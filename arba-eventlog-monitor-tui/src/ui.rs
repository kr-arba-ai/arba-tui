//! 화면 배치와 그리기. 비가 내리는 자리를 가장 크게 두고 옆과 아래에 정보를 둔다.

use std::collections::HashMap;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

use crate::{
    event::{Event, Kind},
    log::{self, DAYS, Msg},
    rain::{self, BACKGROUND, Rain, Word, fade, glyph, hash},
};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
const MAX_EVENTS: usize = 10_000;
/// 자막이 떠 있는 시간과 다음 자막까지 비워 두는 시간(초)
const CAPTION: f32 = 7.0;
const CAPTION_GAP: f32 = 2.5;

const BG: Color = Color::Rgb(BACKGROUND[0], BACKGROUND[1], BACKGROUND[2]);
const LINE: Color = Color::Rgb(26, 84, 48);
const TEXT: Color = Color::Rgb(206, 240, 214);
const DIM: Color = Color::Rgb(112, 164, 128);
const ACCENT: Color = Color::Rgb(80, 240, 130);
const SELECTED: Color = Color::Rgb(18, 62, 36);

/// 목록 한 줄. 묶어 볼 때는 같은 문제 여러 건이다.
struct Row {
    /// 가장 최근 것의 위치
    at: usize,
    count: usize,
    first: i64,
}

struct Caption {
    kind: Option<Kind>,
    lines: [String; 3],
    age: f32,
}

pub struct View {
    pub paused: bool,
    pub full: bool,
    pub grouped: bool,
    pub week: bool,
    /// 이보다 가벼운 것은 목록과 비에서 뺀다.
    pub least: Kind,
    pub selected: usize,
    host: String,
    ready: bool,
    error: Option<String>,
    /// 최신순
    events: Vec<Event>,
    rows: Vec<Row>,
    /// 자주 나는 순서
    frequent: Vec<Row>,
    words: Vec<Word>,
    rain: Rain,
    caption: Option<Caption>,
    /// 다음 자막까지 남은 시간
    wait: f32,
    next: usize,
    since_rebuild: f32,
}

impl View {
    pub fn new(host: String) -> Self {
        Self {
            paused: false,
            full: false,
            grouped: true,
            week: true,
            least: Kind::Warning,
            selected: 0,
            host,
            ready: false,
            error: None,
            events: Vec::new(),
            rows: Vec::new(),
            frequent: Vec::new(),
            words: Vec::new(),
            rain: Rain::new(log::now() as u64),
            caption: None,
            wait: 1.0,
            next: 0,
            since_rebuild: 0.0,
        }
    }

    pub fn receive(&mut self, msg: Msg) {
        match msg {
            Msg::Past(e) => self.events.extend(e),
            Msg::PastDone => self.ready = true,
            Msg::Live(e) => {
                if e.kind >= self.least {
                    self.rain.burst(&Word { text: e.name(), kind: e.kind });
                    // 여러 건이 한꺼번에 오면 가장 심한 것을 남긴다.
                    let keep = self.caption.as_ref().is_some_and(|c| c.age < 1.5 && c.kind > Some(e.kind));
                    if !keep {
                        let head = format!("방금 새로 생긴 {}", e.kind.name());
                        // 멈춘 화면에서는 글자가 풀리지 않으므로 다 풀린 상태로 둔다.
                        let age = if self.paused { 3.0 } else { 0.0 };
                        self.caption =
                            Some(Caption { kind: Some(e.kind), lines: [head, e.name(), e.title.clone()], age });
                    }
                }
                self.events.push(e);
            }
            Msg::Failed(e) => self.error = Some(e),
        }
    }

    /// 받은 이벤트를 반영한다. 고른 줄은 목록이 밀려도 같은 문제를 따라간다.
    pub fn rebuild(&mut self) {
        let key = |e: &Event| (e.provider.clone(), e.id, e.subject.clone(), e.channel.clone(), e.record);
        let old = (self.selected > 0)
            .then(|| self.rows.get(self.selected).map(|r| key(&self.events[r.at])))
            .flatten();

        let now = log::now();
        self.events.retain(|e| e.time >= now - DAYS * DAY);
        self.events.sort_by(|a, b| b.time.cmp(&a.time).then(b.record.cmp(&a.record)));
        self.events.truncate(MAX_EVENTS);

        let from = self.from();
        let shown = |e: &Event| e.time >= from && e.kind >= self.least;
        let mut groups: Vec<Row> = Vec::new();
        let mut index = HashMap::new();
        for (at, e) in self.events.iter().enumerate().filter(|(_, e)| shown(e)) {
            let i = *index.entry((e.provider.as_str(), e.id, e.subject.as_str())).or_insert_with(|| {
                groups.push(Row { at, count: 0, first: e.time });
                groups.len() - 1
            });
            groups[i].count += 1;
            groups[i].first = e.time;
        }
        // 심한 것을 비에 더 자주 넣는다.
        self.words = groups
            .iter()
            .take(40)
            .flat_map(|r| {
                let e = &self.events[r.at];
                let weight = match e.kind {
                    Kind::Critical | Kind::Crash => 4,
                    Kind::Error => 2,
                    Kind::Warning => 1,
                };
                vec![Word { text: e.name(), kind: e.kind }; weight]
            })
            .collect();
        self.frequent = groups.iter().map(|r| Row { ..*r }).collect();
        self.frequent.sort_by_key(|r| std::cmp::Reverse(r.count));
        self.rows = if self.grouped {
            groups
        } else {
            let all = self.events.iter().enumerate().filter(|(_, e)| shown(e));
            all.map(|(at, e)| Row { at, count: 1, first: e.time }).collect()
        };

        self.selected = old
            .and_then(|(provider, id, subject, channel, record)| {
                self.rows.iter().position(|r| {
                    let e = &self.events[r.at];
                    e.id == id
                        && e.provider == provider
                        && e.subject == subject
                        && (self.grouped || (e.record == record && e.channel == channel))
                })
            })
            .unwrap_or(self.selected)
            .min(self.rows.len().saturating_sub(1));
        self.since_rebuild = 0.0;
    }

    pub fn step(&mut self, dt: f32, area: Rect) {
        self.since_rebuild += dt;
        // 시간이 지나 범위를 벗어난 것을 뺀다.
        if self.since_rebuild > 30.0 {
            self.rebuild();
        }
        if self.paused {
            return;
        }
        self.rain.step(dt, self.split(area).0, &self.words);
        match &mut self.caption {
            Some(c) if c.age < CAPTION => c.age += dt,
            Some(_) => {
                self.caption = None;
                self.wait = CAPTION_GAP;
            }
            None => {
                self.wait -= dt;
                if self.wait <= 0.0 && self.ready {
                    self.caption = Some(self.replay());
                }
            }
        }
    }

    /// 새 이벤트가 없을 때 돌려 보여줄 자막. 심한 문제를 최근 것부터 고른다.
    fn replay(&mut self) -> Caption {
        let mut pool: Vec<&Row> = self.frequent.iter().collect();
        pool.sort_by_key(|r| (std::cmp::Reverse(self.events[r.at].kind), r.at));
        pool.truncate(8);
        if pool.is_empty() {
            let range = if self.week { "최근 7일" } else { "최근 24시간" };
            let lines = [range.into(), "문제 없음".into(), "기록된 오류가 없어요".into()];
            return Caption { kind: None, lines, age: 0.0 };
        }
        let row = pool[self.next % pool.len()];
        let e = &self.events[row.at];
        let head = format!("{} · {} · {}번", e.kind.name(), ago(e.time), row.count);
        self.next += 1;
        Caption { kind: Some(e.kind), lines: [head, e.name(), e.title.clone()], age: 0.0 }
    }

    fn from(&self) -> i64 {
        log::now() - if self.week { DAYS * DAY } else { DAY }
    }

    /// (비, 옆 패널, 아래 패널). 비만 볼 때 뒤의 둘은 비어 있다.
    fn split(&self, area: Rect) -> (Rect, Rect, Rect) {
        let body = Rect {
            y: area.y + 1.min(area.height),
            height: area.height.saturating_sub(2),
            ..area
        };
        if self.full {
            return (body, Rect::default(), Rect::default());
        }
        let bottom = (body.height * 2 / 5).max(9);
        let [top, bottom] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(bottom)]).areas(body);
        let side = (body.width / 3).clamp(30, 50);
        let [rain, side] =
            Layout::horizontal([Constraint::Fill(1), Constraint::Length(side)]).areas(top);
        (rain, side, bottom)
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
        let (rain, side, bottom) = self.split(area);
        self.rain.draw(rain, f.buffer_mut());
        self.draw_caption(f, rain);
        self.header(f, Rect { height: 1, ..area });
        self.footer(f, Rect { y: area.bottom() - 1, height: 1, ..area });
        if self.full {
            return;
        }
        let [summary, time, rest] =
            Layout::vertical([Constraint::Length(6), Constraint::Length(7), Constraint::Fill(1)])
                .areas(side);
        self.summary_panel(f, summary);
        if time.height == 7 {
            self.time_panel(f, time);
        }
        if rest.height >= 8 {
            let [frequent, crash] = Layout::vertical([Constraint::Fill(1); 2]).areas(rest);
            self.frequent_panel(f, frequent, "자주 나는 문제", |_| true);
            self.frequent_panel(f, crash, "자주 죽는 앱과 서비스", |k| k == Kind::Crash);
        } else if rest.height >= 3 {
            self.frequent_panel(f, rest, "자주 나는 문제", |_| true);
        }
        let [list, detail] =
            Layout::horizontal([Constraint::Fill(3), Constraint::Fill(2)]).areas(bottom);
        self.list_panel(f, list);
        self.detail_panel(f, detail);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let title = Style::new().fg(ACCENT).add_modifier(Modifier::BOLD);
        let left = Line::from(vec![
            Span::styled(" ARBA Event Log Monitor", title),
            Span::styled(format!("  {}", self.host), TEXT),
        ]);
        let room = (area.width as usize).saturating_sub(left.width() + 2);
        f.render_widget(left, area);
        let state = match &self.error {
            Some(e) => Span::styled(clip(&format!("로그를 읽지 못함: {e}"), room), paint(Kind::Crash)),
            None if !self.ready => Span::styled(format!("지난 기록 읽는 중 {}건", self.events.len()), DIM),
            None if self.paused => Span::styled("비 멈춤", paint(Kind::Warning)),
            None => Span::styled("● 실시간 감시 중", ACCENT),
        };
        f.render_widget(Line::from(vec![state, Span::raw(" ")]).alignment(Alignment::Right), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let least = match self.least {
            Kind::Warning => "전부",
            Kind::Error => "오류부터",
            _ => "충돌부터",
        };
        let keys = [
            ("q", "끝내기".to_owned()),
            ("↑↓", "고르기".to_owned()),
            ("f", format!("보기: {least}")),
            ("t", format!("기간: {}", if self.week { "7일" } else { "24시간" })),
            ("g", if self.grouped { "하나씩 보기" } else { "묶어 보기" }.to_owned()),
            ("z", if self.full { "패널 보기" } else { "비만 보기" }.to_owned()),
            ("space", if self.paused { "다시 시작" } else { "멈춤" }.to_owned()),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            let pair = [Span::styled(format!(" {key} "), ACCENT), Span::styled(format!("{what} "), DIM)];
            let used: usize = spans.iter().map(Span::width).sum();
            if used + pair.iter().map(Span::width).sum::<usize>() > area.width as usize {
                break;
            }
            spans.extend(pair);
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn draw_caption(&self, f: &mut Frame, area: Rect) {
        let Some(c) = &self.caption else { return };
        if area.height < 9 || area.width < 24 {
            return;
        }
        let widest = c.lines.iter().map(|l| width(l)).max().unwrap_or(0) as u16;
        let w = (widest + 6).clamp(24, (area.width - 4).min(72));
        let rect = Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + (area.height - 5) / 2,
            width: w,
            height: 5,
        };
        let color = c.kind.map_or([80, 240, 130], rain::color);
        // 끝나기 전에 서서히 어두워진다.
        let light = ((CAPTION - c.age) / 0.8).clamp(0.15, 1.0);
        let block = Block::bordered()
            .border_type(BorderType::Double)
            .border_style(Style::new().fg(fade(color, light * 0.8)))
            .style(Style::new().bg(BG));
        let inner = block.inner(rect);
        f.render_widget(Clear, rect);
        f.render_widget(block, rect);
        let styles = [
            Style::new().fg(fade(color, light)),
            Style::new().fg(fade([255, 255, 255], light)).add_modifier(Modifier::BOLD),
            Style::new().fg(fade([206, 240, 214], light)),
        ];
        let lines: Vec<Line> = c
            .lines
            .iter()
            .zip(styles)
            .enumerate()
            .map(|(i, (l, style))| {
                let text = clip(l, inner.width as usize);
                Line::styled(decode(&text, c.age - 0.25 * i as f32), style)
            })
            .collect();
        f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), inner);
    }

    fn summary_panel(&self, f: &mut Frame, area: Rect) {
        let range = if self.week { "최근 7일" } else { "최근 24시간" };
        let inner = panel(f, area, "요약", range);
        let from = self.from();
        let mut rows = Rows(inner);
        for kind in Kind::ALL {
            let mut of_kind = self.events.iter().filter(|e| e.kind == kind && e.time >= from);
            let last = of_kind.next();
            let count = last.map_or(0, |_| 1 + of_kind.count());
            let (color, when) = match last {
                Some(e) => (paint(kind), ago(e.time)),
                None => (DIM, "없음".into()),
            };
            let left = Span::styled(
                format!("{} {count:>5}", kind.name()),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            );
            rows.line(f, left, Span::styled(when, DIM));
        }
    }

    fn time_panel(&self, f: &mut Frame, area: Rect) {
        const LABEL: u16 = 5;
        let (span, want, unit) = if self.week { (DAYS * DAY, 28, "6시간") } else { (DAY, 24, "1시간") };
        let inner = panel(f, area, "시간대", &format!("한 칸 {unit}"));
        // 칸 수가 폭과 딱 맞지 않아도 끝까지 채운다.
        let left = |slot: u16| inner.x + LABEL + slot * inner.width.saturating_sub(LABEL).max(want) / want;
        let from = self.from();
        let mut counts = [[0usize; 28]; 4];
        for e in self.events.iter().filter(|e| e.time >= from) {
            let slot = ((e.time - from) * i64::from(want) / span).clamp(0, i64::from(want) - 1);
            let kind = Kind::ALL.iter().position(|&k| k == e.kind).unwrap_or(0);
            counts[kind][slot as usize] += 1;
        }
        // 경고가 수백 건이어도 충돌 한 건이 보이도록 로그 눈금을 쓴다.
        let most = counts.iter().flatten().copied().max().unwrap_or(0).max(3);
        let scale = |n: usize| 0.3 + 0.7 * (n as f32).ln_1p() / (most as f32).ln_1p();
        let buf = f.buffer_mut();
        for (i, kind) in Kind::ALL.into_iter().enumerate() {
            let y = inner.y + i as u16;
            buf.set_string(inner.x, y, kind.name(), Style::new().fg(paint(kind)));
            for (slot, &n) in counts[i].iter().take(want as usize).enumerate() {
                let (x, end) = (left(slot as u16), left(slot as u16 + 1));
                if end > inner.right() {
                    break;
                }
                let (symbol, color) =
                    if n == 0 { ("·", LINE) } else { ("▆", fade(rain::color(kind), scale(n))) };
                buf.set_string(x, y, symbol.repeat((end - x) as usize), Style::new().fg(color));
            }
        }
        let y = inner.y + 4;
        let last = left(want).min(inner.right());
        buf.set_string(inner.x + LABEL, y, if self.week { "7일 전" } else { "24시간 전" }, DIM);
        buf.set_string(last.saturating_sub(4), y, "지금", DIM);
    }

    fn frequent_panel(&self, f: &mut Frame, area: Rect, title: &str, pick: impl Fn(Kind) -> bool) {
        let inner = panel(f, area, title, "");
        let mut rows = Rows(inner);
        let picked = self.frequent.iter().filter(|r| pick(self.events[r.at].kind));
        let mut empty = true;
        for r in picked.take(inner.height as usize) {
            empty = false;
            let e = &self.events[r.at];
            let right = Span::styled(format!("{}번", r.count), paint(e.kind));
            rows.line(f, Span::styled(e.name(), TEXT), right);
        }
        if empty && self.ready {
            rows.line(f, Span::styled("없음", DIM), Span::raw(""));
        }
    }

    fn list_panel(&self, f: &mut Frame, area: Rect) {
        let note = match self.rows.len() {
            0 => String::new(),
            n => format!("{} / {n}", self.selected + 1),
        };
        let title = if self.grouped { "기록 (같은 문제끼리 묶음)" } else { "기록 (하나씩)" };
        let inner = panel(f, area, title, &note);
        if self.rows.is_empty() {
            let text = if self.ready { "이 조건에 맞는 기록이 없어요" } else { "읽는 중..." };
            f.render_widget(Paragraph::new(text).style(DIM), inner);
            return;
        }
        let height = inner.height as usize;
        // 고른 줄이 가운데쯤 오게 한다.
        let from = self.selected.saturating_sub(height / 2).min(self.rows.len().saturating_sub(height));
        for (i, r) in self.rows.iter().enumerate().skip(from).take(height) {
            let e = &self.events[r.at];
            let row = Rect { y: inner.y + (i - from) as u16, height: 1, ..inner };
            if i == self.selected {
                f.buffer_mut().set_style(row, Style::new().bg(SELECTED));
            }
            let count = if r.count > 1 { format!(" ×{}", r.count) } else { String::new() };
            let name_room = (inner.width as usize / 4).clamp(12, 28);
            let name = clip(&e.name(), name_room);
            let pad = " ".repeat(name_room - width(&name) + 1);
            // 시각 11칸, 종류 4칸, 사이 빈칸 3칸
            let room = (inner.width as usize).saturating_sub(18 + name_room + 1 + width(&count));
            let left = vec![
                Span::styled(format!("{} ", stamp(e.time)), DIM),
                Span::styled(format!(" {} ", e.kind.name()), paint(e.kind)),
                Span::styled(name, TEXT),
                Span::raw(pad),
                Span::styled(clip(&e.title, room), DIM),
            ];
            f.render_widget(Line::from(left), row);
            let count = Line::from(Span::styled(count, paint(e.kind)));
            f.render_widget(count.alignment(Alignment::Right), row);
        }
    }

    fn detail_panel(&self, f: &mut Frame, area: Rect) {
        let Some(r) = self.rows.get(self.selected) else {
            panel(f, area, "상세", "");
            return;
        };
        let e = &self.events[r.at];
        let inner = panel(f, area, "상세", &format!("{} 로그", e.channel));
        let name = Style::new().fg(paint(e.kind)).add_modifier(Modifier::BOLD);
        let mut when = full_stamp(e.time);
        if r.count > 1 {
            when = format!("{when} · {}부터 {}번", stamp(r.first), r.count);
        }
        let mut texts = vec![
            (format!("{} · {}", e.kind.name(), e.name()), name),
            (when, Style::new().fg(TEXT)),
            (format!("{} · 이벤트 ID {}", e.source(), e.id), Style::new().fg(DIM)),
            (e.title.clone(), Style::new().fg(TEXT)),
        ];
        let body = e.message.lines().filter(|l| !l.trim().is_empty() && l.trim() != e.title);
        texts.extend(body.map(|l| (l.to_owned(), Style::new().fg(DIM))));
        let lines: Vec<Line> = texts
            .iter()
            .flat_map(|(text, style)| wrap(text, inner.width as usize).into_iter().map(|l| Line::styled(l, *style)))
            .take(inner.height as usize)
            .collect();
        f.render_widget(Paragraph::new(lines), inner);
    }

    pub fn select(&mut self, by: isize) {
        let last = self.rows.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(by).min(last);
    }
}

fn paint(kind: Kind) -> Color {
    let [r, g, b] = rain::color(kind);
    Color::Rgb(r, g, b)
}

/// 앞에서부터 글자가 풀린다. 아직 안 풀린 글자는 같은 폭의 비 글자로 보인다.
fn decode(s: &str, age: f32) -> String {
    let total = s.chars().count();
    let done = (age.max(0.0) / 1.2 * total as f32) as usize;
    let turn = (age.max(0.0) * 14.0) as u64;
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i < done || c == ' ' {
            out.push(c);
        } else {
            let w = width(c.encode_utf8(&mut [0; 4])) as u64;
            out.extend((0..w).map(|n| glyph(hash(i as u64 * 2 + n, turn))));
        }
    }
    out
}

fn stamp(time: i64) -> String {
    let [month, day, hour, minute, _] = log::local(time);
    format!("{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn full_stamp(time: i64) -> String {
    let [month, day, hour, minute, second] = log::local(time);
    format!("{month}월 {day}일 {hour:02}:{minute:02}:{second:02}")
}

fn ago(time: i64) -> String {
    match log::now() - time {
        s if s < 60 => "방금".into(),
        s if s < HOUR => format!("{}분 전", s / 60),
        s if s < DAY => format!("{}시간 전", s / HOUR),
        s => format!("{}일 전", s / DAY),
    }
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str) -> Rect {
    let room = (area.width as usize).saturating_sub(width(title) + 7);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(LINE)
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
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
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// 낱말 단위로 줄을 바꾼다. ratatui의 Wrap은 두 칸짜리 글자가 테두리를 덮는 일이 있어 직접 한다.
fn wrap(s: &str, room: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0;
    for word in s.split_whitespace() {
        let w = width(word);
        if used > 0 && used + 1 + w <= room {
            lines[0].push(' ');
            used += 1;
        } else if used > 0 {
            lines.insert(0, String::new());
            used = 0;
        }
        for c in word.chars() {
            let w = width(c.encode_utf8(&mut [0; 4]));
            if used + w > room {
                lines.insert(0, String::new());
                used = 0;
            }
            lines[0].push(c);
            used += w;
        }
    }
    lines.reverse();
    lines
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
    use crate::demo;
    use ratatui::{Terminal, backend::TestBackend};

    pub fn sample() -> View {
        let mut v = View::new("PC".into());
        let now = log::now();
        // 0번(앱 충돌) 세 건, 5번(디스크 경고) 한 건, 7번(전원) 한 건은 이틀 전
        let events = [(0, 60), (5, 120), (0, 4000), (0, 8000), (7, 2 * DAY)];
        let list = events.iter().enumerate();
        v.receive(Msg::Past(list.map(|(i, &(s, back))| demo::event(s, i as u64, now - back)).collect()));
        v.receive(Msg::PastDone);
        v.rebuild();
        v
    }

    fn screen(view: &mut View, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        view.step(0.05, Rect::new(0, 0, w, h));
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

    #[test]
    fn shows_everything() {
        let s = screen(&mut sample(), 150, 44);
        for text in [
            "실시간 감시 중", "충돌     3", "1분 전", "demo-editor.exe", "×3", "메모리 접근 위반", "ntdll.dll",
            "disk 153", "이벤트 ID 1000", "1 / 3", "자주 죽는 앱과 서비스", "7일 전",
        ] {
            assert!(s.contains(text), "{text}\n{s}");
        }
    }

    #[test]
    fn filters() {
        let mut v = sample();
        assert_eq!(v.rows.len(), 3);
        v.grouped = false;
        v.rebuild();
        assert_eq!(v.rows.len(), 5);
        v.week = false;
        v.rebuild();
        assert_eq!(v.rows.len(), 4);
        v.least = Kind::Crash;
        v.rebuild();
        assert_eq!(v.rows.len(), 3);
        assert!(v.words.iter().all(|w| w.kind == Kind::Crash));
    }

    #[test]
    fn selection_follows_and_live_shows() {
        let mut v = sample();
        v.select(1);
        let id = v.events[v.rows[1].at].id;
        v.receive(Msg::Live(demo::event(1, 99, log::now())));
        v.rebuild();
        assert_eq!((v.selected, v.events[v.rows[2].at].id), (2, id));
        for _ in 0..60 {
            v.step(0.05, Rect::new(0, 0, 150, 44));
        }
        let s = screen(&mut v, 150, 44);
        assert!(s.contains("방금 새로 생긴 충돌") && s.contains("demo-player.exe"), "{s}");
        // 맨 위를 보고 있으면 새 이벤트를 따라간다.
        v.selected = 0;
        v.receive(Msg::Live(demo::event(4, 100, log::now() + 1)));
        v.rebuild();
        assert_eq!((v.selected, v.events[v.rows[0].at].id), (0, 20));
    }

    #[test]
    fn any_size_is_safe() {
        let mut v = sample();
        for full in [false, true] {
            v.full = full;
            for (w, h) in [(1, 1), (79, 40), (80, 24), (100, 25), (120, 30), (300, 90), (80, 90), (300, 24)] {
                for _ in 0..30 {
                    screen(&mut v, w, h);
                }
            }
        }
        assert!(screen(&mut v, 60, 20).contains("키워 주세요"));
        let mut empty = View::new(String::new());
        empty.select(5);
        assert!(screen(&mut empty, 120, 30).contains("읽는 중"));
        empty.receive(Msg::PastDone);
        empty.rebuild();
        for _ in 0..80 {
            screen(&mut empty, 120, 30);
        }
        let s = screen(&mut empty, 120, 30);
        assert!(s.contains("맞는 기록이 없어요") && s.contains("문제 없음"), "{s}");
        empty.receive(Msg::Failed("거부됨".into()));
        assert!(screen(&mut empty, 80, 24).contains("로그를 읽지 못함: 거부됨"));
    }

    #[test]
    fn wraps_inside() {
        let s = "준비되지 않았습니다.\" 서비스에 대한 \"WmiApRpl\" Open  프로시저가 실패 C:\\아주\\긴\\경로\\demo.exe";
        for room in 2..60 {
            let lines = wrap(s, room);
            assert!(lines.iter().all(|l| width(l) <= room), "{room}");
            let squeeze = |s: &str| s.split_whitespace().collect::<String>();
            assert_eq!(squeeze(&lines.concat()), squeeze(s));
        }
        assert_eq!(wrap("가나 다라 ab", 5), ["가나", "다라", "ab"]);
    }

    #[test]
    fn decode_keeps_width() {
        let s = "한글 demo.exe";
        for age in [0.0, 0.3, 0.7] {
            assert_eq!(width(&decode(s, age)), width(s));
        }
        assert_eq!(decode(s, 1.3), s);
    }
}
