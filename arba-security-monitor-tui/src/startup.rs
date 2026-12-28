//! 컴퓨터를 켜거나 로그인할 때 저절로 실행되는 것들.

use crate::{
    apps::{normalize, stem},
    store::{Kind, Seen},
    win::{
        self,
        registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, Key, Value},
        tasks,
    },
};
use std::{fs, hash::Hasher, io, path::Path};

/// 등록된 곳 하나와 거기서 찾은 것들. 읽지 못한 곳은 목록에서 빠진다.
pub struct Found {
    pub scope: String,
    pub items: Vec<Seen>,
}

const RUN: [(&str, HKEY, &str, &str, &str); 6] = [
    ("run-user", HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Run", "Run", "레지스트리(내 계정)"),
    ("once-user", HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\RunOnce", "", "레지스트리(내 계정, 한 번만)"),
    ("run-pc", HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "Run", "레지스트리(모든 계정)"),
    ("once-pc", HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce", "", "레지스트리(모든 계정, 한 번만)"),
    ("run-pc32", HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32", "레지스트리(모든 계정, 32비트)"),
    ("once-pc32", HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\RunOnce", "", "레지스트리(모든 계정, 32비트, 한 번만)"),
];

pub fn scan(elevated: bool) -> Vec<Found> {
    let mut out = Vec::new();
    let mut add = |scope: &str, items: Option<Vec<Seen>>| {
        if let Some(items) = items {
            out.push(Found { scope: format!("start-{scope}"), items });
        }
    };
    for (scope, root, path, approved, place) in RUN {
        add(scope, run_key(scope, root, path, approved, place));
    }
    for (scope, var, root, place) in [
        ("folder-user", "APPDATA", HKEY_CURRENT_USER, "시작프로그램 폴더(내 계정)"),
        ("folder-pc", "ProgramData", HKEY_LOCAL_MACHINE, "시작프로그램 폴더(모든 계정)"),
    ] {
        let dir = std::env::var(var)
            .map(|d| format!(r"{d}\Microsoft\Windows\Start Menu\Programs\Startup"));
        add(scope, dir.ok().and_then(|d| folder(scope, Path::new(&d), root, place).ok()));
    }
    // 관리자에게는 일반 권한으로 못 보던 작업까지 보이므로 따로 배운다.
    let scope = if elevated { "task-admin" } else { "task" };
    add(scope, tasks::at_startup().ok().map(|list| list.into_iter().map(from_task).collect()));
    add("service", services());
    out
}

fn entry(scope: &str, place: &str, name: &str, command: &str, enabled: bool) -> Seen {
    let path = exe_of(command);
    let mut flags = Vec::new();
    let runner = path.as_deref().map(|p| stem(p).to_lowercase()).unwrap_or_default();
    if ["powershell", "pwsh", "cmd", "wscript", "cscript", "mshta", "rundll32", "regsvr32"]
        .contains(&runner.as_str())
    {
        flags.push(format!("{runner}로 다른 명령을 실행"));
    }
    let name_key = name.replace('|', "/");
    Seen {
        key: format!("start|{scope}|{}|{}", normalize(&name_key), normalize(command)),
        kind: Kind::Start,
        title: name.rsplit('\\').next().unwrap_or(name).to_owned(),
        value: if enabled { place.split('(').next().unwrap_or(place).into() } else { "꺼짐".into() },
        path,
        facts: vec![
            ("등록된 곳".into(), place.into()),
            ("명령".into(), command.into()),
            ("상태".into(), if enabled { "켜짐" } else { "꺼짐" }.into()),
        ],
        flags,
    }
}

fn run_key(scope: &str, root: HKEY, path: &str, approved: &str, place: &str) -> Option<Vec<Seen>> {
    let Some(key) = Key::open(root, path).ok()? else { return Some(Vec::new()) };
    let off = if approved.is_empty() { Vec::new() } else { disabled(root, approved) };
    let mut out = Vec::new();
    for (name, value) in key.values().ok()? {
        if let Value::Text(command) = value
            && !command.is_empty()
        {
            out.push(entry(scope, place, &name, &command, !off.contains(&name)));
        }
    }
    Some(out)
}

/// 작업 관리자에서 "사용 안 함"으로 바꾼 이름들. 첫 바이트가 홀수면 꺼진 것이다.
fn disabled(root: HKEY, what: &str) -> Vec<String> {
    let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{what}");
    let values = Key::open(root, &path).ok().flatten().and_then(|k| k.values().ok());
    values
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, v)| matches!(v, Value::Bytes(b) if b.first().is_some_and(|b| b & 1 == 1)))
        .map(|(n, _)| n)
        .collect()
}

fn folder(scope: &str, dir: &Path, root: HKEY, place: &str) -> io::Result<Vec<Seen>> {
    let off = disabled(root, "StartupFolder");
    let mut out = Vec::new();
    let list = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        list => list?,
    };
    for file in list {
        let file = file?;
        let name = file.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let full = file.path().to_string_lossy().into_owned();
        let mut seen = entry(scope, place, &name, &format!("\"{full}\""), !off.contains(&name));
        // 바로 가기의 대상이 바뀐 것도 알아채도록 내용을 함께 본다.
        let mut hash = std::hash::DefaultHasher::new();
        hash.write(&fs::read(file.path()).unwrap_or_default());
        seen.key += &format!("|{:x}", hash.finish());
        out.push(seen);
    }
    Ok(out)
}

fn from_task(t: tasks::Task) -> Seen {
    // 권한에 따라 다시 새것이 되지 않도록 열쇠는 하나로 쓴다.
    entry("task", "작업 스케줄러(부팅, 로그인)", &t.path, &win::expand(&t.command), t.enabled)
}

fn services() -> Option<Vec<Seen>> {
    const AUTO: Value = Value::Number(2);
    /// 사용자마다 이름이 바뀌며 생기는 서비스 사본
    const COPY: u32 = 0x80;
    const PROCESS: u32 = 0x30;
    let root = Key::open(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Services").ok()??;
    let mut out = Vec::new();
    for name in root.children().ok()? {
        let Some(key) = root.child(&name) else { continue };
        let Ok(values) = key.values() else { continue };
        let get = |n: &str| values.iter().find(|v| v.0.eq_ignore_ascii_case(n)).map(|v| &v.1);
        let Some(Value::Number(kind)) = get("Type") else { continue };
        if get("Start") != Some(&AUTO) || kind & PROCESS == 0 || kind & COPY != 0 {
            continue;
        }
        let Some(Value::Text(command)) = get("ImagePath") else { continue };
        let mut seen = entry("service", "서비스(자동 시작)", &name, command, true);
        // svchost 로 도는 서비스는 진짜 내용이 DLL 에 있다.
        let dll = key.child("Parameters").and_then(|k| k.values().ok()).and_then(|v| {
            v.into_iter().find_map(|(n, v)| match v {
                Value::Text(t) if n.eq_ignore_ascii_case("ServiceDll") => Some(t),
                _ => None,
            })
        });
        if let Some(dll) = dll {
            seen.key += &format!("|{}", normalize(&dll));
            seen.facts.push(("DLL".into(), dll.clone()));
            seen.path = Some(dll);
        }
        if let Some(Value::Text(shown)) = get("DisplayName")
            && !shown.starts_with('@')
        {
            seen.title.clone_from(shown);
        }
        out.push(seen);
    }
    Some(out)
}

/// 명령줄에서 실행 파일 경로만 떼어 낸다.
fn exe_of(command: &str) -> Option<String> {
    let c = win::expand(command.trim());
    let path = if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest).to_owned()
    } else if c.starts_with("COM ") {
        return None;
    } else {
        // 따옴표 없이 빈칸이 든 경로도 있어서 .exe 까지를 먼저 본다.
        let end = c.to_ascii_lowercase().find(".exe").map(|i| i + 4);
        end.map_or_else(|| c.split(' ').next().unwrap_or(&c).to_owned(), |e| c[..e].to_owned())
    };
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    // 서비스는 "\SystemRoot\..." 나 "system32\..." 처럼 적기도 한다.
    let lower = path.to_ascii_lowercase();
    let path = if lower.starts_with(r"\systemroot\") {
        format!("{root}{}", &path[11..])
    } else if lower.starts_with(r"system32\") {
        format!(r"{root}\{path}")
    } else if let Some(rest) = path.strip_prefix(r"\??\") {
        rest.to_owned()
    } else if !path.is_empty() && !path.contains('\\') {
        let name = if path.contains('.') { path } else { path + ".exe" };
        let full = format!(r"{root}\System32\{name}");
        if Path::new(&full).is_file() { full } else { name }
    } else {
        path
    };
    (!path.is_empty()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_exe_in_command() {
        let e = |c: &str| exe_of(c).unwrap();
        assert_eq!(e(r#""C:\Program Files\a\b.exe" --x "y""#), r"C:\Program Files\a\b.exe");
        assert_eq!(e(r"C:\Program Files\a\b.EXE -k"), r"C:\Program Files\a\b.EXE");
        assert!(e(r"\SystemRoot\System32\x.exe").ends_with(r":\WINDOWS\System32\x.exe")
            || e(r"\SystemRoot\System32\x.exe").ends_with(r":\Windows\System32\x.exe"));
        assert!(e("rundll32 a.dll,b").to_lowercase().ends_with(r"\system32\rundll32.exe"));
        assert_eq!(exe_of("COM {1}"), None);
        assert_eq!(exe_of(""), None);
    }

    #[test]
    fn script_runners_are_flagged() {
        let s = entry("run-user", "레지스트리(내 계정)", "x", "powershell -enc AAAA", true);
        assert_eq!(s.flags.len(), 1);
        assert_eq!(s.value, "레지스트리");
        assert!(entry("run-user", "p", "x", r"C:\a\b.exe", false).flags.is_empty());
    }

    #[test]
    fn scans_this_pc() {
        let found = scan(false);
        let service = found.iter().find(|f| f.scope == "start-service").unwrap();
        assert!(service.items.len() > 20);
        assert!(found.iter().any(|f| f.scope == "start-task" && !f.items.is_empty()));
        assert_eq!(found.len(), 10);
    }
}
