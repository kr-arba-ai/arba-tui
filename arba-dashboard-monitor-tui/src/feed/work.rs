//! 작업 쪽 숫자: Claude 세션, Git 저장소, 앱 사용 시간, 보안 모니터가 남긴 확인할 항목.
//! 다른 프로젝트 폴더의 파일은 읽기만 한다.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::Sender,
    thread,
    time::{Duration, Instant},
};

use chrono::{Local, NaiveDate, TimeZone};
use serde::Deserialize;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use super::{
    Msg,
    event::clean,
    foreground,
    git::{self, Kind, Repo},
    sessions::Watcher,
};

pub fn spawn(root: &Path, tx: &Sender<Msg>) {
    let (dir, out) = (root.to_owned(), tx.clone());
    thread::spawn(move || claude(&dir, &out));
    let (dir, out) = (root.to_owned(), tx.clone());
    thread::spawn(move || repos(&dir, &out));
    let (dir, out) = (root.join("arba-usage-monitor-tui/data"), tx.clone());
    thread::spawn(move || usage(&dir, &out));
    let (file, out) = (root.join("arba-security-monitor-tui/data/known.json"), tx.clone());
    thread::spawn(move || {
        while out.send(Msg::Watch(fs::read(&file).ok().and_then(|b| watch(&b)))).is_ok() {
            thread::sleep(Duration::from_secs(5));
        }
    });
}

// ---- Claude

fn claude(root: &Path, tx: &Sender<Msg>) {
    let set = |key| std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = set("CLAUDE_CONFIG_DIR").or_else(|| std::env::home_dir().map(|h| h.join(".claude")));
    let (Some(home), Ok(sys)) = (home, System::new()) else { return };
    let sys = RefCell::new(sys);
    let mut watcher = Watcher::new(home, root);
    loop {
        let names: Vec<String> = folders(root)
            .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
            .filter(|n| !n.starts_with('.'))
            .collect();
        let list = watcher.poll(&names, |pid| {
            let pid = Pid::from_u32(pid);
            let mut sys = sys.borrow_mut();
            let only = ProcessesToUpdate::Some(&[pid]);
            sys.refresh_processes_specifics(only, true, ProcessRefreshKind::nothing());
            sys.process(pid).map(|p| p.start_time())
        });
        if tx.send(Msg::Sessions(list)).is_err() {
            return;
        }
        thread::sleep(Duration::from_secs(2));
    }
}

fn folders(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        // 심볼릭 링크와 정션은 is_dir이 거짓이라 따라가지 않는다.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}

// ---- Git

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repos {
    pub total: usize,
    /// (이름, 저장하지 않은 변경 수). 많은 순서
    pub dirty: Vec<(String, usize)>,
    pub conflicts: Vec<String>,
    /// 원격에 올리지 않은 커밋 수
    pub ahead: u32,
    /// 오늘 한 커밋 수
    pub today: usize,
    pub failed: usize,
}

fn repos(root: &Path, tx: &Sender<Msg>) {
    let mut known: HashMap<PathBuf, Repo> = HashMap::new();
    loop {
        let mut next = HashMap::new();
        for path in discover(root) {
            let name = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            let repo = git::read(&path, &name, known.get(&path), false);
            next.insert(path, repo);
        }
        known = next;
        let midnight = Local::now().date_naive().and_time(chrono::NaiveTime::MIN);
        let midnight = Local.from_local_datetime(&midnight).earliest().map_or(i64::MAX, |t| t.timestamp());
        if tx.send(Msg::Repos(sum(known.values(), midnight))).is_err() {
            return;
        }
        thread::sleep(Duration::from_secs(30));
    }
}

/// 프로젝트 폴더와 그 바로 아래까지 저장소를 찾는다.
fn discover(root: &Path) -> Vec<PathBuf> {
    let skip = |p: &PathBuf| {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        !name.starts_with('.') && !matches!(&*name, "node_modules" | "target" | "dist" | "build")
    };
    let first: Vec<PathBuf> = folders(root).filter(skip).collect();
    let second = first.iter().flat_map(|p| folders(p).filter(skip));
    let mut out: Vec<PathBuf> =
        second.chain(first.iter().cloned()).filter(|p| p.join(".git").exists()).collect();
    out.sort();
    out
}

fn sum<'a>(repos: impl Iterator<Item = &'a Repo>, midnight: i64) -> Repos {
    let mut out = Repos::default();
    for r in repos {
        out.total += 1;
        out.failed += usize::from(r.error.is_some());
        out.ahead += r.status.ahead_behind.map_or(0, |(ahead, _)| ahead);
        out.today += r.commits.iter().filter(|c| c.time >= midnight).count();
        if !r.status.changes.is_empty() {
            out.dirty.push((r.name.clone(), r.status.changes.len()));
        }
        if r.status.changes.iter().any(|c| c.kind == Kind::Conflict) {
            out.conflicts.push(r.name.clone());
        }
    }
    out.dirty.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

// ---- 앱 사용

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// 지금 쓰는 앱. 자리를 비웠으면 None
    pub now: Option<String>,
    /// (앱, 초). 오래 쓴 순서
    pub apps: Vec<(String, u32)>,
    /// 사용 시간 모니터의 오늘 기록인지. 아니면 이 화면을 켠 뒤에 잰 값이다.
    pub recorded: bool,
}

fn usage(dir: &Path, tx: &Sender<Msg>) {
    let mut watcher = foreground::Watcher::default();
    let mut own: HashMap<String, f32> = HashMap::new();
    let mut last = Instant::now();
    loop {
        let now = watcher.current().map(|n| clean(&n));
        let passed = last.elapsed().as_secs_f32();
        last = Instant::now();
        // 절전처럼 오래 끊긴 시간은 세지 않는다.
        if let Some(app) = now.as_ref().filter(|_| passed < 5.0) {
            *own.entry(app.clone()).or_default() += passed;
        }
        let recorded = today(dir, Local::now().date_naive());
        let known = recorded.is_some();
        let mut apps: Vec<(String, u32)> = recorded
            .unwrap_or_else(|| own.iter().map(|(n, s)| (n.clone(), *s as u32)).collect())
            .into_iter()
            .collect();
        apps.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if tx.send(Msg::Usage(Usage { now, apps, recorded: known })).is_err() {
            return;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// 사용 시간 모니터의 기록. 한 줄이 "시작 끝 앱 이름"이고 탭으로 나뉜다.
fn today(dir: &Path, date: NaiveDate) -> Option<HashMap<String, u32>> {
    let data = fs::read(dir.join(format!("{date}.txt"))).ok()?;
    let seconds = |t: &str| {
        let mut p = t.split(':').map(|p| p.parse::<u32>().ok());
        Some(p.next()?? * 3600 + p.next()?? * 60 + p.next()??)
    };
    let mut out = HashMap::new();
    for line in String::from_utf8_lossy(&data).lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(start), Some(end), Some(app)) =
            (parts.next().and_then(seconds), parts.next().and_then(seconds), parts.next())
        else {
            continue;
        };
        *out.entry(clean(app)).or_default() += end.saturating_sub(start);
    }
    Some(out)
}

// ---- 보안 모니터의 기억

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Watch {
    /// 아직 확인하지 않은 새 항목 수
    pub fresh: usize,
    /// 그중 눈여겨볼 까닭이 있는 항목 이름. 최근 것부터
    pub flagged: Vec<String>,
}

fn watch(bytes: &[u8]) -> Option<Watch> {
    #[derive(Deserialize)]
    struct File {
        items: HashMap<String, Item>,
    }
    #[derive(Deserialize)]
    struct Item {
        known: bool,
        first: u64,
        title: String,
        #[serde(default)]
        flags: Vec<String>,
    }
    let file: File = serde_json::from_slice(bytes).ok()?;
    let mut fresh: Vec<Item> = file.items.into_values().filter(|i| !i.known).collect();
    fresh.sort_by_key(|i| std::cmp::Reverse(i.first));
    Some(Watch {
        fresh: fresh.len(),
        flagged: fresh.iter().filter(|i| !i.flags.is_empty()).map(|i| clean(&i.title)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::git::{Change, Commit};

    #[test]
    fn repos_are_summed() {
        let commit = |time| Commit { time, date: String::new(), author: String::new(), subject: String::new() };
        let change = |kind| Change { path: "a".into(), kind, staged: false, lines: None };
        let mut a = Repo { name: "a".into(), commits: vec![commit(100), commit(50)], ..Repo::default() };
        a.status.changes = vec![change(Kind::New)];
        a.status.ahead_behind = Some((2, 1));
        let mut b = Repo { name: "b".into(), ..Repo::default() };
        b.status.changes = vec![change(Kind::Conflict), change(Kind::New)];
        let c = Repo { error: Some("x".into()), ..Repo::default() };
        let s = sum([&a, &b, &c].into_iter(), 100);
        assert_eq!((s.total, s.ahead, s.today, s.failed), (3, 2, 1, 1));
        assert_eq!(s.dirty, [("b".into(), 2), ("a".into(), 1)]);
        assert_eq!(s.conflicts, ["b"]);
    }

    #[test]
    fn usage_file_is_read() {
        let dir = std::env::temp_dir().join(format!("arba-dashboard-{}", std::process::id()));
        let date = NaiveDate::from_ymd_opt(2026, 1, 2).unwrap();
        assert_eq!(today(&dir, date), None);
        fs::create_dir_all(&dir).unwrap();
        let text = "09:00:00\t09:10:00\tA\n깨진 줄\n10:00:00\t10:00:30\tA\n10:00:30\t10:01:00\tB C\n";
        fs::write(dir.join("2026-01-02.txt"), text).unwrap();
        let got = today(&dir, date).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, HashMap::from([("A".into(), 630), ("B C".into(), 30)]));
    }

    #[test]
    fn security_memory_is_read() {
        let json = r#"{"learn":{"port":0},"items":{
            "1":{"known":true,"first":9,"kind":"Port","title":"old","value":"","path":null,"facts":[],"flags":["x"]},
            "2":{"known":false,"first":1,"kind":"Port","title":"new","value":"","path":null,"facts":[],"flags":[]},
            "3":{"known":false,"first":2,"kind":"Start","title":"odd","value":"","path":null,"facts":[],"flags":["서명 없음"]}}}"#;
        assert_eq!(watch(json.as_bytes()), Some(Watch { fresh: 2, flagged: vec!["odd".into()] }));
        assert_eq!(watch(b"{"), None);
    }
}
