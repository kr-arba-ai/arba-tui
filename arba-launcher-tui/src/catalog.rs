//! programs.toml 을 읽고, 폴더를 살펴 지금 열 수 있는지 판단한다.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;

pub const LIST: &str = "programs.toml";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    program: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    folder: String,
    title: String,
    group: String,
    #[serde(default)]
    scene: String,
    #[serde(default)]
    about: String,
    done: bool,
    demo: Option<String>,
    /// 묶음 배포(bin 폴더)에서 쓰는 실행 파일 이름. 소스 폴더에서는 Cargo.toml 에서 읽는다.
    exe: Option<String>,
    /// 묶음 배포에서 터미널 창 크기("가로,세로" 또는 "fullscreen")
    size: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// 바로 열린다.
    Ready,
    /// 완성됐지만 실행 파일이 없어 처음 열 때 빌드한다.
    NeedsBuild,
    /// 폴더는 있지만 완성 전이다.
    InProgress,
    /// 아직 폴더도 없다.
    Planned,
    /// 완성으로 적혀 있는데 start.bat 이 없다.
    Broken,
}

impl State {
    pub fn can_open(self) -> bool {
        matches!(self, State::Ready | State::NeedsBuild)
    }
}

#[derive(Clone, Debug)]
pub struct Program {
    pub folder: String,
    pub title: String,
    pub group: String,
    pub scene: String,
    pub about: String,
    pub state: State,
    pub dir: PathBuf,
    pub demo: Option<String>,
    /// 켜져 있는지 확인할 실행 파일 이름(소문자)
    pub exe: Option<String>,
    pub running: bool,
    /// 묶음 배포일 때 bin 폴더 안 실행 파일의 경로
    pub bundled: Option<PathBuf>,
    pub size: Option<String>,
}

/// 실행 파일 위치에서 위로 올라가며 programs.toml 이 있는 런처 폴더를 찾는다.
pub fn home() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().skip(1).find(|d| d.join(LIST).is_file()).map(Path::to_path_buf)
}

/// 목록의 프로그램 뒤에, 목록에 없는 arba-*-tui 폴더를 붙여 돌려준다.
pub fn load(home: &Path) -> Result<Vec<Program>, String> {
    let text = fs::read_to_string(home.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?;
    let file: File = toml::from_str(&text).map_err(|e| {
        let line = e.span().map_or(0, |s| text[..s.start].matches('\n').count() + 1);
        format!("{LIST} {line}번째 줄: {}", e.message())
    })?;
    // bin 폴더가 런처 옆에 있으면 실행 파일만 모아 둔 묶음 배포다.
    let bundle = home.join("bin").is_dir();
    let root = if bundle { home } else { home.parent().ok_or("런처 폴더의 위 폴더가 없습니다")? };

    let mut seen = HashSet::new();
    let mut list = Vec::new();
    for e in file.program {
        // 폴더 밖의 bat 을 실행하지 않도록 이름만 받는다.
        for name in std::iter::once(&e.folder).chain(&e.demo) {
            if name.is_empty() || name.contains(['/', '\\', ':']) || name == ".." {
                return Err(format!("{LIST}: 이름만 적어야 합니다: {name}"));
            }
        }
        if !seen.insert(e.folder.to_lowercase()) {
            return Err(format!("{LIST}: 같은 폴더가 두 번 있습니다: {}", e.folder));
        }
        if let Some(x) = &e.exe
            && (x.is_empty() || x.contains(['/', '\\', ':']) || x == "..")
        {
            return Err(format!("{LIST}: 이름만 적어야 합니다: {x}"));
        }
        if bundle {
            let exe = e.exe.clone();
            let path = exe.as_ref().map(|x| home.join("bin").join(x)).filter(|p| p.is_file());
            let state = match (e.done, path.is_some()) {
                (true, true) => State::Ready,
                (true, false) => State::Broken,
                (false, _) => State::InProgress,
            };
            list.push(Program {
                demo: e.demo.filter(|_| path.is_some()),
                exe: exe.map(|x| x.to_lowercase()),
                folder: e.folder,
                title: e.title,
                group: e.group,
                scene: e.scene,
                about: e.about,
                state,
                dir: home.to_path_buf(),
                running: false,
                bundled: path,
                size: e.size,
            });
            continue;
        }
        let dir = root.join(&e.folder);
        let (manifest_exe, _) = manifest(&dir);
        let exe = e.exe.clone().or(manifest_exe);
        let built = exe.as_ref().is_some_and(|x| dir.join("target/release").join(x).is_file());
        let state = match (e.done, dir.join("start.bat").is_file()) {
            (true, true) if built => State::Ready,
            (true, true) => State::NeedsBuild,
            (true, false) => State::Broken,
            (false, _) if dir.is_dir() => State::InProgress,
            (false, _) => State::Planned,
        };
        list.push(Program {
            demo: e.demo.filter(|d| dir.join(d).is_file()),
            exe: exe.map(|x| x.to_lowercase()),
            folder: e.folder,
            title: e.title,
            group: e.group,
            scene: e.scene,
            about: e.about,
            state,
            dir,
            running: false,
            bundled: None,
            size: None,
        });
    }
    if bundle {
        return Ok(list);
    }

    let mut extra: Vec<PathBuf> = fs::read_dir(root)
        .map_err(|e| format!("{}: {e}", root.display()))?
        .flatten()
        .map(|d| d.path())
        .filter(|p| p.is_dir() && p.as_path() != home)
        .collect();
    extra.sort();
    for dir in extra {
        let folder = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let low = folder.to_lowercase();
        if !(low.starts_with("arba-") && low.ends_with("-tui")) || seen.contains(&low) {
            continue;
        }
        let (exe, about) = manifest(&dir);
        list.push(Program {
            title: low["arba-".len()..low.len() - "-tui".len()].replace('-', " "),
            group: "새로 발견한 폴더".into(),
            scene: String::new(),
            about: about.unwrap_or_default(),
            state: State::InProgress,
            demo: None,
            exe: exe.map(|x| x.to_lowercase()),
            folder,
            dir,
            running: false,
            bundled: None,
            size: None,
        });
    }
    Ok(list)
}

/// Cargo.toml 에서 실행 파일 이름과 설명을 읽는다.
fn manifest(dir: &Path) -> (Option<String>, Option<String>) {
    let table = fs::read_to_string(dir.join("Cargo.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .unwrap_or_default();
    let package = table.get("package");
    let text = |v: Option<&toml::Value>| v.and_then(|v| v.as_str()).map(String::from);
    let bin = table.get("bin").and_then(|b| b.get(0)).and_then(|b| b.get("name"));
    let name = text(bin).or_else(|| text(package.and_then(|p| p.get("name"))));
    (name.map(|n| n + ".exe"), text(package.and_then(|p| p.get("description"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str, list: &str) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test").join(name);
        let _ = fs::remove_dir_all(&root);
        let home = root.join("arba-launcher-tui");
        fs::create_dir_all(&home).unwrap();
        fs::write(home.join(LIST), list).unwrap();
        home
    }

    fn entry(folder: &str, done: bool) -> String {
        format!("[[program]]\nfolder='{folder}'\ntitle='t'\ngroup='g'\ndone={done}\n")
    }

    #[test]
    fn states_and_discovery() {
        let names = ["ready", "fresh", "broken", "dev", "later"];
        let list: String = names.iter().map(|n| entry(n, !["dev", "later"].contains(n))).collect();
        let home = sandbox("states", &list);
        let root = home.parent().unwrap();
        for n in ["ready", "fresh", "broken", "dev", "arba-new-one-tui", "arba-web"] {
            fs::create_dir_all(root.join(n).join("target/release")).unwrap();
            fs::write(root.join(n).join("Cargo.toml"), "[package]\nname='App'\ndescription='설명'").unwrap();
        }
        for n in ["ready", "fresh", "dev"] {
            fs::write(root.join(n).join("start.bat"), "").unwrap();
        }
        for n in ["ready", "dev"] {
            fs::write(root.join(n).join("target/release/App.exe"), "").unwrap();
        }
        let got = load(&home).unwrap();
        let states: Vec<_> = got.iter().map(|p| p.state).collect();
        use State::*;
        assert_eq!(states, [Ready, NeedsBuild, Broken, InProgress, Planned, InProgress]);
        assert_eq!(got[0].exe.as_deref(), Some("app.exe"));
        let new = &got[5];
        assert_eq!((new.title.as_str(), new.about.as_str()), ("new one", "설명"));
    }

    #[test]
    fn bad_lists_are_explained() {
        let e = load(&sandbox("syntax", "[[program]]\nfolder = 3")).unwrap_err();
        assert!(e.contains("번째 줄"), "{e}");
        assert!(load(&sandbox("escape", &entry("..", true))).is_err());
        assert!(load(&sandbox("slash", &entry("a/b", true))).is_err());
        assert!(load(&sandbox("twice", &entry("a", true).repeat(2))).is_err());
    }

    #[test]
    fn real_list_is_valid() {
        let list = load(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        for p in list.iter().filter(|p| !p.scene.is_empty()) {
            assert!(crate::scene::find(&p.scene).is_some(), "모르는 그림: {}", p.scene);
        }
        // 같은 묶음이 떨어져 있으면 제목이 두 번 나온다.
        let mut groups: Vec<_> = list.iter().map(|p| &p.group).collect();
        groups.dedup();
        let unique: HashSet<_> = groups.iter().collect();
        assert_eq!(unique.len(), groups.len());
    }
}
