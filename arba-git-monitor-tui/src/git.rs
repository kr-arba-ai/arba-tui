//! git 명령을 읽기 전용으로 실행하고 결과를 해석한다.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

/// 나무에 잎으로 그리는 커밋 수의 상한.
pub const MAX_COMMITS: usize = 300;
const MAX_SIDE_BRANCHES: usize = 6;
const MAX_SIDE_COMMITS: usize = 40;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub time: i64,
    pub date: String,
    pub author: String,
    pub subject: String,
}

/// 지금 브랜치에 아직 합쳐지지 않은 커밋이 있는 다른 로컬 브랜치.
#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub name: String,
    pub commits: Vec<Commit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    New,
    Modified,
    Deleted,
    Renamed,
    Conflict,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: String,
    pub kind: Kind,
    pub staged: bool,
    /// 더한 줄과 지운 줄. 보고 있는 저장소에서만 센다.
    pub lines: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub oid: Option<String>,
    /// 분리된 HEAD면 None.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    /// (앞섬, 뒤처짐). 마지막으로 가져온 원격 상태가 기준이다.
    pub ahead_behind: Option<(u32, u32)>,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Default)]
pub struct Repo {
    pub path: PathBuf,
    pub name: String,
    pub status: Status,
    pub total: usize,
    /// 최신 커밋이 앞에 온다.
    pub commits: Vec<Commit>,
    pub sides: Vec<Side>,
    pub branches: usize,
    pub error: Option<String>,
    pub refs: Vec<u8>,
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("git");
    // 인덱스 갱신, 저장소가 지정한 외부 프로그램, 부분 복제의 자동 내려받기를 막아 읽기만 한다.
    cmd.args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"])
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        cmd.env_remove(key);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("git을 실행하지 못했습니다: {e}"))?;
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let errors = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = err.read_to_end(&mut buf);
        buf
    });
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let Ok(output) = rx.recv_timeout(TIMEOUT) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("git이 30초 안에 끝나지 않았습니다".into());
    };
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        return Ok(output);
    }
    let text = errors.join().unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    Err(text.lines().next().unwrap_or("git 오류").to_owned())
}

/// 저장소 하나를 읽는다. 커밋이나 브랜치가 그대로면 이전 결과를 다시 쓴다.
pub fn read(path: &Path, name: &str, prev: Option<&Repo>, detail: bool) -> Repo {
    let mut repo = Repo { path: path.into(), name: name.into(), ..Repo::default() };
    if let Err(e) = fill(&mut repo, prev, detail) {
        repo.error = Some(e);
    }
    repo
}

fn fill(repo: &mut Repo, prev: Option<&Repo>, detail: bool) -> Result<(), String> {
    let dir = repo.path.clone();
    repo.status = parse_status(&git(&dir, &["status", "--porcelain=v2", "--branch", "-z"])?);
    if detail && repo.status.oid.is_some() && !repo.status.changes.is_empty() {
        let args =
            ["diff", "HEAD", "--numstat", "-z", "--no-renames", "--no-ext-diff", "--no-textconv"];
        // 줄 수는 덤이라 실패해도 나머지는 보여준다.
        if let Ok(out) = git(&dir, &args) {
            apply_numstat(&mut repo.status.changes, &out);
        }
    }
    let format = "--format=%(objectname) %(refname)";
    repo.refs = git(&dir, &["for-each-ref", format, "refs/heads"])?;
    if let Some(p) = prev
        && p.error.is_none()
        && p.status.oid == repo.status.oid
        && p.status.branch == repo.status.branch
        && p.refs == repo.refs
    {
        repo.total = p.total;
        repo.commits = p.commits.clone();
        repo.sides = p.sides.clone();
        repo.branches = p.branches;
        return Ok(());
    }
    let refs = String::from_utf8_lossy(&repo.refs).into_owned();
    repo.branches = refs.lines().count();
    let Some(head) = repo.status.oid.clone() else { return Ok(()) };
    let count = git(&dir, &["rev-list", "--count", &head])?;
    repo.total = String::from_utf8_lossy(&count).trim().parse().unwrap_or(0);
    repo.commits = log(&dir, MAX_COMMITS, &[&head])?;
    let not_head = format!("^{head}");
    for line in refs.lines() {
        if repo.sides.len() == MAX_SIDE_BRANCHES {
            break;
        }
        let Some((oid, name)) = line.split_once(' ') else { continue };
        if oid == head {
            continue;
        }
        let commits = log(&dir, MAX_SIDE_COMMITS, &[oid, &not_head])?;
        if !commits.is_empty() {
            let name = name.strip_prefix("refs/heads/").unwrap_or(name).to_owned();
            repo.sides.push(Side { name, commits });
        }
    }
    Ok(())
}

fn log(dir: &Path, max: usize, revs: &[&str]) -> Result<Vec<Commit>, String> {
    let max = format!("--max-count={max}");
    let mut args = vec![
        "log",
        "-z",
        "--no-show-signature",
        "--no-color",
        "--date=format-local:%Y-%m-%d",
        "--format=%ct%x1f%cd%x1f%an%x1f%s",
        &max,
    ];
    args.extend(revs);
    args.push("--");
    Ok(parse_log(&git(dir, &args)?))
}

fn parse_log(out: &[u8]) -> Vec<Commit> {
    String::from_utf8_lossy(out)
        .split('\0')
        .filter_map(|r| {
            let mut f = r.splitn(4, '\x1f');
            Some(Commit {
                time: f.next()?.trim().parse().ok()?,
                date: f.next()?.to_owned(),
                author: clean(f.next()?),
                subject: clean(f.next()?),
            })
        })
        .collect()
}

/// 제어 문자가 터미널로 새지 않게 한다.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

fn parse_status(out: &[u8]) -> Status {
    let text = String::from_utf8_lossy(out);
    let mut st = Status::default();
    let mut records = text.split('\0');
    while let Some(r) = records.next() {
        let Some((tag, rest)) = r.split_once(' ') else { continue };
        let (fields, kind) = match tag {
            "#" => {
                header(&mut st, rest);
                continue;
            }
            "1" => (8, None),
            "2" => {
                records.next(); // 바뀌기 전 이름
                (9, None)
            }
            "u" => (10, Some(Kind::Conflict)),
            "?" => {
                let path = clean(rest);
                st.changes.push(Change { path, kind: Kind::New, staged: false, lines: None });
                continue;
            }
            _ => continue,
        };
        let parts: Vec<&str> = rest.splitn(fields, ' ').collect();
        let (Some(xy), Some(path), true) = (parts.first(), parts.last(), parts.len() == fields)
        else {
            continue;
        };
        let kind = kind.unwrap_or(if xy.contains('D') {
            Kind::Deleted
        } else if tag == "2" {
            Kind::Renamed
        } else if xy.contains('A') {
            Kind::New
        } else {
            Kind::Modified
        });
        let staged = kind != Kind::Conflict && !xy.starts_with('.');
        st.changes.push(Change { path: clean(path), kind, staged, lines: None });
    }
    st
}

fn header(st: &mut Status, line: &str) {
    let Some((key, value)) = line.split_once(' ') else { return };
    match key {
        "branch.oid" if value != "(initial)" => st.oid = Some(value.into()),
        "branch.head" if value != "(detached)" => st.branch = Some(value.into()),
        "branch.upstream" => st.upstream = Some(value.into()),
        "branch.ab" => {
            st.ahead_behind = value.split_once(' ').and_then(|(a, b)| {
                Some((a.trim_start_matches('+').parse().ok()?, b.trim_start_matches('-').parse().ok()?))
            });
        }
        _ => {}
    }
}

fn apply_numstat(changes: &mut [Change], out: &[u8]) {
    let text = String::from_utf8_lossy(out);
    for r in text.split('\0') {
        let mut f = r.splitn(3, '\t');
        let (Some(add), Some(del), Some(path)) = (f.next(), f.next(), f.next()) else { continue };
        // 바이너리 파일은 줄 수가 '-'로 나온다.
        let (Ok(add), Ok(del)) = (add.parse(), del.parse()) else { continue };
        let path = clean(path);
        if let Some(c) = changes.iter_mut().find(|c| c.path == path) {
            c.lines = Some((add, del));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::fs;

    /// 시험이 끝나면 지워지는 임시 저장소.
    pub struct Temp(pub PathBuf);

    impl Temp {
        pub fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("arba-git-{}-{name}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        pub fn run(&self, args: &[&str]) {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", "-C"])
                .arg(&self.0)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn status_records() {
        let out = b"# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0\
# branch.ab +2 -1\x001 .M N... 1 1 1 h h src/a b.rs\x001 A. N... 0 1 1 h h new.rs\0\
2 R. N... 1 1 1 h h R100 to.rs\0from.rs\0u UU N... 1 1 1 1 h h h bad.rs\0\
1 .D N... 1 1 0 h h gone.rs\0? \xed\x95\x9c.txt\0";
        let st = parse_status(out);
        assert_eq!(st.oid.as_deref(), Some("abc"));
        assert_eq!(st.branch.as_deref(), Some("main"));
        assert_eq!(st.ahead_behind, Some((2, 1)));
        let got: Vec<_> = st.changes.iter().map(|c| (c.path.as_str(), c.kind, c.staged)).collect();
        assert_eq!(
            got,
            [
                ("src/a b.rs", Kind::Modified, false),
                ("new.rs", Kind::New, true),
                ("to.rs", Kind::Renamed, true),
                ("bad.rs", Kind::Conflict, false),
                ("gone.rs", Kind::Deleted, false),
                ("한.txt", Kind::New, false),
            ]
        );
    }

    #[test]
    fn unborn_and_detached() {
        let st = parse_status(b"# branch.oid (initial)\0# branch.head main\0");
        assert_eq!((st.oid, st.branch), (None, Some("main".into())));
        let st = parse_status(b"# branch.oid abc\0# branch.head (detached)\0");
        assert_eq!((st.oid, st.branch), (Some("abc".into()), None));
    }

    #[test]
    fn log_drops_control_characters() {
        let c = parse_log("10\x1f2026-01-02\x1fme\x1fhi\x1b[31m\x1fthere\0".as_bytes());
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].subject, "hi [31m there");
        assert!(parse_log(b"").is_empty());
    }

    #[test]
    fn reads_a_real_repository_without_touching_it() {
        let t = Temp::new("read");
        t.run(&["init", "-q", "-b", "main"]);
        let unborn = read(&t.0, "t", None, true);
        assert_eq!((unborn.error.clone(), unborn.total), (None, 0));

        fs::write(t.0.join("a.txt"), "1\n2\n").unwrap();
        t.run(&["add", "."]);
        t.run(&["commit", "-qm", "first"]);
        t.run(&["checkout", "-qb", "side"]);
        t.run(&["commit", "-q", "--allow-empty", "-m", "on side"]);
        t.run(&["checkout", "-q", "main"]);
        fs::write(t.0.join("a.txt"), "1\n3\n4\n").unwrap();
        fs::write(t.0.join("b.txt"), "x").unwrap();
        let index = fs::read(t.0.join(".git/index")).unwrap();

        let repo = read(&t.0, "t", Some(&unborn), true);
        assert_eq!(repo.error, None);
        assert_eq!((repo.total, repo.commits.len(), repo.branches), (1, 1, 2));
        assert_eq!(repo.commits[0].subject, "first");
        assert_eq!(repo.sides.len(), 1);
        assert_eq!((repo.sides[0].name.as_str(), repo.sides[0].commits.len()), ("side", 1));
        assert_eq!(repo.status.changes.len(), 2);
        assert_eq!(repo.status.changes[0].lines, Some((2, 1)));
        assert_eq!(fs::read(t.0.join(".git/index")).unwrap(), index);

        // 다른 브랜치만 바뀌어도 다시 읽는다.
        t.run(&["branch", "-qD", "side"]);
        let again = read(&t.0, "t", Some(&repo), false);
        assert_eq!((again.total, again.sides.len(), again.branches), (1, 0, 1));
    }

    #[test]
    fn errors_are_reported() {
        let missing = std::env::temp_dir().join("arba-git-does-not-exist");
        assert!(read(&missing, "x", None, true).error.is_some());
    }
}
