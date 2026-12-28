//! 화면 배치와 패널. 오른쪽에 프로젝트와 변경 기록을 두고, 나머지는 작업실(캐릭터)이나
//! 레이더(세션 목록과 함께)로 쓴다.

use std::time::SystemTime;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};

use crate::{
    brief::Pose,
    collect::Snapshot,
    office::{self, Scene},
    radar::{self, Bearings, Blip},
    scan::{Kind, Project},
    sessions::{Session, Status},
};

pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 20;
const MIN_SIDE: u16 = 28;
const CARD_WIDTH: u16 = 50;
const CARD_HEIGHT: u16 = office::HEIGHT + 2;
/// 끝난 뒤 이 시간(초) 동안 기뻐한 다음 잔다.
const CHEER: u64 = 120;

const BG: Color = Color::Rgb(radar::BACKGROUND[0], radar::BACKGROUND[1], radar::BACKGROUND[2]);
const LINE: Color = Color::Rgb(32, 74, 62);
const TEXT: Color = Color::Rgb(212, 236, 224);
const DIM: Color = Color::Rgb(120, 156, 142);
const SELECT: Color = Color::Rgb(18, 52, 44);
const GREEN: Color = Color::Rgb(96, 240, 160);
const AMBER: Color = Color::Rgb(255, 190, 80);
const RED: Color = Color::Rgb(255, 104, 96);
const BLUE: Color = Color::Rgb(110, 190, 250);
const FADED: Color = Color::Rgb(100, 150, 130);

pub struct View {
    pub root: String,
    pub radar_mode: bool,
    pub spinning: bool,
    pub sweep: f32,
    /// 비행기 움직임에 쓰는 초
    pub clock: f32,
    now: Snapshot,
    selected: Option<String>,
    bearings: Bearings,
}

impl View {
    pub fn new(root: String) -> Self {
        Self {
            root,
            radar_mode: false,
            spinning: true,
            sweep: 0.0,
            clock: 0.0,
            now: Snapshot::default(),
            selected: None,
            bearings: Bearings::default(),
        }
    }

    pub fn update(&mut self, s: Snapshot) {
        self.bearings.assign(s.projects.iter().map(|p| p.name.as_str()));
        self.now = s;
    }

    /// 고르지 않았으면 가장 최근에 바뀐 프로젝트를 따라간다.
    fn current(&self) -> Option<(usize, &Project)> {
        let wanted = self.selected.as_ref();
        let list = &self.now.projects;
        list.iter()
            .enumerate()
            .find(|(_, p)| Some(&p.name) == wanted)
            .or_else(|| list.iter().enumerate().next())
    }

    pub fn step(&mut self, by: isize) {
        let at = self.current().map_or(0, |(i, _)| i);
        let to = at.saturating_add_signed(by).min(self.now.projects.len().saturating_sub(1));
        self.selected = self.now.projects.get(to).map(|p| p.name.clone());
    }

    pub fn follow_latest(&mut self) {
        self.selected = None;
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
        let now = SystemTime::now();
        self.header(f, head);
        self.footer(f, foot);
        if self.radar_mode {
            self.radar(f, middle, now);
            let [strips, detail] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(9)]).areas(left);
            self.sessions_panel(f, strips, now);
            self.detail_panel(f, detail, now);
        } else {
            self.office(f, left.union(middle), now);
        }
        let [projects, changes] =
            Layout::vertical([Constraint::Fill(3), Constraint::Fill(2)]).areas(right);
        self.projects_panel(f, projects, now);
        self.changes_panel(f, changes, now);
    }

    fn sessions_of<'a>(&'a self, project: &'a str) -> impl Iterator<Item = &'a Session> {
        self.now.sessions.iter().filter(move |s| s.project.as_deref() == Some(project))
    }

    fn radar(&self, f: &mut Frame, area: Rect, now: SystemTime) {
        let current = self.current().map(|(_, p)| p.name.as_str());
        let blips: Vec<Blip> = self
            .now
            .projects
            .iter()
            .map(|p| {
                let age = p.last.map(|at| age(now, at));
                Blip {
                    name: &p.name,
                    age: age.map(|a| a as f32),
                    color: freshness(age),
                    selected: current == Some(p.name.as_str()),
                    // 쉬는 세션까지 날리면 무엇이 진행 중인지 묻힌다.
                    planes: self
                        .sessions_of(&p.name)
                        .filter(|s| s.status != Status::Idle)
                        .map(|s| status_color(s.status))
                        .collect(),
                }
            })
            .collect();
        let tower: Vec<Color> = self
            .now
            .sessions
            .iter()
            .filter(|s| s.project.is_none() && s.status != Status::Idle)
            .map(|s| status_color(s.status))
            .collect();
        radar::render(area, f.buffer_mut(), &blips, &tower, &self.bearings, self.sweep, self.clock);
    }

    fn office(&self, f: &mut Frame, area: Rect, now: SystemTime) {
        let list = &self.now.sessions;
        if list.is_empty() {
            let text = "\n\n실행 중인 Claude 세션이 없습니다.\n작업을 시작하면 캐릭터가 나타납니다.";
            f.render_widget(Paragraph::new(text).style(DIM).alignment(Alignment::Center), area);
            return;
        }
        let columns = (area.width / CARD_WIDTH).max(1);
        let full = usize::from(columns * (area.height / CARD_HEIGHT));
        // 다 못 보여주면 맨 아랫줄에 남은 수를 적는다.
        let room = if list.len() <= full {
            full
        } else {
            usize::from(columns * ((area.height - 1) / CARD_HEIGHT))
        };
        let width = area.width / columns;
        for (i, s) in list.iter().take(room).enumerate() {
            let (column, row) = (i as u16 % columns, i as u16 / columns);
            let card = Rect::new(area.x + column * width, area.y + row * CARD_HEIGHT, width, CARD_HEIGHT);
            self.card(f, card, s, now);
        }
        if list.len() > room {
            let rest: Vec<&str> = list[room..].iter().map(project_name).collect();
            let text = format!(" 외 {}개: {}", rest.len(), rest.join(", "));
            let row = Rect { y: area.bottom() - 1, height: 1, ..area };
            f.render_widget(Line::styled(clip(&text, usize::from(area.width)), DIM), row);
        }
    }

    fn card(&self, f: &mut Frame, area: Rect, s: &Session, now: SystemTime) {
        let since = age(now, s.since);
        let scene = scene(s, since);
        let (state, color) = match scene {
            Scene::Done => ("방금 끝남", GREEN),
            _ => (status_name(s.status), status_color(s.status)),
        };
        let title = clip(project_name(s), usize::from(area.width).saturating_sub(width(state) + 9));
        let inner = panel(f, area, &title, state, color);
        let [picture, _, text] = Layout::horizontal([
            Constraint::Length(office::WIDTH),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(inner);
        office::render(picture, f.buffer_mut(), scene, s.pid, self.clock);

        let room = usize::from(text.width);
        let mut rows = Rows(text);
        let doing = match (scene, &s.act) {
            (Scene::Done, _) => "작업을 마쳤어요",
            (Scene::Sleep, _) => "다음 일을 기다리며 자는 중",
            (_, Some(act)) => &act.text,
            (Scene::Wait, None) => "답을 기다리는 중",
            (_, None) => "다음 할 일을 생각하는 중",
        };
        let bold = Style::new().fg(TEXT).add_modifier(Modifier::BOLD);
        for part in wrap(doing, room, 2) {
            rows.line(f, Span::styled(part, bold), "", DIM);
        }
        if let Some(step) = &s.step {
            let what = if step.text.is_empty() { if step.done == step.total { "모두 끝" } else { "할 일" } } else { &step.text };
            for part in wrap(&format!("{}/{} {what}", step.done, step.total), room, 2) {
                rows.line(f, Span::styled(part, office::coat(s.pid)), "", DIM);
            }
        }
        if rows.0.height > 1
            && let Some(last) = &s.last
        {
            rows.line(f, Span::styled(format!("직전: {}", last.text), DIM), "", DIM);
        }
        let mut foot = duration(since);
        if s.subagents > 0 {
            foot += &format!("  {}보조 {}", "▟▙ ".repeat(s.subagents.min(4)), s.subagents);
        }
        if !s.jobs.is_empty() {
            foot += &format!("  {}", s.jobs.join(" "));
        }
        let row = Rect { y: text.bottom() - 1, height: 1, ..text };
        f.render_widget(Line::styled(clip(&foot, room), DIM), row);
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let count = |s| self.now.sessions.iter().filter(|x| x.status == s).count();
        let mut left = vec![
            Span::styled(" ARBA Claude Tower", Style::new().fg(GREEN).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  작업 {}", count(Status::Busy)), AMBER),
        ];
        if count(Status::Waiting) > 0 {
            left.push(Span::styled(
                format!("  응답 필요 {}", count(Status::Waiting)),
                Style::new().fg(RED).add_modifier(Modifier::BOLD),
            ));
        }
        left.push(Span::styled(format!("  쉼 {}", count(Status::Idle)), BLUE));
        let state = match (self.now.ready, self.now.live) {
            (false, _) => "폴더를 훑는 중  ",
            (true, false) => "실시간 감시 안 됨  ",
            _ => "",
        };
        let clock = chrono::Local::now().format("%H:%M:%S ");
        let left = Line::from(left);
        let mut right = format!("{state}{clock}");
        let long = format!("{}  {right}", self.root);
        if left.width() + width(&long) + 2 <= usize::from(area.width) {
            right = long;
        }
        f.render_widget(left, area);
        f.render_widget(Line::styled(right, DIM).alignment(Alignment::Right), area);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let keys = [
            ("q", "끝내기"),
            ("Tab", if self.radar_mode { "작업실" } else { "레이더" }),
            ("space", if self.spinning { "멈춤" } else { "움직임" }),
            ("↑↓", "프로젝트 고르기"),
            ("a", "최근 변경 따라가기"),
        ];
        let mut spans = Vec::new();
        for (key, what) in keys {
            spans.push(Span::styled(format!(" {key} "), GREEN));
            spans.push(Span::styled(format!("{what} "), DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn sessions_panel(&self, f: &mut Frame, area: Rect, now: SystemTime) {
        let list = &self.now.sessions;
        let mut rows = Rows(panel(f, area, "Claude 세션", &format!("{}개", list.len()), AMBER));
        if list.is_empty() {
            rows.line(f, Span::styled("실행 중인 세션 없음", DIM), "", DIM);
            return;
        }
        let shown = fitting(list.len(), usize::from(rows.0.height) / 2);
        for s in &list[..shown] {
            let color = status_color(s.status);
            let name = project_name(s);
            rows.line(
                f,
                Span::styled(format!("◆ {name}"), Style::new().fg(TEXT).add_modifier(Modifier::BOLD)),
                status_name(s.status),
                color,
            );
            rows.line(
                f,
                Span::styled(format!("  {}", activity(s)), DIM),
                &duration(age(now, s.since)),
                DIM,
            );
        }
        if shown < list.len() {
            rows.line(f, Span::styled(format!("  외 {}개", list.len() - shown), DIM), "", DIM);
        }
    }

    fn detail_panel(&self, f: &mut Frame, area: Rect, now: SystemTime) {
        let Some((_, p)) = self.current() else {
            panel(f, area, "프로젝트", "", GREEN);
            return;
        };
        let mode = if self.selected.is_some() { "고정" } else { "최근" };
        let mut rows = Rows(panel(f, area, &clip(&p.name, usize::from(area.width) - 12), mode, GREEN));
        let ago = |t: Option<SystemTime>| t.map_or("없음".to_owned(), |t| when(age(now, t)));
        rows.pair(f, "마지막 변경", &ago(p.last));
        rows.pair(f, "24시간 동안", &format!("파일 {}개", p.today));
        rows.pair(f, "브랜치", p.branch.as_deref().unwrap_or("Git 아님"));
        rows.pair(f, "마지막 커밋", &ago(p.commit));
        let busy = self.sessions_of(&p.name).filter(|s| s.status != Status::Idle).count();
        rows.pair(f, "세션", &format!("{}개 (작업 {busy})", self.sessions_of(&p.name).count()));
        let programs = self.now.programs.get(&p.name).map_or("없음".to_owned(), |v| v.join(", "));
        rows.pair(f, "실행 중", &programs);
        rows.line(f, Span::styled(clip_left(&p.last_file, usize::from(rows.0.width)), DIM), "", DIM);
    }

    fn projects_panel(&self, f: &mut Frame, area: Rect, now: SystemTime) {
        let list = &self.now.projects;
        let mut rows = Rows(panel(f, area, "프로젝트", &format!("{}개 최근순", list.len()), GREEN));
        let at = self.current().map_or(0, |(i, _)| i);
        let height = usize::from(rows.0.height);
        // 고른 줄이 늘 보이도록 민다.
        let first = (at + 1).saturating_sub(height);
        for (i, p) in list.iter().enumerate().skip(first).take(height) {
            let age = p.last.map(|t| age(now, t));
            let running = self.now.programs.contains_key(&p.name);
            let worked = self.sessions_of(&p.name).any(|s| s.status != Status::Idle);
            let mark = match (worked, running) {
                (true, _) => "◆",
                (_, true) => "▶",
                _ => "●",
            };
            let color = if worked { AMBER } else { freshness(age) };
            if i == at {
                f.buffer_mut().set_style(Rect { height: 1, ..rows.0 }, Style::new().bg(SELECT));
            }
            rows.line(
                f,
                Span::styled(format!("{mark} {}", p.name), color),
                &age.map_or("-".to_owned(), when),
                DIM,
            );
        }
    }

    fn changes_panel(&self, f: &mut Frame, area: Rect, now: SystemTime) {
        let mut rows = Rows(panel(f, area, "실시간 변경", "", BLUE));
        if self.now.changes.is_empty() {
            rows.line(f, Span::styled("켠 뒤로 바뀐 파일 없음", DIM), "", DIM);
        }
        for c in self.now.changes.iter().take(usize::from(rows.0.height)) {
            let (mark, color) = match c.kind {
                Kind::Created => ("+", GREEN),
                Kind::Modified => ("~", AMBER),
                Kind::Removed => ("-", RED),
            };
            // 폴더보다 파일 이름이 중요하므로 앞쪽 경로를 줄인다.
            let file = c.file.rsplit('/').next().unwrap_or(&c.file);
            let time = when(age(now, c.at));
            let room = usize::from(rows.0.width).saturating_sub(width(&time) + 4);
            let project = clip(&c.project, room.saturating_sub(width(file) + 1).max(room / 2));
            rows.line(f, Span::styled(format!("{mark} {project}/{file}"), color), &time, DIM);
        }
    }
}

fn project_name(s: &Session) -> &str {
    s.project.as_deref().unwrap_or("프로젝트 미정")
}

fn scene(s: &Session, since: u64) -> Scene {
    match s.status {
        Status::Waiting => Scene::Wait,
        Status::Busy => Scene::Work(s.act.as_ref().map_or(Pose::Think, |a| a.pose)),
        // 켜기만 하고 일을 시키지 않은 세션은 끝낸 일이 없다.
        Status::Idle if since < CHEER && s.last.is_some() => Scene::Done,
        Status::Idle => Scene::Sleep,
    }
}

fn status_color(s: Status) -> Color {
    match s {
        Status::Busy => AMBER,
        Status::Waiting => RED,
        Status::Idle => BLUE,
    }
}

fn status_name(s: Status) -> &'static str {
    match s {
        Status::Busy => "작업 중",
        Status::Waiting => "응답 필요",
        Status::Idle => "쉼",
    }
}

fn activity(s: &Session) -> String {
    let mut parts = vec![format!("#{}", s.pid)];
    if s.status == Status::Busy {
        parts.push(s.act.as_ref().map_or("생각 중".to_owned(), |a| a.text.clone()));
    }
    if s.subagents > 0 {
        parts.push(format!("보조 {}", s.subagents));
    }
    parts.extend(s.jobs.iter().cloned());
    parts.join(" ")
}

fn freshness(age: Option<u64>) -> Color {
    match age {
        Some(0..=600) => GREEN,
        Some(601..=86_400) => Color::Rgb(110, 210, 190),
        _ => FADED,
    }
}

fn age(now: SystemTime, at: SystemTime) -> u64 {
    now.duration_since(at).map_or(0, |d| d.as_secs())
}

/// `room`개까지 들어갈 때, 다 못 보여주면 "외 n개" 줄 자리를 하나 비운다.
fn fitting(len: usize, room: usize) -> usize {
    if len <= room { len } else { room.saturating_sub(1) }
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

    fn line(&mut self, f: &mut Frame, left: Span, right: &str, right_color: Color) {
        let Some(row) = self.next() else { return };
        let gap = usize::from(!right.is_empty());
        let room = usize::from(row.width).saturating_sub(width(right) + gap);
        f.render_widget(Line::styled(clip(&left.content, room), left.style), row);
        f.render_widget(Line::styled(right, right_color).alignment(Alignment::Right), row);
    }

    fn pair(&mut self, f: &mut Frame, label: &str, value: &str) {
        let room = usize::from(self.0.width).saturating_sub(width(label) + 1);
        self.line(f, Span::styled(label.to_owned(), DIM), &clip(value, room), TEXT);
    }
}

fn duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}초"),
        60..=3599 => format!("{}분 {}초", secs / 60, secs % 60),
        3600..=86_399 => format!("{}시간 {}분", secs / 3600, secs / 60 % 60),
        _ => format!("{}일 {}시간", secs / 86_400, secs / 3600 % 24),
    }
}

fn when(secs: u64) -> String {
    match secs {
        0..=2 => "방금".to_owned(),
        3..=59 => format!("{secs}초 전"),
        60..=3599 => format!("{}분 전", secs / 60),
        3600..=86_399 => format!("{}시간 전", secs / 3600),
        _ => format!("{}일 전", secs / 86_400),
    }
}

pub fn width(s: &str) -> usize {
    Span::raw(s).width()
}

/// 표시 폭을 넘으면 말줄임표로 자른다. 한글은 두 칸으로 센다.
fn clip(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    let kept = take_width(s.chars(), room);
    if room > 0 { kept + "…" } else { kept }
}

/// 표시 폭에 맞춰 최대 `lines`줄로 나누고, 넘치면 마지막 줄을 줄인다.
fn wrap(s: &str, room: usize, lines: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() && out.len() + 1 < lines && width(rest) > room {
        let mut end = 0;
        let mut used = 0;
        for (i, c) in rest.char_indices() {
            used += width(c.encode_utf8(&mut [0; 4]));
            if used > room {
                break;
            }
            end = i + c.len_utf8();
        }
        if end == 0 {
            break;
        }
        // 낱말 가운데보다 빈칸에서 나누되, 줄이 너무 짧아지면 그대로 자른다.
        if !rest[end..].starts_with(' ')
            && let Some(space) = rest[..end].rfind(' ').filter(|&i| i * 2 > end)
        {
            end = space;
        }
        out.push(rest[..end].to_owned());
        rest = rest[end..].trim_start();
    }
    if !rest.is_empty() {
        out.push(clip(rest, room));
    }
    out
}

/// 앞쪽을 잘라 파일 이름이 남게 한다.
fn clip_left(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    let kept: String = take_width(s.chars().rev(), room).chars().rev().collect();
    if room > 0 { "…".to_owned() + &kept } else { kept }
}

/// 말줄임표 한 칸을 뺀 폭만큼 글자를 모은다.
fn take_width(chars: impl Iterator<Item = char>, room: usize) -> String {
    let mut used = 1;
    chars
        .take_while(|c| {
            used += width(c.encode_utf8(&mut [0; 4]));
            used <= room
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{brief::{Act, Step}, scan::Change};
    use ratatui::{Terminal, backend::TestBackend};
    use std::time::Duration;

    fn sample() -> Snapshot {
        let now = SystemTime::now();
        let ago = |s| now - Duration::from_secs(s);
        let session = |pid, status, project: Option<&str>| Session {
            pid,
            status,
            since: ago(75),
            started: ago(4000),
            project: project.map(str::to_owned),
            act: (status == Status::Busy)
                .then(|| Act { pose: Pose::Type, text: "ui.rs 고치는 중".into() }),
            last: Some(Act { pose: Pose::Run, text: "테스트 돌리는 중".into() }),
            step: Some(Step { text: "아주 긴 단계 설명이 두 줄을 넘어가도 괜찮은지 보기".into(), done: 2, total: 5 }),
            subagents: 2,
            jobs: vec!["cargo".into()],
        };
        Snapshot {
            projects: (0..45)
                .map(|i| Project {
                    name: format!("프로젝트-{i}"),
                    last: (i != 44).then(|| ago(i * i * 700)),
                    last_file: "src/아주/긴/경로/이름/그리고/파일.rs".into(),
                    today: 3,
                    branch: Some("main".into()),
                    commit: Some(ago(9000)),
                })
                .collect(),
            changes: vec![Change {
                at: now, project: "프로젝트-0".into(), file: "src/new.rs".into(), kind: Kind::Created,
            }],
            sessions: vec![
                session(1, Status::Waiting, Some("프로젝트-1")),
                session(2, Status::Busy, Some("프로젝트-0")),
                session(3, Status::Busy, None),
                session(4, Status::Idle, Some("프로젝트-3")),
            ],
            programs: [("프로젝트-0".to_owned(), vec!["node".to_owned()])].into(),
            ready: true,
            live: true,
        }
    }

    fn view(s: Snapshot) -> View {
        let mut v = View::new("C:\\claude".into());
        v.update(s);
        v
    }

    fn screen(w: u16, h: u16, view: &View) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut views = [view(sample()), view(Snapshot::default())];
        for w in (1..=260).step_by(11) {
            for h in [1, 5, 19, 20, 24, 40, 61, 90] {
                for v in &mut views {
                    v.radar_mode = !v.radar_mode;
                    v.sweep += 0.7;
                    v.clock += 0.9;
                    screen(w, h, v);
                }
            }
        }
    }

    #[test]
    fn important_things_are_shown_at_common_sizes() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (120, 30), (140, 40), (200, 50)] {
            let mut v = view(sample());
            v.radar_mode = true;
            let s = screen(w, h, &v);
            for word in ["Claude세션", "4개", "응답필요1", "프로젝트-1", "new.rs", "1분15초", "마지막커밋"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &view(sample())).contains("터미널을키워"));
    }

    #[test]
    fn office_shows_what_each_session_does() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (120, 30), (150, 42)] {
            let s = screen(w, h, &view(sample()));
            for word in ["프로젝트-1", "응답필요", "ui.rs고치는중", "2/5", "보조2"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        let s = screen(MIN_WIDTH, MIN_HEIGHT, &view(sample()));
        assert!(s.contains("외2개"), "{s}");
        assert!(screen(120, 30, &view(Snapshot::default())).contains("캐릭터가나타납니다"));
        let mut idle = sample().sessions.remove(3);
        assert_eq!(scene(&idle, 10), Scene::Done);
        assert_eq!(scene(&idle, 500), Scene::Sleep);
        idle.last = None;
        assert_eq!(scene(&idle, 10), Scene::Sleep);
    }

    #[test]
    fn selection_follows_the_project_not_the_row() {
        let mut v = view(sample());
        assert_eq!(v.current().unwrap().0, 0);
        v.step(-1);
        assert_eq!(v.current().unwrap().0, 0);
        v.step(2);
        let mut s = sample();
        s.projects.swap(2, 10);
        v.update(s);
        assert_eq!(v.current().unwrap().0, 10);
        v.step(1000);
        assert_eq!(v.current().unwrap().0, 44);
        v.follow_latest();
        assert_eq!(v.current().unwrap().0, 0);
        let mut empty = view(Snapshot::default());
        empty.step(1);
        assert!(empty.current().is_none());
    }

    #[test]
    fn formatting() {
        assert_eq!(duration(59), "59초");
        assert_eq!(duration(3661), "1시간 1분");
        assert_eq!(when(1), "방금");
        assert_eq!(when(90_000), "1일 전");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip("abc", 0), "");
        assert_eq!(clip_left("src/main.rs", 8), "…main.rs");
        assert_eq!(wrap("hello big world", 9, 2), ["hello big", "world"]);
        assert_eq!(wrap("가나다라마바", 4, 2), ["가나", "다…"]);
        assert_eq!(wrap("가", 1, 2), ["…"]);
        assert!(wrap("", 9, 2).is_empty());
        assert_eq!(fitting(3, 3), 3);
        assert_eq!(fitting(4, 3), 2);
        assert_eq!(fitting(4, 0), 0);
    }
}
