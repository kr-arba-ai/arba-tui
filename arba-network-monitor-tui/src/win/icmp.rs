//! 핑과 경로 추적. `ping.exe`, `tracert.exe` 가 쓰는 것과 같은 API 라 관리자 권한이 필요 없다.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Instant;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{
    ICMP_ECHO_REPLY, ICMPV6_ECHO_REPLY_LH, IP_OPTION_INFORMATION, Icmp6CreateFile,
    Icmp6SendEcho2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
};
use windows::Win32::Networking::WinSock::{AF_INET6, IN6_ADDR, IN6_ADDR_0, SOCKADDR_IN6};

const PAYLOAD: [u8; 32] = *b"abcdefghijklmnopqrstuvwabcdefghi";
const IP_SUCCESS: u32 = 0;
const IP_TTL_EXPIRED: u32 = 11013;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Echo {
    /// 목적지가 답함
    Reached { from: IpAddr, rtt_ms: f32 },
    /// 중간 장비가 "여기까지" 라고 답함
    Hop { from: IpAddr, rtt_ms: f32 },
    Lost,
}

struct Icmp(HANDLE);

impl Drop for Icmp {
    fn drop(&mut self) {
        let _ = unsafe { IcmpCloseHandle(self.0) };
    }
}

pub fn echo(target: IpAddr, ttl: u8, timeout_ms: u32) -> Echo {
    match target {
        IpAddr::V4(v) => echo4(v, ttl, timeout_ms),
        IpAddr::V6(v) => echo6(v, ttl, timeout_ms),
    }
}

/// API 가 돌려주는 시간은 정수 밀리초라, 직접 잰 시간이 그 범위와 맞으면 더 자세한 쪽을 쓴다.
fn refine(reported: u32, measured: f32) -> f32 {
    let r = reported as f32;
    if measured < r + 2.0 { measured.max(r) } else { r.max(0.5) }
}

fn echo4(target: Ipv4Addr, ttl: u8, timeout_ms: u32) -> Echo {
    let mut reply = [0u64; 32];
    unsafe {
        let Ok(h) = IcmpCreateFile() else { return Echo::Lost };
        let h = Icmp(h);
        let opts = IP_OPTION_INFORMATION { Ttl: ttl, ..Default::default() };
        let start = Instant::now();
        let n = IcmpSendEcho(
            h.0,
            u32::from(target).to_be(),
            PAYLOAD.as_ptr().cast(),
            PAYLOAD.len() as u16,
            Some(&opts),
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            timeout_ms,
        );
        let measured = start.elapsed().as_secs_f32() * 1000.0;
        if n == 0 {
            return Echo::Lost;
        }
        let r = &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>();
        let from = IpAddr::V4(Ipv4Addr::from(u32::from_be(r.Address)));
        let rtt_ms = refine(r.RoundTripTime, measured);
        match r.Status {
            IP_SUCCESS => Echo::Reached { from, rtt_ms },
            IP_TTL_EXPIRED => Echo::Hop { from, rtt_ms },
            _ => Echo::Lost,
        }
    }
}

fn echo6(target: Ipv6Addr, ttl: u8, timeout_ms: u32) -> Echo {
    let addr = |ip: Ipv6Addr| SOCKADDR_IN6 {
        sin6_family: AF_INET6,
        sin6_addr: IN6_ADDR { u: IN6_ADDR_0 { Byte: ip.octets() } },
        ..Default::default()
    };
    let mut reply = [0u64; 64];
    unsafe {
        let Ok(h) = Icmp6CreateFile() else { return Echo::Lost };
        let h = Icmp(h);
        let (src, dst) = (addr(Ipv6Addr::UNSPECIFIED), addr(target));
        let opts = IP_OPTION_INFORMATION { Ttl: ttl, ..Default::default() };
        let start = Instant::now();
        let n = Icmp6SendEcho2(
            h.0,
            None,
            None,
            None,
            &src,
            &dst,
            PAYLOAD.as_ptr().cast(),
            PAYLOAD.len() as u16,
            Some(&opts),
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            timeout_ms,
        );
        let measured = start.elapsed().as_secs_f32() * 1000.0;
        if n == 0 {
            return Echo::Lost;
        }
        let r = &*reply.as_ptr().cast::<ICMPV6_ECHO_REPLY_LH>();
        let mut bytes = [0u8; 16];
        // 구조체가 1바이트로 채워져 있어 필드를 직접 빌릴 수 없다.
        let words = std::ptr::read_unaligned(&raw const r.Address.sin6_addr);
        for (i, w) in words.iter().enumerate() {
            bytes[i * 2..i * 2 + 2].copy_from_slice(&w.to_ne_bytes());
        }
        let from = IpAddr::V6(Ipv6Addr::from(bytes));
        let rtt_ms = refine(r.RoundTripTime, measured);
        match r.Status {
            IP_SUCCESS => Echo::Reached { from, rtt_ms },
            IP_TTL_EXPIRED => Echo::Hop { from, rtt_ms },
            _ => Echo::Lost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_answers() {
        assert!(matches!(
            echo("127.0.0.1".parse().unwrap(), 64, 1000),
            Echo::Reached { .. }
        ));
        assert!(matches!(echo("::1".parse().unwrap(), 64, 1000), Echo::Reached { .. }));
    }
}
