//! 화면 배치와 그리기. 위에는 서버마다 심전도 한 줄, 아래에는 고른 서버의 수치와 장애 기록을 둔다.

use chrono::{DateTime, Local};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, Wrap},
};

use crate::{
    ecg::{self, Mode, Rgb, Trace, color},
    monitor::{Lane, Monitor, State},
};

pub const MIN_WIDTH: u16 = 72;
pub const MIN_HEIGHT: u16 = 18;
const MIN_LANE: u16 = 5;
const VITALS: u16 = 22;

const PAPER: Rgb = [8, 13, 18];
const BG: Color = Color::Rgb(PAPER[0], PAPER[1], PAPER[2]);
const LINE: Color = Color::Rgb(40, 62, 70);
const TEXT: Color = Color::Rgb(214, 228, 232);
const DIM: Color = Color::Rgb(128, 152, 164);
const ACCENT: Color = Color::Rgb(72, 236, 130);
const HOT: Color = Color::Rgb(255, 78, 88);

pub struct View {
    pub selected: usize,
    pub mode: Mode,
    pub dots_per_sec: f64,
    pub sound: bool,
    pub demo: bool,
    /// 설정 파일 위치
    pub path: String,
    pub error: Option<String>,
}

impl View {
    pub fn draw(&self, f: &mut Frame, m: &Monitor, now: f64, clock: DateTime<Local>) {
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
        let detail_height = if area.height >= 26 { 8 } else { 6 };
        let [head, body, detail, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(detail_height),
            Constraint::Length(1),
        ])
        .areas(area);
        self.header(f, head, m, clock);
        self.footer(f, foot);
        if m.lanes.is_empty() {
            self.empty(f, body.union(detail));
            return;
        }

        let selected = self.selected.min(m.lanes.len() - 1);
        let shown = usize::from(body.height / MIN_LANE).clamp(1, m.lanes.len());
        // 고른 서버가 항상 보이도록 쪽 단위로 넘긴다. 마지막 쪽은 꽉 채운다.
        let first = (selected / shown * shown).min(m.lanes.len() - shown);
        let trace = Trace { now, dots_per_sec: self.dots_per_sec, mode: self.mode };
        let areas = Layout::vertical(vec![Constraint::Fill(1); shown]).split(body);
        for (i, area) in areas.iter().enumerate() {
            let i = first + i;
            lane(f, *area, &m.lanes[i], &trace, i == selected);
        }
        let [left, right] = Layout::horizontal([Constraint::Fill(1); 2]).areas(detail);
        vitals(f, left, &m.lanes[selected]);
        outages(f, right, m, clock);
    }

    fn header(&self, f: &mut Frame, area: Rect, m: &Monitor, clock: DateTime<Local>) {
        let count = |s: State| m.lanes.iter().filter(|l| l.state() == s).count();
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut spans = vec![Span::styled(" ♥ ARBA Server Monitor ", bold.fg(ACCENT))];
        if self.demo {
            spans.push(Span::styled(" 데모: 가짜 서버 ", bold.fg(BG).bg(color(ecg::rgb(State::Slow)))));
        }
        for state in [State::Ok, State::Slow, State::Unstable, State::Down] {
            let n = count(state);
            if n > 0 {
                spans.push(Span::styled(format!("  {} {n}", word(state)), color(ecg::rgb(state))));
            }
        }
        f.render_widget(Line::from(spans), area);
        let time = clock.format("%H:%M:%S ").to_string();
        right_text(f, area, &time, DIM);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        if let Some(e) = &self.error {
            let text = clip(&format!(" 설정 오류: {e} (이전 목록으로 계속 감시 중)"), area.width.into());
            f.render_widget(Line::styled(text, HOT), area);
            return;
        }
        let keys = [
            ("q", "끝내기"),
            ("↑↓", "선택"),
            ("r", "확인"),
            ("e", "주소 편집"),
            ("v", if self.mode == Mode::Sweep { "흘리기" } else { "훑기" }),
            ("←→", "속도"),
            ("s", if self.sound { "소리 끄기" } else { "소리 켜기" }),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!("{key} "), ACCENT));
            spans.push(Span::styled(format!("{what}  "), DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn empty(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "감시할 서버가 없습니다", "", TEXT, false);
        let code = Style::new().fg(ACCENT);
        let lines = vec![
            Line::raw(""),
            Line::raw("e를 누르면 설정 파일이 열립니다. 이렇게 적고 저장하면 바로 시작합니다."),
            Line::raw(""),
            Line::styled("  [[server]]", code),
            Line::styled("  name = \"내 사이트\"", code),
            Line::styled("  url = \"https://example.com\"", code),
            Line::raw(""),
            Line::styled(format!("설정 파일: {}", self.path), DIM),
            Line::styled("먼저 구경하려면 --demo 옵션으로 실행하세요.", DIM),
        ];
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    }
}

fn word(state: State) -> &'static str {
    match state {
        State::Waiting => "확인 중",
        State::Ok => "정상",
        State::Slow => "느림",
        State::Unstable => "불안정",
        State::Down => "장애",
    }
}

fn lane(f: &mut Frame, area: Rect, lane: &Lane, trace: &Trace, selected: bool) {
    let state = lane.state();
    let ink = color(ecg::rgb(state));
    let inner = panel(f, area, &lane.target.name, &lane.target.probe.label(), ink, selected);
    let [wave, side] =
        Layout::horizontal([Constraint::Fill(1), Constraint::Length(VITALS)]).areas(inner);
    trace.render(wave, f.buffer_mut(), lane, PAPER);

    let last = lane.history.back();
    let bold = Style::new().fg(ink).add_modifier(Modifier::BOLD);
    let number = match last {
        Some(c) if c.alive() => format!("{:.0}", c.outcome.ms),
        _ => "--".into(),
    };
    let ms = if number == "--" { "  " } else { "ms" };
    let mut lines = Vec::new();
    // 큰 숫자는 한 자리에 네 칸을 쓴다.
    if side.height >= 5 && number.len() * 4 + 3 <= usize::from(side.width) {
        for row in 0..3 {
            let big: String = number.chars().map(|c| format!("{} ", digit(c)[row])).collect();
            let unit = if row == 2 { ms } else { "  " };
            lines.push(Line::from(vec![Span::styled(big, bold), Span::styled(unit, DIM)]));
        }
    } else {
        lines.push(Line::from(vec![Span::styled(number, bold), Span::styled(format!(" {ms}"), DIM)]));
    }
    let why = last.and_then(|c| c.outcome.error.as_deref()).unwrap_or("");
    let status = clip(&format!("{} {why}", word(state)), side.width.into());
    lines.push(Line::styled(status.trim_end().to_owned(), bold));
    if let Some(up) = lane.uptime() {
        lines.push(Line::styled(format!("성공률 {}", percent(up)), DIM));
    }
    f.render_widget(Paragraph::new(lines).alignment(Alignment::Right), side);
}

fn vitals(f: &mut Frame, area: Rect, lane: &Lane) {
    let inner = panel(f, area, &lane.target.name, "이번 실행 기준", TEXT, false);
    let summary = lane.summary();
    let ms = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.0} ms"));
    let last = lane.history.back();
    let code = last.and_then(|c| c.outcome.code).map_or(String::new(), |c| format!("HTTP {c}"));
    let t = &lane.target;
    let rows = [
        ("평균 / 최대", format!("{} / {}", ms(summary.as_ref().map(|s| s.average)), ms(summary.as_ref().map(|s| s.max)))),
        ("95%가 이 안에 응답", ms(summary.as_ref().map(|s| s.p95))),
        ("확인 / 실패", format!("{}회 / {}회", lane.total, lane.total - lane.good)),
        ("마지막 응답", if code.is_empty() { "-".into() } else { code }),
        ("확인 간격 / 제한", format!("{}초 / {}초", t.interval.as_secs_f64(), t.timeout.as_secs_f64())),
        ("느림 기준", ms(Some(t.slow_ms))),
    ];
    for (row, (label, value)) in inner.rows().zip(rows) {
        f.render_widget(Line::styled(label, DIM), row);
        right_text(f, row, &value, TEXT);
    }
}

fn outages(f: &mut Frame, area: Rect, m: &Monitor, clock: DateTime<Local>) {
    let open = m.outages.iter().filter(|o| o.end.is_none()).count();
    let note = if open > 0 { format!("진행 중 {open}건") } else { String::new() };
    let title = if open > 0 { HOT } else { TEXT };
    let inner = panel(f, area, "장애 기록", &note, title, false);
    if m.outages.is_empty() {
        f.render_widget(Line::styled("장애가 없습니다", DIM), inner);
        return;
    }
    for (row, o) in inner.rows().zip(m.outages.iter().rev()) {
        let secs = (o.end.unwrap_or(clock) - o.start).num_seconds().max(0);
        let (mark, ink) = if o.end.is_some() { ("복구", DIM) } else { ("진행", HOT) };
        let right = format!("{mark} {}", duration(secs as u64));
        let room = usize::from(row.width).saturating_sub(width(&right) + 1);
        let left = format!("{} {} {}", o.start.format("%m-%d %H:%M:%S"), o.name, o.reason);
        f.render_widget(Line::styled(clip(&left, room), if o.end.is_some() { DIM } else { TEXT }), row);
        right_text(f, row, &right, ink);
    }
}

/// Line은 그리는 영역 전체의 색을 바꾸므로, 왼쪽 글자를 건드리지 않게 자기 폭에만 그린다.
fn right_text(f: &mut Frame, row: Rect, text: &str, ink: Color) {
    let w = (width(text) as u16).min(row.width);
    f.render_widget(Line::styled(text, ink), Rect { x: row.right() - w, width: w, ..row });
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, ink: Color, selected: bool) -> Rect {
    let total = usize::from(area.width);
    let title = clip(title, total.saturating_sub(8));
    let room = total.saturating_sub(width(&title) + 7);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(if selected { DIM } else { LINE })
        .title(Line::styled(
            format!(" {}{title} ", if selected { "▶ " } else { "" }),
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        ));
    let note = clip(note, room.saturating_sub(2));
    if !note.is_empty() {
        block = block.title(Line::styled(format!(" {note} "), DIM).alignment(Alignment::Right));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

fn digit(c: char) -> [&'static str; 3] {
    match c {
        '0' => ["█▀█", "█ █", "▀▀▀"],
        '1' => ["▀█ ", " █ ", "▀▀▀"],
        '2' => ["▀▀█", "█▀▀", "▀▀▀"],
        '3' => ["▀▀█", " ▀█", "▀▀▀"],
        '4' => ["█ █", "▀▀█", "  ▀"],
        '5' => ["█▀▀", "▀▀█", "▀▀▀"],
        '6' => ["█▀▀", "█▀█", "▀▀▀"],
        '7' => ["▀▀█", "  █", "  ▀"],
        '8' => ["█▀█", "█▀█", "▀▀▀"],
        '9' => ["█▀█", "▀▀█", "▀▀▀"],
        _ => ["   ", "▀▀▀", "   "],
    }
}

/// 실패가 있었는데 반올림으로 100%가 되지 않게 내림한다.
fn percent(v: f64) -> String {
    if v >= 100.0 { "100%".into() } else { format!("{:.1}%", (v * 10.0).floor() / 10.0) }
}

fn duration(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s}초"),
        (0, 0, _) => format!("{m}분 {s}초"),
        (0, _, _) => format!("{h}시간 {m}분"),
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
    use crate::monitor::tests::{feed, offline};
    use ratatui::{Terminal, backend::TestBackend};

    fn view() -> View {
        View {
            selected: 0,
            mode: Mode::Sweep,
            dots_per_sec: 8.0,
            sound: false,
            demo: false,
            path: "servers.toml".into(),
            error: None,
        }
    }

    fn sample() -> Monitor {
        let mut m = offline(&["블로그", "아주 긴 이름의 서버입니다 정말로 아주 긴 이름", "API", "죽은서버"]);
        for i in 0..20 {
            let t = i as f64 * 5.0;
            feed(&mut m, 0, t, 128.0, None);
            feed(&mut m, 1, t, 123456.0, None);
            feed(&mut m, 2, t, 80.0, (i == 5 || i == 6).then_some("HTTP 503"));
            feed(&mut m, 3, t, 80.0, Some("연결 거부"));
        }
        m
    }

    fn screen(w: u16, h: u16, view: &View, m: &Monitor) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f, m, 100.0, Local::now())).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let monitors = [sample(), offline(&[]), offline(&["a"])];
        for mode in [Mode::Sweep, Mode::Scroll] {
            for w in (1..=260).step_by(7) {
                for h in [1, 5, 17, 18, 24, 26, 40, 90] {
                    for m in &monitors {
                        screen(w, h, &View { mode, selected: 9, ..view() }, m);
                    }
                }
            }
        }
    }

    #[test]
    fn common_sizes_show_what_matters() {
        let m = sample();
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (120, 30), (200, 50)] {
            let s = screen(w, h, &view(), &m);
            for text in ["블로그", "정상2", "장애1", "장애기록", "진행", "성공률100%", "평균/최대"] {
                assert!(s.contains(text), "{w}x{h}: {text}\n{s}");
            }
        }
        // 좁아서 안 보이던 서버도 고르면 나온다.
        assert!(!screen(72, 18, &view(), &m).contains("▶죽은서버"));
        assert!(screen(72, 18, &View { selected: 3, ..view() }, &m).contains("▶죽은서버"));
        assert!(screen(50, 10, &view(), &m).contains("터미널을키워"));
    }

    #[test]
    fn empty_list_and_errors_are_explained() {
        let s = screen(100, 30, &view(), &offline(&[]));
        assert!(s.contains("[[server]]") && s.contains("servers.toml"));
        let v = View { error: Some("3번째 줄".into()), ..view() };
        assert!(screen(100, 30, &v, &sample()).contains("설정오류:3번째줄"));
    }

    #[test]
    fn right_side_text_keeps_left_colors() {
        let mut t = Terminal::new(TestBackend::new(120, 30)).unwrap();
        t.draw(|f| view().draw(f, &sample(), 100.0, Local::now())).unwrap();
        let buf = t.backend().buffer();
        assert_eq!(buf[(3, 0)].fg, ACCENT);
        assert_eq!(buf[(118, 0)].fg, DIM);
    }

    #[test]
    fn formatting() {
        assert_eq!(percent(99.99), "99.9%");
        assert_eq!(percent(100.0), "100%");
        assert_eq!(duration(59), "59초");
        assert_eq!(duration(3700), "1시간 1분");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip("abc", 0), "");
    }
}
