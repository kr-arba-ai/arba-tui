//! 서버 한 번 확인하기. HTTP는 응답 헤더가 올 때까지, TCP는 연결될 때까지의 시간을 잰다.

use std::{
    io,
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

use ureq::{
    Agent, Error,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

use super::config::{Probe, Target};

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub ms: f64,
    pub code: Option<u16>,
    /// 실패 이유. 정상이면 None.
    pub error: Option<String>,
}

pub struct Prober {
    target: Target,
    agent: Agent,
}

impl Prober {
    pub fn new(target: Target) -> Self {
        // 3xx를 기대한다고 적었으면 따라가지 않고 그 응답을 그대로 본다.
        let redirects = match target.probe {
            Probe::Http { expect: Some(300..=399), .. } => 0,
            _ => 10,
        };
        let agent = Agent::config_builder()
            .timeout_global(Some(target.timeout))
            .http_status_as_error(false)
            .max_redirects(redirects)
            // 매번 새로 연결해야 접속 장애도 드러난다.
            .max_idle_connections(0)
            .user_agent("arba-dashboard")
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into();
        Self { target, agent }
    }

    pub fn check(&self) -> Outcome {
        let started = Instant::now();
        let result = match &self.target.probe {
            Probe::Http { url, expect } => self.http(url, *expect),
            Probe::Tcp(addr) => tcp(addr, self.target.timeout).map(|()| None),
        };
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        match result {
            Ok(code) => Outcome { ms, code, error: None },
            Err((code, error)) => Outcome { ms, code, error: Some(error) },
        }
    }

    fn http(&self, url: &str, expect: Option<u16>) -> Result<Option<u16>, (Option<u16>, String)> {
        let response = self.agent.get(url).call().map_err(|e| (None, explain(&e)))?;
        let code = response.status().as_u16();
        let good = expect.map_or((200..400).contains(&code), |e| e == code);
        if good { Ok(Some(code)) } else { Err((Some(code), format!("HTTP {code}"))) }
    }
}

fn tcp(addr: &str, timeout: Duration) -> Result<(), (Option<u16>, String)> {
    let deadline = Instant::now() + timeout;
    let addrs = addr.to_socket_addrs().map_err(|_| (None, NO_HOST.to_owned()))?;
    let mut last = NO_HOST.to_owned();
    for a in addrs {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err((None, TIMEOUT.into()));
        }
        match TcpStream::connect_timeout(&a, left) {
            Ok(_) => return Ok(()),
            Err(e) => last = explain_io(&e),
        }
    }
    Err((None, last))
}

const TIMEOUT: &str = "시간 초과";
const NO_HOST: &str = "주소를 찾을 수 없음";

fn explain(e: &Error) -> String {
    match e {
        Error::Timeout(_) => TIMEOUT.into(),
        Error::HostNotFound => NO_HOST.into(),
        Error::Io(e) => explain_io(e),
        Error::ConnectionFailed => "연결 실패".into(),
        Error::TooManyRedirects => "리디렉션이 너무 많음".into(),
        Error::Tls(_) | Error::NativeTls(_) => "TLS 또는 인증서 오류".into(),
        Error::Protocol(_) => "잘못된 HTTP 응답".into(),
        // 원문에는 주소가 들어 있을 수 있어 그대로 보여주지 않는다.
        _ => "요청 실패".into(),
    }
}

fn explain_io(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => TIMEOUT.into(),
        io::ErrorKind::ConnectionRefused => "연결 거부".into(),
        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted | io::ErrorKind::UnexpectedEof => {
            "연결 끊김".into()
        }
        io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => "네트워크에 닿지 않음".into(),
        // WSAHOST_NOT_FOUND, WSATRY_AGAIN, WSANO_DATA
        _ if matches!(e.raw_os_error(), Some(11001 | 11002 | 11004)) => NO_HOST.into(),
        _ => match e.raw_os_error() {
            Some(n) => format!("연결 오류 {n}"),
            None => "연결 오류".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::{config, demo};

    fn check(server: &str) -> Outcome {
        let mut t = config::parse(&format!("timeout = 0.6\n[[server]]\n{server}")).unwrap();
        Prober::new(t.remove(0)).check()
    }

    #[test]
    fn real_local_servers() {
        let ok = demo::serve(|_| (Duration::from_millis(60), 200)).unwrap();
        let o = check(&format!("url = \"http://{ok}/\""));
        assert_eq!((o.code, &o.error), (Some(200), &None));
        assert!((60.0..500.0).contains(&o.ms), "{}", o.ms);
        assert_eq!(check(&format!("url = \"tcp://{ok}\"")).error, None);
        assert_eq!(check(&format!("url = \"http://{ok}/\"\nexpect = 204")).error.unwrap(), "HTTP 200");

        let bad = demo::serve(|_| (Duration::ZERO, 503)).unwrap();
        let o = check(&format!("url = \"http://{bad}/\""));
        assert_eq!((o.code, o.error.as_deref()), (Some(503), Some("HTTP 503")));
        assert_eq!(check(&format!("url = \"http://{bad}/\"\nexpect = 503")).error, None);

        let moved = demo::serve(|_| (Duration::ZERO, 301)).unwrap();
        assert_eq!(check(&format!("url = \"http://{moved}/\"\nexpect = 301")).error, None);

        let hang = demo::serve(|_| (Duration::from_secs(3), 200)).unwrap();
        let o = check(&format!("url = \"http://{hang}/\""));
        assert_eq!(o.error.as_deref(), Some(TIMEOUT));
        assert!(o.ms < 1500.0);
        // TLS가 아닌 서버에 https로 접속
        assert!(check(&format!("url = \"https://{ok}/\"")).error.is_some());
    }

    /// 인터넷이 필요해서 평소에는 건너뛴다. `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn https_and_unknown_host() {
        let o = check("url = \"https://example.com/\"\ntimeout = 10");
        assert_eq!((o.code, o.error), (Some(200), None));
        for url in ["http://no-such-host.invalid/", "tcp://no-such-host.invalid:80"] {
            let e = check(&format!("url = \"{url}\"\ntimeout = 10")).error.unwrap();
            assert_eq!(e, NO_HOST, "{url}");
        }
    }

    #[test]
    fn closed_port() {
        let addr = demo::closed_port().unwrap();
        for scheme in ["tcp", "http"] {
            let e = check(&format!("url = \"{scheme}://{addr}\"\ntimeout = 5")).error.unwrap();
            assert_eq!(e, "연결 거부", "{scheme}");
        }
    }
}
