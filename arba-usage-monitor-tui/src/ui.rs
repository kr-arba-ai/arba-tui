//! 화면 배치와 그리기. 위에는 하루 도시, 아래에는 앱 순위와 요약을 둔다.

use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use chrono::{Datelike, Days, Local, NaiveDate, NaiveDateTime, Timelike};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};

use crate::{
    city::{self, Rgb, Scene},
    record::{self, DAY, Seg, Status},
};

pub const MIN_WIDTH: u16 = 72;
pub const MIN_HEIGHT: u16 = 20;
/// 다시 보기에서 하루가 지나가는 시간(초).
const REPLAY_SECS: f32 = 14.0;
const RELOAD: Duration = Duration::from_secs(3);

const BG: Color = Color::Rgb(12, 15, 32);
const LINE: Color = Color::Rgb(58, 62, 104);
const TEXT: Color = Color::Rgb(226, 228, 242);
const DIM: Color = Color::Rgb(146, 152, 188);
const TRACK: Color = Color::Rgb(32, 36, 66);
const SUN: Color = Color::Rgb(255, 208, 110);
const MOON: Color = Color::Rgb(160, 180, 255);
const HOT: Color = Color::Rgb(255, 110, 110);

/// 앱 색. 많이 쓰는 앱부터 차례로 나눠 준다.
const PALETTE: [Rgb; 12] = [
    [86, 180, 255],
    [255, 150, 80],
    [110, 220, 130],
    [220, 120, 255],
    [255, 214, 90],
    [255, 110, 140],
    [80, 225, 215],
    [170, 150, 255],
    [190, 220, 90],
    [255, 170, 210],
    [200, 160, 120],
    [170, 190, 210],
];

pub enum Source {
    Files(PathBuf),
    Demo,
}

pub struct View {
    source: Source,
    pub day: NaiveDate,
    pub focus: Option<usize>,
    /// 다시 보기를 시작한 때.
    pub replay: Option<Instant>,
    born: Instant,
    loaded: Option<Instant>,
    /// 보는 날로 끝나거나 오늘로 끝나는 7일. 오래된 날이 먼저다.
    week: Vec<(NaiveDate, Vec<Seg>)>,
    colors: HashMap<String, Rgb>,
    error: Option<String>,
}

impl View {
    pub fn new(source: Source) -> Self {
        let mut view = Self {
            source,
            day: NaiveDate::default(),
            focus: None,
            replay: None,
            born: Instant::now(),
            loaded: None,
            week: Vec::new(),
            colors: HashMap::new(),
            error: None,
        };
        view.day = view.now().date();
        view
    }

    pub fn now(&self) -> NaiveDateTime {
        let now = Local::now().naive_local();
        match self.source {
            Source::Files(_) => now,
            // 예시는 언제 열어도 볼 것이 많은 저녁으로 맞춘다.
            Source::Demo => now.date().and_hms_opt(21, 40, 0).unwrap_or(now),
        }
    }

    pub fn move_day(&mut self, days: i64) {
        let today = self.now().date();
        if let Some(d) = self.day.checked_add_signed(chrono::Duration::days(days)) {
            self.day = d.min(today);
        }
        self.focus = None;
        self.replay = None;
        self.loaded = None;
    }

    pub fn today(&mut self) {
        self.day = self.now().date();
        self.move_day(0);
    }

    pub fn move_focus(&mut self, step: isize) {
        let start = self.now().hour() as usize;
        self.focus = Some(match self.focus {
            Some(h) => (h as isize + step).rem_euclid(24) as usize,
            None if self.day == self.now().date() => start,
            None => 12,
        });
    }

    /// 자정이 지나면 오늘을 보던 화면은 새 날로 넘어간다.
    pub fn follow_midnight(&mut self, before: NaiveDate) {
        if self.day == before && self.now().date() != before {
            self.today();
        }
    }

    pub fn refresh(&mut self) {
        if self.loaded.is_some_and(|t| t.elapsed() < RELOAD) {
            return;
        }
        self.loaded = Some(Instant::now());
        self.error = None;
        let now = self.now();
        let today = now.date();
        let last = if (today - self.day).num_days() < 7 { today } else { self.day };
        self.week.clear();
        for back in (0..7).rev() {
            let Some(date) = last.checked_sub_days(Days::new(back)) else { continue };
            let segs = match &self.source {
                Source::Files(dir) => record::load(dir, date).unwrap_or_else(|e| {
                    self.error = Some(format!("기록을 읽지 못함: {e}"));
                    Vec::new()
                }),
                Source::Demo => {
                    let mut segs = demo(date);
                    segs.retain(|s| date < today || s.end <= now.num_seconds_from_midnight());
                    segs
                }
            };
            self.week.push((date, segs));
        }
        let all = totals(self.week.iter().flat_map(|w| &w.1), 0, DAY);
        for (app, _) in all {
            let next = PALETTE[self.colors.len() % PALETTE.len()];
            self.colors.entry(app).or_insert(next);
        }
    }

    fn color(&self, app: &str) -> Rgb {
        self.colors.get(app).copied().unwrap_or(PALETTE[11])
    }

    /// 화면에 보이는 시각(초). 이 뒤의 기록은 그리지 않는다.
    fn head(&mut self) -> u32 {
        let now = self.now();
        let end = if self.day == now.date() { now.num_seconds_from_midnight() } else { DAY };
        let Some(start) = self.replay else { return end };
        let at = (start.elapsed().as_secs_f32() / REPLAY_SECS * DAY as f32) as u32;
        if at >= end {
            self.replay = None;
        }
        at.min(end)
    }

    pub fn draw(&mut self, f: &mut Frame, status: &Status) {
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
        self.refresh();
        let head = self.head();
        let segs: &[Seg] = self.week.iter().find(|w| w.0 == self.day).map_or(&[], |w| &w.1);

        let lower = (area.height * 2 / 5).clamp(9, 16);
        let [top, town, axis, info, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(lower),
            Constraint::Length(1),
        ])
        .areas(area);

        let day_total = totals(segs, 0, head);
        let mut hours: [Vec<(Rgb, u32)>; 24] = Default::default();
        for (h, floors) in hours.iter_mut().enumerate() {
            let from = h as u32 * 3600;
            *floors = totals(segs, from, (from + 3600).min(head))
                .into_iter()
                .map(|(app, secs)| (self.color(&app), secs))
                .collect();
        }
        let scene = Scene {
            hours: &hours,
            head: head as f32 / 3600.0,
            focus: self.focus,
            time: self.born.elapsed().as_secs_f32(),
        };
        city::render(town, f.buffer_mut(), &scene);
        self.header(f, top, status);
        self.axis(f, axis, head);
        self.footer(f, foot, status);

        let mut widths = vec![Constraint::Fill(1), Constraint::Length(30)];
        if area.width >= 104 {
            widths.push(Constraint::Length(36));
        }
        let parts = Layout::horizontal(widths).split(info);
        match self.focus {
            Some(h) => {
                let from = h as u32 * 3600;
                let list = totals(segs, from, (from + 3600).min(head));
                self.ranking(f, parts[0], &format!("{h}시~{}시", h + 1), &list);
            }
            None => self.ranking(f, parts[0], "앱별 사용 시간", &day_total),
        }
        self.summary(f, parts[1], status, segs, head, &day_total);
        if let Some(&area) = parts.get(2) {
            self.week_panel(f, area);
        }
    }

    fn header(&self, f: &mut Frame, area: Rect, status: &Status) {
        let today = self.day == self.now().date();
        let mut spans = vec![
            Span::styled(" ARBA Usage Monitor", Style::new().fg(SUN).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {} ({})", self.day, weekday(self.day)), TEXT),
        ];
        if today {
            spans.push(Span::styled(" 오늘", SUN));
        }
        if self.replay.is_some() {
            spans.push(Span::styled("  ▶ 다시 보기", MOON));
        }
        f.render_widget(Line::from(spans), area);
        let (text, color) = match (&self.source, status) {
            (Source::Demo, _) => ("예시 데이터, 기록 안 함", DIM),
            (_, s) if s.error.is_some() => ("기록 오류", HOT),
            (_, s) if s.viewer => ("보기 전용, 다른 창이 기록 중", DIM),
            (_, s) if s.paused => ("기록 멈춤", HOT),
            _ => ("● 기록 중", Color::Rgb(110, 220, 130)),
        };
        right_text(f, area, &format!("{text} "), color);
    }

    fn axis(&self, f: &mut Frame, area: Rect, head: u32) {
        let w = area.width as usize;
        let mut marks = Vec::new();
        if let Some(h) = self.focus {
            marks.push((city::column(h, w), format!(" {h}시 "), MOON));
        }
        if head < DAY {
            let at = (head as usize * w / DAY as usize).saturating_sub(3);
            marks.push((at, format!(" {:02}:{:02} ", head / 3600, head / 60 % 60), SUN));
        }
        // 고른 시간, 지금 시각, 눈금 숫자 순으로 자리를 잡고 겹치면 뒤의 것을 뺀다.
        let mut taken: Vec<(usize, usize)> = Vec::new();
        let mut put = |at: usize, text: String, style: Style| {
            let from = at.min(w - width(&text));
            let to = from + width(&text);
            if taken.iter().all(|&(a, b)| to <= a || b <= from) {
                f.buffer_mut().set_string(area.x + from as u16, area.y, text, style);
                taken.push((from, to));
            }
        };
        for (at, text, color) in marks {
            put(at, text, Style::new().fg(BG).bg(color).add_modifier(Modifier::BOLD));
        }
        for h in (0..24).step_by(if w >= 120 { 1 } else { 3 }) {
            let color = if city::daylight(h as f32 + 0.5) > 0.5 { SUN } else { MOON };
            put(city::column(h, w), h.to_string(), Style::new().fg(color));
        }
    }

    fn footer(&self, f: &mut Frame, area: Rect, status: &Status) {
        let error = status.error.as_ref().map(|e| format!("기록하지 못함: {e}")).or(self.error.clone());
        if let Some(e) = error {
            f.render_widget(Line::styled(format!(" {}", clip(&e, area.width as usize - 2)), HOT), area);
            return;
        }
        let keys = [
            ("q", "끝내기"),
            ("←→", "시간"),
            ("↑↓", "날짜"),
            ("t", "오늘"),
            ("space", "다시 보기"),
            ("p", if status.paused { "기록 시작" } else { "기록 멈춤" }),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), Style::new().fg(SUN)));
            spans.push(Span::styled(format!("{what} "), DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn ranking(&self, f: &mut Frame, area: Rect, title: &str, list: &[(String, u32)]) {
        let total: u32 = list.iter().map(|a| a.1).sum();
        let inner = panel(f, area, title, &format!("{}개", list.len()), SUN);
        if list.is_empty() {
            f.render_widget(Paragraph::new("아직 기록이 없습니다").style(DIM), inner);
            return;
        }
        let name_room = (inner.width as usize * 2 / 5).min(28);
        for (row, (app, secs)) in inner.rows().zip(list) {
            let [r, g, b] = self.color(app);
            let color = Color::Rgb(r, g, b);
            let name = clip(app, name_room);
            let pad = " ".repeat(name_room - width(&name));
            let share = *secs as f32 / total as f32;
            let time = format!(" {} {:>3.0}%", right(&duration(*secs), 11), share * 100.0);
            let room = (inner.width as usize).saturating_sub(name_room + 3 + width(&time));
            // 막대는 1위를 기준으로 길이를 잡아 차이가 잘 보이게 한다.
            let (bar, rest) = bar(*secs as f32 / list[0].1 as f32, room);
            let line = Line::from(vec![
                Span::styled("■ ", color),
                Span::styled(format!("{name}{pad} "), TEXT),
                Span::styled(bar + &rest, Style::new().fg(color).bg(TRACK)),
                Span::styled(time, DIM),
            ]);
            f.render_widget(line, row);
        }
    }

    fn summary(
        &self,
        f: &mut Frame,
        area: Rect,
        status: &Status,
        segs: &[Seg],
        head: u32,
        list: &[(String, u32)],
    ) {
        let inner = panel(f, area, "요약", "", MOON);
        let total: u32 = list.iter().map(|a| a.1).sum();
        let (mut day, mut night) = (0, 0);
        let mut busiest = (0, 0);
        for h in 0..24 {
            let from = h * 3600;
            let used = clipped(segs, from, (from + 3600).min(head));
            if (6..18).contains(&h) { day += used } else { night += used }
            if used > busiest.1 {
                busiest = (h, used);
            }
        }
        let clock = |t: u32| format!("{:02}:{:02}", t / 3600, t / 60 % 60);
        let mut rows = vec![("합계", duration(total), SUN)];
        if matches!(self.source, Source::Files(_)) {
            let app = status.app.clone().unwrap_or_else(|| "자리 비움".into());
            rows.push(("지금", app, TEXT));
        }
        rows.push(("낮 (6~18시)", duration(day), SUN));
        rows.push(("밤", duration(night), MOON));
        if busiest.1 > 0 {
            rows.push(("가장 바쁜 때", format!("{}시~{}시", busiest.0, busiest.0 + 1), TEXT));
        }
        let start = segs.iter().map(|s| s.start).min().filter(|&t| t < head);
        if let Some(t) = start {
            rows.push(("첫 사용", clock(t), TEXT));
        }
        for (row, (label, value, color)) in inner.rows().zip(rows) {
            let value = clip(&value, (row.width as usize).saturating_sub(width(label) + 1));
            f.render_widget(Line::styled(label, DIM), row);
            right_text(f, row, &value, color);
        }
    }

    fn week_panel(&self, f: &mut Frame, area: Rect) {
        let sums: Vec<u32> = self.week.iter().map(|w| clipped(&w.1, 0, DAY)).collect();
        let recorded = sums.iter().filter(|&&s| s > 0).count() as u32;
        let note = match recorded {
            0 => String::new(),
            n => format!("평균 {}", duration(sums.iter().sum::<u32>() / n)),
        };
        let inner = panel(f, area, "7일", &note, MOON);
        let max = sums.iter().copied().max().unwrap_or(0).max(1);
        for (row, ((date, _), &sum)) in inner.rows().zip(self.week.iter().zip(&sums)) {
            let label = format!("{:02}/{:02} {} ", date.month(), date.day(), weekday(*date));
            let used = if sum == 0 { "-".into() } else { duration(sum) };
            let time = format!(" {}", right(&used, 11));
            let room = (row.width as usize).saturating_sub(width(&label) + width(&time));
            let (bar, rest) = bar(sum as f32 / max as f32, room);
            let picked = *date == self.day;
            let color = if picked { SUN } else { Color::Rgb(104, 112, 176) };
            let line = Line::from(vec![
                Span::styled(label, if picked { SUN } else { DIM }),
                Span::styled(bar + &rest, Style::new().fg(color).bg(TRACK)),
                Span::styled(time, if picked { TEXT } else { DIM }),
            ]);
            f.render_widget(line, row);
        }
    }
}

/// from부터 to까지의 앱별 시간. 많이 쓴 앱이 먼저다.
fn totals<'a>(segs: impl IntoIterator<Item = &'a Seg>, from: u32, to: u32) -> Vec<(String, u32)> {
    let mut sums: HashMap<&str, u32> = HashMap::new();
    for s in segs {
        let secs = overlap(s, from, to);
        if secs > 0 {
            *sums.entry(&s.app).or_default() += secs;
        }
    }
    let mut list: Vec<(String, u32)> = sums.into_iter().map(|(a, s)| (a.to_owned(), s)).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

fn clipped(segs: &[Seg], from: u32, to: u32) -> u32 {
    segs.iter().map(|s| overlap(s, from, to)).sum()
}

fn overlap(s: &Seg, from: u32, to: u32) -> u32 {
    s.end.min(to).saturating_sub(s.start.max(from))
}

/// 화면을 미리 볼 때 쓰는 꾸며 낸 하루. 같은 날짜는 늘 같다.
fn demo(date: NaiveDate) -> Vec<Seg> {
    const APPS: [&str; 7] =
        ["코드 편집기", "웹 브라우저", "터미널", "메신저", "음악 플레이어", "문서 작성기", "게임"];
    let seed = date.num_days_from_ce() as usize;
    let mut out = Vec::new();
    for h in 0..24usize {
        let busy = match h {
            0 => 0.5,
            1..=7 => 0.0,
            12 | 18 => 0.35,
            8 | 23 => 0.55,
            _ => 0.95,
        };
        for slot in 0..12usize {
            let r = |salt: usize| city::noise(seed * 24 + h, slot, 100 + salt);
            if r(0) >= busy {
                continue;
            }
            // 낮에는 일, 저녁에는 노는 앱이 많다.
            let pick = (r(1) * r(1) * 6.0) as usize;
            let app = if h >= 19 || h == 0 { [6, 1, 4, 3, 6, 1][pick] } else { [0, 1, 2, 3, 5, 0][pick] };
            let start = (h * 3600 + slot * 300) as u32;
            out.push(Seg { start, end: start + 300, app: APPS[app].into() });
        }
    }
    out
}

fn weekday(date: NaiveDate) -> &'static str {
    ["월", "화", "수", "목", "금", "토", "일"][date.weekday().num_days_from_monday() as usize]
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, color: Color) -> Rect {
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(LINE)
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ));
    if !note.is_empty() {
        block = block.title(Line::styled(format!(" {note} "), DIM).alignment(Alignment::Right));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// 같은 줄 왼쪽에 이미 쓴 글자의 색을 덮지 않고 오른쪽에 쓴다.
fn right_text(f: &mut Frame, row: Rect, text: &str, color: Color) {
    let w = (width(text) as u16).min(row.width);
    let area = Rect { x: row.right() - w, width: w, ..row };
    f.render_widget(Line::styled(text, color), area);
}

/// 채운 막대와 나머지 빈칸.
fn bar(share: f32, room: usize) -> (String, String) {
    let eighths = (share.clamp(0.0, 1.0) * room as f32 * 8.0).round() as usize;
    let mut bar = "█".repeat(eighths / 8);
    if !eighths.is_multiple_of(8) {
        bar.push(['▏', '▎', '▍', '▌', '▋', '▊', '▉'][eighths % 8 - 1]);
    }
    (bar, " ".repeat(room - eighths.div_ceil(8)))
}

fn duration(secs: u32) -> String {
    match (secs / 3600, secs / 60 % 60) {
        (0, 0) => format!("{secs}초"),
        (0, m) => format!("{m}분"),
        (h, m) => format!("{h}시간 {m}분"),
    }
}

fn right(text: &str, room: usize) -> String {
    " ".repeat(room.saturating_sub(width(text))) + text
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
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(w: u16, h: u16, view: &mut View, status: &Status) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f, status)).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    fn empty() -> View {
        View::new(Source::Files(std::env::temp_dir().join("arba-usage-no-such-folder")))
    }

    #[test]
    fn every_size_draws_without_panic() {
        let status = Status { app: Some("아주 긴 이름의 프로그램 이름입니다 정말로".into()), ..Default::default() };
        for mut view in [View::new(Source::Demo), empty()] {
            for focus in [None, Some(0), Some(23)] {
                view.focus = focus;
                for w in (1..=260).step_by(9) {
                    for h in [1, 5, 19, 20, 24, 30, 61, 90] {
                        screen(w, h, &mut view, &status);
                    }
                }
            }
        }
    }

    #[test]
    fn shows_apps_and_summary() {
        let status = Status::default();
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (140, 40)] {
            let s = screen(w, h, &mut View::new(Source::Demo), &status);
            for word in ["앱별사용시간", "요약", "합계", "게임", "예시데이터", "21:40"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(140, 40, &mut View::new(Source::Demo), &status).contains("7일"));
        assert!(screen(100, 30, &mut empty(), &status).contains("아직기록이없습니다"));
        let failed = Status { error: Some("디스크 꽉 참".into()), ..Default::default() };
        assert!(screen(100, 30, &mut empty(), &failed).contains("디스크꽉참"));
    }

    #[test]
    fn moving_days_and_hours() {
        let mut v = View::new(Source::Demo);
        let today = v.day;
        v.move_day(1);
        assert_eq!(v.day, today);
        v.move_day(-30);
        v.refresh();
        assert_eq!(v.week.last().unwrap().0, v.day);
        assert_eq!(v.head(), DAY);
        v.move_focus(1);
        assert_eq!(v.focus, Some(12));
        v.focus = Some(0);
        v.move_focus(-1);
        assert_eq!(v.focus, Some(23));
        v.today();
        assert_eq!((v.day, v.focus), (today, None));
    }

    #[test]
    fn totals_split_by_hour() {
        let segs = [
            Seg { start: 3500, end: 3700, app: "a".into() },
            Seg { start: 3700, end: 4300, app: "b".into() },
        ];
        assert_eq!(totals(&segs, 0, 3600), [("a".into(), 100)]);
        assert_eq!(totals(&segs, 3600, 7200), [("b".into(), 600), ("a".into(), 100)]);
        assert_eq!(clipped(&segs, 0, 4000), 500);
    }

    #[test]
    fn formatting() {
        assert_eq!(duration(59), "59초");
        assert_eq!(duration(7980), "2시간 13분");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(bar(0.5, 4), ("██".into(), "  ".into()));
    }
}
