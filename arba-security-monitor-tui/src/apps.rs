//! 실행 파일의 이름과 경로 다루기.

use crate::win::procs::{self, DosPaths};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub path: Option<String>,
    /// 새것인지 가를 때 쓰는 이름
    pub key: String,
}

/// PID 로 앱을 찾는다. PID 는 재사용되므로 경로가 같은지 매번 확인한다.
#[derive(Default)]
pub struct Apps {
    cache: HashMap<u32, (Option<String>, App)>,
    dos: Option<DosPaths>,
}

impl Apps {
    pub fn get(&mut self, pid: u32) -> App {
        let plain = |name: &str| App { name: name.into(), path: None, key: name.into() };
        match pid {
            0 => return plain("알 수 없음"),
            4 => return plain("Windows 시스템"),
            _ => {}
        }
        let nt = procs::nt_image_path(pid);
        if let Some((p, app)) = self.cache.get(&pid)
            && *p == nt
        {
            return app.clone();
        }
        let app = self.identify(pid, nt.as_deref());
        if self.cache.len() > 4000 {
            self.cache.clear();
        }
        self.cache.insert(pid, (nt, app.clone()));
        app
    }

    fn identify(&mut self, pid: u32, nt: Option<&str>) -> App {
        let Some(nt) = nt else {
            let name = procs::process_names().remove(&pid).unwrap_or_default();
            let name = if name.is_empty() { "알 수 없음" } else { stem(&name) }.to_owned();
            return App { key: name.to_lowercase(), name, path: None };
        };
        let path = self.dos.get_or_insert_with(DosPaths::load).to_dos(nt);
        let mut name = stem(&path).to_owned();
        if name.eq_ignore_ascii_case("svchost")
            && let Some(service) = procs::services().remove(&pid).and_then(|s| s.into_iter().min())
        {
            name = service;
        }
        App { name, key: normalize(&path), path: Some(path) }
    }
}

pub fn stem(path: &str) -> &str {
    let file = path.rsplit('\\').next().unwrap_or(path);
    match file.rsplit_once('.') {
        Some((name, ext)) if ext.eq_ignore_ascii_case("exe") => name,
        _ => file,
    }
}

/// 업데이트할 때마다 새것이 되지 않도록 버전 번호와 빌드 해시를 `*` 로 바꾼다.
pub fn normalize(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    let word = |c: char| c.is_alphanumeric() || c == '.';
    let mut rest = lower.as_str();
    while !rest.is_empty() {
        let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
        out += &mask(&rest[..end]);
        rest = &rest[end..];
        let next = rest.find(word).unwrap_or(rest.len());
        out += &rest[..next];
        rest = &rest[next..];
    }
    out
}

fn mask(word: &str) -> String {
    let body = word.strip_prefix('v').unwrap_or(word);
    let digits = body.split('.').take_while(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let (count, len) = digits.fold((0, 0), |(n, len), p| (n + 1, len + p.len() + 1));
    if count >= 2 {
        // len 은 마지막 숫자 뒤의 점까지 센 길이다.
        return format!("*{}", body.get(len - 1..).unwrap_or_default());
    }
    let (first, tail) = word.split_at(word.find('.').unwrap_or(word.len()));
    let hash = first.len() == 16
        && first.bytes().all(|b| b.is_ascii_hexdigit())
        && first.bytes().any(|b| b.is_ascii_digit());
    if hash { format!("*{tail}") } else { word.to_owned() }
}

/// 누구나 쓸 수 있어서 악성 파일이 자주 놓이는 폴더면 그 이름을 돌려준다.
pub fn risky_folder(path: &str) -> Option<&'static str> {
    let p = path.to_lowercase();
    [
        (r"\temp\", "임시 폴더"),
        (r"\downloads\", "다운로드 폴더"),
        (r"\users\public\", "공용 폴더"),
        (r"\$recycle.bin\", "휴지통"),
    ]
    .into_iter()
    .find_map(|(part, name)| p.contains(part).then_some(name))
}

/// 관리자나 스토어만 파일을 넣을 수 있고, 서명이 파일 밖에 있는 곳인지.
pub fn system_folder(path: &str) -> bool {
    let p = path.to_lowercase();
    let windows = p.get(1..).is_some_and(|p| p.starts_with(r":\windows\"));
    (windows && !p.contains(r"\temp\")) || p.contains(r":\program files\windowsapps\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_hashes_are_masked() {
        for (from, to) in [
            (r"C:\App\app-1.2.3\A.exe", r"c:\app\app-*\a.exe"),
            (r"C:\WindowsApps\Claude_1.22.0.0_x64__pz\claude.exe", r"c:\windowsapps\claude_*_x64__pz\claude.exe"),
            (r"setup-v2.10.exe", "setup-*.exe"),
            (r"deps\foo-3a9f00112233aabb.exe", r"deps\foo-*.exe"),
            (r"C:\python312\python.exe", r"c:\python312\python.exe"),
            (r"C:\한글 폴더\7.exe", r"c:\한글 폴더\7.exe"),
            ("", ""),
        ] {
            assert_eq!(normalize(from), to);
        }
    }

    #[test]
    fn folders() {
        assert_eq!(risky_folder(r"C:\Users\a\AppData\Local\Temp\x.exe"), Some("임시 폴더"));
        assert_eq!(risky_folder(r"C:\Program Files\x.exe"), None);
        assert!(system_folder(r"C:\Windows\System32\svchost.exe"));
        assert!(!system_folder(r"C:\Windows\Temp\x.exe"));
        assert!(!system_folder(r"C:\Users\a\x.exe"));
    }

    #[test]
    fn names_ourselves() {
        let app = Apps::default().get(std::process::id());
        assert!(app.name.starts_with("arba_secmon") && app.path.is_some());
    }
}
