//! 저장소를 찾고, 작업 스레드 몇 개로 돌아가며 상태를 읽는다.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use crate::git::{self, Repo};

const WORKERS: usize = 4;
/// 보고 있는 저장소와 나머지 저장소를 다시 읽는 간격.
const FOCUS_EVERY: Duration = Duration::from_secs(3);
const OTHER_EVERY: Duration = Duration::from_secs(20);
const DISCOVER_EVERY: Duration = Duration::from_secs(60);
const DEPTH: usize = 3;
const CLIMB: usize = 4;

pub enum Msg {
    /// 지금 있는 저장소 전체. 없어진 저장소를 지우는 데 쓴다.
    Found(Vec<PathBuf>),
    Repo(Arc<Repo>),
}

#[derive(Default)]
struct Job {
    name: String,
    busy: bool,
    done: Option<Instant>,
    last: Option<Arc<Repo>>,
}

#[derive(Default)]
struct Shared {
    jobs: HashMap<PathBuf, Job>,
    focus: Option<PathBuf>,
}

pub struct Collector {
    shared: Arc<Mutex<Shared>>,
    pub messages: Receiver<Msg>,
}

impl Collector {
    pub fn spawn(root: PathBuf) -> io::Result<Self> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, messages) = mpsc::channel();
        for i in 0..WORKERS {
            let (shared, tx) = (shared.clone(), tx.clone());
            thread::Builder::new().name(format!("git-{i}")).spawn(move || work(&shared, &tx))?;
        }
        let s = shared.clone();
        thread::Builder::new().name("discover".into()).spawn(move || {
            loop {
                let found = discover(&root);
                {
                    let mut s = lock(&s);
                    s.jobs.retain(|p, _| found.contains(p));
                    for p in &found {
                        let name = label(&root, p);
                        s.jobs.entry(p.clone()).or_insert_with(|| Job { name, ..Job::default() });
                    }
                }
                if tx.send(Msg::Found(found)).is_err() {
                    return;
                }
                thread::sleep(DISCOVER_EVERY);
            }
        })?;
        Ok(Self { shared, messages })
    }

    pub fn focus(&self, path: Option<&Path>) {
        let mut s = lock(&self.shared);
        if s.focus.as_deref() != path {
            s.focus = path.map(Path::to_owned);
            // 고르자마자 줄 수까지 다시 읽는다.
            if let Some(job) = path.and_then(|p| s.jobs.get_mut(p)) {
                job.done = None;
            }
        }
    }

    pub fn refresh(&self) {
        for job in lock(&self.shared).jobs.values_mut() {
            job.done = None;
        }
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

fn work(shared: &Mutex<Shared>, tx: &Sender<Msg>) {
    loop {
        let next = {
            let mut s = lock(shared);
            let picked = pick(&s, Instant::now());
            picked.and_then(|path| {
                let focused = s.focus.as_ref() == Some(&path);
                let job = s.jobs.get_mut(&path)?;
                job.busy = true;
                // 읽는 중에 새로 고침을 누르면 None으로 돌아가 한 번 더 읽는다.
                job.done = Some(Instant::now());
                Some((job.name.clone(), job.last.clone(), focused, path))
            })
        };
        let Some((name, last, focused, path)) = next else {
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let repo = Arc::new(git::read(&path, &name, last.as_deref(), focused));
        if let Some(job) = lock(shared).jobs.get_mut(&path) {
            job.busy = false;
            job.done = job.done.map(|_| Instant::now());
            job.last = Some(repo.clone());
        }
        if tx.send(Msg::Repo(repo)).is_err() {
            return;
        }
    }
}

/// 다시 읽을 때가 된 저장소 중 보고 있는 것, 아직 안 읽은 것, 오래된 것 순으로 고른다.
fn pick(s: &Shared, now: Instant) -> Option<PathBuf> {
    s.jobs
        .iter()
        .filter(|(_, j)| !j.busy)
        .filter_map(|(p, j)| {
            let focused = s.focus.as_ref() == Some(p);
            let every = if focused { FOCUS_EVERY } else { OTHER_EVERY };
            let due = j.done.is_none_or(|d| now.duration_since(d) >= every);
            due.then_some(((!focused, j.done, p), p))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, p)| p.clone())
}

fn label(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let rel = if rel.as_os_str().is_empty() { path.file_name().map_or(path, Path::new) } else { rel };
    rel.to_string_lossy().replace('\\', "/")
}

pub fn discover(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join(".git").exists() {
        out.push(dir.to_owned());
    }
    if depth == DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        // 심볼릭 링크와 정션은 is_dir이 거짓이라 따라가지 않는다.
        if e.file_type().is_ok_and(|t| t.is_dir()) && !skip(&e.file_name().to_string_lossy()) {
            walk(&e.path(), depth + 1, out);
        }
    }
}

fn skip(name: &str) -> bool {
    name.starts_with(['.', '$'])
        || matches!(
            name,
            "node_modules" | "target" | "venv" | "__pycache__" | "dist" | "build" | "vendor"
        )
}

/// 폴더를 지정하지 않았을 때 볼 곳. 저장소 안에서 열면 그 저장소의 옆 폴더들까지 보고,
/// 저장소가 없는 폴더에서 열면 저장소가 나올 때까지 위로 올라간다.
pub fn default_root(cwd: &Path) -> (PathBuf, Option<PathBuf>) {
    let own = cwd.ancestors().find(|p| p.join(".git").exists());
    let start = own.and_then(Path::parent).unwrap_or(cwd);
    let root = start
        .ancestors()
        .take(CLIMB + 1)
        // 드라이브 전체를 훑지 않는다.
        .filter(|p| p.parent().is_some())
        .find(|p| !discover(p).is_empty())
        .or(own)
        .unwrap_or(cwd);
    (root.to_owned(), own.map(Path::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::Temp;

    #[test]
    fn finds_nested_repositories_and_the_default_root() {
        let t = Temp::new("discover");
        for d in ["a/.git", "a/wiki/.git", "b/c/.git", "node_modules/x/.git", "tool/target/release"] {
            fs::create_dir_all(t.0.join(d)).unwrap();
        }
        let found = discover(&t.0);
        assert_eq!(found, ["a", "a/wiki", "b/c"].map(|d| t.0.join(d)));
        assert_eq!(label(&t.0, &found[1]), "a/wiki");
        assert_eq!(default_root(&t.0.join("tool/target/release")), (t.0.clone(), None));
        assert_eq!(default_root(&t.0.join("a")), (t.0.clone(), Some(t.0.join("a"))));
    }

    #[test]
    fn focused_repository_comes_first() {
        let now = Instant::now();
        let mut s = Shared::default();
        let old = now.checked_sub(Duration::from_secs(5)).unwrap();
        for (name, done) in [("a", Some(old)), ("b", None), ("c", Some(old))] {
            s.jobs.insert(name.into(), Job { done, ..Job::default() });
        }
        assert_eq!(pick(&s, now), Some("b".into()));
        s.focus = Some("c".into());
        assert_eq!(pick(&s, now), Some("c".into()));
        s.jobs.get_mut(Path::new("c")).unwrap().busy = true;
        s.jobs.get_mut(Path::new("b")).unwrap().busy = true;
        assert_eq!(pick(&s, now), None);
    }
}
