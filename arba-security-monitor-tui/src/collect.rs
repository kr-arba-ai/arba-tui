//! 1초마다 포트와 연결을, 15초마다 시작 프로그램을 살펴 화면 쪽으로 보낸다.

use crate::{
    apps::{App, Apps, risky_folder, system_folder},
    geo::Geo,
    names,
    scope::{Scope, scope},
    startup::{self, Found},
    store::{Kind, Record, Seen, Store},
    win::{
        self,
        sign::{self, Signature},
        sockets::{SocketReader, TcpRow, TcpState, UdpRow},
    },
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    net::IpAddr,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TICK: Duration = Duration::from_secs(1);
const STARTUP_EVERY: Duration = Duration::from_secs(15);
/// 처음 켰을 때 평소에 쓰는 연결을 배우는 시간(초)
const LEARN_CONNS: u64 = 600;
/// 이 번호부터는 Windows 가 그때그때 골라 주는 포트다.
const DYNAMIC: u16 = 49152;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Known,
    New,
    Alert,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub seen: Seen,
    pub level: Level,
    /// 처음 본 때(유닉스 초)
    pub first: u64,
    /// 지금도 있는지
    pub live: bool,
    pub signature: String,
    /// 눈여겨볼 까닭
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// 경고, 새것, 아는 것 순서이고 그 안에서는 최근에 본 것이 앞에 온다.
    pub items: Vec<Item>,
    /// 평소 연결을 배우는 시간이 남았으면 그 초
    pub learning: u64,
    pub elevated: bool,
    /// 시작 프로그램을 한 번이라도 살폈는지
    pub startup_ready: bool,
    pub error: Option<String>,
}

pub enum Command {
    /// 이 열쇠들을 아는 것(true) 또는 새것(false)으로 바꾼다.
    SetKnown(Vec<String>, bool),
}

/// 돌려준 `Sender` 를 버리면 마지막으로 저장하고 스레드가 끝난다.
pub fn spawn(store: Store) -> io::Result<(Receiver<Snapshot>, Sender<Command>, JoinHandle<()>)> {
    let names = names::spawn()?;
    let elevated = win::is_elevated();

    let (found_tx, found) = channel();
    thread::Builder::new().name("startup".into()).spawn(move || {
        while found_tx.send(startup::scan(elevated)).is_ok() {
            thread::sleep(STARTUP_EVERY);
        }
    })?;

    let signatures = Signatures::spawn()?;
    let (tx, rx) = channel();
    let (cmd_tx, commands) = channel();
    let worker = thread::Builder::new().name("collect".into()).spawn(move || {
        let mut c = Collector {
            names,
            geo: Geo::find(),
            sockets: SocketReader::default(),
            apps: Apps::default(),
            store,
            signatures,
            live: HashSet::new(),
            startup: HashSet::new(),
            startup_ready: false,
            elevated,
            started: Instant::now(),
            ticks: 0,
        };
        let mut next = Instant::now();
        loop {
            if Instant::now() >= next {
                next = Instant::now() + TICK;
                if let Some(list) = found.try_iter().last() {
                    c.take_startup(list);
                }
                c.look();
            }
            let error = c.store.save(false).err().map(|e| format!("기억을 저장하지 못함: {e}"));
            if tx.send(c.snapshot(error)).is_err() {
                return;
            }
            match commands.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Command::SetKnown(keys, known)) => c.store.set_known(&keys, known),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    // 배우던 시간의 남은 양까지 적어 둔다.
                    let _ = c.store.save(true);
                    return;
                }
            }
        }
    })?;
    Ok((rx, cmd_tx, worker))
}

/// 서명 확인은 큰 파일이면 오래 걸려서 따로 돈다.
struct Signatures {
    ask: Sender<String>,
    asked: HashSet<String>,
    done: Arc<Mutex<HashMap<String, Signature>>>,
}

impl Signatures {
    fn spawn() -> io::Result<Self> {
        let (ask, paths) = channel::<String>();
        let done = Arc::new(Mutex::new(HashMap::new()));
        let shared = done.clone();
        thread::Builder::new().name("sign".into()).spawn(move || {
            for path in paths {
                let result = sign::verify(&path);
                shared.lock().unwrap().insert(path, result);
            }
        })?;
        Ok(Self { ask, asked: HashSet::new(), done })
    }

    fn get(&mut self, path: &str) -> Option<Signature> {
        if self.asked.insert(path.to_owned()) {
            let _ = self.ask.send(path.to_owned());
        }
        self.done.lock().unwrap().get(path).cloned()
    }
}

struct Collector {
    names: names::Names,
    geo: Option<Geo>,
    sockets: SocketReader,
    apps: Apps,
    store: Store,
    signatures: Signatures,
    /// 마지막으로 살폈을 때 있던 것들의 열쇠
    live: HashSet<String>,
    startup: HashSet<String>,
    startup_ready: bool,
    elevated: bool,
    started: Instant,
    ticks: u64,
}

impl Collector {
    fn take_startup(&mut self, found: Vec<Found>) {
        let now = unix_now();
        self.startup.clear();
        for f in &found {
            // 배우는 시간 0: 처음 살핀 것만 아는 것이 된다.
            self.store.observe(&f.scope, 0, 0, now, &f.items);
            self.startup.extend(f.items.iter().map(|s| s.key.clone()));
        }
        self.startup_ready = true;
    }

    fn look(&mut self) {
        let (mut tcp, mut udp) = (Vec::new(), Vec::new());
        self.sockets.tcp(&mut tcp);
        self.sockets.udp(&mut udp);
        let apps = &mut self.apps;
        let ports = ports(&tcp, &udp, |pid| apps.get(pid));
        let conns = {
            let names = self.names.lock().unwrap();
            let geo = &mut self.geo;
            conns(&tcp, |pid| apps.get(pid), |ip, public| Peer {
                host: names.get(&ip).cloned(),
                place: geo.as_mut().filter(|_| public).and_then(|g| g.lookup(ip)),
            })
        };
        let seconds = self.started.elapsed().as_secs();
        let elapsed = seconds - std::mem::replace(&mut self.ticks, seconds);
        let now = unix_now();
        self.store.observe("port", 0, elapsed, now, &ports);
        // 위치 DB 가 있고 없고에 따라 상대를 가르는 이름이 달라서 따로 배운다.
        let scope = if self.geo.is_some() { "conn" } else { "conn-no-geo" };
        self.store.observe(scope, LEARN_CONNS, elapsed, now, &conns);
        self.live = ports.into_iter().chain(conns).map(|s| s.key).collect();
    }

    fn snapshot(&mut self, error: Option<String>) -> Snapshot {
        let mut items = Vec::new();
        for (key, r) in self.store.records() {
            let live = self.live.contains(key) || self.startup.contains(key);
            if live || !r.known {
                items.push(judge(r, live, |p| self.signatures.get(p)));
            }
        }
        items.sort_by(|a, b| {
            (b.level, b.first).cmp(&(a.level, a.first)).then_with(|| a.seen.title.cmp(&b.seen.title))
        });
        Snapshot {
            items,
            learning: self.store.learning(),
            elevated: self.elevated,
            startup_ready: self.startup_ready,
            error,
        }
    }
}

fn judge(r: &Record, live: bool, mut signature: impl FnMut(&str) -> Option<Signature>) -> Item {
    let mut reasons = r.seen.flags.clone();
    let mut shown = "확인할 파일 없음".to_owned();
    if let Some(path) = &r.seen.path {
        reasons.extend(risky_folder(path).map(|f| format!("{f}에서 실행")));
        shown = if system_folder(path) {
            "Windows 보호 폴더".into()
        } else {
            match signature(path) {
                None => "확인 중".into(),
                Some(Signature::Valid(name)) => name,
                Some(Signature::Unknown) => "확인할 수 없음".into(),
                Some(Signature::None) => {
                    reasons.push("서명이 없는 파일".into());
                    "없음".into()
                }
                Some(Signature::Bad) => {
                    reasons.push("서명이 올바르지 않은 파일".into());
                    "올바르지 않음".into()
                }
            }
        };
    }
    let level = match (r.known, reasons.is_empty()) {
        (true, _) => Level::Known,
        (false, true) => Level::New,
        (false, false) => Level::Alert,
    };
    Item { seen: r.seen.clone(), level, first: r.first, live, signature: shown, reasons }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// 기다리고 있는 포트. 앱, 번호, 열린 범위가 같으면 하나로 모은다.
fn ports(tcp: &[TcpRow], udp: &[UdpRow], mut app: impl FnMut(u32) -> App) -> Vec<Seen> {
    struct Group {
        app: App,
        proto: &'static str,
        scope: &'static str,
        ports: Vec<u16>,
    }
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let tcp = tcp.iter().filter(|r| r.state == TcpState::Listen).map(|r| ("TCP", r.laddr, r.lport, r.pid));
    // 높은 번호의 UDP 는 대부분 앱이 잠깐 쓰는 보내기용이라 뺀다.
    let udp = udp.iter().filter(|r| r.port < DYNAMIC).map(|r| ("UDP", r.addr, r.port, r.pid));
    for (proto, addr, port, pid) in tcp.chain(udp) {
        let app = app(pid);
        let scope = if addr.is_loopback() { "이 PC 안에서만" } else { "다른 기기에서도" };
        let number = if port < DYNAMIC { port.to_string() } else { "자동".into() };
        let key = format!("port|{proto}|{number}|{}|{}", addr.is_loopback(), app.key);
        let group = groups.entry(key).or_insert(Group { app, proto, scope, ports: Vec::new() });
        if !group.ports.contains(&port) {
            group.ports.push(port);
        }
    }
    let seen = |(key, mut g): (String, Group)| {
        g.ports.sort_unstable();
        let more = if g.ports.len() > 1 { format!("+{}", g.ports.len() - 1) } else { String::new() };
        Seen {
            key,
            kind: Kind::Port,
            title: g.app.name,
            value: format!("{} {}{more}", g.proto, g.ports[0]),
            path: g.app.path,
            facts: vec![
                ("포트".into(), format!("{} {}", g.proto, list(g.ports.iter()))),
                ("접속 범위".into(), g.scope.into()),
            ],
            flags: Vec::new(),
        }
    };
    groups.into_iter().map(seen).collect()
}

struct Peer {
    host: Option<String>,
    place: Option<crate::geo::Place>,
}

/// 이 PC 밖과 맺은 연결. 같은 앱이 같은 회사로 가면 하나로 모은다.
fn conns(
    tcp: &[TcpRow],
    mut app: impl FnMut(u32) -> App,
    mut peer: impl FnMut(IpAddr, bool) -> Peer,
) -> Vec<Seen> {
    struct Group {
        app: App,
        name: String,
        country: Option<String>,
        org: Option<String>,
        scope: Scope,
        inbound: bool,
        addrs: Vec<String>,
        count: usize,
    }
    let listening: HashSet<(u32, u16)> =
        tcp.iter().filter(|r| r.state == TcpState::Listen).map(|r| (r.pid, r.lport)).collect();
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for r in tcp.iter().filter(|r| r.state == TcpState::Established) {
        let Some(scope) = scope(r.raddr).filter(|s| *s != Scope::Loopback) else { continue };
        // 이 PC 의 다른 주소로 자기 자신과 통신하는 것은 외부가 아니다.
        if r.laddr == r.raddr {
            continue;
        }
        let app = app(r.pid);
        let p = peer(r.raddr, scope == Scope::Public);
        let inbound = listening.contains(&(r.pid, r.lport));
        let org = p.place.as_ref().and_then(|p| p.org.clone());
        let who = org.clone().unwrap_or_else(|| network(r.raddr, scope));
        let way = if inbound { "in" } else { "out" };
        let group = groups.entry(format!("conn|{way}|{}|{who}", app.key)).or_insert(Group {
            app,
            name: p.host.clone().or_else(|| org.clone()).unwrap_or_else(|| r.raddr.to_string()),
            country: p.place.map(|p| p.country),
            org,
            scope,
            inbound,
            addrs: Vec::new(),
            count: 0,
        });
        group.count += 1;
        let addr = format!("{}:{}", r.raddr, if inbound { r.lport } else { r.rport });
        if !group.addrs.contains(&addr) {
            group.addrs.push(addr);
        }
    }
    let seen = |(key, g): (String, Group)| {
        let mut facts = vec![(if g.inbound { "들어옴" } else { "나감" }.into(), list(g.addrs.iter()))];
        facts.extend(g.org.map(|o| ("회사".into(), o)));
        let place = match g.scope {
            Scope::Public => g.country.unwrap_or_else(|| "알 수 없음".into()),
            Scope::Vpn => "사설망(VPN)".into(),
            _ => "내부망".into(),
        };
        facts.push(("위치".into(), place));
        facts.push(("연결 수".into(), g.count.to_string()));
        let alarm = g.inbound && g.scope == Scope::Public;
        Seen {
            key,
            kind: Kind::Conn,
            title: g.app.name,
            value: if g.inbound { format!("← {}", g.name) } else { g.name },
            path: g.app.path,
            facts,
            flags: if alarm { vec!["인터넷에서 들어온 연결".into()] } else { Vec::new() },
        }
    };
    groups.into_iter().map(seen).collect()
}

/// 회사를 모를 때 상대를 묶는 단위. 내부망은 기기마다, 인터넷은 이웃 주소끼리 묶는다.
fn network(ip: IpAddr, scope: Scope) -> String {
    match ip {
        _ if scope != Scope::Public => ip.to_string(),
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        IpAddr::V6(v) => {
            let [a, b, c, ..] = v.segments();
            format!("{a:x}:{b:x}:{c:x}::/48")
        }
    }
}

/// 앞의 몇 개만 적고 나머지는 개수로 줄인다.
fn list<T: ToString>(all: impl ExactSizeIterator<Item = T>) -> String {
    const SHOW: usize = 4;
    let more = all.len().saturating_sub(SHOW);
    let mut out = all.take(SHOW).map(|v| v.to_string()).collect::<Vec<_>>().join(", ");
    if more > 0 {
        out += &format!(" 외 {more}개");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::{seen, temp};

    fn app(pid: u32) -> App {
        App { name: format!("앱{pid}"), path: None, key: format!("a{pid}") }
    }

    fn row(pid: u32, state: TcpState, l: (&str, u16), r: (&str, u16)) -> TcpRow {
        TcpRow {
            laddr: l.0.parse().unwrap(),
            lport: l.1,
            raddr: r.0.parse().unwrap(),
            rport: r.1,
            pid,
            state,
        }
    }

    #[test]
    fn ports_are_grouped() {
        let any = ("0.0.0.0", 0);
        let tcp = [
            row(1, TcpState::Listen, ("0.0.0.0", 80), any),
            row(1, TcpState::Listen, ("::", 80), ("::", 0)),
            row(1, TcpState::Listen, ("127.0.0.1", 80), any),
            row(2, TcpState::Listen, ("127.0.0.1", 50001), any),
            row(2, TcpState::Listen, ("127.0.0.1", 50000), any),
            row(2, TcpState::Established, ("127.0.0.1", 9), ("127.0.0.1", 8)),
        ];
        let udp = [53, 60000].map(|port| UdpRow { addr: "0.0.0.0".parse().unwrap(), port, pid: 3 });
        let s = ports(&tcp, &udp, app);
        let mut values: Vec<_> = s.iter().map(|s| (s.title.as_str(), s.value.as_str())).collect();
        values.sort_unstable();
        // 80번은 열린 범위가 달라서 둘이다.
        assert_eq!(values, [("앱1", "TCP 80"), ("앱1", "TCP 80"), ("앱2", "TCP 50000+1"), ("앱3", "UDP 53")]);
    }

    #[test]
    fn connections_are_grouped_and_directed() {
        let me = "192.168.0.2";
        let e = TcpState::Established;
        let tcp = [
            row(1, TcpState::Listen, ("0.0.0.0", 22), ("0.0.0.0", 0)),
            row(1, e, (me, 22), ("203.0.113.9", 5555)),
            row(1, e, (me, 22), ("192.168.0.7", 5555)),
            row(2, e, (me, 6000), ("198.51.100.1", 443)),
            row(2, e, (me, 6001), ("198.51.100.2", 443)),
            row(2, e, (me, 6002), (me, 443)),
            row(2, e, ("127.0.0.1", 6003), ("127.0.0.1", 443)),
        ];
        let s = conns(&tcp, app, |_, _| Peer { host: None, place: None });
        assert_eq!(s.len(), 3, "{s:#?}");
        let flagged: Vec<_> = s.iter().filter(|s| !s.flags.is_empty()).collect();
        assert_eq!(flagged.len(), 1);
        assert_eq!(flagged[0].value, "← 203.0.113.9");
        let out = s.iter().find(|s| s.title == "앱2").unwrap();
        assert!(out.facts.contains(&("연결 수".into(), "2".into())));
    }

    #[test]
    fn levels() {
        let record = |known, path: Option<&str>| {
            let mut s = seen(Kind::Port, "a");
            s.path = path.map(Into::into);
            Record { known, first: 0, seen: s }
        };
        let level = |r: &Record, s: Option<Signature>| judge(r, true, |_| s.clone()).level;
        let app = Some(r"C:\Program Files\a\a.exe");
        assert_eq!(level(&record(true, app), Some(Signature::None)), Level::Known);
        assert_eq!(level(&record(false, app), Some(Signature::Valid("A".into()))), Level::New);
        assert_eq!(level(&record(false, app), None), Level::New);
        assert_eq!(level(&record(false, app), Some(Signature::None)), Level::Alert);
        assert_eq!(level(&record(false, Some(r"C:\Windows\a.exe")), Some(Signature::None)), Level::New);
        let temp = Some(r"C:\Users\a\AppData\Local\Temp\a.exe");
        assert_eq!(level(&record(false, temp), Some(Signature::Valid("A".into()))), Level::Alert);
    }

    #[test]
    fn a_port_opened_later_is_new_until_confirmed() {
        let path = temp("live");
        let (rx, tx, worker) = spawn(Store::open(path.clone()).unwrap()).unwrap();
        let first = rx.recv().unwrap();
        assert!(first.items.iter().any(|i| i.seen.kind == Kind::Port));
        assert!(first.items.iter().all(|i| i.level == Level::Known));

        // 자동으로 고르는 범위를 피해 빈 포트를 찾는다.
        let socket = (20000..30000).find_map(|p| std::net::TcpListener::bind(("127.0.0.1", p)).ok()).unwrap();
        let value = format!("TCP {}", socket.local_addr().unwrap().port());
        let wait = |want: &dyn Fn(&Item) -> bool| {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                let s = rx.recv_timeout(end - Instant::now()).unwrap();
                if let Some(i) = s.items.into_iter().find(|i| i.seen.value == value && want(i)) {
                    return i;
                }
            }
        };
        // 이 시험 파일은 서명이 없어서 경고까지 올라간다.
        let item = wait(&|i| i.level == Level::Alert);
        drop(socket);
        wait(&|i| !i.live && i.level == Level::Alert);
        tx.send(Command::SetKnown(vec![item.seen.key.clone()], true)).unwrap();
        drop(tx);
        worker.join().unwrap();
        let store = Store::open(path.clone()).unwrap();
        assert!(store.records().any(|(k, r)| *k == item.seen.key && r.known));
        std::fs::remove_file(path).unwrap();
    }
}
