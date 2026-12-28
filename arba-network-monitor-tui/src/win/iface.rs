//! 네트워크 어댑터와 송수신 카운터.

use super::util::{Buffer, from_wide};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST,
    GetAdaptersAddresses, GetBestInterfaceEx, GetIfTable2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2,
    MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{
    AF_INET, AF_INET6, AF_UNSPEC, IN_ADDR, IN_ADDR_0, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
};

#[derive(Clone, Debug)]
pub struct Adapter {
    pub index: u32,
    pub name: String,
    pub desc: String,
    pub addrs: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub dns: Vec<IpAddr>,
}

#[derive(Clone, Copy, Debug)]
pub struct Counters {
    pub index: u32,
    pub rx: u64,
    pub tx: u64,
    pub link_bps: u64,
}

/// 켜져 있는 어댑터의 누적 바이트.
pub fn counters() -> Vec<Counters> {
    let mut out = Vec::new();
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table) != NO_ERROR || table.is_null() {
            return out;
        }
        let rows: &[MIB_IF_ROW2] = std::slice::from_raw_parts(
            (&raw const (*table).Table).cast(),
            (*table).NumEntries as usize,
        );
        for r in rows {
            // 비트 1: 필터 드라이버(같은 숫자를 중복해서 센다)
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            if r.OperStatus != IfOperStatusUp || flags & 0b10 != 0 {
                continue;
            }
            out.push(Counters {
                index: r.InterfaceIndex,
                rx: r.InOctets,
                tx: r.OutOctets,
                link_bps: r.ReceiveLinkSpeed,
            });
        }
        FreeMibTable(table.cast());
    }
    out
}

/// 인터넷으로 나갈 때 쓰는 어댑터. 라우팅 표만 보며 패킷은 나가지 않는다.
pub fn primary_index() -> Option<u32> {
    let target = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes([1, 1, 1, 1]) } },
        ..Default::default()
    };
    let mut index = 0;
    let code = unsafe { GetBestInterfaceEx((&raw const target).cast::<SOCKADDR>(), &mut index) };
    (code == NO_ERROR.0).then_some(index)
}

pub fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    let mut buf = Buffer::default();
    buf.ensure(32 * 1024);
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_INCLUDE_GATEWAYS;
    for _ in 0..4 {
        let mut size = buf.bytes() as u32;
        let code = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC.0 as u32,
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                &mut size,
            )
        };
        if code == ERROR_BUFFER_OVERFLOW.0 {
            buf.ensure(size as usize + 4096);
            continue;
        }
        if code != NO_ERROR.0 {
            return out;
        }
        break;
    }
    unsafe {
        let mut p = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !p.is_null() {
            let a = &*p;
            if a.OperStatus == IfOperStatusUp {
                let mut addrs = Vec::new();
                let mut u = a.FirstUnicastAddress;
                while !u.is_null() {
                    if let Some(ip) = sockaddr_ip((*u).Address.lpSockaddr) {
                        addrs.push(ip);
                    }
                    u = (*u).Next;
                }
                let (mut gateways, mut dns) = (Vec::new(), Vec::new());
                let mut g = a.FirstGatewayAddress;
                while !g.is_null() {
                    gateways.extend(sockaddr_ip((*g).Address.lpSockaddr));
                    g = (*g).Next;
                }
                let mut d = a.FirstDnsServerAddress;
                while !d.is_null() {
                    dns.extend(sockaddr_ip((*d).Address.lpSockaddr));
                    d = (*d).Next;
                }
                let v4_index = a.Anonymous1.Anonymous.IfIndex;
                out.push(Adapter {
                    index: if v4_index != 0 { v4_index } else { a.Ipv6IfIndex },
                    name: a.FriendlyName.to_string().unwrap_or_default(),
                    desc: a.Description.to_string().unwrap_or_default(),
                    addrs,
                    gateways,
                    dns,
                });
            }
            p = a.Next;
        }
    }
    out
}

unsafe fn sockaddr_ip(sa: *const SOCKADDR) -> Option<IpAddr> {
    if sa.is_null() {
        return None;
    }
    unsafe {
        match (*sa).sa_family {
            AF_INET => {
                let v = &*sa.cast::<SOCKADDR_IN>();
                Some(IpAddr::V4(Ipv4Addr::from(u32::from_be(v.sin_addr.S_un.S_addr))))
            }
            AF_INET6 => {
                let v = &*sa.cast::<SOCKADDR_IN6>();
                Some(IpAddr::V6(Ipv6Addr::from(v.sin6_addr.u.Byte)))
            }
            _ => None,
        }
    }
}

pub fn computer_name() -> String {
    use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
    use windows::core::PWSTR;
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        GetComputerNameExW(ComputerNameDnsHostname, Some(PWSTR(buf.as_mut_ptr())), &mut len)
    };
    if ok.is_ok() { from_wide(&buf) } else { "PC".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_an_adapter_with_an_address() {
        assert!(adapters().iter().any(|a| !a.addrs.is_empty()));
        assert!(!counters().is_empty());
    }
}
