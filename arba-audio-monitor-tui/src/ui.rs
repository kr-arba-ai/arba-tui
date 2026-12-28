//! 화면 배치와 패널.

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

use crate::{
    apps::Output,
    capture::{RATE, Sample},
    scene::{Kind, Scene, Theme},
    sound::{self, BANDS, SILENT, Sound},
};

pub const MIN_WIDTH: u16 = 72;
pub const MIN_HEIGHT: u16 = 20;

const BG: Color = Color::Rgb(10, 10, 24);
const LINE: Color = Color::Rgb(62, 54, 98);
const TEXT: Color = Color::Rgb(226, 222, 242);
const DIM: Color = Color::Rgb(146, 140, 178);
const TRACK: Color = Color::Rgb(34, 30, 58);
const LEFT: Color = Color::Rgb(90, 220, 240);
const RIGHT: Color = Color::Rgb(255, 130, 190);
const WARN: Color = Color::Rgb(255, 176, 64);
const HOT: Color = Color::Rgb(255, 96, 96);
/// 스펙트럼과 크기 막대의 바닥(dB).
const FLOOR: f32 = -80.0;

pub struct View {
    pub sound: Sound,
    pub scene: Scene,
    pub output: Option<Output>,
    pub error: Option<String>,
    pub kind: Kind,
    pub theme: Theme,
    pub paused: bool,
    /// 장면만 크게 보기.
    pub full: bool,
    pub demo: bool,
}

impl View {
    pub fn new(demo: bool) -> Self {
        Self {
            sound: Sound::new(),
            scene: Scene::new(),
            output: None,
            error: None,
            kind: Kind::Valley,
            theme: Theme::Neon,
            paused: false,
            full: false,
            demo,
        }
    }

    pub fn update(&mut self, dt: f32) {
        self.sound.update(dt);
        self.scene.update(&self.sound, dt);
    }

    pub fn draw(&self, f: &mut Frame) {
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
        self.header(f, head);
        self.footer(f, foot);
        if self.full {
            self.stage(f, body);
            return;
        }
        let side = (area.width / 4).clamp(28, 44);
        let [main, side] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(side)]).areas(body);
        let [stage, spectrum, wave] =
            Layout::vertical([Constraint::Fill(50), Constraint::Fill(29), Constraint::Fill(21)])
                .areas(main);
        self.stage(f, stage);
        self.spectrum(f, spectrum);
        self.waveform(f, wave);
        // 좁으면 입체감 그림을 빼고 앱 목록을 남긴다.
        let stereo = if side.height >= 28 { side.height * 2 / 5 } else { 0 };
        let [level, stereo, apps] = Layout::vertical([
            Constraint::Length(8),
            Constraint::Length(stereo),
            Constraint::Fill(1),
        ])
        .areas(side);
        self.level(f, level);
        if stereo.height > 0 {
            self.stereo(f, stereo);
        }
        self.apps(f, apps);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let mut left = vec![Span::styled(
            " ARBA Audio Monitor",
            Style::new().fg(self.theme.color(0.6)).add_modifier(Modifier::BOLD),
        )];
        if self.demo {
            left.push(Span::styled("  데모(가상 소리)", WARN));
        }
        if self.paused {
            left.push(Span::styled("  멈춤", WARN));
        }
        f.render_widget(Line::from(left), area);
        let right = format!("{} · {} ", self.kind.name(), self.theme.name());
        f.render_widget(Line::styled(right, DIM).alignment(Alignment::Right), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let keys = [
            ("q", "끝내기"),
            ("v", "장면"),
            ("t", "색"),
            ("f", if self.full { "작게" } else { "크게" }),
            ("space", if self.paused { "계속" } else { "멈춤" }),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), self.theme.color(0.6)));
            spans.push(Span::styled(format!("{what} "), DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn stage(&self, f: &mut Frame, area: Rect) {
        self.scene.render(area, f.buffer_mut(), &self.sound, self.kind, self.theme);
        let message = match (&self.error, self.sound.quiet > 2.0) {
            (Some(e), _) => format!(" 소리를 받지 못했습니다: {e} "),
            (None, true) => " 지금은 나는 소리가 없습니다 ".to_owned(),
            _ => return,
        };
        let message = clip(&message, area.width as usize);
        let w = width(&message) as u16;
        let row = Rect { x: area.x + (area.width - w) / 2, y: area.bottom() - 1, width: w, height: 1 };
        f.render_widget(Clear, row);
        f.render_widget(Line::styled(message, Style::new().fg(TEXT).bg(BG)), row);
    }

    fn spectrum(&self, f: &mut Frame, area: Rect) {
        let note = self.sound.loudest.map_or(String::new(), |hz| {
            format!("가장 큰 음 {} {}", hertz(hz), sound::note(hz))
        });
        let inner = panel(f, area, "스펙트럼", &note, self.theme.color(0.75));
        if inner.height < 2 || inner.width < 12 {
            return;
        }
        let [plot, axis] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
        let plot = Rect { x: plot.x + 4, width: plot.width - 4, ..plot };
        // 막대 폭을 모두 같게 하고 남는 칸은 오른쪽에 둔다.
        let pitch = (plot.width as usize).div_ceil(BANDS * 2).max(2);
        let bars = plot.width as usize / pitch;
        let columns = bars * pitch;
        let height = f32::from(plot.height) * 8.0;
        let eighths = |v: f32| ((v - FLOOR) / -FLOOR).clamp(0.0, 1.0) * height;
        let buf = f.buffer_mut();
        for bar in 0..bars {
            // 막대 하나에 띠가 여럿이면 그중 가장 큰 값을 보여준다.
            let first = bar * BANDS / bars;
            let range = first..((bar + 1) * BANDS / bars).max(first + 1);
            let value = range.clone().map(|i| self.sound.band(i)).fold(SILENT, f32::max);
            let peak = range.map(|i| self.sound.peaks[i]).fold(SILENT, f32::max);
            let (value, peak) = (eighths(value).round() as usize, eighths(peak) as usize);
            let from = plot.x + (bar * pitch) as u16;
            for row in 0..plot.height {
                let above = (plot.height - 1 - row) as usize;
                let fill = value.saturating_sub(above * 8).min(8);
                let color = self.theme.color(0.12 + 0.88 * (above as f32 + 0.5) / f32::from(plot.height));
                let (symbol, color) = match fill {
                    0 if peak > 0 && peak / 8 == above => ('▁', TEXT),
                    0 => continue,
                    n => (LEVELS[n - 1], color),
                };
                // 막대 사이에 한 칸을 비운다.
                for x in from..from + pitch as u16 - 1 {
                    buf[(x, plot.y + row)].set_char(symbol).set_fg(color);
                }
            }
        }
        for (label, row) in [("0", 0), ("-40", plot.height / 2), ("-80", plot.height - 1)] {
            if plot.height >= 3 || row == 0 {
                buf.set_string(inner.x, plot.y + row, format!("{label:>3}"), DIM);
            }
        }
        buf.set_string(inner.x, axis.y, " dB", DIM);
        let mut free = plot.x;
        for hz in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0] {
            let label = if hz < 1000.0 { format!("{hz}") } else { format!("{}k", hz / 1000.0) };
            let x = plot.x + (sound::place(hz) * columns as f32) as u16;
            let x = x.saturating_sub(label.len() as u16 / 2).max(plot.x);
            if x >= free && x + label.len() as u16 <= plot.right() {
                buf.set_string(x, axis.y, &label, DIM);
                free = x + label.len() as u16 + 1;
            }
        }
    }

    fn waveform(&self, f: &mut Frame, area: Rect) {
        let wave = &self.sound.wave;
        let show = (RATE as usize / 40).min(wave.len() / 2); // 25ms
        let part = &wave[trigger(wave, show)..][..show];
        let top = part.iter().flatten().fold(0.0f32, |a, v| a.max(v.abs()));
        // 작은 소리도 모양이 보이게 2배씩 키우고 배율을 적는다.
        let mut zoom = 1.0;
        while top > 1e-4 && top * zoom * 2.0 <= 0.95 && zoom < 1024.0 {
            zoom *= 2.0;
        }
        let note = if zoom > 1.0 { format!("25ms, {zoom}배 확대") } else { "25ms".into() };
        let inner = panel(f, area, "파형", &note, self.theme.color(0.75));
        if inner.is_empty() {
            return;
        }
        let split = inner.height >= 4;
        let areas = if split {
            Layout::vertical([Constraint::Fill(1); 2]).split(inner).to_vec()
        } else {
            vec![inner]
        };
        for (channel, area) in areas.into_iter().enumerate() {
            let mut dots = Dots::new(area.width, area.height);
            let (w, h) = (dots.w, dots.h);
            let mut before = None;
            for x in 0..w {
                let s = part[x * (show - 1) / (w - 1).max(1)];
                let v = if split { s[channel] } else { (s[0] + s[1]) / 2.0 };
                let y = ((0.5 - v * zoom * 0.5) * (h - 1) as f32).round().clamp(0.0, (h - 1) as f32) as usize;
                let from = before.unwrap_or(y);
                for y in y.min(from)..=y.max(from) {
                    dots.set(x, y);
                }
                before = Some(y);
            }
            dots.draw(f, area, if channel == 0 { LEFT } else { RIGHT });
        }
    }

    fn level(&self, f: &mut Frame, area: Rect) {
        let volume = match &self.output {
            Some(Output { muted: true, .. }) => "음소거".to_owned(),
            Some(o) if o.device.is_some() => format!("볼륨 {:.0}%", o.volume * 100.0),
            _ => String::new(),
        };
        let inner = panel(f, area, "출력", &volume, self.theme.color(0.75));
        let mut rows = Rows(inner);
        let device = match &self.output {
            None => "장치를 찾는 중...",
            Some(o) => o.device.as_deref().unwrap_or("출력 장치 없음"),
        };
        rows.text(f, device, "");
        for (c, name, color) in [(0, "왼쪽  ", LEFT), (1, "오른쪽", RIGHT)] {
            let (rms, peak) = (self.sound.rms[c], self.sound.peak[c]);
            let number = if peak <= -100.0 { "무음".into() } else { format!("{peak:.1} dB") };
            rows.meter(f, name, rms, peak, &number, color);
        }
        let bands = [("저음", 40.0, 250.0), ("중음", 250.0, 4000.0), ("고음", 4000.0, 16_000.0)];
        for (name, from, to) in bands {
            let edge = |hz| (sound::place(hz) * BANDS as f32).round() as usize;
            let range = edge(from)..edge(to);
            let v = range.map(|i| self.sound.band(i)).fold(SILENT, f32::max);
            let number = if v <= -100.0 { "-".into() } else { format!("{v:.0} dB") };
            rows.meter(f, name, v, v, &number, self.theme.color(0.55));
        }
    }

    /// 소리가 좌우로 퍼진 모양. 세로로 가늘면 가운데, 넓으면 넓은 소리다.
    fn stereo(&self, f: &mut Frame, area: Rect) {
        let note = match self.sound.correlation {
            None => String::new(),
            Some(c) if c > 0.95 => "가운데".into(),
            Some(c) if c > 0.0 => format!("퍼짐 {:.0}%", (1.0 - c) * 100.0),
            Some(_) => "좌우 반대".into(),
        };
        let inner = panel(f, area, "입체감", &note, self.theme.color(0.75));
        if inner.is_empty() {
            return;
        }
        let mut dots = Dots::new(inner.width, inner.height);
        let recent = &self.sound.wave[self.sound.wave.len() - 2048..];
        let top = recent.iter().flatten().fold(1e-4f32, |a, v| a.max(v.abs()));
        let (cx, cy) = ((dots.w - 1) as f32 / 2.0, (dots.h - 1) as f32 / 2.0);
        let size = cx.min(cy) / top;
        for s in recent {
            let (mid, wide) = ((s[0] + s[1]) / 2.0, (s[1] - s[0]) / 2.0);
            dots.set((cx + wide * size) as usize, (cy - mid * size) as usize);
        }
        dots.draw(f, inner, self.theme.color(0.6));
        let buf = f.buffer_mut();
        buf.set_string(inner.x, inner.y, "왼쪽", LEFT);
        buf.set_string(inner.right() - 6, inner.y, "오른쪽", RIGHT);
    }

    fn apps(&self, f: &mut Frame, area: Rect) {
        let mut apps: Vec<_> = self.output.iter().flat_map(|o| &o.apps).collect();
        let playing = apps.iter().filter(|a| a.peak > 1e-5).count();
        let note = if playing > 0 { format!("{playing}개 재생 중") } else { "모두 조용함".into() };
        let inner = panel(f, area, "앱별 소리", &note, self.theme.color(0.75));
        // 매번 순서가 뒤바뀌지 않게 재생 여부와 이름으로만 정렬한다.
        apps.sort_by_key(|a| (a.peak <= 1e-5, a.name.to_lowercase()));
        let mut rows = Rows(inner);
        for a in apps {
            let state = match (a.muted, a.peak > 1e-5) {
                (true, _) => "음소거".into(),
                (_, true) => format!("{:.0} dB", sound::db(a.peak)),
                _ => format!("볼륨 {:.0}%", a.volume * 100.0),
            };
            if a.peak > 1e-5 {
                rows.text(f, &a.name, &state);
                rows.meter(f, "", sound::db(a.peak), SILENT, "", self.theme.color(0.55));
            } else {
                rows.quiet(f, &a.name, &state);
            }
        }
    }
}

const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

/// 파형이 제자리에 서 보이도록, 아래에서 위로 0을 지나는 곳에서 시작한다.
fn trigger(wave: &[Sample], show: usize) -> usize {
    let mid = |i: usize| wave[i][0] + wave[i][1];
    let last = wave.len() - show;
    (1..last).rev().find(|&i| mid(i - 1) <= 0.0 && mid(i) > 0.0).unwrap_or(last)
}

/// 한 칸을 가로 2, 세로 4로 나눈 점자 그림판.
struct Dots {
    w: usize,
    h: usize,
    cells: Vec<u8>,
}

impl Dots {
    fn new(columns: u16, rows: u16) -> Self {
        let (c, r) = (columns as usize, rows as usize);
        Self { w: c * 2, h: r * 4, cells: vec![0; c * r] }
    }

    fn set(&mut self, x: usize, y: usize) {
        const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
        if x < self.w && y < self.h {
            self.cells[y / 4 * (self.w / 2) + x / 2] |= BITS[y % 4][x % 2];
        }
    }

    fn draw(&self, f: &mut Frame, area: Rect, color: Color) {
        let buf = f.buffer_mut();
        for (i, &bits) in self.cells.iter().enumerate().filter(|(_, b)| **b != 0) {
            let (x, y) = ((i % (self.w / 2)) as u16, (i / (self.w / 2)) as u16);
            let symbol = char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ');
            buf[(area.x + x, area.y + y)].set_char(symbol).set_fg(color);
        }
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
        self.pair(f, left, right, TEXT);
    }

    fn quiet(&mut self, f: &mut Frame, left: &str, right: &str) {
        self.pair(f, left, right, DIM);
    }

    fn pair(&mut self, f: &mut Frame, left: &str, right: &str, color: Color) {
        let Some(row) = self.next() else { return };
        let room = (row.width as usize).saturating_sub(width(right) + usize::from(!right.is_empty()));
        f.render_widget(Line::styled(clip(left, room), color), row);
        right_text(f, row, right);
    }

    /// 막대는 `value`, 얇은 표시는 `peak`(둘 다 dB).
    fn meter(&mut self, f: &mut Frame, name: &str, value: f32, peak: f32, number: &str, color: Color) {
        let Some(row) = self.next() else { return };
        let name = if name.is_empty() { String::new() } else { format!("{name} ") };
        let tail = if number.is_empty() { 0 } else { 10 };
        let room = (row.width as usize).saturating_sub(width(&name) + tail);
        let scale = |v: f32| ((v - FLOOR) / -FLOOR).clamp(0.0, 1.0) * room as f32;
        let (fill, mark) = (scale(value).round() as usize, scale(peak) as usize);
        let bar = (0..room).map(|i| {
            let near = i as f32 / room as f32 * -FLOOR + FLOOR;
            let hot = if near >= -3.0 { HOT } else if near >= -9.0 { WARN } else { color };
            match i {
                i if i < fill => Span::styled("█", hot),
                i if mark > 0 && i == mark.min(room - 1) => Span::styled("▌", hot),
                _ => Span::styled("━", TRACK),
            }
        });
        let mut spans = vec![Span::styled(name, TEXT)];
        spans.extend(bar);
        f.render_widget(Line::from(spans), row);
        right_text(f, row, number);
    }
}

/// 줄 스타일은 줄 전체를 칠하므로, 왼쪽 글자를 덮지 않게 제 폭만큼만 그린다.
fn right_text(f: &mut Frame, row: Rect, text: &str) {
    let w = (width(text) as u16).min(row.width);
    f.render_widget(Line::styled(text, DIM), Rect { x: row.right() - w, width: w, ..row });
}

fn hertz(hz: f32) -> String {
    if hz < 1000.0 { format!("{hz:.0} Hz") } else { format!("{:.2} kHz", hz / 1000.0) }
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
    use crate::{apps::App, sound::tests::after};
    use ratatui::{Terminal, backend::TestBackend};

    fn playing() -> View {
        let mut view = View::new(false);
        let mut scene = Scene::new();
        view.sound = after(3.1, |s, dt| scene.update(s, dt));
        view.scene = scene;
        let app = |name: &str, peak, muted| App { name: name.into(), peak, volume: 0.8, muted };
        view.output = Some(Output {
            device: Some("아주 긴 이름의 스피커 장치입니다 (High Definition Audio)".into()),
            volume: 0.4,
            muted: false,
            apps: vec![app("discord", 0.0, true), app("chrome", 0.4, false), app("시스템 소리", 0.0, false)],
        });
        view
    }

    fn screen(w: u16, h: u16, view: &View) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut broken = View::new(true);
        broken.output = Some(Output::default());
        broken.error = Some("아주 긴 오류 설명 ".repeat(20));
        let mut views = [playing(), View::new(false), broken];
        for w in (1..=260).step_by(13) {
            for h in [1, 5, 19, 20, 24, 31, 61, 90] {
                for view in &mut views {
                    for kind in Kind::ALL {
                        view.kind = kind;
                        view.full = !view.full;
                        screen(w, h, view);
                    }
                }
            }
        }
    }

    #[test]
    fn all_panels_are_shown_at_common_sizes() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (120, 30), (200, 50)] {
            let s = screen(w, h, &playing());
            for word in ["스펙트럼", "파형", "출력", "볼륨40%", "왼쪽", "저음", "앱별소리", "chrome", "1개재생중"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &playing()).contains("터미널을키워"));
    }

    /// 눈으로 볼 때만 쓴다: `cargo test dump -- --ignored`
    #[test]
    #[ignore = "화면을 target/dump 에 파일로 남긴다"]
    fn dump_screens() {
        let mut view = playing();
        std::fs::create_dir_all("target/dump").unwrap();
        for (kind, theme) in Kind::ALL.into_iter().zip([Theme::Neon, Theme::Fire, Theme::Ocean]) {
            (view.kind, view.theme) = (kind, theme);
            for (w, h) in [(140, 42), (80, 24)] {
                let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
                t.draw(|f| view.draw(f)).unwrap();
                let hex = |c: Color| match c {
                    Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
                    _ => "000000".into(),
                };
                let cells = t.backend().buffer().content().iter();
                let text: Vec<_> = cells.map(|c| format!("{}{}{}", hex(c.fg), hex(c.bg), c.symbol())).collect();
                let rows: Vec<_> = text.chunks(w as usize).map(|r| r.join("\t")).collect();
                std::fs::write(format!("target/dump/{kind:?}-{w}.tsv"), rows.join("\n")).unwrap();
            }
        }
    }

    #[test]
    fn silence_and_errors_are_explained() {
        let mut view = View::new(false);
        for _ in 0..70 {
            view.update(0.033);
        }
        assert!(screen(120, 30, &view).contains("나는소리가없습니다"));
        view.error = Some("장치 없음".into());
        assert!(screen(120, 30, &view).contains("받지못했습니다"));
    }

    #[test]
    fn waveform_starts_at_a_rising_zero() {
        let wave: Vec<Sample> = (0..4096).map(|i| [(i as f32 * 0.05).sin(); 2]).collect();
        let i = trigger(&wave, 1200);
        assert!(wave[i - 1][0] <= 0.0 && wave[i][0] > 0.0 && i + 1200 <= 4096);
        assert_eq!(trigger(&vec![[0.0; 2]; 4096], 1200), 2896);
    }

    #[test]
    fn formatting() {
        assert_eq!(hertz(440.2), "440 Hz");
        assert_eq!(hertz(1234.0), "1.23 kHz");
        assert_eq!(clip("한글이름", 5), "한글…");
    }
}
