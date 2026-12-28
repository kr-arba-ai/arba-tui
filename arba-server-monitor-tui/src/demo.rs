//! 이 PC 안에서만 열리는 가짜 서버. `--demo`와 테스트에서 쓴다.

use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::config::{self, Target};

/// 요청 번호를 받아 (기다릴 시간, 상태 코드)를 정하는 HTTP 서버를 연다.
pub fn serve(
    reply: impl Fn(u64) -> (Duration, u16) + Send + Sync + 'static,
) -> io::Result<SocketAddr> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    let (reply, count) = (Arc::new(reply), AtomicU64::new(0));
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let (reply, n) = (reply.clone(), count.fetch_add(1, Ordering::Relaxed));
            thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let (mut got, mut buf) = (Vec::<u8>::new(), [0; 1024]);
                while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(len) if len > 0 && got.len() < 16384 => got.extend(&buf[..len]),
                        _ => return,
                    }
                }
                let (wait, code) = reply(n);
                thread::sleep(wait);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {code} Demo\r\nLocation: /\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            });
        }
    });
    Ok(addr)
}

/// 아무도 듣지 않는 포트.
pub fn closed_port() -> io::Result<SocketAddr> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()
}

pub fn targets() -> io::Result<Vec<Target>> {
    let ms = Duration::from_millis;
    // 난수 대신 요청 번호를 섞어 들쭉날쭉한 값을 만든다.
    let jitter = |n: u64, range: u64| (n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) % range;
    let healthy = serve(move |n| (ms(25 + jitter(n, 60)), 200))?;
    let slow = serve(move |n| {
        let extra = if n % 5 >= 3 { 550 } else { 0 };
        (ms(180 + extra + jitter(n, 200)), 200)
    })?;
    let start = Instant::now();
    let flaky = serve(move |n| {
        let broken = (12..24).contains(&(start.elapsed().as_secs() % 36));
        (ms(60 + jitter(n, 90)), if broken { 503 } else { 200 })
    })?;
    let dead = closed_port()?;
    let text = format!(
        "interval = 2\ntimeout = 3\nslow = 600\n\
         [[server]]\nname = \"정상 서버\"\nurl = \"http://{healthy}/\"\n\
         [[server]]\nname = \"가끔 느린 서버\"\nurl = \"http://{slow}/\"\n\
         [[server]]\nname = \"오락가락하는 서버\"\nurl = \"http://{flaky}/health\"\n\
         [[server]]\nname = \"꺼진 서버\"\nurl = \"tcp://{dead}\"\n"
    );
    config::parse(&text).map_err(io::Error::other)
}
