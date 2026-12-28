//! 화면 배치와 그리기. 가운데에 용광로, 양옆에 GPU 정보를 둔다.

use std::collections::VecDeque;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, Sparkline},
};

use crate::{
    collect::{App, Host, Limit, Snapshot},
    furnace::{self, Charge, Furnace},
};

pub const MIN_WIDTH: u16 = 72;
pub const MIN_HEIGHT: u16 = 18;
const MIN_SIDE: u16 = 26;
const HISTORY: usize = 300;
/// 쇳물에 이름을 올릴 앱 수. 나머지는 "기타"로 묶는다.
const LAYERS: usize = 6;
/// 한도를 알 수 없을 때 쓰는 온도
const DEFAULT_LIMIT: u32 = 95;

const BG: Color =
    Color::Rgb(furnace::BACKGROUND[0], furnace::BACKGROUND[1], furnace::BACKGROUND[2]);
const LINE: Color = Color::Rgb(92, 58, 48);
const TEXT: Color = Color::Rgb(242, 228, 214);
const DIM: Color = Color::Rgb(176, 146, 130);
const TRACK: Color = Color::Rgb(48, 32, 32);
const TITLE: Color = Color::Rgb(255, 150, 60);
const POWER: Color = Color::Rgb(255, 170, 70);
const USAGE: Color = Color::Rgb(255, 214, 110);
const MEM: Color = Color::Rgb(255, 128, 88);
const STATE: Color = Color::Rgb(150, 196, 220);
const WARN: Color = Color::Rgb(255, 176, 64);
const HOT: Color = Color::Rgb(255, 84, 84);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Usage,
    Memory,
}

pub struct View {
    pub host: Host,
    pub now: Option<Snapshot>,
    pub sort: Sort,
    pub burning: bool,
    /// 수집이 멈췄을 때 보여줄 알림
    pub stopped: bool,
    furnace: Furnace,
    hottest: u32,
    celsius: History,
    watts: History,
    usage: History,
    mem: History,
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
    pub fn new(host: Host) -> Self {
        Self {
            host,
            now: None,
            sort: Sort::Usage,
            burning: true,
            stopped: false,
            furnace: Furnace::new(),
            hottest: 0,
            celsius: History::default(),
            watts: History::default(),
            usage: History::default(),
            mem: History::default(),
        }
    }

    pub fn update(&mut self, s: Snapshot) {
        // 그래프는 모두 천분율로 저장한다.
        let permille = |v: f32| (v.clamp(0.0, 1.0) * 1000.0) as u64;
        self.hottest = self.hottest.max(s.celsius.unwrap_or(0));
        self.celsius.push(permille(heat_share(&s)));
        self.watts.push(permille(power_share(&s)));
        self.usage.push(permille(s.usage / 100.0));
        self.mem.push(permille(share(s.mem_used, s.mem_total)));
        self.furnace.charge(charge(&s));
        self.now = Some(s);
    }

    pub fn step(&mut self) {
        self.furnace.step();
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
        // 셀은 세로가 두 배 길다. 용광로는 정사각형보다 조금 좁게 둔다.
        let mut center = (body.height * 9 / 5).min(body.width - MIN_SIDE * 2);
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
        self.furnace.render(middle, f.buffer_mut());

        let Some(now) = &self.now else {
            f.render_widget(Paragraph::new("정보를 모으는 중...").style(DIM), left);
            return;
        };
        let [heat, power, usage] = Layout::vertical([
            Constraint::Fill(3),
            Constraint::Fill(3),
            Constraint::Fill(4),
        ])
        .areas(left);
        let [mem, state, apps] = Layout::vertical([
            Constraint::Fill(3),
            Constraint::Length((right.height / 3).clamp(5, 8)),
            Constraint::Fill(4),
        ])
        .areas(right);
        self.heat_panel(f, heat, now);
        self.power_panel(f, power, now);
        self.usage_panel(f, usage, now);
        self.mem_panel(f, mem, now);
        state_panel(f, state, now);
        self.app_panel(f, apps, now);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let left = Line::from(vec![
            Span::styled(
                " ARBA GPU Monitor",
                Style::new().fg(TITLE).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("  {}", self.host.gpu), TEXT),
        ]);
        let right = if self.stopped {
            Line::from(Span::styled("수집이 멈췄습니다. 다시 실행해 주세요 ", HOT))
        } else {
            let driver = self.host.driver.as_ref();
            let text = driver.map_or(String::new(), |d| format!("드라이버 {d} "));
            Line::from(Span::styled(text, DIM))
        };
        let room = area.width as usize;
        let fits = left.width() + right.width() < room;
        f.render_widget(left, area);
        if fits || self.stopped {
            f.render_widget(right.alignment(Alignment::Right), area);
        }
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let keys = [
            ("q", "끝내기"),
            ("space", if self.burning { "불 멈춤" } else { "불 켜기" }),
            ("u", "사용률순"),
            ("m", "메모리순"),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), Style::new().fg(TITLE)));
            spans.push(Span::styled(format!("{what} "), DIM));
        }
        let line = Line::from(spans);
        // 자리가 남으면 용광로 읽는 법을 덧붙인다.
        let legend = "  불꽃=전력  쇳물=메모리  쇳물 색=온도  불티=사용률";
        let line = if line.width() + width(legend) <= area.width as usize {
            let mut spans = line.spans;
            spans.push(Span::styled(legend, DIM));
            Line::from(spans)
        } else {
            line
        };
        f.render_widget(line.alignment(Alignment::Center), area);
    }

    fn heat_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let color = furnace::metal(heat(now));
        let Some(c) = now.celsius else {
            return missing(f, area, "온도", color);
        };
        let inner = panel(f, area, "온도", &format!("최고 {}C", self.hottest), color);
        let mut rows = Rows::new(inner);
        rows.gauge(f, heat_share(now), &format!("{c}C"), color);
        if let Some(limit) = now.celsius_limit {
            rows.text(f, "느려지는 온도", &format!("{limit}C"));
        }
        chart(f, rows.rest(), &self.celsius, color);
    }

    fn power_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let Some(w) = now.watts else {
            return missing(f, area, "전력", POWER);
        };
        let share = power_share(now);
        let inner = panel(f, area, "전력", &format!("한도의 {:.0}%", share * 100.0), POWER);
        let mut rows = Rows::new(inner);
        rows.gauge(f, share, &format!("{w:.0}W"), POWER);
        if let Some(limit) = now.watts_limit {
            rows.text(f, "한도", &format!("{limit:.0}W"));
        }
        chart(f, rows.rest(), &self.watts, POWER);
    }

    fn usage_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let inner = panel(f, area, "사용률", "", USAGE);
        let mut rows = Rows::new(inner);
        rows.gauge(f, now.usage / 100.0, &format!("{:.0}%", now.usage), USAGE);
        let e = &now.engines;
        for (a, x, b, y) in [
            ("3D", e.graphics, "계산", e.compute),
            ("디코드", e.decode, "인코드", e.encode),
        ] {
            rows.text(f, &format!("{a} {x:.0}%"), &format!("{b} {y:.0}%"));
        }
        rows.text(f, &format!("복사 {:.0}%", e.copy), "");
        chart(f, rows.rest(), &self.usage, USAGE);
    }

    fn mem_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let used = share(now.mem_used, now.mem_total);
        let inner = panel(f, area, "비디오 메모리", "", MEM);
        let mut rows = Rows::new(inner);
        rows.gauge(f, used, &format!("{:.0}%", used * 100.0), MEM);
        rows.text(f, "전용", &ratio(now.mem_used, now.mem_total));
        rows.text(f, "공유(일반 메모리)", &bytes(now.mem_shared));
        chart(f, rows.rest(), &self.mem, MEM);
    }

    fn app_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let order = if self.sort == Sort::Usage { "사용률순" } else { "메모리순" };
        let inner = panel(f, area, "GPU를 쓰는 앱", order, TEXT);
        let mut rows = Rows::new(inner);
        if now.apps.is_empty() {
            rows.text(f, "없음", "");
        }
        for app in top(&now.apps, self.sort, inner.height as usize) {
            let name = match app.count {
                1 => app.name.clone(),
                n => format!("{} ({n})", app.name),
            };
            rows.text(f, &name, &format!("{:>4.1}% {:>7}", app.usage, bytes(app.mem)));
        }
    }
}

fn state_panel(f: &mut Frame, area: Rect, now: &Snapshot) {
    let inner = panel(f, area, "상태", "", STATE);
    let mut rows = Rows::new(inner);
    let unknown = || "정보 없음".to_owned();
    // 드라이버가 알려 준 최대보다 지금 값이 큰 때가 있어 큰 쪽을 최대로 본다.
    let clock = |c: Option<(u32, u32)>| {
        c.map_or_else(unknown, |(n, max)| format!("{n}/{} MHz", max.max(n)))
    };
    let limit = match now.limit {
        Some(Limit::None) => "제한 없음",
        Some(Limit::Idle) => "쉬는 중",
        Some(Limit::Power) => "전력 한도에 걸림",
        Some(Limit::Heat) => "뜨거워서 느려짐",
        Some(Limit::Other) => "설정에 따라 제한",
        None => "정보 없음",
    };
    rows.text(f, "속도", limit);
    rows.text(f, "코어", &clock(now.clock_core));
    rows.text(f, "메모리", &clock(now.clock_mem));
    let fan = match now.fan {
        Some(0) => "멈춤".to_owned(),
        Some(n) => format!("{n}%"),
        None => unknown(),
    };
    rows.text(f, "팬", &fan);
    rows.text(f, "PCIe", &now.pcie.map_or_else(unknown, |(g, l)| format!("{g}세대 x{l}")));
}

fn missing(f: &mut Frame, area: Rect, title: &str, color: Color) {
    let inner = panel(f, area, title, "", color);
    f.render_widget(Paragraph::new("이 GPU에서는 알 수 없음").style(DIM), inner);
}

/// 0도부터 성능을 낮추는 온도까지에서 지금의 위치.
fn heat_share(s: &Snapshot) -> f32 {
    s.celsius.unwrap_or(0) as f32 / s.celsius_limit.unwrap_or(DEFAULT_LIMIT).max(1) as f32
}

/// 쇳물 색에 쓰는 값. 쉬는 온도인 25도를 가장 어두운 색으로 본다.
fn heat(s: &Snapshot) -> f32 {
    let limit = s.celsius_limit.unwrap_or(DEFAULT_LIMIT) as f32;
    // 온도를 모르는 GPU는 사용률로 대신한다.
    s.celsius
        .map_or(s.usage / 100.0 * 0.7, |c| (c as f32 - 25.0) / (limit - 25.0).max(1.0))
        .clamp(0.0, 1.0)
}

fn power_share(s: &Snapshot) -> f32 {
    match (s.watts, s.watts_limit) {
        (Some(w), Some(limit)) if limit > 0.0 => w / limit,
        _ => 0.0,
    }
}

fn charge(s: &Snapshot) -> Charge {
    // 공유하는 메모리를 두 번 세면 앱 합계가 실제 사용량보다 클 수 있다.
    let sum: u64 = s.apps.iter().map(|a| a.mem).sum();
    let pool = s.mem_used.max(sum);
    let mut layers: Vec<(String, f32)> = top(&s.apps, Sort::Memory, LAYERS)
        .into_iter()
        .map(|a| (format!("{} {}", a.name, bytes(a.mem)), share(a.mem, pool)))
        .collect();
    let named: f32 = layers.iter().map(|l| l.1).sum();
    layers.push(("기타".to_owned(), (1.0 - named).max(0.0)));
    Charge {
        // 전력을 모르는 GPU는 사용률로 불을 피운다.
        fire: if s.watts.is_some() { power_share(s) } else { s.usage / 100.0 },
        usage: s.usage / 100.0,
        heat: heat(s),
        fill: share(s.mem_used, s.mem_total),
        layers,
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
    fn new(area: Rect) -> Self {
        Self(area)
    }

    fn next(&mut self) -> Option<Rect> {
        if self.0.height == 0 {
            return None;
        }
        let row = Rect { height: 1, ..self.0 };
        self.0.y += 1;
        self.0.height -= 1;
        Some(row)
    }

    fn rest(self) -> Rect {
        self.0
    }

    fn text(&mut self, f: &mut Frame, left: &str, right: &str) {
        let Some(row) = self.next() else { return };
        let room = (row.width as usize).saturating_sub(width(right) + usize::from(!right.is_empty()));
        // 줄 전체에 색을 주면 먼저 그린 왼쪽 글자까지 바뀌므로 글자에만 준다.
        f.render_widget(Line::from(Span::styled(clip(left, room), DIM)), row);
        f.render_widget(Line::from(Span::styled(right, TEXT)).alignment(Alignment::Right), row);
    }

    /// 0~1 값을 막대로, 그 오른쪽에 숫자를 쓴다.
    fn gauge(&mut self, f: &mut Frame, value: f32, number: &str, color: Color) {
        let Some(row) = self.next() else { return };
        let value = value.clamp(0.0, 1.0);
        let number = format!(" {number:>4}");
        let room = (row.width as usize).saturating_sub(number.len());
        let eighths = (value * room as f32 * 8.0).round() as usize;
        let mut bar = "█".repeat(eighths / 8);
        if !eighths.is_multiple_of(8) {
            bar.push(['▏', '▎', '▍', '▌', '▋', '▊', '▉'][eighths % 8 - 1]);
        }
        let empty = " ".repeat(room - eighths.div_ceil(8));
        let color = match value {
            v if v >= 0.95 => HOT,
            v if v >= 0.85 => WARN,
            _ => color,
        };
        f.render_widget(
            Line::from(vec![
                Span::styled(bar + &empty, Style::new().fg(color).bg(TRACK)),
                Span::styled(number, Style::new().fg(color).add_modifier(Modifier::BOLD)),
            ]),
            row,
        );
    }
}

fn chart(f: &mut Frame, area: Rect, history: &History, color: Color) {
    if area.is_empty() {
        return;
    }
    let data = history.tail(area.width as usize);
    f.render_widget(Sparkline::default().data(data).max(1000).style(Style::new().fg(color)), area);
}

fn top(apps: &[App], sort: Sort, n: usize) -> Vec<&App> {
    let mut out: Vec<&App> = apps.iter().collect();
    out.sort_by(|a, b| {
        let by_usage = b.usage.total_cmp(&a.usage);
        let by_mem = b.mem.cmp(&a.mem);
        match sort {
            Sort::Usage => by_usage.then(by_mem),
            Sort::Memory => by_mem.then(by_usage),
        }
        .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(n);
    out
}

fn share(used: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (used as f64 / total as f64) as f32 }
}

fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 999.5 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 || v >= 99.95 {
        format!("{v:.0} {}", UNITS[unit])
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

/// 단위가 같으면 앞쪽 단위를 줄인다. 예: 20.0/32.0 GB
fn ratio(used: u64, total: u64) -> String {
    let (used, total) = (bytes(used), bytes(total));
    match (used.split_once(' '), total.split_once(' ')) {
        (Some((n, a)), Some((_, b))) if a == b => format!("{n}/{total}"),
        _ => format!("{used}/{total}"),
    }
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// 표시 폭을 넘으면 말줄임표로 자른다. 한글은 두 칸으로 센다.
pub fn clip(s: &str, room: usize) -> String {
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
mod tests {
    use super::*;
    use crate::collect::demo;
    use ratatui::{Terminal, backend::TestBackend};

    fn view(snapshot: Option<Snapshot>) -> View {
        let mut view = View::new(Host { gpu: "RTX 3080".into(), driver: Some("1.0".into()) });
        if let Some(s) = snapshot {
            view.update(s);
        }
        view
    }

    fn screen(w: u16, h: u16, view: &mut View) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        for _ in 0..3 {
            t.draw(|f| view.draw(f)).unwrap();
            view.step();
        }
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut views = [view(Some(demo(30.0))), view(None), view(Some(Snapshot::default()))];
        for w in (1..=260).step_by(7) {
            for h in [1, 5, 17, 18, 24, 30, 61, 90] {
                for view in &mut views {
                    screen(w, h, view);
                }
            }
        }
    }

    #[test]
    fn all_panels_are_shown_at_common_sizes() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (120, 30), (200, 50)] {
            let s = screen(w, h, &mut view(Some(demo(30.0))));
            for word in ["온도", "전력", "사용률", "비디오메모리", "상태", "GPU를쓰는앱", "90C", "318W", "98%", "python"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &mut view(Some(demo(0.0)))).contains("터미널을키워"));
    }

    #[test]
    fn unknown_sensors_are_said_so() {
        let mut s = demo(10.0);
        (s.celsius, s.watts, s.limit) = (None, None, None);
        assert!(charge(&s).fire > 0.0, "전력을 몰라도 불은 타야 한다");
        assert!(screen(120, 30, &mut view(Some(s))).contains("이GPU에서는알수없음"));
    }

    #[test]
    fn layers_fill_the_pool_exactly() {
        for s in [demo(0.0), demo(30.0), Snapshot { mem_used: 1, ..demo(30.0) }] {
            let sum: f32 = charge(&s).layers.iter().map(|l| l.1).sum();
            assert!((sum - 1.0).abs() < 0.001, "{sum}");
        }
    }

    #[test]
    fn sorting() {
        let apps = [("a", 1.0, 9), ("b", 5.0, 1)]
            .map(|(n, usage, mem)| App { name: n.into(), count: 1, usage, mem });
        assert_eq!(top(&apps, Sort::Usage, 1)[0].name, "b");
        assert_eq!(top(&apps, Sort::Memory, 1)[0].name, "a");
    }

    #[test]
    fn formatting() {
        assert_eq!(bytes(1000), "1.0 KB");
        assert_eq!(ratio(20 << 30, 32 << 30), "20.0/32.0 GB");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip("abc", 0), "");
    }

    #[test]
    fn history_puts_newest_on_the_right() {
        let mut h = History::default();
        h.push(1);
        h.push(2);
        assert_eq!(h.tail(4), [0, 0, 1, 2]);
        assert_eq!(h.tail(1), [2]);
    }
}
