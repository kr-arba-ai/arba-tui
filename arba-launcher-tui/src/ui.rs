//! 화면 배치와 그리기. 왼쪽에 프로그램 메뉴, 오른쪽에 고른 프로그램의 움직이는 미리보기와 설명을 둔다.

use std::time::{Duration, Instant};

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph, Wrap},
};

use crate::{
    catalog::{Program, State},
    scene,
};

const MIN_WIDTH: u16 = 44;
const MIN_HEIGHT: u16 = 14;
/// 이보다 좁으면 미리보기 없이 메뉴와 설명만 나온다.
const SIDE_BY_SIDE: u16 = 84;
const MENU: u16 = 40;
const NOTICE: Duration = Duration::from_secs(6);

const BG: Color = Color::Rgb(8, 12, 26);
const LINE: Color = Color::Rgb(40, 62, 92);
const TEXT: Color = Color::Rgb(214, 226, 240);
const DIM: Color = Color::Rgb(126, 146, 176);
const FAINT: Color = Color::Rgb(88, 102, 128);
const PICK: Color = Color::Rgb(30, 58, 92);
const GOLD: Color = Color::Rgb(255, 196, 92);
const OK: Color = Color::Rgb(120, 225, 150);
const WAIT: Color = Color::Rgb(255, 170, 90);
const BAD: Color = Color::Rgb(255, 110, 110);
const LIVE: Color = Color::Rgb(90, 200, 235);

const HELP: [(&str, &str); 7] = [
    ("↑ ↓ Home End", "고르기 (마우스 휠도 됨)"),
    ("Enter", "새 창으로 열기"),
    ("클릭", "고르기. 고른 것을 또 누르면 열기"),
    ("d", "데모가 있으면 데모로 열기"),
    ("흐린 이름", "아직 완성되지 않아 열 수 없음"),
    ("q, Esc", "런처 끝내기 (연 프로그램은 그대로)"),
    ("?", "이 도움말"),
];

pub struct View {
    list: Vec<Program>,
    loaded: bool,
    selected: usize,
    offset: usize,
    /// 메뉴 영역과 줄마다의 프로그램 번호. 묶음 제목과 빈 줄은 None.
    menu: Rect,
    rows: Vec<Option<usize>>,
    /// programs.toml 을 읽지 못한 까닭. 고칠 때까지 마지막 목록을 쓴다.
    error: Option<String>,
    notice: Option<(String, Color, Instant)>,
    pub help: bool,
    pub time: f32,
}

fn state(p: &Program) -> (&'static str, Color) {
    match p.state {
        _ if p.running && p.state.can_open() => ("실행 중", LIVE),
        State::Ready => ("열기 가능", OK),
        State::NeedsBuild => ("첫 실행 때 빌드", OK),
        State::InProgress => ("개발 중", WAIT),
        State::Planned => ("예정", FAINT),
        State::Broken => ("실행 파일 없음", BAD),
    }
}

impl View {
    pub fn new() -> Self {
        Self {
            list: Vec::new(),
            loaded: false,
            selected: 0,
            offset: 0,
            menu: Rect::ZERO,
            rows: Vec::new(),
            error: None,
            notice: None,
            help: false,
            time: 0.0,
        }
    }

    pub fn update(&mut self, list: Result<Vec<Program>, String>) {
        self.loaded = true;
        match list {
            Ok(list) => {
                // 목록 순서가 바뀌어도 고른 프로그램을 따라간다.
                let folder = self.current().map(|p| p.folder.clone());
                let same = folder.and_then(|f| list.iter().position(|p| p.folder == f));
                self.selected = same.unwrap_or(self.selected.min(list.len().saturating_sub(1)));
                self.list = list;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn current(&self) -> Option<&Program> {
        self.list.get(self.selected)
    }

    pub fn move_by(&mut self, n: isize) {
        let last = self.list.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(n).min(last);
    }

    /// 이미 골라 둔 프로그램을 다시 눌렀으면 true.
    pub fn click(&mut self, x: u16, y: u16) -> bool {
        if self.help {
            self.help = false;
            return false;
        }
        if !self.menu.contains((x, y).into()) {
            return false;
        }
        let row = (y - self.menu.y) as usize + self.offset;
        let Some(&Some(i)) = self.rows.get(row) else { return false };
        std::mem::replace(&mut self.selected, i) == i
    }

    pub fn say(&mut self, text: String, good: bool) {
        self.notice = Some((text, if good { OK } else { WAIT }, Instant::now()));
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        f.buffer_mut().set_style(area, Style::new().bg(BG).fg(TEXT));
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            let text = format!("창을 {MIN_WIDTH}x{MIN_HEIGHT}보다 크게 늘려 주세요");
            f.render_widget(Paragraph::new(text).alignment(Alignment::Center), area);
            return;
        }
        let [top, body, bottom] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1), Constraint::Length(1)])
                .areas(area);
        self.header(f, top);
        if area.width >= SIDE_BY_SIDE {
            let [menu, right] =
                Layout::horizontal([Constraint::Length(MENU), Constraint::Fill(1)]).areas(body);
            let [preview, about] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(7)]).areas(right);
            self.menu(f, menu);
            self.preview(f, preview);
            self.about(f, about);
        } else {
            let [menu, about] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(7)]).areas(body);
            self.menu(f, menu);
            self.about(f, about);
        }
        self.footer(f, bottom);
        if self.help {
            help(f, area);
        }
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let open = self.list.iter().filter(|p| p.state.can_open()).count();
        let live = self.list.iter().filter(|p| p.running).count();
        let left = Line::from(vec![
            Span::styled(" ◆ ARBA ", Style::new().fg(GOLD).add_modifier(Modifier::BOLD)),
            Span::styled("런처", Style::new().add_modifier(Modifier::BOLD)),
        ]);
        let right = Line::from(vec![
            Span::styled(format!("열기 가능 {open}"), Style::new().fg(OK)),
            Span::styled(format!(" / {}   ", self.list.len()), Style::new().fg(DIM)),
            Span::styled(format!("실행 중 {live} "), Style::new().fg(LIVE)),
        ]);
        f.render_widget(Paragraph::new(left), area);
        f.render_widget(Paragraph::new(right).alignment(Alignment::Right), area);
    }

    fn menu(&mut self, f: &mut Frame, area: Rect) {
        let block = panel("프로그램");
        let inner = block.inner(area);
        f.render_widget(block, area);
        self.menu = inner;
        self.rows.clear();
        for (i, p) in self.list.iter().enumerate() {
            if i == 0 || self.list[i - 1].group != p.group {
                if i > 0 {
                    self.rows.push(None);
                }
                self.rows.push(None);
            }
            self.rows.push(Some(i));
        }
        let height = inner.height as usize;
        if let Some(at) = self.rows.iter().position(|r| *r == Some(self.selected)) {
            // 위로 갈 때는 묶음 제목까지 보이게 한다.
            let top = if at > 0 && self.rows[at - 1].is_none() { at.saturating_sub(1) } else { at };
            self.offset = self.offset.min(top).max((at + 1).saturating_sub(height));
        }
        self.offset = self.offset.min(self.rows.len().saturating_sub(height));

        for (y, r) in (self.offset..self.rows.len()).take(height).enumerate() {
            let line = Rect { y: inner.y + y as u16, height: 1, ..inner };
            let Some(i) = self.rows[r] else {
                if let Some(Some(next)) = self.rows.get(r + 1) {
                    let style = Style::new().fg(DIM);
                    f.render_widget(Line::styled(format!(" {}", self.list[*next].group), style), line);
                }
                continue;
            };
            let p = &self.list[i];
            let (label, color) = state(p);
            let picked = i == self.selected;
            let mut name = Style::new().fg(if p.state.can_open() { TEXT } else if picked { DIM } else { FAINT });
            if picked {
                f.buffer_mut().set_style(line, Style::new().bg(PICK));
                name = name.add_modifier(Modifier::BOLD);
            }
            let mark = if picked { "▶" } else { " " };
            let dot = if p.running { "●" } else if p.state.can_open() { "○" } else { "·" };
            let left = Line::from(vec![
                Span::styled(format!(" {mark} "), Style::new().fg(GOLD)),
                Span::styled(format!("{dot} "), Style::new().fg(color)),
                Span::styled(p.title.as_str(), name),
            ]);
            // 열 수 있는 것은 점 색으로 충분하므로 다른 상태만 글자로 적는다.
            let label = if p.state == State::Ready && !p.running { "" } else { label };
            let right = Line::styled(format!("{label} "), Style::new().fg(color));
            let [a, b] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(right.width() as u16)])
                    .areas(line);
            f.render_widget(left, a);
            f.render_widget(right, b);
        }
        if self.list.is_empty() && self.loaded {
            f.render_widget(Paragraph::new("목록이 비어 있어요").style(Style::new().fg(DIM)), inner);
        }
    }

    fn preview(&self, f: &mut Frame, area: Rect) {
        let block = panel("미리보기");
        let inner = block.inner(area);
        f.render_widget(block, area);
        let Some(p) = self.current() else { return };
        let closed = !p.state.can_open();
        scene::draw(&p.scene, self.time, closed, inner, f.buffer_mut());
        if closed && inner.height >= 5 {
            let (label, color) = state(p);
            let text = Line::styled(label, Style::new().fg(color).add_modifier(Modifier::BOLD));
            let sign = inner.centered(
                Constraint::Length(text.width() as u16 + 8),
                Constraint::Length(3),
            );
            let block = Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(color))
                .style(Style::new().bg(BG));
            f.render_widget(Clear, sign);
            f.render_widget(Paragraph::new(text).centered().block(block), sign);
        }
    }

    fn about(&self, f: &mut Frame, area: Rect) {
        let Some(p) = self.current() else {
            f.render_widget(panel(""), area);
            return;
        };
        let (label, color) = state(p);
        let action = match p.state {
            State::Ready if p.running => "이미 켜져 있어요. Enter를 누르면 창을 하나 더 열어요.",
            State::Ready => "Enter를 누르면 새 창으로 열려요.",
            State::NeedsBuild => "Enter를 누르면 먼저 빌드하고 열어요. 몇 분 걸릴 수 있어요.",
            State::InProgress => "아직 만드는 중이라 열 수 없어요.",
            State::Planned => "아직 만들기 전이에요.",
            State::Broken => "실행 파일이 없어서 열 수 없어요.",
        };
        let demo = if p.demo.is_some() && p.state.can_open() { " d는 데모예요." } else { "" };
        let lines = vec![
            Line::from(vec![
                Span::styled("● ", Style::new().fg(color)),
                Span::styled(label, Style::new().fg(color)),
                Span::styled(format!("   {}", p.folder), Style::new().fg(FAINT)),
            ]),
            Line::raw(p.about.as_str()),
            Line::styled(format!("{action}{demo}"), Style::new().fg(DIM)),
        ];
        let block = panel(&p.title);
        f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }).block(block), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let line = match (&self.error, &self.notice) {
            (Some(e), _) => Line::styled(format!(" 목록을 읽지 못했어요. {e}"), Style::new().fg(BAD)),
            (_, Some((text, color, at))) if at.elapsed() < NOTICE => {
                Line::styled(format!(" {text}"), Style::new().fg(*color))
            }
            _ => {
                let mut spans = Vec::new();
                for (key, what) in [("↑↓", "고르기"), ("Enter", "열기"), ("?", "도움말"), ("q", "끝내기")] {
                    spans.push(Span::styled(format!(" {key} "), Style::new().fg(GOLD)));
                    spans.push(Span::styled(format!("{what}  "), Style::new().fg(DIM)));
                }
                Line::from(spans)
            }
        };
        f.render_widget(line, area);
    }
}

fn panel(title: &str) -> Block<'_> {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(LINE));
    if title.is_empty() {
        return block;
    }
    block.title(Line::styled(
        format!(" {title} "),
        Style::new().fg(TEXT).add_modifier(Modifier::BOLD),
    ))
}

fn help(f: &mut Frame, area: Rect) {
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, what)| {
            let pad = 15usize.saturating_sub(Span::raw(*key).width());
            Line::from(vec![
                Span::styled(format!(" {key}{}", " ".repeat(pad)), Style::new().fg(GOLD)),
                Span::raw(*what),
            ])
        })
        .collect();
    let wide = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 3;
    let area = area.centered(
        Constraint::Length(wide.min(area.width)),
        Constraint::Length((lines.len() as u16 + 2).min(area.height)),
    );
    f.render_widget(Clear, area);
    let block = panel("도움말").style(Style::new().bg(BG).fg(TEXT));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    fn program(folder: &str, group: &str, state: State) -> Program {
        Program {
            folder: folder.into(),
            title: format!("이름 {folder}"),
            group: group.into(),
            scene: "globe".into(),
            about: "설명".into(),
            state,
            dir: Default::default(),
            demo: None,
            exe: None,
            running: false,
            bundled: None,
            size: None,
        }
    }

    fn sample() -> Vec<Program> {
        vec![
            program("a", "하나", State::Ready),
            program("b", "하나", State::InProgress),
            program("c", "둘", State::Planned),
        ]
    }

    fn show(view: &mut View, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        let text: String = t.backend().buffer().content.iter().map(|c| c.symbol()).collect();
        text.replace(' ', "")
    }

    #[test]
    fn draws_at_any_size() {
        let mut view = View::new();
        show(&mut view, 130, 38);
        view.update(Ok(sample()));
        for (w, h) in [(1, 1), (44, 14), (84, 14), (130, 38), (250, 70)] {
            for help in [false, true] {
                view.help = help;
                show(&mut view, w, h);
            }
        }
        view.help = false;
        view.move_by(1);
        assert!(show(&mut view, 130, 38).contains("아직만드는중이라"));
    }

    #[test]
    fn click_selects_then_opens() {
        let mut view = View::new();
        view.update(Ok(sample()));
        show(&mut view, 130, 38);
        // 묶음 제목, a, b, 빈 줄, 묶음 제목, c
        let (x, y) = (view.menu.x + 3, view.menu.y);
        assert!(!view.click(x, y));
        assert!(!view.click(x, y + 5));
        assert_eq!(view.current().unwrap().folder, "c");
        assert!(view.click(x, y + 5));
        assert!(!view.click(x, y + 30));
    }

    #[test]
    fn keeps_selection_and_list_across_reloads() {
        let mut view = View::new();
        view.update(Ok(sample()));
        view.move_by(1);
        let mut list = sample();
        list.insert(0, program("new", "하나", State::Ready));
        view.update(Ok(list));
        assert_eq!(view.current().unwrap().folder, "b");
        view.update(Err("고장".into()));
        assert_eq!(view.current().unwrap().folder, "b");
        assert!(show(&mut view, 130, 38).contains("고장"));
        view.update(Ok(Vec::new()));
        assert!(view.current().is_none());
        show(&mut view, 130, 38);
    }

    #[test]
    fn scrolls_to_selection() {
        let mut view = View::new();
        view.update(Ok((0..40).map(|i| program(&format!("p{i}"), "g", State::Ready)).collect()));
        view.move_by(isize::MAX);
        assert!(show(&mut view, 130, 20).contains("이름p39"));
        view.move_by(isize::MIN);
        let text = show(&mut view, 130, 20);
        assert!(text.contains("이름p0") && view.offset == 0);
    }
}
