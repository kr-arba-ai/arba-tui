//! 이 PC 안에서만 열리는 가짜 서버. 테스트에서만 쓴다.

use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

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
