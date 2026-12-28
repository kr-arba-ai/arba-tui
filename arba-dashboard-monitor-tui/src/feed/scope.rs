//! 주소 분류.

use std::net::{IpAddr, Ipv4Addr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Loopback,
    Lan,
    /// Tailscale 같은 가상 사설망
    Vpn,
    Public,
}

/// 모니터링할 가치가 없는 주소(브로드캐스트, 멀티캐스트 등)는 None.
pub fn scope(ip: IpAddr) -> Option<Scope> {
    match ip {
        IpAddr::V4(v) => scope4(v),
        IpAddr::V6(v) => {
            let s = v.segments();
            if v.is_unspecified() || v.is_multicast() {
                None
            } else if v.is_loopback() {
                Some(Scope::Loopback)
            } else if s[..3] == [0xfd7a, 0x115c, 0xa1e0] {
                Some(Scope::Vpn) // Tailscale
            } else if s[0] & 0xfe00 == 0xfc00 || s[0] & 0xffc0 == 0xfe80 {
                Some(Scope::Lan)
            } else if s[0] == 0x64 && s[1] == 0xff9b {
                // NAT64: 뒤쪽 32비트가 진짜 IPv4 주소다.
                scope4(Ipv4Addr::from(((s[6] as u32) << 16) | s[7] as u32))
            } else {
                Some(Scope::Public)
            }
        }
    }
}

fn scope4(v: Ipv4Addr) -> Option<Scope> {
    let o = v.octets();
    if v.is_unspecified() || v.is_multicast() || v.is_broadcast() || o[3] == 255 && v.is_private() {
        None
    } else if v.is_loopback() {
        Some(Scope::Loopback)
    } else if o[0] == 100 && o[1] & 0xc0 == 64 {
        Some(Scope::Vpn)
    } else if v.is_private() || v.is_link_local() {
        Some(Scope::Lan)
    } else {
        Some(Scope::Public)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies() {
        let s = |t: &str| scope(t.parse().unwrap());
        assert_eq!(s("8.8.8.8"), Some(Scope::Public));
        assert_eq!(s("192.168.0.3"), Some(Scope::Lan));
        assert_eq!(s("172.32.0.1"), Some(Scope::Public));
        assert_eq!(s("100.127.255.254"), Some(Scope::Vpn));
        assert_eq!(s("100.128.0.1"), Some(Scope::Public));
        assert_eq!(s("127.0.0.1"), Some(Scope::Loopback));
        assert_eq!(s("fd7a:115c:a1e0::3e4a:514d"), Some(Scope::Vpn));
        assert_eq!(s("fe80::1"), Some(Scope::Lan));
        assert_eq!(s("2606:4700::1111"), Some(Scope::Public));
        assert_eq!(s("64:ff9b::c0a8:1"), Some(Scope::Lan));
        assert_eq!(s("239.255.255.250"), None);
        assert_eq!(s("192.168.0.255"), None);
        assert_eq!(s("ff02::fb"), None);
    }
}
