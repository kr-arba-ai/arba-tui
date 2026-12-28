//! 화면 배치와 그리기. 가운데에 지구본, 양옆에 모니터링 패널을 둔다.

use std::collections::VecDeque;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, Sparkline},
};

use crate::{
    collect::{App, Host, Snapshot},
    globe::{self, Globe},
};

pub const MIN_WIDTH: u16 = 72;
pub const MIN_HEIGHT: u16 = 18;
const MIN_SIDE: u16 = 26;
const HISTORY: usize = 300;

const BG: Color = Color::Rgb(globe::BACKGROUND[0], globe::BACKGROUND[1], globe::BACKGROUND[2]);
const LINE: Color = Color::Rgb(48, 62, 92);
const TEXT: Color = Color::Rgb(214, 224, 240);
const DIM: Color = Color::Rgb(130, 146, 176);
const TRACK: Color = Color::Rgb(30, 40, 62);
const CPU: Color = Color::Rgb(88, 200, 250);
const MEM: Color = Color::Rgb(186, 148, 255);
const GPU: Color = Color::Rgb(120, 220, 140);
const NET: Color = Color::Rgb(80, 220, 200);
const NET_UP: Color = Color::Rgb(250, 160, 200);
const DISK: Color = Color::Rgb(245, 196, 100);
const WARN: Color = Color::Rgb(255, 176, 64);
const HOT: Color = Color::Rgb(255, 96, 96);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Cpu,
    Memory,
}

pub struct View {
    pub host: Host,
    pub now: Option<Snapshot>,
    pub sort: Sort,
    pub lon: f64,
    pub tilt: f32,
    pub spinning: bool,
    pub style: globe::Style,
    globe: Globe,
    cpu: History,
    mem: History,
    gpu: History,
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
    pub fn new(host: Host) -> Self {
        Self {
            host,
            now: None,
            sort: Sort::Cpu,
            lon: 127.0,
            tilt: 20.0,
            spinning: true,
            style: globe::Style::Solid,
            globe: Globe::new(),
            cpu: History::default(),
            mem: History::default(),
            gpu: History::default(),
            rx: History::default(),
            tx: History::default(),
        }
    }

    pub fn update(&mut self, s: Snapshot) {
        // 퍼센트는 소수 한 자리까지 남기려고 10배로 저장한다.
        self.cpu.push((s.cpu * 10.0) as u64);
        self.mem.push((percent(s.mem_used, s.mem_total) * 10.0) as u64);
        self.gpu.push(s.gpu.as_ref().and_then(|g| g.usage).map_or(0, |u| (u * 10.0) as u64));
        self.rx.push(s.net.as_ref().map_or(0, |n| n.rx_ps));
        self.tx.push(s.net.as_ref().map_or(0, |n| n.tx_ps));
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
        self.globe.render(middle, f.buffer_mut(), self.lon, self.tilt, self.style);

        let Some(now) = &self.now else {
            f.render_widget(Paragraph::new("정보를 모으는 중...").style(DIM), left);
            return;
        };
        let [cpu, mem, gpu] = Layout::vertical([
            Constraint::Fill(4),
            Constraint::Fill(3),
            Constraint::Fill(3),
        ])
        .areas(left);
        let disk_rows = (now.disks.len() as u16 * 2).clamp(1, (right.height / 3).max(2));
        let [net, disk, apps] = Layout::vertical([
            Constraint::Fill(2),
            Constraint::Length(disk_rows + 2),
            Constraint::Fill(3),
        ])
        .areas(right);
        self.cpu_panel(f, cpu, now);
        self.mem_panel(f, mem, now);
        self.gpu_panel(f, gpu, now);
        self.net_panel(f, net, now);
        disk_panel(f, disk, now);
        self.app_panel(f, apps, now);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let title = " ARBA Resource Monitor".to_owned();
        let left = Line::from(vec![
            Span::styled(title, Style::new().fg(CPU).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", self.host.name), TEXT),
        ]);
        let uptime = self.now.as_ref().map_or(String::new(), |s| duration(s.uptime));
        let mut right = format!("가동 {uptime} ");
        let long = format!("{}  {right}", self.host.os);
        if left.width() + width(&long) + 2 <= area.width as usize {
            right = long;
        }
        f.render_widget(left, area);
        f.render_widget(Line::styled(right, DIM).alignment(Alignment::Right), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let keys = [
            ("q", "끝내기"),
            ("space", if self.spinning { "멈춤" } else { "회전" }),
            ("방향키", "돌리기"),
            ("g", "지구 모양"),
            ("c", "CPU순"),
            ("m", "메모리순"),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), Style::new().fg(CPU)));
            spans.push(Span::styled(format!("{what} "), DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn cpu_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let inner = panel(f, area, "CPU", &format!("{}스레드", self.host.threads), CPU);
        let mut rows = Rows::new(inner);
        rows.bar(f, now.cpu, CPU);
        rows.text(f, &self.host.cpu, "");
        // 스레드마다 한 칸짜리 세로 막대. 자리가 되면 간격을 둔다.
        if let Some(r) = rows.next() {
            let gap = if now.cores.len() * 2 <= r.width as usize { " " } else { "" };
            let spans: Vec<Span> = now
                .cores
                .iter()
                .map(|&c| Span::styled(format!("{}{gap}", level(c)), heat(c, CPU)))
                .collect();
            f.render_widget(Line::from(spans), r);
        }
        chart(f, rows.rest(), &self.cpu, Some(1000), CPU);
    }

    fn mem_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let used = percent(now.mem_used, now.mem_total);
        let inner = panel(f, area, "메모리", "", MEM);
        let mut rows = Rows::new(inner);
        rows.bar(f, used, MEM);
        rows.text(f, "사용", &ratio(now.mem_used, now.mem_total));
        if now.swap_total > 0 {
            rows.text(f, "스왑", &ratio(now.swap_used, now.swap_total));
        }
        chart(f, rows.rest(), &self.mem, Some(1000), MEM);
    }

    fn gpu_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let Some(g) = &now.gpu else {
            let inner = panel(f, area, "GPU", "", GPU);
            f.render_widget(Paragraph::new("GPU 정보 없음").style(DIM), inner);
            return;
        };
        let mut state = Vec::new();
        state.extend(g.celsius.map(|c| format!("{c}C")));
        state.extend(g.watts.map(|w| format!("{w}W")));
        let inner = panel(f, area, "GPU", &state.join(" "), GPU);
        let mut rows = Rows::new(inner);
        match g.usage {
            Some(u) => rows.bar(f, u, GPU),
            None => rows.text(f, "사용률", "측정 중"),
        }
        rows.text(f, "전용 메모리", &ratio(g.mem_used, g.mem_total));
        rows.text(f, &g.name, "");
        chart(f, rows.rest(), &self.gpu, Some(1000), GPU);
    }

    fn net_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let Some(n) = &now.net else {
            let inner = panel(f, area, "네트워크", "", NET);
            f.render_widget(Paragraph::new("연결된 어댑터 없음").style(DIM), inner);
            return;
        };
        let inner = panel(f, area, "네트워크", &n.name, NET);
        let [down, up] = Layout::vertical([Constraint::Fill(1); 2]).areas(inner);
        for (area, label, value, history, color) in [
            (down, "↓ 받기", n.rx_ps, &self.rx, NET),
            (up, "↑ 보내기", n.tx_ps, &self.tx, NET_UP),
        ] {
            let mut rows = Rows::new(area);
            rows.text(f, label, &format!("{}/s", bytes(value)));
            chart(f, rows.rest(), history, None, color);
        }
    }

    fn app_panel(&self, f: &mut Frame, area: Rect, now: &Snapshot) {
        let order = if self.sort == Sort::Cpu { "CPU순" } else { "메모리순" };
        let inner = panel(f, area, "프로세스", &format!("{}개 {order}", now.process_count), TEXT);
        let mut rows = Rows::new(inner);
        for app in top(&now.apps, self.sort, inner.height as usize) {
            let name = match app.count {
                1 => app.name.clone(),
                n => format!("{} ({n})", app.name),
            };
            rows.text(f, &name, &format!("{:>4.1}% {:>7}", app.cpu, bytes(app.mem)));
        }
    }
}

fn disk_panel(f: &mut Frame, area: Rect, now: &Snapshot) {
    let inner = panel(f, area, "디스크", "", DISK);
    let mut rows = Rows::new(inner);
    let shown = (inner.height as usize / 2).min(now.disks.len());
    for d in &now.disks[..shown] {
        let io = format!("읽기 {}/s 쓰기 {}/s", bytes(d.read_ps), bytes(d.write_ps));
        let space = ratio(d.used, d.total);
        // 폭이 좁으면 입출력 대신 용량을 남긴다.
        let detail = if width(&io) + width(&space) + 3 <= inner.width as usize {
            (io, space)
        } else {
            (space, format!("I/O {}/s", bytes(d.read_ps + d.write_ps)))
        };
        rows.labeled_bar(f, &d.mount, percent(d.used, d.total), DISK);
        rows.text(f, &detail.0, &detail.1);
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
        f.render_widget(Line::styled(clip(left, room), DIM), row);
        f.render_widget(Line::styled(right, TEXT).alignment(Alignment::Right), row);
    }

    fn bar(&mut self, f: &mut Frame, value: f32, color: Color) {
        self.labeled_bar(f, "", value, color);
    }

    fn labeled_bar(&mut self, f: &mut Frame, label: &str, value: f32, color: Color) {
        let Some(row) = self.next() else { return };
        let label = if label.is_empty() { String::new() } else { format!("{} ", clip(label, 8)) };
        let number = format!(" {value:>5.1}%");
        let room = (row.width as usize).saturating_sub(width(&label) + number.len());
        let eighths = (value.clamp(0.0, 100.0) / 100.0 * room as f32 * 8.0).round() as usize;
        let mut bar = "█".repeat(eighths / 8);
        if !eighths.is_multiple_of(8) {
            bar.push(['▏', '▎', '▍', '▌', '▋', '▊', '▉'][eighths % 8 - 1]);
        }
        let empty = " ".repeat(room - eighths.div_ceil(8));
        let color = heat(value, color);
        f.render_widget(
            Line::from(vec![
                Span::styled(label, TEXT),
                Span::styled(bar + &empty, Style::new().fg(color).bg(TRACK)),
                Span::styled(number, Style::new().fg(color).add_modifier(Modifier::BOLD)),
            ]),
            row,
        );
    }
}

fn chart(f: &mut Frame, area: Rect, history: &History, max: Option<u64>, color: Color) {
    if area.is_empty() {
        return;
    }
    let data = history.tail(area.width as usize);
    // 조용할 때 잡음이 크게 보이지 않도록 최소 눈금을 64KB/s로 둔다.
    let max = max.unwrap_or_else(|| data.iter().copied().max().unwrap_or(0).max(64 * 1024));
    f.render_widget(Sparkline::default().data(data).max(max).style(Style::new().fg(color)), area);
}

fn top(apps: &[App], sort: Sort, n: usize) -> Vec<&App> {
    let mut out: Vec<&App> = apps.iter().collect();
    out.sort_by(|a, b| {
        let by_cpu = b.cpu.total_cmp(&a.cpu);
        let by_mem = b.mem.cmp(&a.mem);
        match sort {
            Sort::Cpu => by_cpu.then(by_mem),
            Sort::Memory => by_mem.then(by_cpu),
        }
        .then_with(|| a.name.cmp(&b.name))
    });
    out.truncate(n);
    out
}

fn heat(value: f32, normal: Color) -> Color {
    match value {
        v if v >= 90.0 => HOT,
        v if v >= 75.0 => WARN,
        _ => normal,
    }
}

fn level(value: f32) -> char {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    LEVELS[((value / 100.0 * 8.0) as usize).min(7)]
}

fn percent(used: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (used as f64 / total as f64 * 100.0) as f32 }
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

fn duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60);
    match (d, h) {
        (0, 0) => format!("{m}분"),
        (0, _) => format!("{h}시간 {m}분"),
        _ => format!("{d}일 {h}시간"),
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
mod tests {
    use super::*;
    use crate::collect::{Disk, Gpu, Net};
    use ratatui::{Terminal, backend::TestBackend};

    fn sample() -> Snapshot {
        Snapshot {
            cpu: 42.5,
            cores: (0..16).map(|i| i as f32 * 6.6).collect(),
            mem_used: 20 << 30,
            mem_total: 32 << 30,
            swap_used: 1 << 30,
            swap_total: 8 << 30,
            gpu: Some(Gpu {
                name: "NVIDIA GeForce RTX 3080".into(),
                usage: Some(91.0),
                mem_used: 4 << 30,
                mem_total: 10 << 30,
                celsius: Some(55),
                watts: Some(120),
            }),
            disks: ["C:", "D:"]
                .map(|m| Disk { mount: m.into(), used: 700 << 30, total: 931 << 30, read_ps: 5 << 20, write_ps: 900 })
                .to_vec(),
            net: Some(Net { name: "아주 긴 이름의 이더넷 어댑터 이름입니다".into(), rx_ps: 3 << 20, tx_ps: 12 << 10 }),
            apps: (0..40)
                .map(|i| App { name: format!("프로그램{i}"), count: 1 + i % 3, cpu: i as f32 / 10.0, mem: (40 - i as u64) << 20 })
                .collect(),
            process_count: 80,
            uptime: 100_000,
        }
    }

    fn view(snapshot: Option<Snapshot>) -> View {
        let host = Host { name: "PC".into(), os: "Windows 11".into(), cpu: "AMD Ryzen".into(), threads: 16 };
        let mut view = View::new(host);
        if let Some(s) = snapshot {
            view.update(s);
        }
        view
    }

    fn screen(w: u16, h: u16, view: &mut View) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut views = [view(Some(sample())), view(None), view(Some(Snapshot::default()))];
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
            let s = screen(w, h, &mut view(Some(sample())));
            for word in ["CPU", "메모리", "GPU", "네트워크", "디스크", "프로세스", "42.5%", "62.5%", "91.0%", "프로그램39"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &mut view(Some(sample()))).contains("터미널을키워"));
    }

    #[test]
    fn sorting() {
        let apps = sample().apps;
        assert_eq!(top(&apps, Sort::Cpu, 1)[0].name, "프로그램39");
        assert_eq!(top(&apps, Sort::Memory, 2)[0].name, "프로그램0");
    }

    #[test]
    fn formatting() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1000), "1.0 KB");
        assert_eq!(bytes(32 << 30), "32.0 GB");
        assert_eq!(bytes(931 << 30), "931 GB");
        assert_eq!(ratio(20 << 30, 32 << 30), "20.0/32.0 GB");
        assert_eq!(ratio(20 << 20, 32 << 30), "20.0 MB/32.0 GB");
        assert_eq!(duration(59), "0분");
        assert_eq!(duration(90_000), "1일 1시간");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip("abc", 3), "abc");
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
