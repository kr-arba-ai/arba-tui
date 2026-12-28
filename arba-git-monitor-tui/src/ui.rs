//! 화면 배치와 그리기. 왼쪽에 저장소 목록, 가운데에 나무, 오른쪽에 자세한 내용을 둔다.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};

use crate::{
    canvas::{Canvas, Rgb},
    collect::Msg,
    git::{Commit, Kind, Repo},
    tree::{self, Clock, Place, Tree},
};

pub const MIN_WIDTH: u16 = 72;
pub const MIN_HEIGHT: u16 = 18;
const MIN_SIDE: u16 = 24;
/// 고른 나무가 자라는 시간과 `t`로 다시 볼 때 걸리는 시간(초).
const GROW: f32 = 2.5;
const REPLAY: f32 = 14.0;
const DAY: i64 = 86400;

const BG: Color = rgb(tree::SKY);
const LINE: Color = Color::Rgb(44, 66, 72);
const TEXT: Color = Color::Rgb(218, 230, 226);
const DIM: Color = Color::Rgb(134, 156, 156);
const LEAF: Color = Color::Rgb(140, 224, 120);
const FRUIT: Color = rgb(tree::MODIFIED);
const FIREFLY: Color = Color::Rgb(255, 240, 150);
const HOT: Color = rgb(tree::DELETED);
const SELECTED: Color = Color::Rgb(34, 54, 52);

const fn rgb(c: Rgb) -> Color {
    Color::Rgb(c[0] as u8, c[1] as u8, c[2] as u8)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Recent,
    Changes,
    Name,
}

struct Growing {
    tree: Tree,
    shown: f32,
    /// 초당 자라는 잎 수.
    speed: f32,
}

impl Growing {
    fn restart(&mut self, secs: f32) {
        self.shown = self.tree.start();
        self.speed = (self.tree.end() - self.shown) / secs;
    }
}

pub struct View {
    root: String,
    repos: Vec<Arc<Repo>>,
    found: Option<usize>,
    selected: Option<PathBuf>,
    trees: HashMap<PathBuf, Growing>,
    sort: Sort,
    pub forest: bool,
    pub windy: bool,
    t: f32,
    columns: usize,
}

impl View {
    pub fn new(root: String, selected: Option<PathBuf>) -> Self {
        Self {
            root,
            repos: Vec::new(),
            found: None,
            selected,
            trees: HashMap::new(),
            sort: Sort::Recent,
            forest: false,
            windy: true,
            t: 0.0,
            columns: 1,
        }
    }

    pub fn update(&mut self, m: Msg) {
        match m {
            Msg::Found(paths) => {
                self.found = Some(paths.len());
                self.repos.retain(|r| paths.contains(&r.path));
                self.trees.retain(|p, _| paths.contains(p));
                if self.selected.as_ref().is_some_and(|p| !paths.contains(p)) {
                    self.selected = None;
                }
            }
            Msg::Repo(r) => {
                match self.trees.get_mut(&r.path) {
                    Some(g) if g.tree.fits(&r) => {}
                    Some(g) => {
                        // 다 자란 나무에 새 커밋이 오면 그 잎만 새로 돋는다.
                        g.tree = Tree::build(&r);
                        g.shown = g.shown.min(g.tree.end());
                        g.speed = ((g.tree.end() - g.shown) / GROW).max(0.7);
                    }
                    None => {
                        let mut g = Growing { tree: Tree::build(&r), shown: 0.0, speed: 0.0 };
                        g.restart(GROW);
                        self.trees.insert(r.path.clone(), g);
                    }
                }
                match self.repos.iter_mut().find(|x| x.path == r.path) {
                    Some(x) => *x = r,
                    None => self.repos.push(r),
                }
                self.sort_repos();
            }
        }
        // 다 읽기 전에는 맨 위 저장소가 계속 바뀌므로 다 읽은 뒤에 고정한다.
        if self.selected.is_none() && self.found.is_some_and(|n| self.repos.len() >= n) {
            self.selected = self.repos.first().map(|r| r.path.clone());
        }
    }

    fn sort_repos(&mut self) {
        let latest = |r: &Repo| r.commits.first().map_or(i64::MIN, |c| c.time);
        let sort = self.sort;
        self.repos.sort_by(|a, b| {
            match sort {
                Sort::Recent => latest(b).cmp(&latest(a)),
                Sort::Changes => b.status.changes.len().cmp(&a.status.changes.len()),
                Sort::Name => std::cmp::Ordering::Equal,
            }
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }

    fn index(&self) -> usize {
        self.repos.iter().position(|r| Some(&r.path) == self.selected.as_ref()).unwrap_or(0)
    }

    pub fn selected_path(&self) -> Option<&Path> {
        self.repos.get(self.index()).map(|r| r.path.as_path())
    }

    pub fn step(&mut self, dx: isize, dy: isize) {
        if self.repos.is_empty() {
            return;
        }
        let by = if self.forest { dx + dy * self.columns as isize } else { dx + dy };
        let now = self.index();
        let next = now as isize + by;
        let last = self.repos.len() as isize - 1;
        // 숲에서 빈칸으로 가는 이동은 무시한다.
        if self.forest && !(0..=last).contains(&next) {
            return;
        }
        let next = next.clamp(0, last) as usize;
        let path = self.repos[next].path.clone();
        if next != now
            && !self.forest
            && let Some(g) = self.trees.get_mut(&path)
        {
            g.restart(GROW);
        }
        self.selected = Some(path);
    }

    pub fn toggle_forest(&mut self) {
        self.forest = !self.forest;
        self.regrow(GROW);
    }

    pub fn replay(&mut self) {
        self.regrow(REPLAY);
    }

    fn regrow(&mut self, secs: f32) {
        let selected = self.selected_path().map(Path::to_owned);
        for (path, g) in &mut self.trees {
            if self.forest || Some(path) == selected.as_ref() {
                g.restart(secs);
            }
        }
    }

    pub fn next_sort(&mut self) {
        self.sort = match self.sort {
            Sort::Recent => Sort::Changes,
            Sort::Changes => Sort::Name,
            Sort::Name => Sort::Recent,
        };
        self.selected = self.selected_path().map(Path::to_owned);
        self.sort_repos();
    }

    /// 다시 그려야 하면 true.
    pub fn tick(&mut self, dt: f32) -> bool {
        // 창을 옮기는 등 오래 멈췄다 와도 한꺼번에 건너뛰지 않는다.
        let dt = dt.min(0.25);
        let mut dirty = self.windy;
        if self.windy {
            self.t += dt;
        }
        let selected = self.selected_path().map(Path::to_owned);
        for (path, g) in &mut self.trees {
            let end = g.tree.end();
            if g.shown < end && (self.forest || Some(path) == selected.as_ref()) {
                g.shown = (g.shown + g.speed * dt).min(end);
                dirty = true;
            }
        }
        dirty
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        self.draw_at(f, now);
    }

    fn draw_at(&mut self, f: &mut Frame, now: i64) {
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
        let clock = Clock { t: self.t, now };
        if self.repos.is_empty() {
            let text = match self.found {
                Some(0) => format!("{} 아래에서 Git 저장소를 찾지 못했습니다", self.root),
                _ => "저장소를 찾는 중...".into(),
            };
            let [_, middle, _] = Layout::vertical([Constraint::Fill(1); 3]).areas(body);
            f.render_widget(Paragraph::new(text).style(DIM).alignment(Alignment::Center), middle);
            return;
        }
        if self.forest {
            self.draw_forest(f, body, clock);
            return;
        }
        // 셀은 세로가 두 배 길어서 폭이 높이의 두 배일 때 나무가 꽉 찬다.
        let mut center = (body.height * 2).min(body.width - MIN_SIDE * 2);
        center -= (body.width - center) % 2;
        let side = (body.width - center) / 2;
        let [left, middle, right] = Layout::horizontal([
            Constraint::Length(side),
            Constraint::Length(center),
            Constraint::Length(side),
        ])
        .areas(body);
        let repo = self.repos[self.index()].clone();
        self.list(f, left, now);
        self.draw_tree(f, middle, &repo, clock);
        details(f, right, &repo, now);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let title = Span::styled(" ARBA Git Monitor", Style::new().fg(LEAF).add_modifier(Modifier::BOLD));
        let changes: usize = self.repos.iter().map(|r| r.status.changes.len()).sum();
        let ahead: u32 = self.repos.iter().filter_map(|r| r.status.ahead_behind).map(|a| a.0).sum();
        let count = match self.found {
            Some(n) if self.repos.len() < n => format!("읽는 중 {}/{n}", self.repos.len()),
            _ => format!("저장소 {}", self.repos.len()),
        };
        let right = format!("{count}  커밋 전 변경 {changes}  푸시 전 커밋 {ahead} ");
        let room = (area.width as usize).saturating_sub(title.width() + width(&right) + 4);
        let left = Line::from(vec![title, Span::styled(format!("  {}", clip(&self.root, room)), DIM)]);
        f.render_widget(left, area);
        f.render_widget(Line::styled(right, TEXT).alignment(Alignment::Right), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let sort = match self.sort {
            Sort::Recent => "최근 커밋순",
            Sort::Changes => "변경 많은순",
            Sort::Name => "이름순",
        };
        let keys = [
            ("q", "끝내기"),
            (if self.forest { "방향키" } else { "↑↓" }, "고르기"),
            ("f", if self.forest { "나무" } else { "숲" }),
            ("t", "다시 자라기"),
            ("s", sort),
            ("r", "새로 읽기"),
            ("space", if self.windy { "바람 멈춤" } else { "바람" }),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), Style::new().fg(LEAF)));
            spans.push(Span::styled(what, DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn list(&self, f: &mut Frame, area: Rect, now: i64) {
        let inner = panel(f, area, "저장소", &format!("{}개", self.repos.len()), LEAF);
        let rows = inner.height as usize;
        let selected = self.index();
        // 고른 줄이 늘 보이도록 가운데 근처에 둔다.
        let first = selected.saturating_sub(rows / 2).min(self.repos.len().saturating_sub(rows));
        for (i, r) in self.repos.iter().enumerate().skip(first).take(rows) {
            let row = Rect { y: inner.y + (i - first) as u16, height: 1, ..inner };
            let mut right = Vec::new();
            if inner.width >= 28 {
                right.push(Span::styled(spark(&r.commits, now, 7), LEAF));
            }
            let changes = r.status.changes.len();
            right.push(match changes {
                _ if r.error.is_some() => Span::styled("  읽기 실패", HOT),
                0 => Span::raw("     "),
                n => Span::styled(format!(" {:>4}", format!("●{}", n.min(999))), FRUIT),
            });
            if r.error.is_none() {
                let ahead = r.status.ahead_behind.map_or(0, |a| a.0).min(99);
                let text = if ahead > 0 { format!(" {:>3}", format!("↑{ahead}")) } else { "    ".into() };
                right.push(Span::styled(text, FIREFLY));
            }
            let right = Line::from(right).alignment(Alignment::Right);
            let room = (row.width as usize).saturating_sub(right.width() + 2);
            let (mark, style) = if i == selected {
                f.buffer_mut().set_style(row, Style::new().bg(SELECTED));
                ("▌", Style::new().fg(TEXT).add_modifier(Modifier::BOLD))
            } else {
                (" ", Style::new().fg(TEXT))
            };
            let name = Span::styled(clip(&r.name, room), style);
            f.render_widget(Line::from(vec![Span::styled(mark, LEAF), name]), row);
            f.render_widget(right, row);
        }
    }

    fn draw_tree(&self, f: &mut Frame, area: Rect, repo: &Repo, clock: Clock) {
        let Some(g) = self.trees.get(&repo.path) else { return };
        let mut c = Canvas::new(area.width, area.height);
        let (w, h) = (c.w as f32, c.h as f32);
        let ground = h * 0.90;
        let place = Place { cx: w / 2.0, ground, size: (ground - 4.0).min(w / 1.12) };
        tree::sky(&mut c, ground, true, clock.t);
        let (cw, ch) = (c.w, c.h);
        tree::hill(&mut c, place, 0, cw, ch, 1.0);
        g.tree.draw(&mut c, place, repo, g.shown, clock);
        let buf = f.buffer_mut();
        c.show(area, buf);

        let title = Style::new().fg(TEXT).add_modifier(Modifier::BOLD);
        centered(buf, area, area.y, &repo.name, title);
        let n = repo.commits.len();
        if n > 0 && g.shown < n as f32 {
            // 자라는 동안에는 그때의 날짜를 보여준다.
            let i = g.shown.max(0.0) as usize;
            let date = &repo.commits[n - 1 - i.min(n - 1)].date;
            centered(buf, area, area.y + 1, &format!("{date}  커밋 {}/{n}", i + 1), Style::new().fg(LEAF));
        } else if n == 0 && repo.error.is_none() {
            centered(buf, area, area.y + 1, "아직 커밋이 없는 씨앗", Style::new().fg(DIM));
        } else if let Some(e) = &repo.error {
            centered(buf, area, area.y + 1, e, Style::new().fg(HOT));
        }
        let legend = [
            ("♣", LEAF, "잎 커밋"),
            ("●", FRUIT, "열매 변경 파일"),
            ("*", FIREFLY, "반딧불 푸시 전"),
        ];
        let total: usize = legend.iter().map(|l| width(l.0) + width(l.2) + 3).sum();
        if total <= area.width as usize {
            let mut x = area.x + (area.width - total as u16) / 2 + 1;
            for (mark, color, text) in legend {
                x = put(buf, x, area.bottom() - 1, mark, Style::new().fg(color));
                x = put(buf, x + 1, area.bottom() - 1, text, Style::new().fg(TEXT)) + 1;
            }
        }
    }

    fn draw_forest(&mut self, f: &mut Frame, area: Rect, clock: Clock) {
        let (cols, rows) = grid(self.repos.len(), area);
        self.columns = cols;
        let (cw, rh) = (area.width as usize / cols, area.height as usize / rows);
        let mut c = Canvas::new(area.width, area.height);
        let bottom = c.h as f32;
        tree::sky(&mut c, bottom, false, clock.t);
        let selected = self.index();
        // 화면에 다 못 들어가면 고른 줄이 보이게 넘긴다.
        let first = (selected / cols + 1).saturating_sub(rows) * cols;
        let shown = self.repos.iter().enumerate().skip(first).take(cols * rows);
        for (i, r) in shown.clone() {
            let Some(g) = self.trees.get(&r.path) else { continue };
            let (col, row) = ((i - first) % cols, (i - first) / cols);
            // 아래 두 줄은 이름과 숫자 자리다.
            let base = ((row + 1) * rh - 2) * 2;
            let ground = base as f32 - 1.5;
            let height = (rh as f32 - 2.0) * 2.0 - 2.0;
            let x0 = col * cw;
            let size = height.min(cw as f32 / 1.12);
            let place = Place { cx: x0 as f32 + cw as f32 / 2.0, ground, size };
            let bright = if i == selected { 1.9 } else { 1.0 };
            tree::hill(&mut c, place, x0 + 1, x0 + cw - 1, base, bright);
            g.tree.draw(&mut c, place, r, g.shown, clock);
        }
        // 이름 뒤로 별이 비치지 않게 한다.
        for row in 1..=rows {
            for y in (row * rh - 2) * 2..row * rh * 2 {
                tree::sky_row(&mut c, y, bottom);
            }
        }
        let buf = f.buffer_mut();
        c.show(area, buf);
        for (i, r) in shown {
            let (col, row) = ((i - first) % cols, (i - first) / cols);
            let cell = Rect {
                x: area.x + (col * cw) as u16,
                y: area.y + ((row + 1) * rh) as u16 - 2,
                width: cw as u16,
                height: 2,
            };
            let style = if i == selected {
                Style::new().fg(BG).bg(LEAF).add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(TEXT)
            };
            centered(buf, cell, cell.y, &r.name, style);
            let mut note = age(r.commits.first().map(|c| clock.now - c.time));
            if r.error.is_some() {
                note = "읽기 실패".into();
            } else if !r.status.changes.is_empty() {
                note = format!("●{} {note}", r.status.changes.len());
            }
            let color = if r.status.changes.is_empty() { DIM } else { FRUIT };
            centered(buf, cell, cell.y + 1, &note, Style::new().fg(color));
        }
    }
}

/// 나무가 가장 크게 나오는 (열, 줄).
fn grid(n: usize, area: Rect) -> (usize, usize) {
    const MIN: (usize, usize) = (12, 7);
    let (w, h) = (area.width as usize, area.height as usize);
    let most = ((w / MIN.0).max(1), (h / MIN.1).max(1));
    let size = |cols: usize| {
        let rows = n.div_ceil(cols).max(1);
        (w / cols).min((h / rows).saturating_sub(2) * 2)
    };
    let cols = (1..=most.0)
        .filter(|&c| n.div_ceil(c) <= most.1)
        .max_by_key(|&c| (size(c), std::cmp::Reverse(c)))
        .unwrap_or(most.0);
    (cols, n.div_ceil(cols).clamp(1, most.1))
}

fn details(f: &mut Frame, area: Rect, r: &Repo, now: i64) {
    let st = &r.status;
    let changes = st.changes.len() as u16;
    let sides = r.sides.len() as u16;
    let free = area.height.saturating_sub(7);
    let change_rows = (changes.max(1) + 2).min((free / 2).max(3));
    let side_rows = if sides > 0 && free - change_rows >= sides + 8 { sides + 2 } else { 0 };
    let [state, files, branches, commits] = Layout::vertical([
        Constraint::Length(7),
        Constraint::Length(change_rows),
        Constraint::Length(side_rows),
        Constraint::Fill(1),
    ])
    .areas(area);

    let inner = panel(f, state, "상태", "", TEXT);
    let mut rows = Rows(inner);
    rows.text(f, "브랜치", st.branch.as_deref().unwrap_or("없음(분리된 HEAD)"), TEXT);
    let (remote, color) = match (&st.upstream, st.ahead_behind) {
        (None, _) => ("연결 없음".into(), DIM),
        (Some(_), None) => ("원격 브랜치 없음".into(), DIM),
        (Some(_), Some((0, 0))) => ("푸시 완료".into(), LEAF),
        (Some(_), Some((a, 0))) => (format!("푸시 전 {a}"), FIREFLY),
        (Some(_), Some((0, b))) => (format!("받을 것 {b}"), FRUIT),
        (Some(_), Some((a, b))) => (format!("푸시 전 {a}, 받을 것 {b}"), FIREFLY),
    };
    rows.text(f, "원격", &remote, color);
    rows.text(f, "커밋", &format!("{}개, 브랜치 {}개", r.total, r.branches), TEXT);
    rows.text(f, "마지막 커밋", &age(r.commits.first().map(|c| now - c.time)), TEXT);
    rows.text(f, "최근 14일", &spark(&r.commits, now, 14), LEAF);

    let staged = st.changes.iter().filter(|c| c.staged).count();
    let note = match (changes, staged) {
        (0, _) => String::new(),
        (n, 0) => format!("{n}개"),
        (n, s) => format!("{n}개, 준비됨 {s}"),
    };
    let inner = panel(f, files, "커밋 전 변경", &note, FRUIT);
    let mut rows = Rows(inner);
    if r.error.is_some() {
        rows.text(f, "읽지 못했습니다", "", HOT);
    } else if changes == 0 {
        rows.text(f, "모두 커밋됨", "", DIM);
    }
    let room = inner.height as usize;
    let fit = if st.changes.len() > room { room.saturating_sub(1) } else { room };
    for c in st.changes.iter().take(fit) {
        let Some(row) = rows.next() else { break };
        let mark = match c.kind {
            Kind::New => "새",
            Kind::Modified => "수정",
            Kind::Deleted => "삭제",
            Kind::Renamed => "이동",
            Kind::Conflict => "충돌",
        };
        let color = rgb(tree::kind_color(c.kind));
        let lines = c.lines.map_or(String::new(), |(a, d)| format!("+{a} -{d}"));
        let left = (row.width as usize).saturating_sub(width(&lines) + 6);
        let style = if c.staged { Style::new().fg(TEXT).add_modifier(Modifier::BOLD) } else { Style::new().fg(TEXT) };
        let spans = vec![
            Span::styled(format!("{mark}{}", " ".repeat(5 - width(mark))), color),
            Span::styled(clip_start(&c.path, left), style),
        ];
        f.render_widget(Line::from(spans), row);
        right_text(f, row, &lines, DIM);
    }
    if fit < st.changes.len() {
        rows.text(f, &format!("외 {}개", st.changes.len() - fit), "", DIM);
    }

    if side_rows > 0 {
        let inner = panel(f, branches, "합치지 않은 브랜치", "", TEXT);
        let mut rows = Rows(inner);
        for (i, s) in r.sides.iter().enumerate() {
            rows.pair(f, &s.name, rgb(tree::SIDES[i % tree::SIDES.len()]), &format!("{}커밋", s.commits.len()), DIM);
        }
    }

    let inner = panel(f, commits, "최근 커밋", "", LEAF);
    let mut rows = Rows(inner);
    for c in r.commits.iter().take(inner.height as usize) {
        let color = rgb(tree::leaf_color(now - c.time));
        rows.pair(f, &c.subject, TEXT, &age(Some(now - c.time)), color);
    }
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, color: Color) -> Rect {
    let room = (area.width as usize).saturating_sub(width(title) + 7);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(LINE)
        .title(Line::styled(format!(" {title} "), Style::new().fg(color).add_modifier(Modifier::BOLD)));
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

    /// 값이 길면 값을 자른다.
    fn text(&mut self, f: &mut Frame, label: &str, value: &str, color: Color) {
        let Some(row) = self.next() else { return };
        let label_color = if value.is_empty() { color } else { DIM };
        let room = (row.width as usize).saturating_sub(width(label) + 1);
        f.render_widget(Line::styled(label, label_color), row);
        right_text(f, row, &clip(value, room), color);
    }

    /// 왼쪽이 길면 왼쪽을 자른다.
    fn pair(&mut self, f: &mut Frame, left: &str, lc: Color, right: &str, rc: Color) {
        let Some(row) = self.next() else { return };
        let room = (row.width as usize).saturating_sub(width(right) + 1);
        f.render_widget(Line::styled(clip(left, room), lc), row);
        right_text(f, row, right, rc);
    }
}

/// 줄에 스타일을 주면 왼쪽 글자 색까지 덮으므로 글자에만 색을 준다.
fn right_text(f: &mut Frame, row: Rect, s: &str, color: Color) {
    f.render_widget(Line::from(Span::styled(s, color)).alignment(Alignment::Right), row);
}

/// 그림 위에 글자만 얹는다. 배경은 그림을 그대로 둔다. 다음 칸의 x를 돌려준다.
fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, style: Style) -> u16 {
    buf.set_string(x, y, s, style);
    x + width(s) as u16
}

fn centered(buf: &mut Buffer, area: Rect, y: u16, s: &str, style: Style) {
    let s = clip(s, area.width.saturating_sub(2) as usize);
    let x = area.x + (area.width - width(&s) as u16) / 2;
    put(buf, x, y, &s, style);
}

/// 최근 `days`일의 하루별 커밋 수. 오른쪽 끝이 지난 24시간이다.
fn spark(commits: &[Commit], now: i64, days: usize) -> String {
    const LEVELS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let mut counts = vec![0usize; days];
    for c in commits {
        let ago = ((now - c.time).max(0) / DAY) as usize;
        if ago < days {
            counts[days - 1 - ago] += 1;
        }
    }
    let max = counts.iter().copied().max().unwrap_or(0).max(4);
    counts.iter().map(|&n| if n == 0 { ' ' } else { LEVELS[(n * 8).div_ceil(max) - 1] }).collect()
}

fn age(secs: Option<i64>) -> String {
    let Some(s) = secs else { return "없음".into() };
    match s {
        ..60 => "방금".into(),
        60..3600 => format!("{}분 전", s / 60),
        3600..DAY => format!("{}시간 전", s / 3600),
        _ if s < 60 * DAY => format!("{}일 전", s / DAY),
        _ if s < 730 * DAY => format!("{}달 전", s / (30 * DAY)),
        _ => format!("{}년 전", s / (365 * DAY)),
    }
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// 표시 폭을 넘으면 말줄임표로 자른다. 한글은 두 칸으로 센다.
fn clip(s: &str, room: usize) -> String {
    cut(s, room, s.chars(), |out| out.push('…'))
}

/// 경로는 파일 이름이 있는 뒤쪽을 남긴다.
fn clip_start(s: &str, room: usize) -> String {
    let cut = cut(s, room, s.chars().rev(), |out| out.push('…'));
    if cut == s { cut } else { cut.chars().rev().collect() }
}

fn cut(s: &str, room: usize, chars: impl Iterator<Item = char>, end: impl Fn(&mut String)) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    let mut out = String::new();
    let mut used = 1;
    for c in chars {
        let w = width(c.encode_utf8(&mut [0; 4]));
        if used + w > room {
            break;
        }
        used += w;
        out.push(c);
    }
    if room > 0 {
        end(&mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tests::sample;
    use ratatui::{Terminal, backend::TestBackend};

    const NOW: i64 = 1_800_000_000;

    fn view(repos: Vec<Repo>) -> View {
        let mut v = View::new("C:\\claude".into(), None);
        v.update(Msg::Found(repos.iter().map(|r| r.path.clone()).collect()));
        for r in repos {
            v.update(Msg::Repo(Arc::new(r)));
        }
        v
    }

    fn many() -> Vec<Repo> {
        let mut out: Vec<Repo> = [0, 1, 3, 20, 58, 104, 300, 5000]
            .iter()
            .enumerate()
            .map(|(i, &n)| sample(&format!("저장소-{i}"), n, if i % 2 == 0 && n > 0 { &[5, 2] } else { &[] }, i * 4))
            .collect();
        out[2].error = Some("fatal: 시험".into());
        out
    }

    fn buffer(w: u16, h: u16, v: &mut View) -> Buffer {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| v.draw_at(f, NOW)).unwrap();
        t.backend().buffer().clone()
    }

    fn screen(w: u16, h: u16, v: &mut View) -> String {
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        buffer(w, h, v).content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    fn finish(v: &mut View) {
        for _ in 0..100 {
            v.tick(0.25);
        }
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut views = [view(many()), view(vec![]), View::new("x".into(), None)];
        for w in (1..=250).step_by(23) {
            for h in [1, 17, 18, 24, 43, 80] {
                for v in &mut views {
                    for _ in 0..2 {
                        screen(w, h, v);
                        v.tick(0.2);
                        v.step(0, 1);
                        v.toggle_forest();
                    }
                }
            }
        }
    }

    #[test]
    fn main_information_is_shown() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (120, 30), (200, 50)] {
            let mut v = view(vec![sample("topolio", 58, &[3], 5), sample("sanda", 9, &[], 0)]);
            v.selected = Some("topolio".into());
            finish(&mut v);
            let s = screen(w, h, &mut v);
            for word in ["topolio", "sanda", "●5", "푸시전4", "58개", "수정", "저장소2"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &mut view(vec![])).contains("터미널을키워"));
        assert!(screen(90, 24, &mut view(vec![])).contains("찾지못했습니다"));
    }

    #[test]
    fn a_new_commit_grows_only_the_new_leaf() {
        let mut v = view(vec![sample("a", 10, &[], 0)]);
        finish(&mut v);
        v.update(Msg::Repo(Arc::new(sample("a", 11, &[], 0))));
        let g = &v.trees[Path::new("a")];
        assert_eq!((g.shown, g.tree.end()), (10.0, 11.0));
        v.windy = false;
        assert!(v.tick(0.1));
        finish(&mut v);
        assert!(!v.tick(0.1));
    }

    #[test]
    fn selection_survives_sorting_and_removal() {
        let mut v = view(vec![sample("b", 3, &[], 1), sample("a", 3, &[], 9), sample("c", 3, &[], 0)]);
        v.step(0, 9);
        assert_eq!(v.selected_path(), Some(Path::new("c")));
        v.next_sort();
        assert_eq!(v.repos[0].name, "a");
        assert_eq!(v.selected_path(), Some(Path::new("c")));
        v.update(Msg::Found(vec!["a".into(), "b".into()]));
        assert_eq!(v.selected_path(), Some(Path::new("a")));
    }

    #[test]
    fn forest_fits_every_repository() {
        for n in [1, 5, 23, 40] {
            let (cols, rows) = grid(n, Rect::new(0, 0, 150, 40));
            assert!(cols * rows >= n, "{n}: {cols}x{rows}");
        }
        assert_eq!(grid(500, Rect::new(0, 0, 72, 16)), (6, 2));
    }

    #[test]
    fn formatting() {
        assert_eq!(age(None), "없음");
        assert_eq!(age(Some(-5)), "방금");
        assert_eq!(age(Some(7200)), "2시간 전");
        assert_eq!(age(Some(3 * DAY)), "3일 전");
        assert_eq!(age(Some(800 * DAY)), "2년 전");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip_start("src/ui.rs", 6), "…ui.rs");
        assert_eq!(clip_start("ui.rs", 6), "ui.rs");
        let now = 10 * DAY;
        let mut c = crate::tree::tests::commits(3, now, 0);
        c[2].time = now - 2 * DAY;
        assert_eq!(spark(&c, now, 3), "▂ ▄");
    }

    /// 눈으로 확인할 때: `cargo test dump -- --ignored`. target/preview에 PPM으로 남긴다.
    #[test]
    #[ignore]
    fn dump() {
        let dir = Path::new("target/preview");
        std::fs::create_dir_all(dir).unwrap();
        let save = |name: &str, b: &Buffer| {
            let (w, h) = (b.area.width, b.area.height);
            let mut out = format!("P6\n{w} {}\n255\n", h * 2).into_bytes();
            for y in 0..h * 2 {
                for x in 0..w {
                    let cell = &b[(x, y / 2)];
                    let top = y % 2 == 0 && cell.symbol() == "▀";
                    // 두 칸짜리 글자의 뒤 칸은 색이 비어 있다.
                    let color = if top { cell.fg } else { cell.bg };
                    let Color::Rgb(r, g, bl) = (if color == Color::Reset { BG } else { color }) else {
                        unreachable!()
                    };
                    out.extend([r, g, bl]);
                }
            }
            std::fs::write(dir.join(name), out).unwrap();
        };
        let mut v = view(many());
        for i in 0..8 {
            v.selected = Some(format!("저장소-{i}").into());
            finish(&mut v);
            save(&format!("tree{i}.ppm"), &buffer(150, 42, &mut v));
        }
        v.replay();
        for i in 0..4 {
            for _ in 0..12 {
                v.tick(0.25);
            }
            save(&format!("grow{i}.ppm"), &buffer(150, 42, &mut v));
        }
        v.toggle_forest();
        finish(&mut v);
        v.selected = Some("저장소-3".into());
        save("forest.ppm", &buffer(150, 42, &mut v));
    }
}
