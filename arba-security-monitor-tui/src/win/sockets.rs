//! 운영체제의 TCP/UDP 표. 관리자 권한이 필요 없다.

use super::util::Buffer;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
    MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_UDP6ROW_OWNER_PID, MIB_UDP6TABLE_OWNER_PID,
    MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TcpState {
    Listen,
    SynSent,
    SynReceived,
    Established,
    Closing,
    TimeWait,
    Closed,
}

impl TcpState {
    fn from_mib(v: u32) -> Self {
        match v {
            2 => Self::Listen,
            3 => Self::SynSent,
            4 => Self::SynReceived,
            5 => Self::Established,
            6..=10 => Self::Closing,
            11 => Self::TimeWait,
            _ => Self::Closed,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TcpRow {
    pub laddr: IpAddr,
    pub lport: u16,
    pub raddr: IpAddr,
    pub rport: u16,
    pub pid: u32,
    pub state: TcpState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UdpRow {
    pub addr: IpAddr,
    pub port: u16,
    pub pid: u32,
}

/// 표를 읽을 때마다 버퍼를 다시 잡지 않도록 들고 있는다.
#[derive(Default)]
pub struct SocketReader {
    buf: Buffer,
}

fn port(v: u32) -> u16 {
    u16::from_be(v as u16)
}
fn v4(v: u32) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(u32::from_be(v)))
}
fn v6(v: [u8; 16]) -> IpAddr {
    // ::ffff:a.b.c.d 는 IPv4 로 되돌린다.
    Ipv6Addr::from(v).to_canonical()
}

impl SocketReader {
    /// `call(버퍼, 크기)` 를 버퍼가 충분해질 때까지 되풀이한다.
    fn fill(&mut self, mut call: impl FnMut(*mut core::ffi::c_void, &mut u32) -> u32) -> bool {
        self.buf.ensure(32 * 1024);
        for _ in 0..6 {
            let mut size = self.buf.bytes() as u32;
            let code = call(self.buf.as_mut_ptr().cast(), &mut size);
            if code == NO_ERROR.0 {
                return true;
            }
            if code != ERROR_INSUFFICIENT_BUFFER.0 {
                return false;
            }
            // 읽는 사이에 늘어날 수 있으니 여유를 둔다.
            self.buf.ensure(size as usize + 4096);
        }
        false
    }

    pub fn tcp(&mut self, out: &mut Vec<TcpRow>) {
        out.clear();
        if self.fill(|p, n| unsafe {
            GetExtendedTcpTable(Some(p), n, false, AF_INET.0 as u32, TCP_TABLE_OWNER_PID_ALL, 0)
        }) {
            let rows: &[MIB_TCPROW_OWNER_PID] = unsafe {
                let t = self.buf.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
                std::slice::from_raw_parts((&raw const (*t).table).cast(), (*t).dwNumEntries as _)
            };
            out.extend(rows.iter().map(|r| TcpRow {
                laddr: v4(r.dwLocalAddr),
                lport: port(r.dwLocalPort),
                raddr: v4(r.dwRemoteAddr),
                rport: port(r.dwRemotePort),
                pid: r.dwOwningPid,
                state: TcpState::from_mib(r.dwState),
            }));
        }
        if self.fill(|p, n| unsafe {
            GetExtendedTcpTable(Some(p), n, false, AF_INET6.0 as u32, TCP_TABLE_OWNER_PID_ALL, 0)
        }) {
            let rows: &[MIB_TCP6ROW_OWNER_PID] = unsafe {
                let t = self.buf.as_ptr().cast::<MIB_TCP6TABLE_OWNER_PID>();
                std::slice::from_raw_parts((&raw const (*t).table).cast(), (*t).dwNumEntries as _)
            };
            out.extend(rows.iter().map(|r| TcpRow {
                laddr: v6(r.ucLocalAddr),
                lport: port(r.dwLocalPort),
                raddr: v6(r.ucRemoteAddr),
                rport: port(r.dwRemotePort),
                pid: r.dwOwningPid,
                state: TcpState::from_mib(r.dwState),
            }));
        }
    }

    /// UDP 는 상대 주소가 표에 없다. 어떤 앱이 어떤 포트를 열었는지만 알 수 있다.
    pub fn udp(&mut self, out: &mut Vec<UdpRow>) {
        out.clear();
        if self.fill(|p, n| unsafe {
            GetExtendedUdpTable(Some(p), n, false, AF_INET.0 as u32, UDP_TABLE_OWNER_PID, 0)
        }) {
            let rows: &[MIB_UDPROW_OWNER_PID] = unsafe {
                let t = self.buf.as_ptr().cast::<MIB_UDPTABLE_OWNER_PID>();
                std::slice::from_raw_parts((&raw const (*t).table).cast(), (*t).dwNumEntries as _)
            };
            out.extend(rows.iter().map(|r| UdpRow {
                addr: v4(r.dwLocalAddr),
                port: port(r.dwLocalPort),
                pid: r.dwOwningPid,
            }));
        }
        if self.fill(|p, n| unsafe {
            GetExtendedUdpTable(Some(p), n, false, AF_INET6.0 as u32, UDP_TABLE_OWNER_PID, 0)
        }) {
            let rows: &[MIB_UDP6ROW_OWNER_PID] = unsafe {
                let t = self.buf.as_ptr().cast::<MIB_UDP6TABLE_OWNER_PID>();
                std::slice::from_raw_parts((&raw const (*t).table).cast(), (*t).dwNumEntries as _)
            };
            out.extend(rows.iter().map(|r| UdpRow {
                addr: v6(r.ucLocalAddr),
                port: port(r.dwLocalPort),
                pid: r.dwOwningPid,
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_a_socket_we_open() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::net::TcpStream::connect(addr).unwrap();
        let mine = client.local_addr().unwrap();
        let mut rows = Vec::new();
        SocketReader::default().tcp(&mut rows);
        assert!(rows.iter().any(|r| r.state == TcpState::Listen
            && r.lport == addr.port()
            && r.pid == std::process::id()));
        assert!(rows.iter().any(|r| r.state == TcpState::Established
            && r.lport == mine.port()
            && r.rport == addr.port()
            && r.raddr == addr.ip()));
    }

    #[test]
    fn sees_a_udp_socket_we_open() {
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = s.local_addr().unwrap().port();
        let mut rows = Vec::new();
        SocketReader::default().udp(&mut rows);
        assert!(rows.iter().any(|r| r.port == port && r.pid == std::process::id()));
    }
}
