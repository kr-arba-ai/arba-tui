//! 화면 배치와 패널. 가운데에 행성계, 왼쪽에 폴더 목록, 오른쪽에 드라이브와 파일 정보를 둔다.

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::{Duration, Instant}};

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};

use crate::{
    drives::Drive,
    scan::{self, Entry, KINDS, Kind, Scan, Stats},
    space::{self, Planet, Scene, Space},
};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 20;
const MIN_SIDE: u16 = 28;
/// 목록을 다시 읽는 간격. 스캔이 끝나면 읽지 않는다.
const REFRESH: Duration = Duration::from_millis(300);

const BG: Color = rgb(space::BACKGROUND);
const LINE: Color = Color::Rgb(56, 54, 92);
const TEXT: Color = Color::Rgb(222, 222, 240);
const DIM: Color = Color::Rgb(144, 142, 180);
const TRACK: Color = Color::Rgb(32, 31, 56);
const SELECT: Color = Color::Rgb(50, 48, 88);
const GOLD: Color = rgb(space::STAR);
const DRIVE: Color = Color::Rgb(120, 190, 255);
const KIND: Color = Color::Rgb(190, 150, 255);
const FILE: Color = Color::Rgb(120, 220, 180);
const WARN: Color = Color::Rgb(255, 160, 72);
const HOT: Color = Color::Rgb(255, 92, 92);

const fn rgb(c: space::Rgb) -> Color {
    Color::Rgb(c[0], c[1], c[2])
}

pub struct View {
    pub drives: Vec<Drive>,
    /// 프로그램을 켰을 때의 사용량. 그 뒤로 늘거나 준 양을 보여준다.
    first_used: HashMap<char, u64>,
    /// 한 번 스캔한 곳은 r을 누를 때까지 다시 읽지 않는다.
    scans: HashMap<PathBuf, Arc<Scan>>,
    root: PathBuf,
    pub scan: Arc<Scan>,
    pub dir: u32,
    /// 고른 항목. 한 번도 고르지 않았으면 항상 가장 큰 것을 따라간다.
    picked: Option<(u32, Kind)>,
    pub entries: Vec<Entry>,
    big: Vec<(String, u64)>,
    path: (Vec<String>, u64),
    stats: Stats,
    refreshed: Option<Instant>,
    pub moving: bool,
    pub time: f32,
    space: Space,
    /// 항목 번호마다 정한 색. 행성으로 보이는 것끼리는 색이 겹치지 않는다.
    hues: HashMap<u32, usize>,
}

impl View {
    pub fn new(drives: Vec<Drive>, root: PathBuf) -> Self {
        let first_used = drives.iter().map(|d| (d.letter, d.used())).collect();
        let scan = Scan::start(display(&root), root.clone());
        let mut view = Self {
            drives,
            first_used,
            scans: HashMap::from([(root.clone(), Arc::clone(&scan))]),
            root,
            scan,
            dir: scan::ROOT,
            picked: None,
            entries: Vec::new(),
            big: Vec::new(),
            path: (Vec::new(), 0),
            stats: Stats::default(),
            refreshed: None,
            moving: true,
            time: 0.0,
            space: Space::default(),
            hues: HashMap::new(),
        };
        view.reload();
        view
    }

    pub fn set_drives(&mut self, drives: Vec<Drive>) {
        for d in &drives {
            self.first_used.entry(d.letter).or_insert(d.used());
        }
        self.drives = drives;
    }

    /// 스캔 중이면 정해진 간격으로 목록을 새로 읽는다.
    pub fn tick(&mut self) {
        if !self.stats.done && self.refreshed.is_none_or(|t| t.elapsed() >= REFRESH) {
            self.reload();
        }
    }

    fn reload(&mut self) {
        // 끝났는지를 먼저 읽어야 마지막 결과를 놓치지 않는다.
        self.stats = self.scan.stats();
        self.entries = self.scan.entries(self.dir);
        self.big = self.scan.biggest(self.dir, 40);
        self.paint();
        self.path = self.scan.path(self.dir);
        self.refreshed = Some(Instant::now());
    }

    fn paint(&mut self) {
        let ids: Vec<u32> = self
            .entries
            .iter()
            .filter(|e| e.kind != Kind::Small)
            .take(space::MAX_PLANETS)
            .map(|e| e.id)
            .collect();
        for (i, id) in ids.iter().enumerate() {
            let used: Vec<usize> =
                ids.iter().filter(|o| *o != id).filter_map(|o| self.hues.get(o).copied()).collect();
            if self.hues.get(id).is_none_or(|h| used.contains(h)) {
                let free = (0..space::PALETTE.len()).find(|h| !used.contains(h)).unwrap_or(i);
                self.hues.insert(*id, free);
            }
        }
    }

    fn hue(&self, id: u32) -> space::Rgb {
        space::PALETTE[self.hues.get(&id).copied().unwrap_or(id as usize) % space::PALETTE.len()]
    }

    fn go(&mut self, dir: u32, picked: Option<(u32, Kind)>) {
        self.dir = dir;
        self.picked = picked;
        self.space = Space::default();
        self.hues.clear();
        self.reload();
    }

    pub fn selected(&self) -> usize {
        self.picked
            .and_then(|key| self.entries.iter().position(|e| (e.id, e.kind) == key))
            .unwrap_or(0)
    }

    pub fn step(&mut self, by: isize) {
        let last = self.entries.len().saturating_sub(1);
        let at = self.selected().saturating_add_signed(by).min(last);
        self.picked = self.entries.get(at).map(|e| (e.id, e.kind));
    }

    /// 고른 폴더로 들어간다.
    pub fn enter(&mut self) {
        if let Some(e) = self.entries.get(self.selected())
            && e.kind == Kind::Dir
        {
            self.go(e.id, None);
        }
    }

    /// 상위 폴더로. 나온 폴더가 골라진 채로 남는다.
    pub fn leave(&mut self) {
        if self.dir != scan::ROOT {
            self.go(self.scan.parent(self.dir), Some((self.dir, Kind::Dir)));
        }
    }

    pub fn open(&mut self, root: PathBuf) {
        if root != self.root {
            self.scan = Arc::clone(
                self.scans
                    .entry(root.clone())
                    .or_insert_with(|| Scan::start(display(&root), root.clone())),
            );
            self.root = root;
            self.go(scan::ROOT, None);
        }
    }

    pub fn next_drive(&mut self) {
        if self.drives.is_empty() {
            return;
        }
        let at = self.drives.iter().position(|d| drive_root(d.letter) == self.root);
        let next = at.map_or(0, |i| (i + 1) % self.drives.len());
        self.open(drive_root(self.drives[next].letter));
    }

    pub fn rescan(&mut self) {
        self.scan.cancel();
        self.scan = Scan::start(display(&self.root), self.root.clone());
        self.scans.insert(self.root.clone(), Arc::clone(&self.scan));
        self.go(scan::ROOT, None);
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
        // 셀은 세로가 두 배 길어서 폭이 높이의 두 배일 때 가운데가 정사각이다.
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
        self.system(f, middle);
        self.folder_panel(f, left);
        let drives = (self.drives.len() as u16 * 2).clamp(1, (right.height / 3).max(2));
        let [drive, kind, file] = Layout::vertical([
            Constraint::Length(drives + 2),
            Constraint::Max(KINDS.len() as u16 + 2),
            Constraint::Min(right.height / 4),
        ])
        .areas(right);
        self.drive_panel(f, drive);
        self.kind_panel(f, kind);
        self.file_panel(f, file);
    }

    fn system(&mut self, f: &mut Frame, area: Rect) {
        let chosen = self.entries.get(self.selected());
        let planets: Vec<Planet> = self
            .entries
            .iter()
            .filter(|e| e.kind != Kind::Small && e.size > 0)
            .take(space::MAX_PLANETS)
            .map(|e| Planet {
                id: e.id,
                color: self.hue(e.id),
                rocky: e.kind == Kind::File,
                size: e.size,
                label: format!("{} {}", clip(&e.name, 20), bytes(e.size)),
            })
            .collect();
        let small = self.entries.iter().find(|e| e.kind == Kind::Small).map_or(0, |e| e.size);
        let scene = Scene {
            planets: &planets,
            belt: percent(small, self.path.1) / 100.0,
            selected: chosen.filter(|e| e.kind != Kind::Small).map(|e| e.id),
            belt_selected: chosen.is_some_and(|e| e.kind == Kind::Small),
            time: self.time,
        };
        self.space.render(area, f.buffer_mut(), &scene);
        if planets.is_empty() {
            let text = match (self.stats.done, self.entries.is_empty()) {
                (false, _) => "별을 찾는 중...",
                (true, true) => "빈 폴더이거나 읽을 수 없는 폴더",
                (true, false) => "행성이 될 만한 항목이 없음",
            };
            let row = Rect { y: area.y + area.height * 3 / 4, height: 1, ..area };
            f.render_widget(Line::styled(text, DIM).alignment(Alignment::Center), row);
        }
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let s = &self.stats;
        let mut state = if s.done {
            format!("스캔 완료 {} ", seconds(s.elapsed))
        } else {
            format!("스캔 중 {} ", seconds(s.elapsed))
        };
        state = format!("파일 {}개  폴더 {}개  {state}", count(s.files), count(s.dirs));
        if s.denied > 0 {
            state = format!("못 읽은 폴더 {}개  {state}", count(s.denied));
        }
        let title = " ARBA Disk Monitor  ";
        let room = (area.width as usize).saturating_sub(width(title) + width(&state) + 2);
        // 경로가 길면 앞쪽을 줄여 지금 폴더 이름을 남긴다.
        let path = clip_front(&self.path.0.join(" › "), room);
        f.render_widget(
            Line::from(vec![
                Span::styled(title, Style::new().fg(GOLD).add_modifier(Modifier::BOLD)),
                Span::styled(path, TEXT),
            ]),
            area,
        );
        let color = if s.done { DIM } else { GOLD };
        let w = (width(&state) as u16).min(area.width);
        let right = Rect { x: area.right() - w, width: w, ..area };
        f.render_widget(Line::styled(state, color), right);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let keys = [
            ("q", "끝내기"),
            ("↑↓", "고르기"),
            ("Enter", "들어가기"),
            ("←", "위로"),
            ("Tab", "드라이브"),
            ("r", "다시 스캔"),
            ("space", if self.moving { "멈춤" } else { "공전" }),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), Style::new().fg(GOLD)));
            spans.push(Span::styled(what, DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn folder_panel(&self, f: &mut Frame, area: Rect) {
        let (path, total) = &self.path;
        let name = path.last().map_or("", String::as_str);
        let inner = panel(f, area, &clip(name, area.width as usize / 2), &bytes(*total), GOLD);
        // 항목마다 두 줄: 이름과 크기, 비율 막대
        let fit = (inner.height as usize / 2).max(1);
        let at = self.selected();
        let from = at.saturating_sub(fit / 2).min(self.entries.len().saturating_sub(fit));
        let mut rows = Rows(inner);
        for (i, e) in self.entries.iter().enumerate().skip(from).take(fit) {
            let color = match e.kind {
                Kind::Small => DIM,
                _ => rgb(self.hue(e.id)),
            };
            let mark = match e.kind {
                Kind::Dir => "●",
                Kind::File => "◆",
                Kind::Small => "∴",
            };
            let name = match e.kind {
                Kind::Small => format!("작은 파일 {}개", count(e.files)),
                _ => e.name.clone(),
            };
            let size = bytes(e.size);
            let Some(row) = rows.next() else { break };
            if i == at {
                let both = Rect { height: 2.min(inner.bottom() - row.y), ..row };
                f.buffer_mut().set_style(both, Style::new().bg(SELECT));
            }
            let room = (row.width as usize).saturating_sub(width(&size) + 4);
            f.render_widget(
                Line::from(vec![
                    Span::styled(format!("{mark} "), color),
                    Span::styled(clip(&name, room), if i == at { Color::White } else { TEXT }),
                ]),
                row,
            );
            right_text(f, row, &size);
            rows.bar(f, "  ", percent(e.size, *total), color, color);
        }
    }

    fn drive_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "드라이브", "", DRIVE);
        let mut rows = Rows(inner);
        let fit = inner.height as usize / 2;
        // 자리가 모자라면 지금 보는 드라이브가 보이도록 넘긴다.
        let here = self.drives.iter().position(|d| self.root.starts_with(drive_root(d.letter)));
        let from = here.map_or(0, |i| (i + 1).saturating_sub(fit));
        for (i, d) in self.drives.iter().enumerate().skip(from).take(fit) {
            let used = d.percent();
            let color = match used {
                v if v >= 95.0 => HOT,
                v if v >= 85.0 => WARN,
                _ => DRIVE,
            };
            let mark = if here == Some(i) { "▸" } else { " " };
            rows.bar(f, &format!("{mark}{}: ", d.letter), used, color, color);
            let first = self.first_used.get(&d.letter).copied().unwrap_or(d.used());
            let change = match d.used().cmp(&first) {
                std::cmp::Ordering::Greater => format!("+{}", bytes(d.used() - first)),
                std::cmp::Ordering::Less => format!("-{}", bytes(first - d.used())),
                std::cmp::Ordering::Equal => String::new(),
            };
            let left = if change.is_empty() { d.label.clone() } else { format!("켠 뒤 {change}") };
            let right = format!("{} 남음", bytes(d.free));
            rows.text(f, &format!("  {left}"), &right);
        }
    }

    fn kind_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "파일 종류", &format!("{} 전체", self.scan.label), KIND);
        let mut kinds: Vec<(&str, u64)> = KINDS.into_iter().zip(self.stats.kinds).collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.1));
        let mut rows = Rows(inner);
        for (name, size) in kinds.into_iter().filter(|k| k.1 > 0) {
            if inner.width < 32 {
                rows.text(f, name, &bytes(size));
                continue;
            }
            let label = format!("{name}{}", " ".repeat(12usize.saturating_sub(width(name))));
            let Some(row) = rows.next() else { break };
            let size = format!("{:>8}", bytes(size));
            let bar = Rect { width: row.width.saturating_sub(width(&size) as u16), ..row };
            let mut line = Rows(bar);
            line.bar(f, &label, percent(size_of(&self.stats, name), self.stats.bytes), KIND, TEXT);
            right_text(f, row, &size);
        }
    }

    fn file_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "큰 파일", "이 폴더 아래 전체", FILE);
        if self.big.is_empty() {
            let text = if self.stats.done { "64 MB 넘는 파일 없음" } else { "찾는 중..." };
            f.render_widget(Paragraph::new(text).style(DIM), inner);
            return;
        }
        let mut rows = Rows(inner);
        for (name, size) in self.big.iter().take(inner.height as usize) {
            rows.text(f, name, &bytes(*size));
        }
    }
}

fn size_of(stats: &Stats, name: &str) -> u64 {
    KINDS.iter().position(|k| *k == name).map_or(0, |i| stats.kinds[i])
}

/// `\\?\`를 붙이면 260자가 넘는 경로와 끝에 점이 있는 이름도 읽을 수 있다.
pub fn drive_root(letter: char) -> PathBuf {
    PathBuf::from(format!("\\\\?\\{letter}:\\"))
}

fn display(root: &std::path::Path) -> String {
    let s = root.to_string_lossy();
    let s = match s.strip_prefix("\\\\?\\UNC\\") {
        Some(rest) => format!("\\\\{rest}"),
        None => s.strip_prefix("\\\\?\\").unwrap_or(&s).to_owned(),
    };
    s.trim_end_matches('\\').to_owned()
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, color: Color) -> Rect {
    let room = (area.width as usize).saturating_sub(width(title) + 7);
    let mut block = Block::bordered().border_type(BorderType::Rounded).border_style(LINE).title(
        Line::styled(format!(" {title} "), Style::new().fg(color).add_modifier(Modifier::BOLD)),
    );
    if !note.is_empty() {
        let note = Line::styled(format!(" {} ", clip(note, room)), DIM);
        block = block.title(note.alignment(Alignment::Right));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// 줄 전체에 색을 입히면 왼쪽에 먼저 그린 색이 덮이므로 글자 자리에만 그린다.
fn right_text(f: &mut Frame, row: Rect, text: &str) {
    let w = (width(text) as u16).min(row.width);
    f.render_widget(Line::styled(text, TEXT), Rect { x: row.right() - w, width: w, ..row });
}

/// 패널 안을 위에서부터 한 줄씩 채운다. 자리가 없으면 조용히 건너뛴다.
struct Rows(Rect);

impl Rows {
    fn next(&mut self) -> Option<Rect> {
        if self.0.height == 0 {
            return None;
        }
        let row = Rect { height: 1, ..self.0 };
        self.0.y += 1;
        self.0.height -= 1;
        Some(row)
    }

    fn text(&mut self, f: &mut Frame, left: &str, right: &str) {
        let Some(row) = self.next() else { return };
        let room = (row.width as usize).saturating_sub(width(right) + 1);
        f.render_widget(Line::styled(clip(left, room), DIM), row);
        right_text(f, row, right);
    }

    fn bar(&mut self, f: &mut Frame, label: &str, value: f32, color: Color, number: Color) {
        let Some(row) = self.next() else { return };
        let text = format!(" {value:>5.1}%");
        let room = (row.width as usize).saturating_sub(width(label) + text.len());
        let eighths = (value.clamp(0.0, 100.0) / 100.0 * room as f32 * 8.0).round() as usize;
        let mut bar = "█".repeat(eighths / 8);
        if !eighths.is_multiple_of(8) {
            bar.push(['▏', '▎', '▍', '▌', '▋', '▊', '▉'][eighths % 8 - 1]);
        }
        let empty = " ".repeat(room - eighths.div_ceil(8));
        f.render_widget(
            Line::from(vec![
                Span::styled(label.to_owned(), TEXT),
                Span::styled(bar + &empty, Style::new().fg(color).bg(TRACK)),
                Span::styled(text, number),
            ]),
            row,
        );
    }
}

fn percent(part: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (part as f64 / total as f64 * 100.0) as f32 }
}

pub fn bytes(n: u64) -> String {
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

fn count(n: u64) -> String {
    if n >= 100_000 { format!("{:.1}만", n as f64 / 10_000.0) } else { n.to_string() }
}

fn seconds(d: Duration) -> String {
    match d.as_secs() {
        s if s < 60 => format!("{:.1}초", d.as_secs_f32()),
        s => format!("{}분 {}초", s / 60, s % 60),
    }
}

pub fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// 표시 폭을 넘으면 말줄임표로 자른다. 한글은 두 칸으로 센다.
pub fn clip(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    if room == 0 {
        return String::new();
    }
    let mut out = take(s.chars(), room - 1);
    out.push('…');
    out
}

fn clip_front(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    if room == 0 {
        return String::new();
    }
    let tail = take(s.chars().rev(), room - 1);
    std::iter::once('…').chain(tail.chars().rev()).collect()
}

fn take(chars: impl Iterator<Item = char>, room: usize) -> String {
    let mut used = 0;
    chars
        .take_while(|c| {
            used += width(c.encode_utf8(&mut [0; 4]));
            used <= room
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    pub fn drives() -> Vec<Drive> {
        [('C', 60), ('O', 91)]
            .map(|(letter, used)| Drive {
                letter,
                label: "이름이 꽤 긴 볼륨".into(),
                total: 1000 << 30,
                free: ((100 - used) * 10) << 30,
            })
            .to_vec()
    }

    /// 이 프로젝트의 소스 폴더를 스캔한 화면.
    pub fn view() -> View {
        let mut v = View::new(drives(), PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"));
        scan::tests::finish(&v.scan);
        v.reload();
        v
    }

    fn screen(w: u16, h: u16, view: &mut View) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut v = view();
        for w in (1..=260).step_by(9) {
            for h in [1, 5, 19, 20, 24, 30, 61, 90] {
                screen(w, h, &mut v);
            }
        }
    }

    #[test]
    fn panels_are_shown_at_common_sizes() {
        let mut v = view();
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (100, 30), (150, 42)] {
            let s = screen(w, h, &mut v);
            for word in ["src", "드라이브", "파일종류", "큰파일", "작은파일", "60.0%", "91.0%", "스캔완료"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &mut v).contains("터미널을키워"));
    }

    #[test]
    fn drive_change_since_start() {
        let mut v = view();
        let mut now = drives();
        now[0].free -= 5 << 30;
        v.set_drives(now);
        assert!(screen(150, 42, &mut v).contains("켠뒤+5.0GB"));
    }

    #[test]
    fn formatting() {
        assert_eq!(bytes(931 << 30), "931 GB");
        assert_eq!(bytes(1000), "1.0 KB");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip("abc", 0), "");
        assert_eq!(clip_front("C: › 아주 › 긴곳", 7), "…› 긴곳");
        assert_eq!(count(1_234_567), "123.5만");
        assert_eq!(display(&drive_root('C')), "C:");
        assert_eq!(display(std::path::Path::new("\\\\?\\C:\\a b")), "C:\\a b");
    }
}
