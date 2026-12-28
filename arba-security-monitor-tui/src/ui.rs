//! 화면 배치와 그리기. 가운데에 레이더, 왼쪽에 목록, 오른쪽에 새로 발견한 것을 둔다.

use crate::{
    collect::{Item, Level, Snapshot},
    radar::{self, Blip, Radar},
    store::Kind,
};
use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph, Wrap},
};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 20;
const MIN_SIDE: u16 = 28;

const BG: Color = Color::Rgb(radar::BACKGROUND.0, radar::BACKGROUND.1, radar::BACKGROUND.2);
const LINE: Color = Color::Rgb(32, 84, 62);
const TEXT: Color = Color::Rgb(220, 240, 228);
const DIM: Color = Color::Rgb(130, 170, 150);
const ACCENT: Color = Color::Rgb(110, 236, 164);
const NEW: Color = Color::Rgb(255, 206, 84);
const ALERT: Color = Color::Rgb(255, 112, 104);
const PICK: Color = Color::Rgb(26, 72, 52);

/// 방향키로 고를 수 있는 목록.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Found,
    Of(Kind),
}

const LISTS: [List; 4] =
    [List::Found, List::Of(Kind::Port), List::Of(Kind::Conn), List::Of(Kind::Start)];

impl List {
    fn holds(self, i: &Item) -> bool {
        match self {
            Self::Found => i.level > Level::Known,
            Self::Of(kind) => i.seen.kind == kind && i.live,
        }
    }
}

/// 목록이 바뀌어도 고른 것을 따라가도록 열쇠를 함께 기억한다.
#[derive(Clone, Default)]
struct Pick {
    index: usize,
    key: Option<String>,
}

pub struct View {
    pub spinning: bool,
    /// 빛줄기의 각도(0~1)
    pub sweep: f32,
    now: Option<Snapshot>,
    focus: usize,
    picks: [Pick; 4],
    /// 되돌릴 수 있도록 확인한 것들을 순서대로 남긴다.
    confirmed: Vec<Vec<String>>,
    radar: Radar,
}

impl View {
    pub fn new() -> Self {
        Self {
            spinning: true,
            sweep: 0.0,
            now: None,
            focus: 0,
            picks: Default::default(),
            confirmed: Vec::new(),
            radar: Radar::default(),
        }
    }

    fn items(&self, list: List) -> impl Iterator<Item = &Item> {
        self.now.iter().flat_map(|s| &s.items).filter(move |i| list.holds(i))
    }

    pub fn update(&mut self, s: Snapshot) {
        self.now = Some(s);
        for (n, list) in LISTS.into_iter().enumerate() {
            let keys: Vec<&str> = self.items(list).map(|i| i.seen.key.as_str()).collect();
            let old = &self.picks[n];
            // 맨 위에 있었으면 새로 들어온 것을 따라 맨 위에 남는다.
            let found = old.key.as_deref().filter(|_| old.index > 0 || n == self.focus);
            let index = found
                .and_then(|k| keys.iter().position(|x| *x == k))
                .unwrap_or(old.index.min(keys.len().saturating_sub(1)));
            let key = keys.get(index).map(|k| (*k).to_owned());
            self.picks[n] = Pick { index, key };
        }
    }

    pub fn move_focus(&mut self, by: usize) {
        self.focus = (self.focus + by) % LISTS.len();
    }

    pub fn move_pick(&mut self, by: isize) {
        let keys: Vec<String> = self.items(LISTS[self.focus]).map(|i| i.seen.key.clone()).collect();
        let pick = &mut self.picks[self.focus];
        pick.index = pick.index.saturating_add_signed(by).min(keys.len().saturating_sub(1));
        pick.key = keys.get(pick.index).cloned();
    }

    pub fn picked(&self) -> Option<&Item> {
        let key = self.picks[self.focus].key.as_deref()?;
        self.items(LISTS[self.focus]).find(|i| i.seen.key == key)
    }

    /// 고른 것 또는 전부를 확인했다고 적고, 저장할 열쇠를 돌려준다.
    pub fn confirm(&mut self, all: bool) -> Option<Vec<String>> {
        let keys: Vec<String> = if all {
            self.items(List::Found).map(|i| i.seen.key.clone()).collect()
        } else {
            let picked = self.picked().filter(|i| i.level > Level::Known);
            picked.map(|i| i.seen.key.clone()).into_iter().collect()
        };
        if keys.is_empty() {
            return None;
        }
        // 다음 정보가 오기 전에 두 번 눌러도 다음 것이 확인되지 않는다.
        if self.confirmed.last() != Some(&keys) {
            self.confirmed.push(keys.clone());
        }
        Some(keys)
    }

    pub fn undo(&mut self) -> Option<Vec<String>> {
        self.confirmed.pop()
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
        let picked = self.picked().map(|i| i.seen.key.clone());
        let blips: Vec<Blip> = self
            .now
            .iter()
            .flat_map(|s| &s.items)
            .map(|i| {
                let s = &i.seen;
                let selected = picked.as_ref() == Some(&s.key);
                Blip::new(s.kind, &s.key, i.level, i.live, &clip(&s.title, 18), selected)
            })
            .collect();
        let counts = Kind::ALL.map(|k| (k, self.items(List::Of(k)).count()));
        let count = |kind| counts.iter().find(|c| c.0 == kind).map_or(0, |c| c.1);
        self.radar.render(middle, f.buffer_mut(), self.sweep, &blips, count);

        let [ports, conns, starts] = Layout::vertical([Constraint::Fill(1); 3]).areas(left);
        self.list(f, ports, 1);
        self.list(f, conns, 2);
        self.list(f, starts, 3);
        let [found, detail] =
            Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(right);
        self.list(f, found, 0);
        self.detail(f, detail);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let title = Style::new().fg(ACCENT).add_modifier(Modifier::BOLD);
        let mut left = vec![Span::styled(" ARBA Security Monitor", title)];
        let mut right = Vec::new();
        if let Some(s) = &self.now {
            let count = |level| s.items.iter().filter(|i| i.level == level).count();
            let (alerts, new) = (count(Level::Alert), count(Level::New));
            left.push(match (alerts, new) {
                (0, 0) => Span::styled("  새로 발견한 것 없음", ACCENT),
                (0, n) => Span::styled(format!("  새것 {n}"), NEW),
                (a, n) => Span::styled(format!("  경고 {a}  새것 {n}"), ALERT),
            });
            if let Some(e) = &s.error {
                left.push(Span::styled(format!("  {e}"), ALERT));
            }
            if s.learning > 0 {
                let text = format!("평소 연결을 배우는 중, {}분 남음 ", s.learning.div_ceil(60));
                right.push(Span::styled(text, NEW));
            }
            right.push(Span::styled(if s.elevated { "관리자 권한 " } else { "일반 권한 " }, DIM));
        }
        // 폭이 좁으면 왼쪽을 지킨다.
        let left = Line::from(left);
        let right = Line::from(right).alignment(Alignment::Right);
        if left.width() + right.width() < area.width as usize {
            f.render_widget(right, area);
        }
        f.render_widget(left, area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let mut keys = vec![
            ("q", "끝내기"),
            ("Tab", "목록 바꾸기"),
            ("↑↓", "고르기"),
            ("Enter", "확인함"),
            ("a", "모두 확인함"),
        ];
        if !self.confirmed.is_empty() {
            keys.push(("u", "되돌리기"));
        }
        keys.push(("space", if self.spinning { "멈춤" } else { "회전" }));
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

    fn list(&self, f: &mut Frame, area: Rect, n: usize) {
        let list = LISTS[n];
        let items: Vec<&Item> = self.items(list).collect();
        let focused = self.focus == n;
        let title = match list {
            List::Found => "새로 발견",
            List::Of(kind) => kind.label(),
        };
        let note = match items.len() {
            0 => String::new(),
            len if focused => format!("{}/{len}", self.picks[n].index + 1),
            len => len.to_string(),
        };
        let inner = panel(f, area, title, &note, focused);
        if items.is_empty() {
            let text = match (&self.now, list) {
                (None, _) => "살펴보는 중...",
                (Some(s), List::Of(Kind::Start)) if !s.startup_ready => "살펴보는 중...",
                (_, List::Found) => "새로 발견한 것이 없습니다.",
                _ => "없음",
            };
            f.render_widget(Paragraph::new(text).style(DIM).wrap(Wrap { trim: true }), inner);
            return;
        }
        // 고른 줄이 가운데쯤 오도록 넘긴다.
        let rows = inner.height as usize;
        let index = self.picks[n].index;
        let from = index.saturating_sub(rows / 2).min(items.len().saturating_sub(rows));
        for (row, (i, item)) in items.iter().enumerate().skip(from).take(rows).enumerate() {
            let place = Rect { y: inner.y + row as u16, height: 1, ..inner };
            if focused && i == index {
                f.buffer_mut().set_style(place, Style::new().bg(PICK));
            }
            let (mark, color) = match item.level {
                Level::Alert => ("! ", ALERT),
                Level::New => ("+ ", NEW),
                Level::Known => ("  ", TEXT),
            };
            let color = if item.live { color } else { DIM };
            let room = (inner.width as usize).saturating_sub(3);
            let value = clip(&item.seen.value, room / 2);
            let name = clip(&item.seen.title, room - width(&value));
            let left = Line::from(vec![Span::styled(mark, color), Span::styled(name, color)]);
            f.render_widget(left, place);
            let value = Line::from(Span::styled(value, DIM)).alignment(Alignment::Right);
            f.render_widget(value, place);
        }
    }

    fn detail(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "자세히", "", false);
        let Some(i) = self.picked() else {
            let text = "Tab으로 목록을 바꾸고 방향키로 고르면 여기에 나옵니다.";
            f.render_widget(Paragraph::new(text).style(DIM).wrap(Wrap { trim: true }), inner);
            return;
        };
        let (word, color) = match i.level {
            Level::Alert => ("경고", ALERT),
            Level::New => ("새것", NEW),
            Level::Known => ("아는 것", ACCENT),
        };
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let mut lines = vec![
            Line::styled(i.seen.title.clone(), bold.fg(TEXT)),
            Line::from(vec![
                Span::styled(word, bold.fg(color)),
                Span::styled(format!(" · {}", i.seen.kind.label()), DIM),
                Span::styled(if i.live { "" } else { " · 지금은 없음" }, DIM),
            ]),
        ];
        let color = if i.level == Level::Known { DIM } else { ALERT };
        lines.extend(i.reasons.iter().map(|r| Line::styled(format!("· {r}"), color)));
        let mut fact = |name: &str, value: &str| {
            lines.push(Line::from(vec![
                Span::styled(format!("{name}  "), DIM),
                Span::styled(value.to_owned(), TEXT),
            ]));
        };
        for (name, value) in &i.seen.facts {
            fact(name, value);
        }
        fact("서명", &i.signature);
        fact("처음 본 때", &ago(i.first));
        if let Some(path) = &i.seen.path {
            fact("파일", path);
        }
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), inner);
    }
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, focused: bool) -> Rect {
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(if focused { ACCENT } else { LINE })
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    if !note.is_empty() {
        block = block.title(Line::styled(format!(" {note} "), DIM).alignment(Alignment::Right));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

fn ago(at: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    match now.saturating_sub(at) {
        0..60 => "방금".into(),
        s @ 60..3600 => format!("{}분 전", s / 60),
        s @ 3600..86400 => format!("{}시간 전", s / 3600),
        s => format!("{}일 전", s / 86400),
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
    use crate::store::Seen;
    use ratatui::{Terminal, backend::TestBackend};

    fn item(kind: Kind, title: &str, level: Level, live: bool) -> Item {
        Item {
            seen: Seen {
                key: format!("{kind:?}|{title}"),
                kind,
                title: title.into(),
                value: "TCP 8080".into(),
                path: Some(r"C:\Users\me\아주 긴 폴더 이름\그 안의 폴더\program.exe".into()),
                facts: vec![("접속 범위".into(), "다른 기기에서도".into())],
                flags: Vec::new(),
            },
            level,
            first: 0,
            live,
            signature: "없음".into(),
            reasons: if level == Level::Alert { vec!["서명이 없는 파일".into()] } else { Vec::new() },
        }
    }

    pub fn sample() -> Snapshot {
        Snapshot {
            items: vec![
                item(Kind::Port, "수상한서버", Level::Alert, true),
                item(Kind::Conn, "newapp", Level::New, false),
                item(Kind::Port, "sshd", Level::Known, true),
                item(Kind::Conn, "chrome", Level::Known, true),
                item(Kind::Start, "아주긴이름을가진한글시작프로그램입니다", Level::Known, true),
            ],
            learning: 61,
            startup_ready: true,
            ..Snapshot::default()
        }
    }

    pub fn screen(view: &mut View, w: u16, h: u16) -> String {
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
        let mut v = View::new();
        v.update(sample());
        v
    }

    #[test]
    fn shows_everything() {
        let s = screen(&mut view(), 160, 45);
        for text in [
            "경고 1  새것 1", "2분 남음", "일반 권한", "수상한서버", "newapp", "sshd", "열린 포트 2",
            "외부 연결 1", "시작 프로그램 1", "서명이 없는 파일", "접속 범위", "일 전", "Enter",
        ] {
            assert!(s.contains(text), "{text}\n{s}");
        }
        assert!(!s.contains("되돌리기"));
    }

    #[test]
    fn any_size_is_safe() {
        let mut v = view();
        for (w, h) in [(1, 1), (79, 40), (80, 20), (80, 90), (100, 21), (120, 30), (300, 90)] {
            for focus in 0..4 {
                v.focus = focus;
                screen(&mut v, w, h);
            }
        }
        assert!(screen(&mut v, 60, 20).contains("키워 주세요"));
        screen(&mut View::new(), 120, 30);
        v.update(Snapshot::default());
        assert!(screen(&mut v, 120, 30).contains("새로 발견한 것이 없습니다"));
    }

    #[test]
    fn pick_follows_its_item() {
        let mut v = view();
        v.move_pick(1);
        assert_eq!(v.picked().unwrap().seen.title, "newapp");
        let mut s = sample();
        s.items.insert(0, item(Kind::Start, "더 새것", Level::Alert, true));
        v.update(s);
        assert_eq!(v.picked().unwrap().seen.title, "newapp");
        v.move_pick(99);
        v.move_pick(-99);
        assert_eq!(v.picked().unwrap().seen.title, "더 새것");
        // 시작 프로그램 목록에서도 새것이 위에 있다.
        v.move_focus(3);
        v.move_pick(1);
        assert!(v.picked().unwrap().seen.title.starts_with("아주긴"));
        // 아는 것은 확인할 것이 없다.
        assert_eq!(v.confirm(false), None);
    }

    #[test]
    fn confirm_and_undo() {
        let mut v = view();
        let one = v.confirm(false).unwrap();
        assert_eq!(one, ["Port|수상한서버"]);
        assert_eq!(v.confirm(true).unwrap().len(), 2);
        assert_eq!(v.undo().unwrap().len(), 2);
        assert_eq!(v.undo(), Some(one));
        assert_eq!(v.undo(), None);
    }

    #[test]
    fn formats() {
        assert_eq!(clip("한글이름", 5), "한글…");
        assert!(ago(0).ends_with("일 전"));
        assert_eq!(ago(u64::MAX), "방금");
    }
}
