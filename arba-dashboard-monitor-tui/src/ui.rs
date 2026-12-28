//! 화면 배치와 계기.

use std::{collections::VecDeque, time::SystemTime};

use chrono::Local;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, Widget},
};

use crate::{
    cockpit::{self, Cockpit, Mark, Rgb},
    feed::{Board, Level, Notice, Panel, event::Kind, eventlog, monitor::State, percent, places, sessions::Status},
};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;

const PANEL: Color = Color::Rgb(11, 15, 26);
const TEXT: Color = Color::Rgb(214, 224, 240);
const DIM: Color = Color::Rgb(118, 132, 158);
const EDGE: Color = Color::Rgb(46, 62, 92);
const TRACK: Color = Color::Rgb(30, 38, 58);
const CYAN: Color = Color::Rgb(92, 214, 226);
const GREEN: Color = Color::Rgb(108, 222, 150);
const VIOLET: Color = Color::Rgb(178, 150, 255);
const ORANGE: Color = Color::Rgb(255, 160, 92);
const AMBER: Color = Color::Rgb(255, 200, 84);
const RED: Color = Color::Rgb(255, 96, 96);
const BLUE: Color = Color::Rgb(110, 170, 255);

pub struct View {
    pub picked: Panel,
    pub paused: bool,
    /// 잠깐 보여줄 말
    pub message: Option<String>,
    cockpit: Cockpit,
    columns: usize,
    clock: f32,
}

impl View {
    pub fn new() -> Self {
        Self {
            picked: Panel::Cpu,
            paused: false,
            message: None,
            cockpit: Cockpit::new(),
            columns: 4,
            clock: 0.0,
        }
    }

    pub fn advance(&mut self, secs: f32, board: &Board) {
        if !self.paused {
            let load = board.sys.as_ref().map_or(0.0, |s| s.cpu / 100.0);
            self.cockpit.advance(secs, load);
            self.clock += secs;
        }
    }

    /// 맨 윗줄에서 위로 가면 창밖이 골라진다.
    pub fn step(&mut self, dx: isize, dy: isize) {
        let n = Panel::GRID.len() as isize;
        let columns = self.columns as isize;
        let Some(at) = Panel::GRID.iter().position(|&p| p == self.picked) else {
            if dy > 0 || dx != 0 {
                self.picked = Panel::GRID[if dx < 0 { n as usize - 1 } else { 0 }];
            }
            return;
        };
        let next = at as isize + dx + dy * columns;
        self.picked = if next < 0 && dy < 0 {
            Panel::Earth
        } else if dy > 0 && next >= n {
            self.picked
        } else {
            Panel::GRID[next.rem_euclid(n) as usize]
        };
    }

    pub fn draw(&mut self, f: &mut Frame, board: &Board) {
        let area = f.area();
        let buf = f.buffer_mut();
        buf.set_style(area, Style::new().bg(PANEL).fg(TEXT));
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            let text = format!("창을 {MIN_WIDTH}x{MIN_HEIGHT}보다 크게 해 주세요");
            Paragraph::new(text).centered().render(area, buf);
            return;
        }
        self.columns = if area.width >= 120 { 4 } else { 3 };
        let rows = Panel::GRID.len().div_ceil(self.columns) as u16;
        // 창밖에 화면의 절반 가까이를 주되 계기는 세 줄까지만 줄인다.
        let body = area.height - 1;
        let tall = ((body * 11 / 20) / rows).clamp(5, 9).min((body - 3) / rows);
        let glass = Rect { height: body - tall * rows, ..area };
        let notices = board.notices();
        self.window(glass, buf, board, &notices);
        let columns = self.columns as u16;
        for (i, panel) in Panel::GRID.into_iter().enumerate() {
            let (col, row) = (i as u16 % columns, i as u16 / columns);
            let edge = |c: u16| (u32::from(area.width) * u32::from(c) / u32::from(columns)) as u16;
            let cell = Rect::new(edge(col), glass.height + row * tall, edge(col + 1) - edge(col), tall);
            let level = notices.iter().filter(|n| n.panel == panel).map(|n| n.level).max();
            self.panel(cell, buf, board, panel, level.unwrap_or(Level::Ok));
        }
        let foot = Rect { y: area.height - 1, height: 1, ..area };
        self.footer(foot, buf);
    }

    fn footer(&self, area: Rect, buf: &mut Buffer) {
        let line = match &self.message {
            Some(m) => Line::styled(format!(" {m}"), AMBER),
            None => {
                let mut line = Line::default();
                let pause = if self.paused { "다시 움직이기" } else { "멈추기" };
                for (key, what) in [
                    ("방향키", "계기 고르기"),
                    ("Enter", &*format!("{} 모니터 열기", self.picked.name())),
                    ("space", pause),
                    ("q", "끝내기"),
                ] {
                    line.push_span(Span::styled(format!(" {key} "), CYAN));
                    line.push_span(Span::styled(format!("{what}  "), DIM));
                }
                line
            }
        };
        line.render(area, buf);
    }

    fn window(&mut self, area: Rect, buf: &mut Buffer, board: &Board, notices: &[Notice]) {
        let worst = notices.first().map_or(Level::Ok, |n| n.level);
        let mut glow = rgb(level_color(worst));
        if worst == Level::Alert {
            // 경고일 때는 불빛이 천천히 깜빡인다.
            glow = cockpit::mix(glow, [70.0, 24.0, 30.0], 0.5 + 0.5 * (self.clock * 4.0).sin());
        }
        let quakes = board.quakes.iter().flatten().flatten();
        let marks: Vec<Mark> = quakes
            .filter(|q| q.mag >= 4.0)
            .map(|q| Mark { lat: q.lat, lon: q.lon, mag: q.mag })
            .collect();
        self.cockpit.render(area, buf, &marks, glow);

        let status = match worst {
            Level::Ok if board.sys.is_none() => "계기 켜는 중",
            Level::Ok => "모두 정상",
            Level::Info => "알림 있음",
            Level::Warn => "주의",
            Level::Alert => "경고",
        };
        let text = format!(" ● {status} ");
        let w = width(&text) as u16;
        let bold = Style::new().fg(PANEL).bg(level_color(worst)).add_modifier(Modifier::BOLD);
        buf.set_string(area.x + (area.width - w) / 2, area.y, text, bold);

        let side = cockpit::side(area.width);
        let left = Rect::new(area.x + 3, area.y + 1, side, area.height.saturating_sub(2));
        let right = Rect { x: area.right() - 3 - side, ..left };
        let mut pen = Pen::new(left, buf);
        if notices.is_empty() {
            pen.line(vec![Span::styled("알림 없음", bold_fg(GREEN))]);
        } else {
            pen.line(vec![Span::styled(format!("알림 {}건", notices.len()), bold_fg(level_color(worst)))]);
        }
        let room = pen.left().saturating_sub(1);
        let shown = if notices.len() > room { room.saturating_sub(1) } else { notices.len() };
        for n in &notices[..shown] {
            pen.line(vec![
                Span::styled(if n.level >= Level::Warn { "▲ " } else { "• " }, level_color(n.level)),
                Span::styled(n.text.clone(), TEXT),
            ]);
        }
        if shown < notices.len() && room > 0 {
            pen.line(vec![Span::styled(format!("  외 {}건", notices.len() - shown), DIM)]);
        }
        self.outside(right, buf, board);
    }

    fn outside(&self, area: Rect, buf: &mut Buffer, board: &Board) {
        let on = self.picked == Panel::Earth;
        let mut pen = Pen::new(area, buf);
        pen.line(vec![Span::styled(Local::now().format("%m월 %d일 %H:%M:%S").to_string(), bold_fg(TEXT))]);
        if let Some(s) = &board.sys
            && pen.left() > 6
        {
            pen.line(vec![Span::styled(format!("켜진 지 {}", long(s.uptime)), DIM)]);
            pen.skip();
        }
        let title = if on { "▶ 날씨·지진" } else { "날씨·지진" };
        pen.line(vec![Span::styled(title, bold_fg(if on { CYAN } else { BLUE }))]);
        match &board.air {
            None => pen.line(vec![Span::styled("날씨 받는 중", DIM)]),
            Some(Err(e)) => pen.line(vec![Span::styled(format!("날씨: {e}"), DIM)]),
            Some(Ok(a)) => {
                pen.line(vec![
                    Span::styled("서울 ", DIM),
                    Span::styled(format!("{:.0}°C ", a.temp.round() + 0.0), bold_fg(TEXT)),
                    Span::styled(places::condition(a.code), TEXT),
                ]);
                pen.line(vec![Span::styled(
                    format!("습도 {:.0}%  바람 {} {:.0}m/s", a.humidity, places::arrow(a.from), a.wind),
                    DIM,
                )]);
            }
        }
        match &board.quakes {
            None => pen.line(vec![Span::styled("지진 받는 중", DIM)]),
            Some(Err(e)) => pen.line(vec![Span::styled(format!("지진: {e}"), DIM)]),
            Some(Ok(list)) => {
                pen.line(vec![Span::styled(format!("하루 동안 지진 {}번", list.len()), DIM)]);
                let mut big: Vec<_> = list.iter().collect();
                big.sort_by(|a, b| b.mag.total_cmp(&a.mag));
                for q in big.into_iter().take(3) {
                    let color = if q.mag >= 6.0 { RED } else { AMBER };
                    let ago = short(eventlog::now() - q.time);
                    pen.line(vec![
                        Span::styled(format!("M{:.1} ", q.mag), color),
                        Span::styled(format!("{ago} "), DIM),
                        Span::styled(q.place.clone(), TEXT),
                    ]);
                }
            }
        }
    }

    fn panel(&self, area: Rect, buf: &mut Buffer, b: &Board, panel: Panel, level: Level) {
        let picked = self.picked == panel;
        let edge = match (picked, level) {
            (true, _) => CYAN,
            (_, Level::Ok) => EDGE,
            (_, l) => level_color(l),
        };
        let title = Style::new().fg(if picked { CYAN } else { TEXT }).add_modifier(Modifier::BOLD);
        let block = Block::bordered()
            .border_type(if picked { BorderType::Thick } else { BorderType::Rounded })
            .border_style(edge)
            .style(Style::new().bg(PANEL))
            .title(Span::styled(format!(" {} ", panel.name()), title))
            .title(Line::styled(" ● ", level_color(level)).right_aligned());
        let inner = block.inner(area);
        block.render(area, buf);
        let mut pen = Pen::new(Rect { x: inner.x + 1, width: inner.width - 2, ..inner }, buf);
        match panel {
            Panel::Cpu => cpu(&mut pen, b),
            Panel::Memory => memory(&mut pen, b),
            Panel::Gpu => gpu(&mut pen, b),
            Panel::Disk => disk(&mut pen, b),
            Panel::Network => network(&mut pen, b),
            Panel::Security => security(&mut pen, b),
            Panel::Server => server(&mut pen, b),
            Panel::Events => events(&mut pen, b),
            Panel::Claude => claude(&mut pen, b),
            Panel::Git => repos(&mut pen, b),
            Panel::Usage => usage(&mut pen, b),
            Panel::Sound => sound(&mut pen, b),
            Panel::Earth => {}
        }
    }
}

// ---- 계기

fn waiting(pen: &mut Pen) {
    pen.line(vec![Span::styled("읽는 중", DIM)]);
}

fn cpu(pen: &mut Pen, b: &Board) {
    let Some(s) = &b.sys else { return waiting(pen) };
    pen.gauge(s.cpu, CYAN, &format!("{:.0}%", s.cpu));
    let top = s.apps.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu));
    pen.graph(&b.history.cpu, 100.0, CYAN, 1);
    let name = top.map_or(String::new(), |a| format!("{} {:.0}%", a.name, a.cpu));
    pen.ends(&name, &format!("프로세스 {}개", s.process_count));
}

fn memory(pen: &mut Pen, b: &Board) {
    let Some(s) = &b.sys else { return waiting(pen) };
    let used = percent(s.mem_used, s.mem_total);
    pen.gauge(used, VIOLET, &format!("{used:.0}%"));
    pen.graph(&b.history.memory, 100.0, VIOLET, 1);
    let name = s
        .apps
        .iter()
        .max_by_key(|a| a.mem)
        .map_or(String::new(), |a| format!("{} {}", a.name, bytes(a.mem)));
    pen.ends(&name, &format!("{} / {}", bytes(s.mem_used), bytes(s.mem_total)));
}

fn gpu(pen: &mut Pen, b: &Board) {
    let Some(s) = &b.sys else { return waiting(pen) };
    let Some(g) = &s.gpu else {
        return pen.line(vec![Span::styled("그래픽 카드를 찾지 못했어요", DIM)]);
    };
    let usage = g.usage.unwrap_or(0.0);
    pen.gauge(usage, ORANGE, &format!("{usage:.0}%"));
    pen.graph(&b.history.gpu, 100.0, ORANGE, 1);
    let mut heat = Vec::new();
    heat.extend(g.celsius.map(|c| format!("{c}°C")));
    heat.extend(g.watts.map(|w| format!("{w}W")));
    pen.ends(&heat.join("  "), &format!("{} / {}", bytes(g.mem_used), bytes(g.mem_total)));
}

fn disk(pen: &mut Pen, b: &Board) {
    let Some(s) = &b.sys else { return waiting(pen) };
    let mut disks: Vec<_> = s.disks.iter().map(|d| (percent(d.used, d.total), d)).collect();
    disks.sort_by(|a, b| b.0.total_cmp(&a.0));
    let rows = pen.left().saturating_sub(1).max(1);
    for (used, d) in disks.into_iter().take(rows) {
        let color = match used {
            u if u >= 97.0 => RED,
            u if u >= 90.0 => AMBER,
            _ => GREEN,
        };
        let free = bytes(d.total.saturating_sub(d.used));
        pen.gauge_named(&d.mount, used, color, &format!("{used:.0}%  {free} 남음"));
    }
    let sum = |f: fn(&crate::feed::system::Disk) -> u64| bytes(s.disks.iter().map(f).sum());
    pen.ends(&format!("읽기 {}/s", sum(|d| d.read_ps)), &format!("쓰기 {}/s", sum(|d| d.write_ps)));
}

fn network(pen: &mut Pen, b: &Board) {
    let Some(s) = &b.sys else { return waiting(pen) };
    let (rx, tx) = s.net.as_ref().map_or((0, 0), |n| (n.rx_ps, n.tx_ps));
    pen.line(vec![
        Span::styled("↓ ", BLUE),
        Span::styled(format!("{:<12}", format!("{}/s", bytes(rx))), bold_fg(TEXT)),
        Span::styled("↑ ", GREEN),
        Span::styled(format!("{}/s", bytes(tx)), bold_fg(TEXT)),
    ]);
    // 조용할 때 잡음이 크게 보이지 않도록 바닥을 둔다.
    let top = b.history.rx.iter().copied().fold(128.0 * 1024.0, f32::max);
    pen.graph(&b.history.rx, top, BLUE, 1);
    let ms = |v: Option<f32>| v.map_or("응답 없음".to_owned(), |v| format!("{v:.0}ms"));
    let ping = b.pings.map_or(String::new(), |p| {
        format!("인터넷 {} 공유기 {}", ms(p.internet), ms(p.gateway))
    });
    pen.ends(&ping, &b.sockets.map_or(String::new(), |n| format!("연결 {}", n.connections)));
}

fn security(pen: &mut Pen, b: &Board) {
    let Some(n) = &b.sockets else { return waiting(pen) };
    let number = |v: usize| Span::styled(v.to_string(), bold_fg(TEXT));
    pen.line(vec![
        Span::styled("열린 포트 ", DIM),
        number(n.open_ports),
        Span::styled(format!("개  (내부용 {}개)", n.local_ports), DIM),
    ]);
    pen.line(vec![
        Span::styled("외부 상대 ", DIM),
        number(n.remotes),
        Span::styled(format!("곳  프로세스 {}개", n.apps), DIM),
    ]);
    match &b.watch {
        None => {
            pen.line(vec![Span::styled("새 항목은 보안 모니터를 한 번", DIM)]);
            pen.line(vec![Span::styled("켜면 여기에도 나와요", DIM)]);
        }
        Some(w) => {
            let color = if w.flagged.is_empty() { GREEN } else { AMBER };
            pen.line(vec![
                Span::styled("새 항목 ", DIM),
                Span::styled(format!("{}건", w.fresh), bold_fg(color)),
                Span::styled(format!("  눈여겨볼 것 {}건", w.flagged.len()), DIM),
            ]);
            for name in &w.flagged {
                pen.line(vec![Span::styled("▲ ", AMBER), Span::styled(name.clone(), TEXT)]);
            }
        }
    }
}

fn server(pen: &mut Pen, b: &Board) {
    if let Some(e) = &b.servers_error {
        return pen.line(vec![Span::styled(e.clone(), AMBER)]);
    }
    let lanes = &b.servers.lanes;
    if lanes.is_empty() {
        pen.line(vec![Span::styled("등록한 서버가 없어요", TEXT)]);
        pen.line(vec![Span::styled("서버 모니터의 servers.toml에", DIM)]);
        return pen.line(vec![Span::styled("주소를 적으면 나와요", DIM)]);
    }
    let good = lanes.iter().filter(|l| matches!(l.state(), State::Ok | State::Slow)).count();
    pen.ends(&format!("{good} / {} 응답 중", lanes.len()), "");
    let mut order: Vec<_> = lanes.iter().collect();
    // 문제가 있는 서버가 먼저 보이게 한다.
    order.sort_by_key(|l| match l.state() {
        State::Down => 0,
        State::Unstable => 1,
        State::Slow => 2,
        State::Waiting => 3,
        State::Ok => 4,
    });
    for lane in order {
        let color = match lane.state() {
            State::Ok => GREEN,
            State::Slow | State::Unstable => AMBER,
            State::Down => RED,
            State::Waiting => DIM,
        };
        let result = lane.history.back().map_or("확인 중".to_owned(), |c| match &c.outcome.error {
            Some(e) => e.clone(),
            None => format!("{:.0}ms", c.outcome.ms),
        });
        pen.row(color, &lane.target.name, &result);
    }
}

fn events(pen: &mut Pen, b: &Board) {
    if let Some(e) = &b.events_error {
        return pen.line(vec![Span::styled(format!("읽지 못했어요: {e}"), AMBER)]);
    }
    let counts = Kind::ALL.map(|kind| (kind, b.events.iter().filter(|e| e.kind == kind).count()));
    // 숫자가 중간에서 잘리면 틀린 값으로 읽히므로, 자리가 모자라면 0인 것과 가벼운 것부터 통째로 뺀다.
    let long = |list: &[(Kind, usize)]| list.iter().map(|(k, n)| width(&format!("{} {n}  ", k.name()))).sum::<usize>();
    let mut counts = counts.to_vec();
    let room = pen.area.width as usize + 2;
    if long(&counts) > room {
        counts.retain(|c| c.1 > 0);
    }
    while long(&counts) > room {
        counts.pop();
    }
    let mut spans = Vec::new();
    for (kind, n) in counts {
        let color = if n == 0 { DIM } else { kind_color(kind) };
        let gap = if spans.is_empty() { "" } else { "  " };
        spans.push(Span::styled(format!("{gap}{} ", kind.name()), DIM));
        spans.push(Span::styled(n.to_string(), bold_fg(color)));
    }
    pen.line(spans);
    if !b.events_ready && b.events.is_empty() {
        return waiting(pen);
    }
    if b.events.is_empty() {
        return pen.line(vec![Span::styled("하루 동안 문제가 없었어요", GREEN)]);
    }
    // 심한 것부터, 같으면 최근 것부터. 같은 이름은 한 번만.
    let mut list: Vec<_> = b.events.iter().collect();
    list.sort_by_key(|e| (std::cmp::Reverse(e.kind), std::cmp::Reverse(e.time)));
    let mut seen: Vec<String> = Vec::new();
    for e in list {
        if pen.left() == 0 {
            return;
        }
        let name = e.name();
        if !seen.contains(&name) {
            pen.row(kind_color(e.kind), &name, &short(eventlog::now() - e.time));
            seen.push(name);
        }
    }
}

fn claude(pen: &mut Pen, b: &Board) {
    let Some(list) = &b.sessions else { return waiting(pen) };
    let count = |s| list.iter().filter(|x| x.status == s).count();
    let (busy, asking) = (count(Status::Busy), count(Status::Waiting));
    pen.line(vec![
        Span::styled("작업 ", DIM),
        Span::styled(busy.to_string(), bold_fg(if busy > 0 { GREEN } else { DIM })),
        Span::styled("  답 기다림 ", DIM),
        Span::styled(asking.to_string(), bold_fg(if asking > 0 { AMBER } else { DIM })),
        Span::styled(format!("  쉼 {}", count(Status::Idle)), DIM),
    ]);
    for s in list.iter().filter(|s| s.status != Status::Idle) {
        let name = s.project.as_deref().unwrap_or("프로젝트 밖");
        let name = name.strip_prefix("arba-").unwrap_or(name);
        let name = name.strip_suffix("-monitor-tui").or(name.strip_suffix("-tui")).unwrap_or(name);
        let what = match (&s.act, &s.step) {
            (Some(a), _) => a.text.clone(),
            (None, Some(step)) if !step.text.is_empty() => step.text.clone(),
            _ => "생각하는 중".into(),
        };
        let mins = SystemTime::now().duration_since(s.since).map_or(0, |d| d.as_secs() / 60);
        let color = if s.status == Status::Busy { GREEN } else { AMBER };
        pen.pair(color, name, &if mins > 0 { format!("{mins}분째 {what}") } else { what });
    }
}

fn repos(pen: &mut Pen, b: &Board) {
    let Some(r) = &b.repos else { return waiting(pen) };
    pen.line(vec![
        Span::styled("저장소 ", DIM),
        Span::styled(r.total.to_string(), bold_fg(TEXT)),
        Span::styled("  오늘 커밋 ", DIM),
        Span::styled(r.today.to_string(), bold_fg(GREEN)),
        Span::styled(format!("  안 올림 {}", r.ahead), DIM),
    ]);
    if r.failed > 0 {
        pen.line(vec![Span::styled(format!("읽지 못한 저장소 {}개", r.failed), AMBER)]);
    }
    if r.dirty.is_empty() {
        pen.line(vec![Span::styled("커밋하지 않은 변경이 없어요", GREEN)]);
    }
    for (name, n) in &r.dirty {
        let color = if r.conflicts.contains(name) { RED } else { AMBER };
        pen.row(color, name, &format!("변경 {n}개"));
    }
}

fn usage(pen: &mut Pen, b: &Board) {
    let Some(u) = &b.usage else { return waiting(pen) };
    let sum: u32 = u.apps.iter().map(|a| a.1).sum();
    let what = if u.recorded { "오늘" } else { "켠 뒤" };
    pen.ends(u.now.as_deref().unwrap_or("자리 비움"), &format!("{what} {}", long(sum.into())));
    let most = u.apps.first().map_or(1, |a| a.1.max(1));
    for (name, secs) in &u.apps {
        let part = *secs as f32 / most as f32 * 100.0;
        pen.gauge_named(name, part, BLUE, &long((*secs).into()));
    }
}

fn sound(pen: &mut Pen, b: &Board) {
    let Some(o) = &b.sound else { return waiting(pen) };
    let Some(device) = &o.device else {
        return pen.line(vec![Span::styled("소리 장치가 없어요", DIM)]);
    };
    let volume = if o.muted { "음소거".to_owned() } else { format!("볼륨 {:.0}", o.volume * 100.0) };
    pen.ends(device, &volume);
    pen.graph(&b.history.sound, 1.0, GREEN, 1);
    let mut on: Vec<_> = o.apps.iter().filter(|a| a.peak > 0.001).collect();
    on.sort_by(|a, b| b.peak.total_cmp(&a.peak));
    let names: Vec<&str> = on.iter().map(|a| a.name.as_str()).collect();
    pen.ends(&if names.is_empty() { "조용해요".to_owned() } else { names.join(", ") }, "");
}

// ---- 그리기 도구

/// 위에서부터 한 줄씩 쓴다. 자리가 없으면 아무것도 하지 않는다.
struct Pen<'a> {
    area: Rect,
    y: u16,
    buf: &'a mut Buffer,
}

impl<'a> Pen<'a> {
    fn new(area: Rect, buf: &'a mut Buffer) -> Self {
        Self { area: area.intersection(buf.area), y: 0, buf }
    }

    fn left(&self) -> usize {
        self.area.height.saturating_sub(self.y) as usize
    }

    fn skip(&mut self) {
        self.y += 1;
    }

    fn next(&mut self) -> Option<Rect> {
        let row = Rect { y: self.area.y + self.y, height: 1, ..self.area };
        let free = self.left() > 0;
        self.y += 1;
        free.then_some(row)
    }

    /// 넘치는 글은 말줄임표로 자른다.
    fn line(&mut self, spans: Vec<Span>) {
        let Some(row) = self.next() else { return };
        let mut x = row.x;
        for s in spans {
            let room = (row.right() - x) as usize;
            let text = clip(&s.content, room);
            let cut = text.len() != s.content.len();
            self.buf.set_string(x, row.y, &text, s.style);
            for col in x..x + width(&text) as u16 {
                // 지나가던 별이 글자 뒤에 깔리면 읽기 어렵다.
                let cell = &mut self.buf[(col, row.y)];
                if matches!(cell.bg, Color::Rgb(r, g, b) if r as u16 + g as u16 + b as u16 > 200) {
                    cell.bg = PANEL;
                }
            }
            x += width(&text) as u16;
            if cut || x >= row.right() {
                return;
            }
        }
    }

    /// 왼쪽 글과 오른쪽 글. 좁으면 왼쪽을 줄인다.
    fn ends(&mut self, left: &str, right: &str) {
        let Some(row) = self.next() else { return };
        put_ends(self.buf, row, (left, TEXT), (right, DIM));
    }

    fn row(&mut self, color: Color, name: &str, value: &str) {
        let Some(row) = self.next() else { return };
        self.buf.set_string(row.x, row.y, "● ", color);
        let rest = Rect { x: row.x + 2, width: row.width - 2, ..row };
        put_ends(self.buf, rest, (name, TEXT), (value, DIM));
    }

    /// 이름 뒤에 설명을 이어 쓴다. 이름은 절반까지만 쓴다.
    fn pair(&mut self, color: Color, name: &str, what: &str) {
        let name = clip(name, self.area.width as usize / 2);
        self.line(vec![
            Span::styled("● ", color),
            Span::styled(format!("{name} "), TEXT),
            Span::styled(what.to_owned(), DIM),
        ]);
    }

    fn gauge(&mut self, value: f32, color: Color, label: &str) {
        let Some(row) = self.next() else { return };
        let color = if value >= 90.0 { RED } else { color };
        self.buf.set_string(row.x, row.y, format!("{label:<5}"), bold_fg(color));
        bar(self.buf, Rect { x: row.x + 5, width: row.width - 5, ..row }, value / 100.0, color);
    }

    fn gauge_named(&mut self, name: &str, value: f32, color: Color, label: &str) {
        let Some(row) = self.next() else { return };
        // 이름과 막대의 자리를 줄마다 맞춘다.
        let (first, last) = if name.len() <= 3 { (3, 18) } else { (row.width / 2 - 2, 11) };
        self.buf.set_string(row.x, row.y, clip(name, first as usize), TEXT);
        let label = clip(label, last as usize);
        self.buf.set_string(row.right() - width(&label) as u16, row.y, &label, DIM);
        let room = row.width.saturating_sub(first + last + 2);
        bar(self.buf, Rect { x: row.x + first + 1, width: room, ..row }, value / 100.0, color);
    }

    /// 아래에 `keep`줄을 남기고 나머지를 그래프로 채운다. 오른쪽이 지금이다.
    fn graph(&mut self, values: &VecDeque<f32>, top: f32, color: Color, keep: usize) {
        const STEPS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let rows = self.left().saturating_sub(keep);
        let c = rgb(color);
        for (x, v) in (0..self.area.width).rev().zip(values.iter().rev()) {
            // 값이 0이어도 바닥 선은 보이게 한다.
            let filled = ((v / top).clamp(0.0, 1.0) * rows as f32 * 8.0).round().max(1.0) as usize;
            for r in 0..rows {
                let part = filled.saturating_sub((rows - 1 - r) * 8).min(8);
                let shade = 0.45 + 0.5 * (rows - r) as f32 / rows as f32;
                let fg = c.map(|v| (v * shade) as u8);
                self.buf[(self.area.x + x, self.area.y + self.y + r as u16)]
                    .set_char(STEPS[part])
                    .set_fg(Color::Rgb(fg[0], fg[1], fg[2]));
            }
        }
        self.y += rows as u16;
    }
}

fn put_ends(buf: &mut Buffer, row: Rect, left: (&str, Color), right: (&str, Color)) {
    let end = clip(right.0, row.width as usize);
    let used = width(&end);
    buf.set_string(row.right() - used as u16, row.y, &end, right.1);
    let room = (row.width as usize).saturating_sub(used + usize::from(used > 0));
    buf.set_string(row.x, row.y, clip(left.0, room), left.1);
}

fn bar(buf: &mut Buffer, area: Rect, part: f32, color: Color) {
    const STEPS: [char; 8] = ['█', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let filled = (part.clamp(0.0, 1.0) * f32::from(area.width) * 8.0).round() as u16;
    for x in 0..area.width {
        let cell = &mut buf[(area.x + x, area.y)];
        cell.set_bg(TRACK).set_fg(color);
        match filled.saturating_sub(x * 8) {
            0 => cell.set_char(' '),
            n if n >= 8 => cell.set_char('█'),
            n => cell.set_char(STEPS[n as usize]),
        };
    }
}

fn bold_fg(color: Color) -> Style {
    Style::new().fg(color).add_modifier(Modifier::BOLD)
}

fn level_color(level: Level) -> Color {
    match level {
        Level::Ok => GREEN,
        Level::Info => BLUE,
        Level::Warn => AMBER,
        Level::Alert => RED,
    }
}

fn kind_color(kind: Kind) -> Color {
    match kind {
        Kind::Critical => RED,
        Kind::Crash => ORANGE,
        Kind::Error => AMBER,
        Kind::Warning => BLUE,
    }
}

fn rgb(color: Color) -> Rgb {
    match color {
        Color::Rgb(r, g, b) => [r.into(), g.into(), b.into()],
        _ => [0.0; 3],
    }
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 999.5 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 || v >= 99.95 { format!("{v:.0}{}", UNITS[unit]) } else { format!("{v:.1}{}", UNITS[unit]) }
}

/// 걸린 시간. 예: 2일 3시간, 5분
fn long(secs: u64) -> String {
    match (secs / 86_400, secs / 3600 % 24, secs / 60 % 60) {
        (0, 0, 0) => format!("{secs}초"),
        (0, 0, m) => format!("{m}분"),
        (0, h, m) => format!("{h}시간 {m}분"),
        (d, h, _) => format!("{d}일 {h}시간"),
    }
}

fn short(secs: i64) -> String {
    match secs {
        ..60 => "방금".into(),
        60..3600 => format!("{}분 전", secs / 60),
        3600..86_400 => format!("{}시간 전", secs / 3600),
        _ => format!("{}일 전", secs / 86_400),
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
        used += width(c.encode_utf8(&mut [0; 4]));
        if used > room {
            break;
        }
        out.push(c);
    }
    if room > 0 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::tests::sample;
    use ratatui::{Terminal, backend::TestBackend};

    fn draw(view: &mut View, board: &Board, w: u16, h: u16) -> Buffer {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f, board)).unwrap();
        t.backend().buffer().clone()
    }

    fn text(b: &Buffer) -> String {
        let mut out = String::new();
        for y in 0..b.area.height {
            let mut skip = 0;
            for x in 0..b.area.width {
                let s = b[(x, y)].symbol();
                if skip == 0 {
                    out.push_str(s);
                    skip = width(s).max(1);
                }
                skip -= 1;
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn every_size_draws() {
        let mut view = View::new();
        for board in [sample(false), sample(true)] {
            for w in [1, 40, 80, 100, 119, 120, 150, 240] {
                for h in [1, 10, 24, 25, 30, 44, 70] {
                    draw(&mut view, &board, w, h);
                }
            }
        }
    }

    #[test]
    fn shows_all_instruments_and_the_status() {
        let mut view = View::new();
        for (w, h) in [(80, 24), (100, 30), (150, 44)] {
            let s = text(&draw(&mut view, &sample(false), w, h));
            for p in Panel::GRID {
                assert!(s.contains(&format!(" {} ", p.name())), "{w}x{h} {}", p.name());
            }
            assert!(s.contains("모두 정상"), "{s}");
        }
        let s = text(&draw(&mut view, &sample(true), 150, 44));
        assert!(s.contains("● 경고") && s.contains("인터넷이 답하지 않아요"), "{s}");
    }

    #[test]
    fn event_counts_are_never_cut() {
        let mut b = sample(true);
        let one = b.events[0].clone();
        b.events = vec![one; 1234];
        for kind in Kind::ALL {
            b.events.iter_mut().for_each(|e| e.kind = kind);
            for w in 9..40 {
                let mut buf = Buffer::empty(Rect::new(0, 0, w, 1));
                events(&mut Pen::new(buf.area, &mut buf), &b);
                let t = text(&buf);
                assert!(!t.contains('…') && t.contains("1234"), "{w}: {t}");
            }
        }
    }

    #[test]
    fn arrows_reach_every_instrument() {
        let mut view = View::new();
        view.step(0, -1);
        assert_eq!(view.picked, Panel::Earth);
        view.step(0, 1);
        assert_eq!(view.picked, Panel::Cpu);
        view.step(0, 1);
        assert_eq!(view.picked, Panel::Network);
        view.step(-1, 0);
        assert_eq!(view.picked, Panel::Disk);
        for _ in 0..5 {
            view.step(0, 1);
        }
        assert_eq!(view.picked, Panel::Sound);
        view.step(1, 0);
        assert_eq!(view.picked, Panel::Cpu);
    }

    #[test]
    fn small_words() {
        assert_eq!([bytes(999), bytes(1536), bytes(200 << 30)], ["999B", "1.5KB", "200GB"]);
        assert_eq!([long(59), long(3700), long(180_000)], ["59초", "1시간 1분", "2일 2시간"]);
        assert_eq!([clip("한글이름", 5), clip("abc", 3), clip("abc", 0)], ["한글…", "abc", ""]);
    }

    /// 화면을 색까지 파일로 남긴다. `ARBA_DUMP=폴더 cargo test dump -- --ignored`
    #[test]
    #[ignore]
    fn dump() {
        let dir = std::path::PathBuf::from(std::env::var("ARBA_DUMP").unwrap());
        for (name, bad, w, h) in [("calm", false, 150, 44), ("bad", true, 150, 44), ("small", true, 80, 24)] {
            let board = sample(bad);
            let mut view = View::new();
            for _ in 0..100 {
                view.advance(0.05, &board);
            }
            let b = draw(&mut view, &board, w, h);
            let mut out = String::new();
            for y in 0..h {
                let mut skip = 0;
                for x in 0..w {
                    let c = &b[(x, y)];
                    if skip == 0 {
                        let (f, g) = (rgb(c.fg), rgb(c.bg));
                        out += &format!(
                            "\x1b[38;2;{};{};{};48;2;{};{};{}m{}",
                            f[0], f[1], f[2], g[0], g[1], g[2], c.symbol()
                        );
                        skip = width(c.symbol()).max(1);
                    }
                    skip -= 1;
                }
                out += "\x1b[0m\n";
            }
            std::fs::write(dir.join(format!("{name}.ans")), out).unwrap();
        }
    }
}
