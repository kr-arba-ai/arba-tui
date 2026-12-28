//! 무엇을 이미 알고 있는지 기억하는 곳. `data/known.json` 한 파일에 저장한다.

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Kind {
    Port,
    Conn,
    Start,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Port, Self::Conn, Self::Start];

    pub fn label(self) -> &'static str {
        match self {
            Self::Port => "열린 포트",
            Self::Conn => "외부 연결",
            Self::Start => "시작 프로그램",
        }
    }
}

/// 이번에 본 것 하나.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    /// 같은 것인지 가르는 이름. 버전처럼 자주 바뀌는 부분은 빠져 있다.
    #[serde(skip)]
    pub key: String,
    pub kind: Kind,
    pub title: String,
    pub value: String,
    /// 실행 파일
    pub path: Option<String>,
    pub facts: Vec<(String, String)>,
    /// 눈여겨볼 까닭
    pub flags: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub known: bool,
    /// 처음 본 때(유닉스 초)
    pub first: u64,
    #[serde(flatten)]
    pub seen: Seen,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    /// 종류마다 남은 배우는 시간(초). 없으면 아직 한 번도 보지 못한 종류다.
    learn: BTreeMap<String, u64>,
    items: BTreeMap<String, Record>,
}

pub struct Store {
    path: PathBuf,
    file: File,
    dirty: bool,
}

impl Store {
    /// 파일이 깨졌으면 덮어쓰지 않고 실패한다.
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let mut file: File = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => File::default(),
            Err(e) => return Err(e),
        };
        for (k, r) in &mut file.items {
            r.seen.key.clone_from(k);
        }
        Ok(Self { path, file, dirty: false })
    }

    /// 이번에 본 것들을 적는다. `scope` 를 처음 보면 `learn` 초 동안 본 것은 모두 아는 것으로 친다.
    pub fn observe(&mut self, scope: &str, learn: u64, elapsed: u64, now: u64, seen: &[Seen]) {
        let left = self.file.learn.get(scope).copied();
        let learning = left.is_none_or(|l| l > 0);
        let next = left.map_or(learn, |l| l.saturating_sub(elapsed));
        if left != Some(next) {
            self.file.learn.insert(scope.to_owned(), next);
            // 배우는 동안 매초 쓰지 않고, 시작과 끝 그리고 새것이 있을 때만 쓴다.
            self.dirty |= left.is_none() || next == 0;
        }
        for s in seen {
            if let Some(r) = self.file.items.get_mut(&s.key) {
                // 처음 본 까닭은 남겨 둔다.
                let mut fresh = s.clone();
                for f in &r.seen.flags {
                    if !fresh.flags.contains(f) {
                        fresh.flags.push(f.clone());
                    }
                }
                r.seen = fresh;
                continue;
            }
            let mut fresh = s.clone();
            if s.kind == Kind::Start && !learning && self.has_sibling(&s.key) {
                fresh.flags.push("있던 항목의 실행 명령이 바뀜".into());
            }
            self.dirty = true;
            self.file.items.insert(s.key.clone(), Record { known: learning, first: now, seen: fresh });
        }
    }

    /// 시작 프로그램의 열쇠는 `종류|등록된 곳|이름|명령` 이다. 명령만 다른 것이 있는지 본다.
    fn has_sibling(&self, key: &str) -> bool {
        let Some(end) = key.match_indices('|').nth(2).map(|(i, _)| i + 1) else { return false };
        let prefix = &key[..end];
        self.file.items.range(prefix.to_owned()..).next().is_some_and(|(k, _)| k.starts_with(prefix))
    }

    pub fn set_known(&mut self, keys: &[String], known: bool) {
        for k in keys {
            if let Some(r) = self.file.items.get_mut(k) {
                self.dirty |= r.known != known;
                r.known = known;
            }
        }
    }

    pub fn records(&self) -> impl Iterator<Item = (&String, &Record)> {
        self.file.items.iter()
    }

    /// 배우는 시간이 가장 많이 남은 종류의 남은 초.
    pub fn learning(&self) -> u64 {
        self.file.learn.values().copied().max().unwrap_or(0)
    }

    pub fn save(&mut self, force: bool) -> io::Result<()> {
        if !self.dirty && !force {
            return Ok(());
        }
        // 쓰다가 꺼져도 원래 파일이 남도록 옆에 쓰고 바꿔 끼운다.
        let temp = self.path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(&self.file)?)?;
        fs::rename(&temp, &self.path)?;
        self.dirty = false;
        Ok(())
    }
}

/// 프로젝트 폴더의 `data`. 실행 파일만 옮겨 쓰면 그 옆에 만든다.
pub fn data_dir() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let root = exe.ancestors().skip(1).find(|d| d.join("Cargo.toml").is_file());
    let dir = root.or(exe.parent()).unwrap_or(Path::new(".")).join("data");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn seen(kind: Kind, key: &str) -> Seen {
        Seen {
            key: key.into(),
            kind,
            title: key.into(),
            value: String::new(),
            path: None,
            facts: Vec::new(),
            flags: Vec::new(),
        }
    }

    pub fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("arba-secmon-{}-{name}.json", std::process::id()));
        let _ = fs::remove_file(&p);
        p
    }

    fn known(s: &Store, key: &str) -> bool {
        s.file.items[key].known
    }

    #[test]
    fn learns_first_then_reports_new_and_remembers() {
        let path = temp("learn");
        let mut s = Store::open(path.clone()).unwrap();
        s.observe("port", 0, 0, 1, &[seen(Kind::Port, "a")]);
        s.observe("port", 0, 1, 2, &[seen(Kind::Port, "a"), seen(Kind::Port, "b")]);
        assert!(known(&s, "a") && !known(&s, "b"));
        s.save(false).unwrap();

        // 다시 켜도 새것은 확인할 때까지 새것이다.
        let mut s = Store::open(path.clone()).unwrap();
        s.observe("port", 0, 1, 3, &[seen(Kind::Port, "b"), seen(Kind::Port, "c")]);
        assert!(!known(&s, "b") && !known(&s, "c"));
        assert_eq!(s.file.items["b"].first, 2);
        s.set_known(&["b".into()], true);
        assert!(known(&s, "b"));
        s.set_known(&["b".into()], false);
        assert!(!known(&s, "b"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn learning_period_counts_down() {
        let mut s = Store::open(temp("period")).unwrap();
        s.observe("conn", 10, 0, 0, &[]);
        s.observe("conn", 10, 9, 0, &[seen(Kind::Conn, "a")]);
        assert_eq!(s.learning(), 1);
        s.observe("conn", 10, 5, 0, &[seen(Kind::Conn, "b")]);
        s.observe("conn", 10, 1, 0, &[seen(Kind::Conn, "c")]);
        assert!(known(&s, "a") && known(&s, "b") && !known(&s, "c"));
    }

    #[test]
    fn changed_startup_command_is_flagged() {
        let mut s = Store::open(temp("changed")).unwrap();
        s.observe("start", 0, 0, 0, &[seen(Kind::Start, "start|run|A|a.exe")]);
        let next = [seen(Kind::Start, "start|run|A|b.exe"), seen(Kind::Start, "start|run|AB|b.exe")];
        s.observe("start", 0, 1, 0, &next);
        // 다시 봐도 까닭이 사라지지 않는다.
        s.observe("start", 0, 1, 0, &next);
        assert_eq!(s.file.items["start|run|A|b.exe"].seen.flags.len(), 1);
        assert!(s.file.items["start|run|AB|b.exe"].seen.flags.is_empty());
    }

    #[test]
    fn broken_file_is_not_overwritten() {
        let path = temp("broken");
        fs::write(&path, "{깨짐").unwrap();
        assert!(Store::open(path.clone()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{깨짐");
        fs::remove_file(path).unwrap();
    }
}
