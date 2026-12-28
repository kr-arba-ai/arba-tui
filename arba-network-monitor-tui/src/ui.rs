//! 화면 배치와 그리기. 가운데에 지구본, 양옆에 네트워크 정보를 둔다.

use std::collections::{HashMap, VecDeque};

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, Sparkline},
};

use crate::{
    collect::{Conn, Ping, Snapshot},
    globe::{self, Camera, Globe, Spot},
    scope::Scope,
};

pub const MIN_WIDTH: u16 = 76;
pub const MIN_HEIGHT: u16 = 20;
const MIN_SIDE: u16 = 26;
const HISTORY: usize = 300;
/// 지구본에 한꺼번에 그릴 상대 수
const MAX_SPOTS: usize = 24;

const BG: Color = Color::Rgb(globe::BACKGROUND[0], globe::BACKGROUND[1], globe::BACKGROUND[2]);
const LINE: Color = Color::Rgb(84, 58, 104);
const TEXT: Color = Color::Rgb(240, 228, 236);
const DIM: Color = Color::Rgb(170, 146, 182);
const ACCENT: Color = Color::Rgb(255, 168, 80);
const DOWN: Color = Color::Rgb(96, 226, 222);
const UP: Color = Color::Rgb(255, 140, 170);
const PLACE: Color = Color::Rgb(206, 156, 255);
const HOT: Color = Color::Rgb(255, 96, 96);

pub struct View {
    pub cam: Camera,
    pub spinning: bool,
    pub lines: bool,
    pub scroll: usize,
    pub now: Option<Snapshot>,
    pub phase: f32,
    host: String,
    home: Spot,
    spots: Vec<Spot>,
    globe: Globe,
    rx: History,
    tx: History,
}

#[derive(Default)]
struct History(VecDeque<u64>);

impl History {
    fn push(&mut self, v: u64) {
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    fn tail(&self, n: usize) -> Vec<u64> {
        // 새 값이 오른쪽 끝에 오도록 왼쪽을 0으로 채운다.
        let have = self.0.len().min(n);
        let mut out = vec![0; n - have];
        out.extend(self.0.iter().skip(self.0.len() - have));
        out
    }
}

impl View {
    pub fn new(host: String, (name, lat, lon): (&str, f32, f32)) -> Self {
        let mut view = Self {
            cam: Camera { lon: 0.0, tilt: 0.0 },
            spinning: true,
            lines: true,
            scroll: 0,
            now: None,
            phase: 0.0,
            host,
            home: Spot { label: name.to_owned(), lat, lon },
            spots: Vec::new(),
            globe: Globe::new(),
            rx: History::default(),
            tx: History::default(),
        };
        view.face_home();
        view
    }

    pub fn face_home(&mut self) {
        self.cam = Camera { lon: f64::from(self.home.lon), tilt: 20.0 };
    }

    pub fn update(&mut self, s: Snapshot) {
        self.rx.push(s.net.as_ref().map_or(0, |n| n.rx_ps));
        self.tx.push(s.net.as_ref().map_or(0, |n| n.tx_ps));
        self.scroll = self.scroll.min(s.conns.len().saturating_sub(1));
        self.spots = spots(&s.conns);
        self.now = Some(s);
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        f.buffer_mut().set_style(area, Style::new().fg(TEXT).bg(BG));
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            let text = format!(
                "터미널을 키워 주세요\n최소 {MIN_WIDTH}x{MIN_HEIGHT}, 지금 {}x{}\nq 끝내기",
                area.width, area.height
            );
            f.render_widget(Paragraph::new(text).alignment(Alignment::Center), area);
            return;
        }
        let [head, body, foot] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1), Constraint::Length(1)])
                .areas(area);
        // 셀은 세로가 두 배 길어서 폭이 높이의 두 배일 때 원이 꽉 찬다.
        let mut center = (body.height * 2).min(body.width - MIN_SIDE * 2);
        center -= (body.width - center) % 2;
        let side = (body.width - center) / 2;
        let [left, middle, right] = Layout::horizontal([
            Constraint::Length(side),
            Constraint::Length(center),
            Constraint::Length(side),
        ])
        .areas(body);

        self.header(f, head);
        self.footer(f, foot);
        let peers: &[Spot] = if self.lines { &self.spots } else { &[] };
        self.globe.render(middle, f.buffer_mut(), self.cam, &self.home, peers, self.phase);

        let Some(now) = &self.now else {
            f.render_widget(Paragraph::new("정보를 모으는 중...").style(DIM), left);
            return;
        };
        let [speed, net, stats] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(if body.height >= 24 { 9 } else { 7 }),
            Constraint::Length(4),
        ])
        .areas(left);
        self.speed_panel(f, speed, now);
        net_panel(f, net, now);
        stats_panel(f, stats, now);

        let [apps, places, conns] =
            Layout::vertical([Constraint::Fill(3), Constraint::Fill(3), Constraint::Fill(5)])
                .areas(right);
        app_panel(f, apps, now);
        place_panel(f, places, now);
        self.conn_panel(f, conns, now);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let left = Line::from(vec![
            Span::styled(
                " ARBA Network Monitor",
                Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {}", self.host), TEXT),
        ]);
        f.render_widget(left, area);
        let mode = match &self.now {
            Some(s) if s.precise => "정밀 모드 ",
            Some(_) => "일반 모드 ",
            None => "",
        };
        // Line 에 색을 주면 줄 전체가 물들어 왼쪽 제목까지 바뀐다. 글자에만 준다.
        let mode = Line::from(Span::styled(mode, DIM));
        f.render_widget(mode.alignment(Alignment::Right), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let internet = self.now.as_ref().is_some_and(|s| s.internet_ping.is_some());
        let keys = [
            ("q", "끝내기"),
            ("space", if self.spinning { "멈춤" } else { "회전" }),
            ("←→↑↓", "돌리기"),
            ("h", "내 위치"),
            ("a", if self.lines { "선 끄기" } else { "선 켜기" }),
            ("PgUp/PgDn", "연결 넘기기"),
            ("p", if internet { "인터넷 핑 끄기" } else { "인터넷 핑 켜기" }),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            let pair = [
                Span::styled(format!(" {key} "), Style::new().fg(ACCENT)),
                Span::styled(format!("{what} "), DIM),
            ];
            let used: usize = spans.iter().map(Span::width).sum();
            if used + pair.iter().map(Span::width).sum::<usize>() > area.width as usize {
                break;
            }
            spans.extend(pair);
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn speed_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let Some(n) = &now.net else {
            let inner = panel(f, area, "속도", "", DOWN);
            f.render_widget(Paragraph::new("인터넷 연결 없음").style(HOT), inner);
            return;
        };
        let inner = panel(f, area, "속도", "", DOWN);
        let [down, up] = Layout::vertical([Constraint::Fill(1); 2]).areas(inner);
        for (area, label, value, sum, history, color) in [
            (down, "↓ 받기", n.rx_ps, n.rx_sum, &self.rx, DOWN),
            (up, "↑ 보내기", n.tx_ps, n.tx_sum, &self.tx, UP),
        ] {
            let mut rows = Rows(area);
            let speed = Span::styled(
                format!("{}/s", bytes(value)),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            );
            rows.line(f, Span::styled(label, TEXT), speed);
            // 낮은 화면에서는 그래프 자리를 먼저 남긴다.
            if area.height >= 4 {
                rows.text(f, "켠 뒤로", &bytes(sum));
            }
            chart(f, rows.0, history, color);
        }
    }

    fn conn_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let rows = area.height.saturating_sub(2) as usize;
        let from = self.scroll.min(now.conns.len().saturating_sub(rows));
        let to = (from + rows).min(now.conns.len());
        let note = match now.conns.len() {
            0 => String::new(),
            n => format!("{}-{to} / {n}", from + 1),
        };
        let inner = panel(f, area, "연결", &note, ACCENT);
        let mut rows = Rows(inner);
        for c in &now.conns[from..to] {
            let name_room = (inner.width as usize * 2 / 5).max(8);
            let app = Span::styled(clip(&c.app, name_room), TEXT);
            let room = (inner.width as usize).saturating_sub(app.width() + 1);
            let color = if c.scope == Scope::Public { DOWN } else { DIM };
            rows.line(f, app, Span::styled(clip(&target(c), room), color));
        }
    }
}

/// 상대를 부르는 이름: 도메인, 없으면 통신사, 그것도 없으면 주소.
fn target(c: &Conn) -> String {
    let org = c.place.as_ref().and_then(|p| p.org.clone());
    let name = c.host.clone().or(org).unwrap_or_else(|| c.ip.to_string());
    match (c.udp, c.port) {
        (false, 443) => name,
        (true, port) => format!("{name} udp:{port}"),
        (false, port) => format!("{name} :{port}"),
    }
}

/// 같은 도시로 가는 연결을 하나로 모아 많은 순서로 고른다.
fn spots(conns: &[Conn]) -> Vec<Spot> {
    let mut map: HashMap<(i32, i32), (usize, Spot)> = HashMap::new();
    for p in conns.iter().filter_map(|c| c.place.as_ref()) {
        let key = (p.lat.round() as i32, p.lon.round() as i32);
        let label = p.city.clone().unwrap_or_else(|| p.country.clone());
        map.entry(key).or_insert_with(|| (0, Spot { label, lat: p.lat, lon: p.lon })).0 += 1;
    }
    let mut out: Vec<_> = map.into_values().collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
    out.truncate(MAX_SPOTS);
    out.into_iter().map(|(_, s)| s).collect()
}

fn net_panel(f: &mut Frame, area: Rect, now: &Snapshot) {
    let Some(n) = &now.net else {
        panel(f, area, "어댑터", "", ACCENT);
        return;
    };
    let inner = panel(f, area, "어댑터", &n.name, ACCENT);
    let ip = |ip: Option<std::net::IpAddr>| ip.map_or("없음".into(), |i| i.to_string());
    let mut rows = Rows(inner);
    rows.text(f, "내 주소", &ip(n.addr));
    rows.text(f, "공유기", &ip(n.gateway));
    rows.ping(f, "공유기 응답", now.gateway_ping);
    match now.internet_ping {
        Some(p) => rows.ping(f, "인터넷 응답", p),
        None => rows.text(f, "인터넷 응답", "p로 켜기"),
    }
    rows.text(f, "DNS", &ip(n.dns));
    rows.text(f, "링크 속도", &bits(n.link_bps));
    rows.text(f, &n.device, "");
}

fn stats_panel(f: &mut Frame, area: Rect, now: &Snapshot) {
    let inner = panel(f, area, "소켓", "", PLACE);
    let c = now.counts;
    let mut rows = Rows(inner);
    let pair = |a: &str, x: usize, b: &str, y: usize| (format!("{a} {x}"), format!("{b} {y}"));
    for (left, right) in
        [pair("연결됨", c.established, "대기 중", c.listening), pair("닫는 중", c.closing, "UDP", c.udp)]
    {
        rows.line(f, Span::styled(left, TEXT), Span::styled(right, TEXT));
    }
}

fn app_panel(f: &mut Frame, area: Rect, now: &Snapshot) {
    let note = if now.precise { "속도순" } else { "연결 많은 순" };
    let inner = panel(f, area, "앱", note, DOWN);
    let mut rows = Rows(inner);
    for a in now.apps.iter().take(inner.height as usize) {
        let value = if now.precise {
            format!("↓{} ↑{}", bytes(a.rx_ps), bytes(a.tx_ps))
        } else {
            format!("{}개", a.conns)
        };
        rows.line(f, Span::styled(a.name.clone(), TEXT), Span::styled(value, DOWN));
    }
}

fn place_panel(f: &mut Frame, area: Rect, now: &Snapshot) {
    let inner = panel(f, area, "나라", "", PLACE);
    if !now.has_geo {
        f.render_widget(Paragraph::new("위치 DB 없음\nREADME 참고").style(DIM), inner);
        return;
    }
    let mut map: HashMap<&str, usize> = HashMap::new();
    for p in now.conns.iter().filter_map(|c| c.place.as_ref()) {
        *map.entry(&p.country).or_default() += 1;
    }
    let mut list: Vec<_> = map.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let most = list.first().map_or(1, |l| l.1);
    let mut rows = Rows(inner);
    for (country, n) in list.into_iter().take(inner.height as usize) {
        let width = (inner.width as usize / 3).max(4);
        let bar = "━".repeat((n * width).div_ceil(most));
        rows.line(f, Span::styled(country.to_owned(), TEXT), Span::styled(format!("{bar} {n:>3}"), PLACE));
    }
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, color: Color) -> Rect {
    let room = (area.width as usize).saturating_sub(width(title) + 7);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(LINE)
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ));
    if !note.is_empty() {
        let note = Line::styled(format!(" {} ", clip(note, room)), DIM);
        block = block.title(note.alignment(Alignment::Right));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// 패널 안을 위에서부터 한 줄씩 채운다. 자리가 없으면 조용히 건너뛴다.
struct Rows(Rect);

impl Rows {
    /// 오른쪽 값을 먼저 지키고 왼쪽 이름을 줄인다.
    fn line(&mut self, f: &mut Frame, mut left: Span, right: Span) {
        if self.0.height == 0 {
            return;
        }
        let row = Rect { height: 1, ..self.0 };
        self.0.y += 1;
        self.0.height -= 1;
        let used = right.width() + usize::from(right.width() > 0);
        left.content = clip(&left.content, (row.width as usize).saturating_sub(used)).into();
        f.render_widget(Line::from(left), row);
        f.render_widget(Line::from(right).alignment(Alignment::Right), row);
    }

    fn text(&mut self, f: &mut Frame, left: &str, right: &str) {
        self.line(f, Span::styled(left, DIM), Span::styled(right, TEXT));
    }

    fn ping(&mut self, f: &mut Frame, label: &str, ping: Ping) {
        let value = match ping {
            Ping::Waiting => Span::styled("재는 중", DIM),
            Ping::Reply(ms) if ms < 1.0 => Span::styled("1ms 미만", DOWN),
            Ping::Reply(ms) => Span::styled(format!("{ms:.0}ms"), if ms < 100.0 { DOWN } else { ACCENT }),
            Ping::Lost => Span::styled("응답 없음", HOT),
        };
        self.line(f, Span::styled(label, DIM), value);
    }
}

fn chart(f: &mut Frame, area: Rect, history: &History, color: Color) {
    if area.is_empty() {
        return;
    }
    let data = history.tail(area.width as usize);
    // 조용할 때 잡음이 크게 보이지 않도록 최소 눈금을 64KB/s로 둔다.
    let max = data.iter().copied().max().unwrap_or(0).max(64 * 1024);
    f.render_widget(Sparkline::default().data(data).max(max).style(Style::new().fg(color)), area);
}

fn bytes(n: u64) -> String {
    scaled(n as f64, 1024.0, &["B", "KB", "MB", "GB", "TB"])
}

fn bits(n: u64) -> String {
    scaled(n as f64, 1000.0, &["bps", "Kbps", "Mbps", "Gbps"])
}

fn scaled(mut v: f64, step: f64, units: &[&str]) -> String {
    let mut unit = 0;
    while v >= 999.5 && unit < units.len() - 1 {
        v /= step;
        unit += 1;
    }
    if unit == 0 || v >= 99.95 || v.fract() == 0.0 {
        format!("{v:.0} {}", units[unit])
    } else {
        format!("{v:.1} {}", units[unit])
    }
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// 표시 폭을 넘으면 말줄임표로 자른다. 한글은 두 칸으로 센다.
fn clip(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in s.chars() {
        let w = width(c.encode_utf8(&mut [0; 4]));
        if used + w > room {
            break;
        }
        used += w;
        out.push(c);
    }
    if room > 0 {
        out.push('…');
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{
        collect::{App, Counts, Net},
        geo::Place,
    };
    use ratatui::{Terminal, backend::TestBackend};
    use std::time::Instant;

    pub fn sample() -> Snapshot {
        let conn = |app: &str, ip: &str, host: Option<&str>, place: Option<(&str, &str, f32, f32)>| Conn {
            app: app.into(),
            ip: ip.parse().unwrap(),
            port: 443,
            udp: false,
            scope: if place.is_some() { Scope::Public } else { Scope::Lan },
            host: host.map(Into::into),
            place: place.map(|(country, city, lat, lon)| Place {
                country: country.into(),
                city: Some(city.into()),
                org: Some("Example Networks".into()),
                lat,
                lon,
            }),
            since: Instant::now(),
        };
        let us = Some(("미국", "Ashburn", 39.0, -77.5));
        Snapshot {
            net: Some(Net {
                name: "이더넷".into(),
                device: "Example 2.5GbE Controller".into(),
                addr: "192.168.0.2".parse().ok(),
                gateway: "192.168.0.1".parse().ok(),
                dns: "192.168.0.1".parse().ok(),
                link_bps: 2_500_000_000,
                rx_ps: 3 << 20,
                tx_ps: 200 << 10,
                rx_sum: 5 << 30,
                tx_sum: 1 << 20,
            }),
            gateway_ping: Ping::Reply(0.4),
            internet_ping: Some(Ping::Lost),
            conns: vec![
                conn("chrome", "203.0.113.7", Some("example.com"), us),
                conn("chrome", "203.0.113.8", None, us),
                conn("아주긴이름을가진한글프로그램", "198.51.100.3", None, Some(("싱가포르", "Singapore", 1.35, 103.8))),
                conn("explorer", "192.168.0.9", None, None),
            ],
            apps: vec![App { name: "chrome".into(), conns: 2, rx_ps: 0, tx_ps: 0 }],
            counts: Counts { established: 4, listening: 30, closing: 2, udp: 50 },
            precise: false,
            has_geo: true,
        }
    }

    fn screen(view: &mut View, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        let b = t.backend().buffer();
        // 두 칸짜리 글자 뒤의 빈칸을 빼서 한글을 그대로 찾을 수 있게 한다.
        let mut out = String::new();
        for y in 0..h {
            let mut x = 0;
            while x < w {
                let s = b[(x, y)].symbol();
                out.push_str(s);
                x += (width(s) as u16).max(1);
            }
            out.push('\n');
        }
        out
    }

    fn view() -> View {
        let mut v = View::new("PC".into(), ("서울", 37.57, 126.98));
        v.update(sample());
        v
    }

    #[test]
    fn shows_everything() {
        let s = screen(&mut view(), 140, 40);
        for text in [
            "서울", "Singapore", "3 MB/s", "200 KB/s", "192.168.0.1", "1ms 미만", "응답 없음", "2.5 Gbps",
            "example.com", "Example Networks", "192.168.0.9", "미국", "2개", "대기 중 30", "1-4 / 4",
        ] {
            assert!(s.contains(text), "{text}\n{s}");
        }
    }

    #[test]
    fn any_size_is_safe() {
        let mut v = view();
        for (w, h) in [(1, 1), (75, 40), (76, 20), (80, 24), (100, 21), (120, 30), (300, 90), (76, 90)] {
            screen(&mut v, w, h);
        }
        assert!(screen(&mut v, 60, 20).contains("키워 주세요"));
        // 연결이 끊기고 위치 DB 도 없을 때
        let mut s = sample();
        (s.net, s.has_geo) = (None, false);
        s.conns.clear();
        s.apps.clear();
        v.scroll = 99;
        v.update(s);
        let text = screen(&mut v, 120, 30);
        assert!(text.contains("인터넷 연결 없음") && text.contains("위치 DB 없음"));
    }

    #[test]
    fn spots_group_by_city() {
        let s = spots(&sample().conns);
        assert_eq!(s.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["Ashburn", "Singapore"]);
    }

    #[test]
    fn formats() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bits(1_000_000_000), "1 Gbps");
        assert_eq!(clip("한글이름", 5), "한글…");
    }
}
