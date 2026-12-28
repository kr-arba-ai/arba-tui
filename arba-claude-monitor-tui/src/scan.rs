//! 프로젝트 폴더의 변경 시각을 모은다. 파일 내용은 열지 않고 이름과 시각만 본다.
//! 예외는 브랜치와 마지막 커밋 시각을 얻으려고 읽는 `.git/HEAD`와 `.git/logs/HEAD`뿐이다.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAY: Duration = Duration::from_secs(86_400);
const FEED: usize = 100;

/// 작업이 아니라 도구가 만들어 내는 폴더.
const SKIP_DIRS: [&str; 17] = [
    ".git", "target", "node_modules", ".venv", "venv", "__pycache__", "dist", "build", ".next",
    ".cache", ".gradle", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".vite", ".svelte-kit",
    ".turbo",
];
/// 실행 중인 프로그램이 계속 쓰는 파일.
const SKIP_EXTS: [&str; 11] = [
    "log", "tmp", "lock", "db", "db-wal", "db-shm", "db-journal", "sqlite", "sqlite3",
    "sqlite3-wal", "sqlite3-shm",
];

#[derive(Clone, Default, Debug)]
pub struct Project {
    pub name: String,
    pub last: Option<SystemTime>,
    pub last_file: String,
    /// 24시간 안에 바뀐 파일 수
    pub today: usize,
    pub branch: Option<String>,
    pub commit: Option<SystemTime>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Created,
    Modified,
    Removed,
}

#[derive(Clone, Debug)]
pub struct Change {
    pub at: SystemTime,
    pub project: String,
    pub file: String,
    pub kind: Kind,
}

#[derive(Default)]
struct Entry {
    last: Option<(SystemTime, String)>,
    recent: HashMap<String, SystemTime>,
}

impl Entry {
    fn touch(&mut self, file: String, at: SystemTime, now: SystemTime) {
        if self.last.as_ref().is_none_or(|(t, _)| at >= *t) {
            self.last = Some((at, file.clone()));
        }
        if now.duration_since(at).is_ok_and(|age| age < DAY) {
            self.recent.insert(file, at);
        }
    }
}

/// 한 번 훑은 결과.
#[derive(Default)]
pub struct Tree(BTreeMap<String, Entry>);

impl Tree {
    pub fn walk(root: &Path) -> Self {
        let now = SystemTime::now();
        let mut out = Self::default();
        for name in project_names(root) {
            let base = root.join(&name);
            let mut entry = Entry::default();
            let mut stack = vec![base.clone()];
            while let Some(dir) = stack.pop() {
                let Ok(items) = fs::read_dir(&dir) else { continue };
                for item in items.flatten() {
                    // 정션과 링크를 따라가면 같은 곳을 맴돌 수 있다.
                    let Ok(kind) = item.file_type() else { continue };
                    let path = item.path();
                    if kind.is_dir() {
                        if !skip_dir(&item.file_name().to_string_lossy()) {
                            stack.push(path);
                        }
                    } else if kind.is_file()
                        && !skip_file(&path)
                        && let Some(at) = item.metadata().ok().and_then(|m| m.modified().ok())
                    {
                        // 시계가 어긋난 파일이 늘 맨 위에 오지 않게 한다.
                        entry.touch(relative(&base, &path), at.min(now), now);
                    }
                }
            }
            out.0.insert(name, entry);
        }
        out
    }
}

#[derive(Default)]
pub struct Tracker {
    root: PathBuf,
    tree: Tree,
    feed: VecDeque<Change>,
    git: HashMap<String, (Option<String>, Option<SystemTime>)>,
    /// 알림을 받았을 때 이미 사라진 새 파일. 도구가 잠깐 쓴 임시 파일이다.
    ghosts: HashMap<PathBuf, SystemTime>,
}

impl Tracker {
    pub fn new(root: &Path) -> Self {
        let mut t = Self { root: root.to_owned(), ..Self::default() };
        t.refresh_names();
        t
    }

    pub fn names(&self) -> Vec<String> {
        self.tree.0.keys().cloned().collect()
    }

    /// 새로 생기거나 없어진 프로젝트와 Git 상태를 반영한다.
    pub fn refresh_names(&mut self) {
        let names = project_names(&self.root);
        // 루트를 잠깐 읽지 못한 것이면 있던 목록을 지우지 않는다.
        if names.is_empty() && !self.root.is_dir() {
            return;
        }
        self.tree.0.retain(|name, _| names.contains(name));
        self.git.clear();
        for name in names {
            self.git.insert(name.clone(), read_git(&self.root.join(&name)));
            self.tree.0.entry(name).or_default();
        }
    }

    /// 훑는 동안 들어온 실시간 변경이 더 최신이면 남긴다.
    pub fn replace(&mut self, mut tree: Tree) {
        let now = SystemTime::now();
        for (name, old) in std::mem::take(&mut self.tree.0) {
            let entry = tree.0.entry(name).or_default();
            if let Some((at, file)) = old.last {
                entry.touch(file, at, now);
            }
        }
        self.tree = tree;
        self.refresh_names();
    }

    /// 감시자가 알려준 경로 하나를 기록한다.
    pub fn record(&mut self, path: &Path, kind: Kind, now: SystemTime) {
        let Some((project, file)) = locate(&self.root, path) else { return };
        if kind != Kind::Removed {
            let Ok(meta) = fs::metadata(path) else {
                self.ghosts.retain(|_, at| now.duration_since(*at).is_ok_and(|d| d.as_secs() < 10));
                self.ghosts.insert(path.to_owned(), now);
                return;
            };
            // 폴더 자체와, 내용은 그대로인데 속성만 바뀐 파일은 뺀다.
            let fresh = meta
                .modified()
                .is_ok_and(|at| now.duration_since(at).map_or(true, |age| age.as_secs() < 10));
            if !meta.is_file() || (kind == Kind::Modified && !fresh) {
                return;
            }
        }
        let old = self.feed.iter().position(|c| c.project == project && c.file == file);
        let Some(entry) = self.tree.0.get_mut(&project) else { return };
        if kind == Kind::Removed {
            let ghost = self.ghosts.remove(path).is_some();
            let brief = old.filter(|&i| {
                let c = &self.feed[i];
                c.kind == Kind::Created && now.duration_since(c.at).is_ok_and(|d| d.as_secs() < 10)
            });
            if ghost || brief.is_some() {
                entry.recent.remove(&file);
                brief.and_then(|i| self.feed.remove(i));
                return;
            }
        }
        entry.touch(file.clone(), now, now);
        if kind == Kind::Removed {
            entry.recent.remove(&file);
        }
        // 저장 한 번에 알림이 여러 번 오므로 같은 파일은 한 줄로 합친다.
        let mut kind = kind;
        if let Some(old) = old.and_then(|i| self.feed.remove(i)) {
            let just_now = now.duration_since(old.at).is_ok_and(|d| d.as_secs() < 5);
            if just_now && old.kind == Kind::Created && kind == Kind::Modified {
                kind = Kind::Created;
            }
        }
        self.feed.push_front(Change { at: now, project, file, kind });
        self.feed.truncate(FEED);
    }

    pub fn projects(&mut self, now: SystemTime) -> Vec<Project> {
        let mut out: Vec<Project> = Vec::new();
        for (name, entry) in &mut self.tree.0 {
            entry.recent.retain(|_, at| now.duration_since(*at).map_or(true, |age| age < DAY));
            let (branch, commit) = self.git.get(name).cloned().unwrap_or_default();
            let (last, last_file) = match &entry.last {
                Some((at, file)) => (Some(*at), file.clone()),
                None => (None, String::new()),
            };
            out.push(Project {
                name: name.clone(),
                last,
                last_file,
                today: entry.recent.len(),
                branch,
                commit,
            });
        }
        out.sort_by(|a, b| b.last.cmp(&a.last).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub fn feed(&self) -> Vec<Change> {
        self.feed.iter().cloned().collect()
    }
}

fn project_names(root: &Path) -> Vec<String> {
    let Ok(items) = fs::read_dir(root) else { return Vec::new() };
    items
        .flatten()
        .filter(|i| i.file_type().is_ok_and(|t| t.is_dir()))
        .map(|i| i.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !skip_dir(n))
        .collect()
}

fn skip_dir(name: &str) -> bool {
    SKIP_DIRS.iter().any(|s| name.eq_ignore_ascii_case(s))
}

fn skip_file(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy()).unwrap_or_default();
    // 편집 도구가 저장할 때 잠깐 만드는 이름: a.rs.tmp.1234.abcd, a~, .#a
    name.ends_with('~')
        || name.starts_with(".#")
        || name.contains(".tmp.")
        || SKIP_EXTS.iter().any(|s| ext.eq_ignore_ascii_case(s))
}

fn relative(base: &Path, path: &Path) -> String {
    path.strip_prefix(base).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

/// 경로를 (프로젝트, 프로젝트 안 경로)로 나눈다. 볼 필요 없는 파일이면 None.
fn locate(root: &Path, path: &Path) -> Option<(String, String)> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rest
        .components()
        .map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let (project, inside) = parts.split_first()?;
    let (_, dirs) = inside.split_last()?;
    if skip_dir(project) || dirs.iter().any(|d| skip_dir(d)) || skip_file(path) {
        return None;
    }
    Some((project.clone(), inside.join("/")))
}

fn read_git(dir: &Path) -> (Option<String>, Option<SystemTime>) {
    let git = dir.join(".git");
    let branch = fs::read_to_string(git.join("HEAD")).ok().map(|head| {
        let head = head.trim();
        match head.strip_prefix("ref: refs/heads/") {
            Some(name) => name.to_owned(),
            None => head.chars().take(7).collect(),
        }
    });
    let commit = fs::read(git.join("logs/HEAD"))
        .ok()
        .and_then(|log| commit_time(&String::from_utf8_lossy(&log)));
    (branch, commit)
}

/// reflog 마지막 줄의 시각. 이름, 이메일, 메시지는 버린다.
fn commit_time(log: &str) -> Option<SystemTime> {
    let line = log.lines().rev().find(|l| !l.trim().is_empty())?;
    let mut words = line.split('\t').next()?.split_whitespace().rev();
    words.next()?;
    let secs: u64 = words.next()?.parse().ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arba-tower-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn locate_filters_generated_files() {
        let root = Path::new(r"C:\claude");
        let at = |p: &str| locate(root, &root.join(p));
        assert_eq!(at(r"app\src\main.rs"), Some(("app".into(), "src/main.rs".into())));
        assert_eq!(at(r"app\target\debug\x.rs"), None);
        assert_eq!(at(r"app\.git\index"), None);
        assert_eq!(at(r"app\data.db-wal"), None);
        assert_eq!(at(r"app\main.rs.tmp.12.ab"), None);
        assert_eq!(at("loose.png"), None);
        assert_eq!(locate(root, Path::new(r"D:\x\y")), None);
    }

    #[test]
    fn commit_time_ignores_identity_and_message() {
        let log = "0 1 A B <a@b> 100 +0900\tx\n1 2 A B <a@b> 200 +0900\tcommit: 5 6\n";
        assert_eq!(commit_time(log), Some(UNIX_EPOCH + Duration::from_secs(200)));
        assert_eq!(commit_time(""), None);
    }

    #[test]
    fn walk_and_live_changes() {
        let root = temp("walk");
        fs::create_dir_all(root.join("app/src")).unwrap();
        fs::create_dir_all(root.join("app/target")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join("app/src/a.rs"), "a").unwrap();
        fs::write(root.join("app/target/b.rs"), "b").unwrap();
        let mut t = Tracker::new(&root);
        t.replace(Tree::walk(&root));
        let now = SystemTime::now();
        let p = t.projects(now);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].last_file.as_str(), p[0].today), ("src/a.rs", 1));

        let new = root.join("app/src/new.rs");
        fs::write(&new, "n").unwrap();
        t.record(&new, Kind::Created, now);
        t.record(&new, Kind::Modified, now);
        t.record(&root.join("app/src"), Kind::Modified, now);
        assert_eq!(t.feed().len(), 1);
        assert_eq!(t.feed()[0].kind, Kind::Created);
        assert_eq!(t.projects(now)[0].today, 2);

        // 만들자마자 지운 파일은 흔적을 남기지 않는다.
        let ghost = root.join("app/sedAbC");
        t.record(&ghost, Kind::Created, now);
        t.record(&ghost, Kind::Removed, now);
        assert_eq!(t.feed().len(), 1);
        let later = now + Duration::from_secs(60);
        fs::remove_file(&new).unwrap();
        t.record(&new, Kind::Removed, later);
        assert_eq!(t.feed()[0].kind, Kind::Removed);
        assert_eq!(t.projects(later)[0].today, 1);
        fs::remove_dir_all(&root).unwrap();
    }
}
