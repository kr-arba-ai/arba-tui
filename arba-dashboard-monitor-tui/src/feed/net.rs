//! 네트워크와 보안 쪽 숫자: 연결, 대기 포트, 핑. 표를 읽기만 하고 막거나 바꾸지 않는다.

use std::{
    collections::HashSet,
    net::{IpAddr, Ipv4Addr},
    sync::mpsc::Sender,
    thread,
    time::Duration,
};

use super::{
    Msg,
    icmp::{self, Echo},
    iface,
    scope::{Scope, scope},
    sockets::{SocketReader, TcpRow, TcpState},
};

const INTERNET: IpAddr = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Sockets {
    /// 다른 기기에서도 닿을 수 있는 주소로 기다리는 TCP 포트 수
    pub open_ports: usize,
    /// 이 PC 안에서만 쓰는 대기 포트 수
    pub local_ports: usize,
    pub connections: usize,
    /// 인터넷에 있는 서로 다른 상대 주소 수
    pub remotes: usize,
    /// 인터넷에 연결한 프로세스 수
    pub apps: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pings {
    pub gateway: Option<f32>,
    pub internet: Option<f32>,
}

pub fn spawn(tx: &Sender<Msg>) {
    let sockets = tx.clone();
    thread::spawn(move || {
        let (mut reader, mut rows) = (SocketReader::default(), Vec::new());
        loop {
            reader.tcp(&mut rows);
            if sockets.send(Msg::Sockets(count(&rows))).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(2));
        }
    });
    let pings = tx.clone();
    thread::spawn(move || {
        loop {
            let gateway = gateway().and_then(ping);
            if pings.send(Msg::Pings(Pings { gateway, internet: ping(INTERNET) })).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(5));
        }
    });
}

fn ping(ip: IpAddr) -> Option<f32> {
    match icmp::echo(ip, 128, 1000) {
        Echo::Reached { rtt_ms, .. } => Some(rtt_ms),
        _ => None,
    }
}

fn gateway() -> Option<IpAddr> {
    let index = iface::primary_index()?;
    let adapter = iface::adapters().into_iter().find(|a| a.index == index)?;
    adapter.gateways.into_iter().find(IpAddr::is_ipv4)
}

fn count(rows: &[TcpRow]) -> Sockets {
    let (mut open, mut local) = (HashSet::new(), HashSet::new());
    let (mut remotes, mut apps, mut connections) = (HashSet::new(), HashSet::new(), 0);
    for r in rows {
        match r.state {
            TcpState::Listen if r.laddr.is_loopback() => {
                local.insert(r.lport);
            }
            TcpState::Listen => {
                open.insert(r.lport);
            }
            TcpState::Established if scope(r.raddr) != Some(Scope::Loopback) => {
                connections += 1;
                if scope(r.raddr) == Some(Scope::Public) {
                    remotes.insert(r.raddr);
                    apps.insert(r.pid);
                }
            }
            _ => {}
        }
    }
    Sockets {
        open_ports: open.len(),
        local_ports: local.difference(&open).count(),
        connections,
        remotes: remotes.len(),
        apps: apps.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_by_kind() {
        let row = |laddr: &str, lport, raddr: &str, pid, state| TcpRow {
            laddr: laddr.parse().unwrap(),
            lport,
            raddr: raddr.parse().unwrap(),
            rport: 443,
            pid,
            state,
        };
        let rows = [
            row("0.0.0.0", 80, "0.0.0.0", 1, TcpState::Listen),
            row("::", 80, "::", 1, TcpState::Listen),
            row("127.0.0.1", 9000, "0.0.0.0", 2, TcpState::Listen),
            row("10.0.0.2", 5000, "8.8.8.8", 3, TcpState::Established),
            row("10.0.0.2", 5001, "8.8.8.8", 3, TcpState::Established),
            row("10.0.0.2", 5002, "10.0.0.9", 4, TcpState::Established),
            row("127.0.0.1", 5003, "127.0.0.1", 5, TcpState::Established),
        ];
        let want = Sockets { open_ports: 1, local_ports: 1, connections: 3, remotes: 1, apps: 1 };
        assert_eq!(count(&rows), want);
    }
}
