//! 감시 대상 설정 파일(TOML) 읽기.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;

pub const EXAMPLE: &str = include_str!("../servers.example.toml");
const FILE: &str = "servers.toml";

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub probe: Probe,
    pub interval: Duration,
    pub timeout: Duration,
    pub slow_ms: f64,
    pub fail_after: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    /// expect가 없으면 200~399를 정상으로 본다.
    Http { url: String, expect: Option<u16> },
    /// "호스트:포트"
    Tcp(String),
}

impl Probe {
    /// 화면에 보일 주소. 계정 정보와 쿼리에는 비밀값이 있을 수 있어 뺀다.
    pub fn label(&self) -> String {
        match self {
            Self::Tcp(addr) => format!("tcp {addr}"),
            Self::Http { url, .. } => {
                let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
                let rest = rest.split(['?', '#']).next().unwrap_or("");
                let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
                let host = host.rsplit('@').next().unwrap_or(host);
                let path = if path.is_empty() { String::new() } else { format!("/{path}") };
                let scheme = if scheme.eq_ignore_ascii_case("http") { "http://" } else { "" };
                format!("{scheme}{host}{path}")
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    interval: Option<f64>,
    timeout: Option<f64>,
    slow: Option<f64>,
    fail_after: Option<u32>,
    #[serde(default)]
    server: Vec<Server>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    name: Option<String>,
    url: String,
    expect: Option<u16>,
    interval: Option<f64>,
    timeout: Option<f64>,
    slow: Option<f64>,
    fail_after: Option<u32>,
}

pub fn parse(text: &str) -> Result<Vec<Target>, String> {
    let file: File = toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        let line = e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        let what = e.message().lines().next().unwrap_or("").to_owned();
        line.map_or(what.clone(), |n| format!("{n}번째 줄: {what}"))
    })?;
    let secs = |label: &str, own: Option<f64>, common: Option<f64>, min: f64| {
        let v = own.or(common).unwrap_or(5.0);
        if (min..=86400.0).contains(&v) {
            Ok(Duration::from_secs_f64(v))
        } else {
            Err(format!("{label} 값은 {min}~86400초여야 합니다: {v}"))
        }
    };
    file.server
        .into_iter()
        .map(|s| {
            let probe = probe(&s.url, s.expect)?;
            let slow_ms = s.slow.or(file.slow).unwrap_or(1000.0);
            if !(slow_ms > 0.0 && slow_ms.is_finite()) {
                return Err(format!("slow 값은 0보다 커야 합니다: {slow_ms}"));
            }
            Ok(Target {
                name: s.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| probe.label()),
                probe,
                interval: secs("interval", s.interval, file.interval, 1.0)?,
                timeout: secs("timeout", s.timeout, file.timeout, 0.1)?,
                slow_ms,
                fail_after: s.fail_after.or(file.fail_after).unwrap_or(2).max(1),
            })
        })
        .collect()
}

fn probe(url: &str, expect: Option<u16>) -> Result<Probe, String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" if !rest.is_empty() && !rest.starts_with(['/', ':']) => {
            Ok(Probe::Http { url: url.to_owned(), expect })
        }
        "tcp" => {
            let addr = rest.trim_end_matches('/');
            match addr.rsplit_once(':') {
                Some((host, port)) if !host.is_empty() && port.parse::<u16>().is_ok_and(|p| p > 0) => {
                    Ok(Probe::Tcp(addr.to_owned()))
                }
                _ => Err(format!("tcp 주소에는 포트가 필요합니다: tcp://{rest}")),
            }
        }
        // 주소에 비밀값이 있을 수 있어 오류에는 원문을 넣지 않는다.
        _ => Err("주소는 http://, https://, tcp:// 중 하나로 시작해야 합니다".into()),
    }
}

/// 현재 폴더, 실행 파일이 있는 폴더와 그 위 두 폴더 순서로 찾는다.
pub fn locate() -> PathBuf {
    let here = std::env::current_dir().unwrap_or_default();
    let exe = std::env::current_exe().unwrap_or_default();
    let mut dirs = vec![here.clone()];
    dirs.extend(exe.ancestors().skip(1).take(3).map(Path::to_path_buf));
    dirs.iter()
        .map(|d| d.join(FILE))
        .find(|p| p.is_file())
        .unwrap_or_else(|| here.join(FILE))
}

/// 파일이 없으면 빈 목록이다.
pub fn read(path: &Path) -> Result<Vec<Target>, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("설정 파일을 읽지 못했습니다: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_is_valid_and_watches_nothing() {
        assert_eq!(parse(EXAMPLE), Ok(vec![]));
        // 예시의 주석을 풀어도 그대로 동작해야 한다.
        let on: String = EXAMPLE
            .lines()
            .map(|l| match l.strip_prefix("# ") {
                Some(rest) if rest.starts_with('[') || rest.contains(" = ") => format!("{rest}\n"),
                _ => format!("{l}\n"),
            })
            .collect();
        let t = parse(&on).unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!((t[1].slow_ms, t[1].interval.as_secs()), (300.0, 10));
        assert_eq!((t[0].slow_ms, t[0].interval.as_secs()), (1000.0, 5));
        assert_eq!(t[2].probe, Probe::Tcp("192.0.2.10:22".into()));
    }

    #[test]
    fn bad_files_are_explained() {
        for (text, word) in [
            ("[[server]]\nurl = \"example.com\"", "http://"),
            ("[[server]]\nurl = \"tcp://a\"", "포트"),
            ("[[server]]\nurl = \"http://a\"\ninterval = 0", "interval"),
            ("[[server]]\nurl = \"http://a\"\nslow = -1", "slow"),
            ("\n[[server]]\nurll = \"http://a\"", "3번째 줄"),
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.contains(word), "{text}: {e}");
        }
        assert!(parse("\u{feff}interval = 3").is_ok());
    }

    #[test]
    fn labels_hide_secrets() {
        let label = |u: &str| probe(u, None).unwrap().label();
        assert_eq!(label("https://me:pw@a.kr/x?token=1"), "a.kr/x");
        assert_eq!(label("http://a.kr:8080"), "http://a.kr:8080");
    }
}
