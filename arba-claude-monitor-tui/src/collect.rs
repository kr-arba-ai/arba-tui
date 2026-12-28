//! 파일 감시, 세션, 프로세스 정보를 1초마다 합쳐 화면 쪽으로 보내는 수집 스레드.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use notify::{EventKind, RecursiveMode, Watcher as _, event::ModifyKind};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

use crate::{
    scan::{Change, Kind, Project, Tracker, Tree},
    sessions::{Session, Status, Watcher},
};

const INTERVAL: Duration = Duration::from_secs(1);
const NAMES_EVERY: Duration = Duration::from_secs(5);
/// 감시자가 놓친 변경을 메우려고 전체를 다시 훑는 간격.
const WALK_EVERY: Duration = Duration::from_secs(600);

/// 셸과 창 껍데기는 "무엇을 실행 중인지"를 알려주지 않으므로 뺀다.
const SHELLS: [&str; 11] = [
    "bash", "sh", "cmd", "powershell", "pwsh", "conhost", "openconsole", "claude", "timeout",
    "tail", "sleep",
];

#[derive(Clone, Default)]
pub struct Snapshot {
    /// 최근에 바뀐 순서
    pub projects: Vec<Project>,
    pub changes: Vec<Change>,
    pub sessions: Vec<Session>,
    /// 프로젝트 폴더에서 실행 중인 프로그램 이름
    pub programs: HashMap<String, Vec<String>>,
    /// 첫 전체 훑기가 끝났는지
    pub ready: bool,
    /// 실시간 감시가 되는지. 안 되면 10분마다 훑은 결과만 나온다.
    pub live: bool,
}

struct Proc {
    pid: u32,
    parent: Option<u32>,
    name: String,
    started: u64,
    project: Option<String>,
}

pub fn spawn(root: PathBuf, home: PathBuf) -> Result<Receiver<Snapshot>, sysinfo::Error> {
    let sys = System::new()?;
    let (tx, rx) = sync_channel(2);
    thread::spawn(move || run(sys, &root, home, &tx));
    Ok(rx)
}

fn run(mut sys: System, root: &Path, home: PathBuf, tx: &SyncSender<Snapshot>) {
    // 훑기보다 감시를 먼저 켜야 그 사이의 변경을 놓치지 않는다.
    let (event_tx, events) = channel();
    let mut watcher = notify::recommended_watcher(move |e| {
        let _ = event_tx.send(e);
    })
    .ok();
    let live = watcher.as_mut().is_some_and(|w| w.watch(root, RecursiveMode::Recursive).is_ok());

    let (tree_tx, trees) = channel();
    let mut walking = true;
    walk(root, &tree_tx);
    let mut tracker = Tracker::new(root);
    let mut sessions = Watcher::new(home, root);
    let mut ready = false;
    let (mut names_at, mut walk_at) = (Instant::now(), Instant::now());
    loop {
        let started = Instant::now();
        let now = SystemTime::now();
        let mut missed = false;
        for event in events.try_iter() {
            match event {
                Ok(e) if e.need_rescan() => missed = true,
                Ok(e) => {
                    for path in &e.paths {
                        if let Some(kind) = change_kind(&e.kind, path) {
                            tracker.record(path, kind, now);
                        }
                    }
                }
                Err(_) => missed = true,
            }
        }
        if let Ok(tree) = trees.try_recv() {
            tracker.replace(tree);
            (ready, walking, walk_at) = (true, false, started);
        }
        if !walking && (missed || walk_at.elapsed() > WALK_EVERY) {
            walking = true;
            walk(root, &tree_tx);
        }
        if names_at.elapsed() > NAMES_EVERY {
            tracker.refresh_names();
            names_at = started;
        }
        let procs = processes(&mut sys, root);
        let mut list = sessions.poll(&tracker.names(), |pid| {
            procs.iter().find(|p| p.pid == pid).map(|p| p.started)
        });
        for s in &mut list {
            s.jobs = jobs(s, &procs);
        }
        let snapshot = Snapshot {
            projects: tracker.projects(now),
            changes: tracker.feed(),
            sessions: list,
            programs: programs(&procs),
            ready,
            live,
        };
        if tx.send(snapshot).is_err() {
            return;
        }
        thread::sleep(INTERVAL.saturating_sub(started.elapsed()));
    }
}

fn walk(root: &Path, tx: &Sender<Tree>) {
    let (root, tx) = (root.to_owned(), tx.clone());
    thread::spawn(move || {
        let _ = tx.send(Tree::walk(&root));
    });
}

fn change_kind(kind: &EventKind, path: &Path) -> Option<Kind> {
    match kind {
        EventKind::Create(_) => Some(Kind::Created),
        EventKind::Remove(_) => Some(Kind::Removed),
        // 이름 바꾸기는 옛 이름과 새 이름이 따로 온다.
        EventKind::Modify(ModifyKind::Name(_)) if !path.exists() => Some(Kind::Removed),
        EventKind::Modify(_) => Some(Kind::Modified),
        _ => None,
    }
}

fn processes(sys: &mut System, root: &Path) -> Vec<Proc> {
    let kind = ProcessRefreshKind::nothing()
        .with_exe(UpdateKind::OnlyIfNotSet)
        .with_cwd(UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let inside = |path: Option<&Path>| {
        let first = path?.strip_prefix(root).ok()?.components().next()?;
        Some(first.as_os_str().to_string_lossy().into_owned())
    };
    sys.processes()
        .values()
        .map(|p| {
            let name = p.name().to_string_lossy();
            Proc {
                pid: p.pid().as_u32(),
                parent: p.parent().map(Pid::as_u32),
                name: name.strip_suffix(".exe").unwrap_or(&name).to_owned(),
                started: p.start_time(),
                project: inside(p.exe()).or_else(|| inside(p.cwd())),
            }
        })
        .collect()
}

fn is_shell(name: &str) -> bool {
    SHELLS.iter().any(|s| name.eq_ignore_ascii_case(s))
}

fn programs(procs: &[Proc]) -> HashMap<String, Vec<String>> {
    let me = std::process::id();
    let mut out: HashMap<String, BTreeSet<String>> = HashMap::new();
    for p in procs.iter().filter(|p| p.pid != me && !is_shell(&p.name)) {
        if let Some(project) = &p.project {
            out.entry(project.clone()).or_default().insert(p.name.clone());
        }
    }
    out.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect()
}

/// 이번 작업에서 세션이 띄운 프로그램. 세션과 함께 켜지는 MCP 서버는 시작 시각으로 거른다.
fn jobs(s: &Session, procs: &[Proc]) -> Vec<String> {
    if s.status != Status::Busy {
        return Vec::new();
    }
    let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let from = secs(s.since).max(secs(s.started) + 10);
    let mut family = vec![s.pid];
    let mut out = BTreeSet::new();
    let mut i = 0;
    while let Some(&parent) = family.get(i) {
        for p in procs.iter().filter(|p| p.parent == Some(parent)) {
            // 부모 pid가 재사용되면 고리가 생길 수 있다.
            if family.contains(&p.pid) {
                continue;
            }
            family.push(p.pid);
            if p.started >= from && !is_shell(&p.name) {
                out.insert(p.name.clone());
            }
        }
        i += 1;
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(pid: u32, parent: u32, name: &str, started: u64) -> Proc {
        Proc { pid, parent: Some(parent), name: name.into(), started, project: None }
    }

    #[test]
    fn jobs_skip_shells_and_helpers_started_with_the_session() {
        let at = |s| UNIX_EPOCH + Duration::from_secs(s);
        let mut s = Session {
            pid: 1, status: Status::Busy, since: at(100), started: at(100),
            project: None, act: None, last: None, step: None, subagents: 0, jobs: vec![],
        };
        let procs = [
            proc(1, 3, "claude", 100),
            proc(2, 1, "node", 102),
            proc(3, 1, "bash", 200),
            proc(4, 3, "cargo", 200),
            proc(5, 9, "other", 200),
        ];
        assert_eq!(jobs(&s, &procs), ["cargo"]);
        s.status = Status::Idle;
        assert!(jobs(&s, &procs).is_empty());
    }

    /// 실제 폴더 감시가 변경을 잡는지 본다.
    #[test]
    fn live_change_reaches_the_snapshot() {
        let root = std::env::temp_dir().join(format!("arba-tower-live-{}", std::process::id()));
        std::fs::create_dir_all(root.join("app")).unwrap();
        let rx = spawn(root.clone(), root.join("no-home")).expect("수집 시작");
        let wait = |what: &str, ok: &dyn Fn(&Snapshot) -> bool| {
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                if rx.recv_timeout(Duration::from_secs(20)).is_ok_and(|s| ok(&s)) {
                    return;
                }
            }
            panic!("{what}");
        };
        wait("첫 훑기", &|s| s.ready && s.live && s.projects.len() == 1);
        std::fs::write(root.join("app/hello.txt"), "x").unwrap();
        wait("파일 추가", &|s| s.changes.first().is_some_and(|c| c.file == "hello.txt"));
        drop(rx);
        let _ = std::fs::remove_dir_all(&root);
    }
}
