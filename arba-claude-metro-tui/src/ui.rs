//! 화면: 왼쪽 노선도, 오른쪽 열차 안내판, 아래 고른 열차의 노선.

use std::time::{Duration, SystemTime};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::Line,
};

use crate::{
    brief::Mark,
    map::{self, Canvas, HUBS, Hub, Rgb, Size, along, color, mix},
    sessions::{Session, Status, Stop},
    trains::{Train, Yard},
};

/// 자동으로 고를 때 다음 열차로 넘어가는 간격(초).
const TOUR: f32 = 10.0;
/// 끝난 뒤 "방금 도착"으로 보여주는 시간.
const FRESH: Duration = Duration::from_secs(120);

struct Theme {
    paper: Rgb,
    panel: Rgb,
    pick: Rgb,
    water: Rgb,
    /// 역 표시의 테두리와 속
    ring: (Rgb, Rgb),
    ink: Rgb,
    soft: Rgb,
}

const DAY: Theme = Theme {
    paper: [0xf7, 0xf5, 0xee],
    panel: [0xff, 0xff, 0xff],
    pick: [0xe4, 0xec, 0xf7],
    water: [0xcf, 0xe6, 0xf3],
    ring: ([0x22, 0x26, 0x2e], WHITE),
    ink: [0x22, 0x26, 0x2e],
    soft: [0x6b, 0x72, 0x7e],
};
const NIGHT: Theme = Theme {
    paper: [0x14, 0x18, 0x22],
    panel: [0x0e, 0x11, 0x19],
    pick: [0x25, 0x2f, 0x45],
    water: [0x1c, 0x2f, 0x45],
    ring: ([0xe8, 0xea, 0xf0], [0x14, 0x18, 0x22]),
    ink: [0xe8, 0xea, 0xf0],
    soft: [0x93, 0x9c, 0xad],
};

const RED: Rgb = [0xd9, 0x2d, 0x2d];
const GREEN: Rgb = [0x1f, 0x93, 0x45];
const WHITE: Rgb = [255, 255, 255];

/// 흰 글자가 읽히는 색만 쓴다.
const COLORS: [Rgb; 12] = [
    [0xc6, 0x28, 0x4b], [0x1f, 0x6f, 0xc4], [0x1d, 0x85, 0x4a], [0xb8, 0x56, 0x0a],
    [0x7a, 0x3f, 0xb0], [0x0d, 0x80, 0x88], [0xc2, 0x35, 0x8f], [0x5a, 0x6b, 0x1c],
    [0x4a, 0x50, 0xb8], [0x96, 0x52, 0x34], [0x33, 0x6b, 0x82], [0x8d, 0x2f, 0x2f],
];

pub struct View {
    pub yard: Yard,
    pub running: bool,
    pub night: bool,
    /// 고른 열차의 pid. 없으면 일하는 열차를 돌아가며 보여준다.
    picked: Option<u32>,
    clock: f32,
    ready: bool,
    size: Size,
    base: Option<(Size, bool, Canvas)>,
}

impl View {
    pub fn new() -> Self {
        Self {
            yard: Yard::default(),
            running: true,
            night: false,
            picked: None,
            clock: 0.0,
            ready: false,
            size: Size { w: 100, h: 30 },
            base: None,
        }
    }

    pub fn update(&mut self, sessions: Vec<Session>) {
        self.yard.update(sessions);
        self.ready = true;
        if self.picked.is_some_and(|p| self.yard.trains.iter().all(|t| t.session.pid != p)) {
            self.picked = None;
        }
    }

    pub fn tick(&mut self, secs: f32) {
        self.clock += secs;
        // 잠자기에서 깨어나도 열차가 순간 이동하지 않게 한다.
        self.yard.advance(self.size, secs.min(0.25));
    }

    /// 안내판 순서: 답을 기다리는 열차, 달리는 열차, 쉬는 열차.
    fn board(&self) -> Vec<&Train> {
        let mut list: Vec<&Train> = self.yard.trains.iter().collect();
        list.sort_by_key(|t| {
            let rank = match t.session.status {
                Status::Waiting => 0,
                Status::Busy => 1,
                Status::Idle => 2,
            };
            (rank, t.number)
        });
        list
    }

    fn selected(&self) -> Option<&Train> {
        let board = self.board();
        if let Some(pid) = self.picked {
            return board.into_iter().find(|t| t.session.pid == pid);
        }
        let live = board.iter().filter(|t| t.session.status != Status::Idle).count();
        let n = if live > 0 { live } else { board.len() };
        (n > 0).then(|| board[(self.clock / TOUR) as usize % n])
    }

    pub fn step(&mut self, by: isize) {
        let order: Vec<u32> = self.board().iter().map(|t| t.session.pid).collect();
        let Some(pid) = self.selected().map(|t| t.session.pid) else { return };
        let i = order.iter().position(|p| *p == pid).unwrap_or(0);
        self.picked = Some(order[(i as isize + by).rem_euclid(order.len() as isize) as usize]);
    }

    pub fn auto(&mut self) {
        self.picked = None;
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        let th = if self.night { &NIGHT } else { &DAY };
        let buf = f.buffer_mut();
        buf.set_style(area, Style::new().fg(color(th.ink)).bg(color(th.panel)));
        if area.width < 60 || area.height < 16 {
            put(buf, area, 0, 0, "창을 60x16보다 크게 키워 주세요", Style::new());
            return;
        }
        let strip = if area.height >= 28 { 8 } else { 0 };
        let [head, body, low, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(strip),
            Constraint::Length(1),
        ])
        .areas(area);
        // 좁은 창에서는 글로 읽을 수 있는 안내판만 남긴다.
        let side = if area.width >= 100 { (area.width / 3).clamp(38, 56) } else { area.width };
        let [left, right] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(side)]).areas(body);
        self.header(head, buf);
        if left.width > 0 {
            self.map(left, buf, th);
        }
        self.list(right, buf, th);
        if strip > 0 {
            self.strip(low, buf, th);
        }
        let pick = if self.picked.is_some() { "a 자동으로 돌아가며 보기" } else { "자동으로 돌아가며 보는 중" };
        let keys = format!(" ↑↓ 열차 고르기   {pick}   t 낮/밤   space 멈춤   q 끝내기");
        put(buf, foot, 0, 0, &keys, Style::new().fg(color(th.soft)));
    }

    fn header(&self, area: Rect, buf: &mut Buffer) {
        let bar = Style::new().fg(color(WHITE)).bg(color(map::LINES[0].0));
        buf.set_style(area, bar);
        put(buf, area, 1, 0, "ARBA METRO  Claude 작업 노선도", bar.add_modifier(Modifier::BOLD));
        let count = |s| self.yard.trains.iter().filter(|t| t.session.status == s).count();
        let stopped = if self.running { "" } else { "멈춤 · " };
        let text = format!(
            "{stopped}운행 {} · 응답 필요 {} · 차량기지 {}   {} ",
            count(Status::Busy),
            count(Status::Waiting),
            count(Status::Idle),
            chrono::Local::now().format("%H:%M:%S")
        );
        right(buf, area, 0, &text, bar);
    }

    fn map(&mut self, area: Rect, buf: &mut Buffer, th: &Theme) {
        let size = Size { w: area.width, h: area.height };
        self.size = size;
        if self.base.as_ref().is_none_or(|(s, n, _)| (*s, *n) != (size, self.night)) {
            self.base = Some((size, self.night, map::draw_base(size, th.paper, th.water, th.ring)));
        }
        let Some((_, _, base)) = &self.base else { return };
        let mut canvas = base.clone();
        let chosen = self.selected().map(|t| t.session.pid);
        let mut heads = Vec::new();
        for t in &self.yard.trains {
            let Some((line, at)) = t.on_track(size) else { continue };
            // 뒤 칸부터 그려 앞 칸이 위에 오게 한다.
            for car in (0..3).rev() {
                let front = (at - car as f32 * 4.0).max(0.0);
                let back = (front - 2.6).max(0.0);
                let (a, b) = (along(&line, back), along(&line, front));
                canvas.path(&[a, b], 2.1, th.paper);
                canvas.path(&[a, b], 1.4, train_color(t));
            }
            heads.push((t, along(&line, at)));
        }
        canvas.blit(area, buf);

        for (hub, name, ..) in HUBS {
            let (x, y) = size.cell(hub);
            let style = Style::new()
                .fg(color(th.ink))
                .bg(color(th.paper))
                .add_modifier(Modifier::BOLD);
            let label = format!(" {name} ");
            centered(buf, area, x, y.saturating_sub(2), &label, style);
            self.platform(hub, (x, y + 2), area, buf, th, chosen);
        }
        // 달리는 열차의 번호는 역 이름보다 위에 보여야 한다.
        for (t, p) in heads {
            let (x, y) = (p.0 as u16, (p.1 / 2.0) as u16);
            centered(buf, area, x, y, &badge(t), self.badge_style(t, chosen));
        }
    }

    /// 역에 서 있는 열차들의 번호.
    fn platform(
        &self,
        hub: Hub,
        (x, y): (u16, u16),
        area: Rect,
        buf: &mut Buffer,
        th: &Theme,
        chosen: Option<u32>,
    ) {
        let here: Vec<&Train> =
            self.yard.trains.iter().filter(|t| !t.moving() && t.at == hub).collect();
        // 차량기지에는 쉬는 열차가 몰린다.
        let per_row = if hub == Hub::Depot { 5 } else { 4 };
        let rows = usize::from(area.height.saturating_sub(y)).min(3);
        let show = if here.len() > per_row * rows { (per_row * rows).saturating_sub(1) } else { here.len() };
        for (row, group) in here[..show].chunks(per_row).enumerate() {
            let width = group.len() * 4 - 1;
            let left = (usize::from(x) + 1).saturating_sub(width.div_ceil(2));
            for (i, t) in group.iter().enumerate() {
                let at = left + i * 4;
                put(buf, area, at as u16, y + row as u16, &badge(t), self.badge_style(t, chosen));
            }
        }
        if show < here.len() && rows > 0 {
            let style = Style::new().fg(color(th.ink)).bg(color(th.paper));
            let more = format!("+{}", here.len() - show);
            put(buf, area, x + 6, y + rows as u16 - 1, &more, style);
        }
    }

    fn badge_style(&self, t: &Train, chosen: Option<u32>) -> Style {
        let blink = self.clock.fract() < 0.5;
        let style = match t.session.status {
            Status::Waiting if blink => Style::new().fg(color(RED)).bg(color(WHITE)),
            Status::Waiting => Style::new().fg(color(WHITE)).bg(color(RED)),
            _ => Style::new().fg(color(WHITE)).bg(color(train_color(t))),
        };
        let style = style.add_modifier(Modifier::BOLD);
        if chosen == Some(t.session.pid) { style.add_modifier(Modifier::UNDERLINED) } else { style }
    }

    fn list(&self, area: Rect, buf: &mut Buffer, th: &Theme) {
        let board = self.board();
        let title = Style::new().fg(color(th.ink)).add_modifier(Modifier::BOLD);
        put(buf, area, 1, 0, "열차 안내", title);
        if board.is_empty() {
            let text = if self.ready { "실행 중인 Claude 세션이 없습니다" } else { "기록을 읽는 중" };
            put(buf, area, 1, 2, text, Style::new().fg(color(th.soft)));
            return;
        }
        let chosen = self.selected().map(|t| t.session.pid);
        let room = area.height.saturating_sub(1);
        let pick = board.iter().position(|t| Some(t.session.pid) == chosen).unwrap_or(0);
        // 모두 들어가면 두 줄씩, 아니면 쉬는 열차는 한 줄로 줄인다.
        let idle = |t: &Train| t.session.status == Status::Idle;
        let roomy = board.len() * 3 <= usize::from(room);
        let height = |t: &Train| if roomy { 3 } else if idle(t) { 1 } else { 2 };
        let mut first = 0;
        while board[first..=pick].iter().map(|t| height(t)).sum::<u16>() > room && first < pick {
            first += 1;
        }
        let mut y = 1;
        let mut shown = first;
        for t in &board[first..] {
            let h = height(t);
            if y + h.min(2) > area.height {
                break;
            }
            let row = Rect { y: area.y + y, height: h.min(2), ..area };
            if chosen == Some(t.session.pid) {
                buf.set_style(row, Style::new().bg(color(th.pick)));
            }
            self.train_row(t, row, buf, th, chosen);
            y += h;
            shown += 1;
        }
        if first > 0 || shown < board.len() {
            let text = format!("{}~{} / {} ", first + 1, shown, board.len());
            right(buf, area, 0, &text, Style::new().fg(color(th.soft)));
        }
    }

    fn train_row(&self, t: &Train, row: Rect, buf: &mut Buffer, th: &Theme, chosen: Option<u32>) {
        let s = &t.session;
        let (hub, what, at) = s.now();
        let soft = Style::new().fg(color(th.soft));
        put(buf, row, 1, 0, &badge(t), self.badge_style(t, chosen));
        let fresh = s.status == Status::Idle && age(s.since) < FRESH;
        let (state, tone) = match s.status {
            Status::Waiting => ("응답 필요".to_owned(), RED),
            Status::Idle if fresh => ("방금 도착".to_owned(), GREEN),
            Status::Idle => ("쉬는 중".to_owned(), th.soft),
            Status::Busy => (hub.name().to_owned(), th.ink),
        };
        let state = format!("{state} {} ", span(age(at)));
        let used = right(buf, row, 0, &state, Style::new().fg(color(tone)));
        let name = Style::new().fg(color(th.ink)).add_modifier(Modifier::BOLD);
        let room = row.width.saturating_sub(used + 6);
        put_max(buf, row, 5, 0, &s.project, room, name);
        if row.height < 2 {
            return;
        }
        let mut tail = String::new();
        if s.subagents > 0 {
            tail += &format!("보조 {}  ", s.subagents);
        }
        if !s.steps.is_empty() {
            let done = s.steps.iter().filter(|(m, _)| *m == Mark::Done).count();
            tail += &format!("{done}/{} ", s.steps.len());
        }
        let used = if tail.is_empty() { 0 } else { right(buf, row, 1, &tail, soft) };
        let last = s.stops.last().filter(|p| p.left.is_some()).map(|p| p.text.as_str());
        let text = match (s.status, last) {
            (Status::Idle, Some(last)) => format!("마지막: {last}"),
            (Status::Busy, Some(last)) if hub == Hub::Think => format!("생각 중, 방금 {last}"),
            _ => what.to_owned(),
        };
        put_max(buf, row, 5, 1, &text, row.width.saturating_sub(used + 6), soft);
    }

    /// 고른 열차가 지나온 역, 지금 역, 진행 목록의 남은 단계.
    fn strip(&self, area: Rect, buf: &mut Buffer, th: &Theme) {
        buf.set_style(area, Style::new().bg(color(th.panel)));
        let Some(t) = self.selected() else { return };
        let s = &t.session;
        let line = train_color(t);
        let soft = Style::new().fg(color(th.soft));
        let bold = Style::new().fg(color(th.ink)).add_modifier(Modifier::BOLD);
        put(buf, area, 1, 0, &badge(t), self.badge_style(t, None));
        let mut x = 5 + put(buf, area, 5, 0, &s.project, bold);
        if let Some(i) = s.steps.iter().position(|(m, _)| *m == Mark::Now) {
            let text = format!("  {}단계 {}", i + 1, s.steps[i].1);
            x += put(buf, area, x, 0, &text, soft);
        }
        if x + 24 < area.width {
            right(buf, area, 0, &format!("시작한 지 {} ", span(age(s.started))), soft);
        }

        let slots = usize::from(area.width.saturating_sub(4) / 13).max(3);
        let ahead: Vec<&str> = s
            .steps
            .iter()
            .filter(|(m, _)| *m == Mark::Todo && s.status != Status::Idle)
            .map(|(_, text)| text.as_str())
            .take(slots / 3)
            .collect();
        let mut past = merge(&s.stops);
        let (hub, what, at) = s.now();
        // 아직 열려 있는 마지막 역은 "지금"으로 따로 그린다.
        if past.last().is_some_and(|p| p.open) {
            past.pop();
        }
        let from = past.len().saturating_sub(slots - 1 - ahead.len());
        let past = &past[from..];
        let cell = area.width.saturating_sub(4) / slots as u16;
        let mid = 4;
        let spot = |i: usize| 2 + cell * i as u16 + cell / 2;
        let here = past.len();
        let total = here + 1 + ahead.len();
        for x in spot(0)..=spot(total - 1) {
            let (mark, c) =
                if x <= spot(here) { ("━", line) } else { ("┄", mix(line, th.panel, 0.45)) };
            put(buf, area, x, mid, mark, Style::new().fg(color(c)));
        }
        let label = |buf: &mut Buffer, i: usize, top: &str, low: &str, a: Style, b: Style| {
            // 위아래로 번갈아 적어 칸의 두 배 너비를 쓴다.
            let y = if i.is_multiple_of(2) { mid - 2 } else { mid + 1 };
            // 양 끝에서는 가운데를 지킬 수 있는 너비까지만 써서 옆 글과 겹치지 않게 한다.
            let edge = spot(i).min(area.width.saturating_sub(spot(i) + 1)) * 2;
            let max = (cell * 2 - 2).min(edge);
            centered(buf, area, spot(i), y, &cut(top, max), a);
            centered(buf, area, spot(i), y + 1, &cut(low, max), b);
        };
        let ink = Style::new().fg(color(th.ink));
        for (i, p) in past.iter().enumerate() {
            put(buf, area, spot(i), mid, "●", Style::new().fg(color(line)));
            let times = if p.count > 1 { format!(" ×{}", p.count) } else { String::new() };
            let low = format!("{}{times} · {}", p.hub.name(), span(p.spent));
            label(buf, i, p.text, &low, ink, soft);
        }
        centered(buf, area, spot(here), mid, &badge(t), self.badge_style(t, None));
        let low = format!("{} · {}", hub.name(), span(age(at)));
        label(buf, here, what, &low, bold, soft);
        for (i, text) in ahead.iter().enumerate() {
            let i = here + 1 + i;
            put(buf, area, spot(i), mid, "○", Style::new().fg(color(line)));
            label(buf, i, text, "남은 단계", soft, soft);
        }
    }
}

struct Past<'a> {
    hub: Hub,
    text: &'a str,
    count: usize,
    spent: Duration,
    open: bool,
}

/// 같은 일을 이어서 한 역은 하나로 묶는다.
fn merge(stops: &[Stop]) -> Vec<Past<'_>> {
    let mut out: Vec<Past> = Vec::new();
    for s in stops {
        let spent = s.left.and_then(|l| l.duration_since(s.at).ok()).unwrap_or_default();
        let open = s.left.is_none();
        match out.last_mut() {
            Some(p) if p.text == s.text && p.hub == s.hub && !p.open && !open => {
                p.count += 1;
                p.spent += spent;
            }
            _ => out.push(Past { hub: s.hub, text: &s.text, count: 1, spent, open }),
        }
    }
    out
}

fn train_color(t: &Train) -> Rgb {
    let i = t.number - 1;
    // 색을 다 쓰면 한 번 더 어둡게 해서 같은 색 열차가 없게 한다.
    let c = mix(COLORS[i % COLORS.len()], [0; 3], if i < COLORS.len() { 0.0 } else { 0.4 });
    if t.session.status == Status::Idle { mix(c, [0x80, 0x84, 0x8c], 0.75) } else { c }
}

fn badge(t: &Train) -> String {
    format!("{:^3}", t.number)
}

fn age(at: SystemTime) -> Duration {
    at.elapsed().unwrap_or_default()
}

fn span(d: Duration) -> String {
    match d.as_secs() {
        s @ 0..60 => format!("{s}초"),
        s @ 60..3600 => format!("{}분", s / 60),
        s @ 3600..86400 => format!("{}시간", s / 3600),
        s => format!("{}일", s / 86400),
    }
}

fn width(s: &str) -> u16 {
    Line::raw(s).width() as u16
}

/// 너비에 맞게 자르고 잘렸으면 줄임표를 붙인다.
fn cut(s: &str, max: u16) -> String {
    if width(s) <= max {
        return s.to_owned();
    }
    let mut out = String::new();
    for c in s.chars() {
        out.push(c);
        if width(&out) + 1 > max {
            out.pop();
            break;
        }
    }
    out + "…"
}

/// 영역 안에 쓰고 쓴 너비를 돌려준다.
fn put(buf: &mut Buffer, area: Rect, x: u16, y: u16, s: &str, style: Style) -> u16 {
    put_max(buf, area, x, y, s, area.width.saturating_sub(x), style)
}

fn put_max(buf: &mut Buffer, area: Rect, x: u16, y: u16, s: &str, max: u16, style: Style) -> u16 {
    if x >= area.width || y >= area.height || max == 0 {
        return 0;
    }
    let s = cut(s, max.min(area.width - x));
    buf.set_string(area.x + x, area.y + y, &s, style);
    width(&s)
}

fn right(buf: &mut Buffer, area: Rect, y: u16, s: &str, style: Style) -> u16 {
    put(buf, area, area.width.saturating_sub(width(s)), y, s, style)
}

fn centered(buf: &mut Buffer, area: Rect, x: u16, y: u16, s: &str, style: Style) {
    let w = width(s);
    let left = (x + 1).saturating_sub(w.div_ceil(2)).min(area.width.saturating_sub(w));
    put(buf, area, left, y, s, style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(view: &mut View, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| view.draw(f)).unwrap();
        term.backend().to_string().replace(' ', "")
    }

    #[test]
    fn every_size_draws() {
        let mut view = View::new();
        screen(&mut view, 150, 43);
        let demo = crate::demo::spawn();
        for _ in 0..2 {
            view.update(demo.recv().unwrap());
            view.tick(0.2);
            for (w, h) in [(1, 1), (59, 15), (60, 16), (99, 28), (100, 28), (150, 43), (300, 90)] {
                screen(&mut view, w, h);
            }
        }
        let text = screen(&mut view, 150, 43);
        for want in ["차량기지", "응답필요", "남은단계", "demo-project-1", "보조2"] {
            assert!(text.contains(want), "{want}");
        }
    }

    #[test]
    fn picking_wraps_and_returns_to_auto() {
        let mut view = View::new();
        view.step(1);
        view.update(crate::demo::spawn().recv().unwrap());
        // 답을 기다리는 6번이 맨 앞이다.
        assert_eq!(view.selected().unwrap().number, 6);
        view.step(-1);
        assert_eq!(view.selected().unwrap().number, 7);
        view.auto();
        view.clock = TOUR * 1.5;
        assert_eq!(view.selected().unwrap().number, 1);
    }

    #[test]
    fn text_is_cut_by_width() {
        assert_eq!(cut("한글이름", 5), "한글…");
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(span(Duration::from_secs(61)), "1분");
    }
}
