//! 화면 배치와 그리기. 왼쪽에 수족관과 그래프, 오른쪽에 프로세스 목록과 상세를 둔다.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

use crate::{
    collect::{Host, Process, Snapshot},
    model::{self, Row, Sort},
    tank::{self, Tank},
    win::{self, KillError},
};

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 20;
/// 이보다 좁으면 수족관을 위, 목록을 아래에 둔다.
const SIDE_BY_SIDE: u16 = 100;
const HISTORY: usize = 300;
/// 드나든 프로세스를 기억하는 개수
const EVENTS: usize = 50;
/// 끝내기 결과를 아래 줄에 보여주는 시간
const NOTICE: Duration = Duration::from_secs(6);

const BG: Color = Color::Rgb(8, 12, 26);
const LINE: Color = Color::Rgb(40, 62, 92);
const TEXT: Color = Color::Rgb(214, 226, 240);
const DIM: Color = Color::Rgb(126, 146, 176);
const TRACK: Color = Color::Rgb(24, 36, 58);
const PICK: Color = Color::Rgb(30, 58, 92);
const CPU: Color = Color::Rgb(255, 150, 70);
const MEM: Color = Color::Rgb(90, 200, 235);
const BORN: Color = Color::Rgb(120, 225, 150);
const DANGER: Color = Color::Rgb(255, 104, 96);
const GONE: Color = Color::Rgb(160, 160, 176);

const HELP: [(&str, &str); 18] = [
    ("물고기", "프로세스 하나(묶으면 같은 이름 전체)"),
    ("크기", "메모리. 2GB부터 고래"),
    ("붉은 빛, 속도", "CPU를 많이 쓸수록 뜨겁고 빠름"),
    ("물 높이", "전체 메모리 사용률"),
    ("바닥 불기둥", "CPU 스레드별 사용률"),
    ("위에서 떨어짐", "방금 켜진 프로세스"),
    ("뒤집혀 떠오름", "끝난 프로세스"),
    ("", ""),
    ("↑ ↓ PgUp PgDn", "고르기 (마우스 클릭, 휠도 됨)"),
    ("c m i n", "CPU, 메모리, I/O, 이름순"),
    ("g", "같은 이름 묶기와 풀기"),
    ("/", "이름이나 PID로 찾기"),
    ("x, Del", "고른 프로세스 끝내기 (한 번 더 물어봄)"),
    ("l", "물고기 이름표 켜기와 끄기"),
    ("space", "화면 멈춤과 다시 시작"),
    ("Esc", "찾기, 선택 풀기. 풀 것이 없으면 나가기"),
    ("q", "나가기"),
    ("?", "이 도움말"),
];

/// 끝내도 되는지 묻는 창. 묻는 동안 목록이 바뀌어도 처음 고른 것만 끝낸다.
struct Confirm {
    name: String,
    targets: Vec<Process>,
    warnings: Vec<&'static str>,
}

struct Notice {
    text: String,
    color: Color,
    until: Instant,
}

struct Event {
    born: bool,
    name: String,
    pid: u32,
}

pub struct View {
    host: Host,
    now: Option<Snapshot>,
    /// 거르고 정렬한 줄
    rows: Vec<Row>,
    pub sort: Sort,
    pub grouped: bool,
    pub filter: String,
    pub typing: bool,
    pub labels: bool,
    pub paused: bool,
    pub help: bool,
    pub selected: Option<u64>,
    confirm: Option<Confirm>,
    notice: Option<Notice>,
    offset: usize,
    list: Rect,
    tank: Tank,
    cpu: VecDeque<f32>,
    mem: VecDeque<f32>,
    /// 줄마다 최근 CPU 사용률
    trails: HashMap<u64, VecDeque<f32>>,
    events: VecDeque<Event>,
    path: Option<(u32, u64, String)>,
}

fn push<T>(history: &mut VecDeque<T>, value: T, limit: usize) {
    if history.len() == limit {
        history.pop_front();
    }
    history.push_back(value);
}

impl View {
    pub fn new(host: Host) -> Self {
        Self {
            host,
            now: None,
            rows: Vec::new(),
            sort: Sort::Cpu,
            grouped: true,
            filter: String::new(),
            typing: false,
            labels: true,
            paused: false,
            help: false,
            selected: None,
            confirm: None,
            notice: None,
            offset: 0,
            list: Rect::ZERO,
            tank: Tank::new(),
            cpu: VecDeque::new(),
            mem: VecDeque::new(),
            trails: HashMap::new(),
            events: VecDeque::new(),
            path: None,
        }
    }

    pub fn update(&mut self, s: Snapshot) {
        push(&mut self.cpu, s.cpu, HISTORY);
        push(&mut self.mem, percent(s.mem_used, s.mem_total), HISTORY);
        if let Some(old) = &self.now {
            self.events.extend(changes(old, &s));
            let extra = self.events.len().saturating_sub(EVENTS);
            self.events.drain(..extra);
        }
        self.now = Some(s);
        self.rebuild(true);
    }

    /// 보기 설정이나 자료가 바뀌면 줄과 수족관을 다시 맞춘다.
    fn rebuild(&mut self, fresh: bool) {
        let Some(now) = &self.now else { return };
        let all = model::rows(&now.processes, self.grouped);
        let alive: HashSet<u64> = all.iter().map(|r| r.key).collect();
        if fresh {
            self.trails.retain(|k, _| alive.contains(k));
            for r in &all {
                push(self.trails.entry(r.key).or_default(), r.cpu, HISTORY);
            }
        }
        if self.selected.is_some_and(|k| !alive.contains(&k)) {
            self.selected = None;
        }
        self.rows = all.into_iter().filter(|r| model::matches(r, &self.filter)).collect();
        model::sort(&mut self.rows, self.sort);
        self.tank.set_load(&now.cores, percent(now.mem_used, now.mem_total) / 100.0);
        self.tank.sync(&self.rows.iter().collect::<Vec<_>>(), &alive, self.selected);
        self.find_path();
    }

    fn find_path(&mut self) {
        let Some(p) = self.selected_row().map(|r| (r.main.pid, r.main.created)) else { return };
        if self.path.as_ref().is_none_or(|(pid, created, _)| (*pid, *created) != p) {
            self.path = Some((p.0, p.1, win::image_path(p.0).unwrap_or_default()));
        }
    }

    pub fn step(&mut self, dt: f32) {
        self.tank.step(dt);
    }

    pub fn sort_by(&mut self, sort: Sort) {
        self.sort = sort;
        self.offset = 0;
        self.rebuild(false);
    }

    pub fn toggle_group(&mut self) {
        // 고른 것은 방식이 바뀌어도 같은 프로그램을 가리키게 한다.
        let pid = self.selected_row().map(|r| r.main.pid);
        self.grouped = !self.grouped;
        self.trails.clear();
        // 열쇠가 통째로 바뀌므로 끝난 프로세스로 보이지 않게 수족관을 새로 채운다.
        self.tank = Tank::new();
        self.selected = pid.and_then(|pid| {
            let p = self.now.as_ref()?.processes.iter().find(|p| p.pid == pid)?;
            Some(model::rows(std::slice::from_ref(p), self.grouped)[0].key)
        });
        self.rebuild(true);
        self.reveal();
    }

    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.offset = 0;
        self.rebuild(false);
        if self.selected_row().is_none() {
            self.selected = None;
        }
    }

    fn selected_index(&self) -> Option<usize> {
        self.rows.iter().position(|r| Some(r.key) == self.selected)
    }

    fn selected_row(&self) -> Option<&Row> {
        self.selected_index().map(|i| &self.rows[i])
    }

    pub fn select(&mut self, key: Option<u64>) {
        self.selected = key;
        self.rebuild(false);
        self.reveal();
    }

    pub fn page(&self) -> isize {
        (self.list.height as isize - 1).max(1)
    }

    pub fn move_by(&mut self, delta: isize) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let next = match self.selected_index() {
            Some(i) => i.saturating_add_signed(delta).min(last),
            None if delta < 0 => last,
            None => 0,
        };
        self.select(Some(self.rows[next].key));
    }

    /// 고른 줄이 보이도록 목록을 굴린다.
    fn reveal(&mut self) {
        let height = self.list.height as usize;
        if let Some(i) = self.selected_index()
            && height > 0
        {
            self.offset = self.offset.clamp((i + 1).saturating_sub(height), i);
        }
    }

    pub fn scroll(&mut self, delta: isize) {
        self.offset = self.offset.saturating_add_signed(delta);
    }

    pub fn confirming(&self) -> bool {
        self.confirm.is_some()
    }

    fn notify(&mut self, text: String, color: Color) {
        self.notice = Some(Notice { text, color, until: Instant::now() + NOTICE });
    }

    /// 고른 줄을 끝낼지 묻는다. 끝내면 안 되는 것은 묻지 않고 이유를 알린다.
    pub fn ask_kill(&mut self) {
        let Some(r) = self.selected_row() else {
            self.notify("끝낼 프로세스를 먼저 고르세요".to_owned(), CPU);
            return;
        };
        let (key, name) = (r.key, r.name.clone());
        let all = self.now.as_ref().map_or(&[][..], |s| &s.processes);
        let me = std::process::id();
        let targets: Vec<Process> = all
            .iter()
            .filter(|p| model::key(p, self.grouped) == key && p.pid != me)
            .cloned()
            .collect();
        if win::is_vital(&name) {
            self.notify(format!("{name}: Windows에 꼭 필요해서 끝낼 수 없습니다"), DANGER);
            return;
        }
        if targets.is_empty() {
            self.notify("이 프로그램은 q로 나가세요".to_owned(), CPU);
            return;
        }
        let mut warnings = vec!["저장하지 않은 내용은 사라집니다."];
        if targets.iter().any(|p| in_windows_folder(p.pid)) {
            warnings.push("Windows 구성 요소라 기능이 멈출 수 있습니다.");
        }
        let hosts = ancestors(all, me);
        if targets.iter().any(|p| hosts.contains(&p.pid)) {
            warnings.push("이 화면을 띄운 프로그램이라 함께 닫힙니다.");
        }
        self.confirm = Some(Confirm { name, targets, warnings });
    }

    pub fn answer_kill(&mut self, yes: bool) {
        let Some(c) = self.confirm.take() else { return };
        if !yes {
            self.notify("끝내지 않았습니다".to_owned(), DIM);
            return;
        }
        let results: Vec<_> =
            c.targets.iter().map(|p| win::terminate(p.pid, p.created, &p.name)).collect();
        let (text, ok) = summary(&c.name, &results);
        self.notify(text, if ok { BORN } else { DANGER });
    }

    pub fn click(&mut self, column: u16, row: u16) {
        if self.confirming() {
            return;
        }
        if self.list.contains((column, row).into()) {
            let i = self.offset + (row - self.list.y) as usize;
            if let Some(key) = self.rows.get(i).map(|r| r.key) {
                self.select(Some(key));
            }
        } else if let Some(key) = self.tank.hit(column, row) {
            self.select(Some(key));
        }
    }

    pub fn draw(&mut self, f: &mut Frame) {
        let area = f.area();
        f.buffer_mut().set_style(area, Style::new().fg(TEXT).bg(BG));
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            let text = format!(
                "터미널을 키워 주세요\n최소 {MIN_WIDTH}x{MIN_HEIGHT}, 지금 {}x{}\nq 나가기",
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
        if self.now.is_none() {
            let text = Paragraph::new("프로세스를 모으는 중...").style(DIM);
            f.render_widget(text.alignment(Alignment::Center), body);
            return;
        }
        if area.width >= SIDE_BY_SIDE {
            let side = (body.width * 2 / 5).clamp(46, 76);
            let [left, right] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(side)]).areas(body);
            let graphs = if body.height >= 26 { 9 } else { 6 };
            let [water, graphs] =
                Layout::vertical([Constraint::Fill(1), Constraint::Length(graphs)]).areas(left);
            self.tank_panel(f, water);
            self.graphs(f, graphs);
            let events = if body.height >= 34 { 7 } else { 0 };
            let [list, detail, log] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(9),
                Constraint::Length(events),
            ])
            .areas(right);
            self.list_panel(f, list);
            self.detail_panel(f, detail);
            if events > 0 {
                self.event_panel(f, log);
            }
        } else {
            let detail = if body.height >= 34 { 9 } else { 0 };
            let [water, list, info] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Fill(1),
                Constraint::Length(detail),
            ])
            .areas(body);
            self.tank_panel(f, water);
            self.list_panel(f, list);
            if detail > 0 {
                self.detail_panel(f, info);
            }
        }
        if self.help {
            help(f, area);
        }
        if let Some(c) = &self.confirm {
            confirm(f, area, c);
        }
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let left = Line::from(vec![
            Span::styled(" ARBA Process Monitor", Style::new().fg(MEM).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {}", self.host.name), TEXT),
        ]);
        let room = area.width as usize - left.width();
        f.render_widget(left, area);
        let Some(now) = &self.now else { return };
        let threads: u32 = now.processes.iter().map(|p| p.threads).sum();
        let handles: u32 = now.processes.iter().map(|p| p.handles).sum();
        let count = format!("프로세스 {}", now.processes.len());
        let threads = format!("{count}  스레드 {threads}");
        let uptime = duration(now.uptime);
        // 자리가 되는 만큼 자세히 보여준다.
        let choices = [
            format!("{}   {threads}  핸들 {handles}  가동 {uptime} ", self.host.cpu),
            format!("{threads}  핸들 {handles}  가동 {uptime} "),
            format!("{threads} "),
            format!("{count} "),
        ];
        if let Some(text) = choices.into_iter().find(|t| width(t) + 2 <= room) {
            f.render_widget(Line::styled(text, DIM).alignment(Alignment::Right), area);
        }
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        if self.typing {
            let line = Line::from(vec![
                Span::styled(" 찾기: ", Style::new().fg(MEM)),
                Span::styled(format!("{}█", self.filter), TEXT),
                Span::styled("   Enter 확인  Esc 취소", DIM),
            ]);
            f.render_widget(line, area);
            return;
        }
        if let Some(n) = self.notice.as_ref().filter(|n| Instant::now() < n.until) {
            let text = clip(&n.text, area.width as usize);
            f.render_widget(Line::styled(text, n.color).alignment(Alignment::Center), area);
            return;
        }
        let keys = [
            ("q", "나가기"),
            ("?", "도움말"),
            ("↑↓", "고르기"),
            ("/", "찾기"),
            ("x", "끝내기"),
            ("g", if self.grouped { "풀기" } else { "묶기" }),
            ("space", if self.paused { "다시 시작" } else { "멈춤" }),
            ("c m i n", "정렬"),
            ("l", "이름표"),
        ];
        let mut spans: Vec<Span> = Vec::new();
        if self.paused {
            spans.push(Span::styled(" 멈춤 ", Style::new().fg(BG).bg(CPU)));
        }
        let mut used: usize = spans.iter().map(Span::width).sum();
        for (key, what) in keys {
            let (key, what) = (format!(" {key} "), format!("{what} "));
            used += width(&key) + width(&what);
            if used > area.width as usize {
                break;
            }
            spans.push(Span::styled(key, Style::new().fg(MEM)));
            spans.push(Span::styled(what, DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    fn tank_panel(&mut self, f: &mut Frame, area: Rect) {
        let note = if self.filter.is_empty() {
            "크기 = 메모리   열기 = CPU".to_owned()
        } else {
            format!("찾기: {}", self.filter)
        };
        let inner = panel(f, area, "프로세스 수족관", &note, MEM);
        let buf = f.buffer_mut();
        self.tank.render(inner, buf, self.selected, self.labels);
        let Some(now) = &self.now else { return };
        if inner.height < 4 {
            return;
        }
        // 물 높이와 불기둥이 무엇인지 그림 위에 바로 적는다.
        let mem = percent(now.mem_used, now.mem_total);
        let text = format!(" 메모리 {mem:.0}%  {} ", ratio(now.mem_used, now.mem_total));
        let row = self.tank.surface_row().saturating_sub(1).min(inner.height - 2);
        self.tank.text(inner, buf, inner.x, inner.y + row, &text, MEM);
        let text = format!(" CPU {:.0}%  {}스레드 ", now.cpu, now.cores.len());
        self.tank.text(inner, buf, inner.x, inner.bottom() - 1, &text, CPU);
    }

    fn graphs(&self, f: &mut Frame, area: Rect) {
        let Some(now) = &self.now else { return };
        let [left, right] = Layout::horizontal([Constraint::Fill(1); 2]).areas(area);
        let cpu = format!("{:.1}%", now.cpu);
        let inner = panel(f, left, "CPU", &cpu, CPU);
        graph(f, inner, &self.cpu, 100.0, [(120, 50, 90), (255, 140, 50), (255, 235, 150)]);
        let mem = format!("{:.1}%", percent(now.mem_used, now.mem_total));
        let inner = panel(f, right, "메모리", &mem, MEM);
        graph(f, inner, &self.mem, 100.0, [(24, 70, 130), (50, 170, 210), (190, 245, 245)]);
    }

    fn list_panel(&mut self, f: &mut Frame, area: Rect) {
        let mode = if self.grouped { "묶음" } else { "개별" };
        let note = format!("{}개 {mode} {}", self.rows.len(), self.sort.label());
        let inner = panel(f, area, "프로세스", &note, TEXT);
        if inner.height < 2 {
            return;
        }
        let columns = Columns::fit(inner.width as usize, self.grouped);
        f.render_widget(columns.header(self.sort), Rect { height: 1, ..inner });
        self.list = Rect { y: inner.y + 1, height: inner.height - 1, ..inner };
        let height = self.list.height as usize;
        self.offset = self.offset.min(self.rows.len().saturating_sub(height));
        if self.rows.is_empty() {
            f.render_widget(Line::styled(" 맞는 프로세스가 없습니다", DIM), self.list);
        }
        // 막대는 가장 많이 쓰는 줄을 기준으로 채운다.
        let top_mem = self.rows.iter().map(|r| r.mem).max().unwrap_or(1).max(1);
        let top_cpu = self.rows.iter().map(|r| r.cpu).fold(5.0, f32::max);
        for (i, r) in self.rows.iter().skip(self.offset).take(height).enumerate() {
            let row = Rect { y: self.list.y + i as u16, height: 1, ..self.list };
            if self.selected == Some(r.key) {
                f.buffer_mut().set_style(row, Style::new().bg(PICK));
            }
            f.render_widget(columns.row(r, top_cpu, top_mem), row);
        }
    }

    fn detail_panel(&self, f: &mut Frame, area: Rect) {
        let Some(r) = self.selected_row() else {
            let inner = panel(f, area, "상세", "", TEXT);
            let text = "목록이나 물고기를 누르거나 ↑↓로 고르면\n여기에 자세히 나옵니다.";
            f.render_widget(Paragraph::new(text).style(DIM), inner);
            return;
        };
        let title = clip(&r.name, area.width as usize / 2);
        let inner = panel(f, area, &title, &format!("켜진 지 {}", duration(r.age)), tank::name_color(&r.name));
        let parent = self
            .now
            .iter()
            .flat_map(|s| &s.processes)
            // PID는 다시 쓰이므로 자식보다 늦게 켜진 것은 부모가 아니다.
            .find(|p| p.pid == r.main.parent && p.created <= r.main.created)
            .map_or_else(|| "끝남".to_owned(), |p| format!("{} ({})", p.name, p.pid));
        let id = if r.count > 1 {
            format!("{}개 (가장 큰 것 PID {})", r.count, r.main.pid)
        } else {
            r.main.pid.to_string()
        };
        let path = match &self.path {
            Some((pid, _, path)) if *pid == r.main.pid && !path.is_empty() => path.as_str(),
            _ => "볼 수 없음",
        };
        let lines = [
            ("PID", id),
            ("부모", parent),
            ("메모리", format!("{}  작업 집합 {}", bytes(r.mem), bytes(r.working_set))),
            ("I/O", format!("읽기 {}/s  쓰기 {}/s", bytes(r.read_ps), bytes(r.write_ps))),
            ("스레드", format!("{}  핸들 {}", r.threads, r.handles)),
            ("경로", String::new()),
        ];
        let label = 8;
        let room = (inner.width as usize).saturating_sub(label);
        for (i, (name, value)) in lines.into_iter().enumerate().take(inner.height as usize) {
            let value = if name == "경로" { clip_start(path, room) } else { clip(&value, room) };
            let line = Line::from(vec![
                Span::styled(pad(name, label), DIM),
                Span::styled(value, TEXT),
            ]);
            f.render_widget(line, Rect { y: inner.y + i as u16, height: 1, ..inner });
        }
        if inner.height >= 7 {
            let number = format!(" {:.1}%", r.cpu);
            let row = Rect { y: inner.y + 6, height: 1, ..inner };
            f.render_widget(Span::styled(pad("CPU", label), DIM), row);
            let room = room.saturating_sub(width(&number));
            let trail = self.trails.get(&r.key);
            let max = trail.into_iter().flatten().copied().fold(1.0, f32::max);
            let mut spark = String::new();
            for v in tail(trail, room) {
                spark.push(v.map_or(' ', |v| eighth((v / max * 7.0).round() as usize + 1)));
            }
            let line = Line::from(vec![Span::styled(spark, CPU), Span::styled(number, TEXT)]);
            f.render_widget(line, Rect { x: row.x + label as u16, width: row.width.saturating_sub(label as u16), ..row });
        }
    }

    fn event_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "드나든 프로세스", "", TEXT);
        if self.events.is_empty() {
            f.render_widget(Line::styled("아직 없음", DIM), inner);
        }
        for (i, e) in self.events.iter().rev().take(inner.height as usize).enumerate() {
            let (mark, color) = if e.born { ("+ 켜짐 ", BORN) } else { ("- 끝남 ", GONE) };
            let pid = format!(" {}", e.pid);
            let room = (inner.width as usize).saturating_sub(width(mark) + pid.len());
            let line = Line::from(vec![
                Span::styled(mark, color),
                Span::styled(clip(&e.name, room), TEXT),
                Span::styled(pid, DIM),
            ]);
            f.render_widget(line, Rect { y: inner.y + i as u16, height: 1, ..inner });
        }
    }
}

fn changes(old: &Snapshot, new: &Snapshot) -> Vec<Event> {
    let ids = |s: &Snapshot| -> HashSet<(u32, u64)> {
        s.processes.iter().map(|p| (p.pid, p.created)).collect()
    };
    let (before, after) = (ids(old), ids(new));
    let pick = |s: &Snapshot, other: &HashSet<(u32, u64)>, born: bool| -> Vec<Event> {
        s.processes
            .iter()
            .filter(|p| !other.contains(&(p.pid, p.created)))
            .map(|p| Event { born, name: p.name.clone(), pid: p.pid })
            .collect()
    };
    let mut out = pick(old, &after, false);
    out.extend(pick(new, &before, true));
    out
}

fn in_windows_folder(pid: u32) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    // 경로를 볼 수 없는 것은 대개 보호된 시스템 프로세스다.
    win::image_path(pid)
        .is_none_or(|p| p.to_lowercase().starts_with(&format!("{}\\", root.to_lowercase())))
}

/// 부모를 따라 올라가며 만난 PID들
fn ancestors(all: &[Process], pid: u32) -> HashSet<u32> {
    let mut out = HashSet::new();
    let mut child = all.iter().find(|p| p.pid == pid);
    while let Some(c) = child {
        child = all
            .iter()
            .find(|p| p.pid == c.parent && p.created <= c.created && !out.contains(&p.pid));
        out.extend(child.map(|p| p.pid));
    }
    out
}

/// 결과 한 줄과, 남은 것 없이 끝났는지
fn summary(name: &str, results: &[Result<(), KillError>]) -> (String, bool) {
    let count = |want: Result<(), KillError>| results.iter().filter(|r| **r == want).count();
    let parts = [
        (count(Ok(())), "끝냄"),
        (count(Err(KillError::Gone)), "이미 끝나 있음"),
        (count(Err(KillError::Denied)), "권한 없음"),
        (count(Err(KillError::Vital)), "Windows에 필요해 남김"),
    ];
    let ok = parts[2].0 + parts[3].0 == 0;
    let text: Vec<String> =
        parts.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{what} {n}개")).collect();
    (format!("{name}: {}", text.join(", ")), ok)
}

fn confirm(f: &mut Frame, area: Rect, c: &Confirm) {
    let w = 56.min(area.width);
    let room = w as usize - 4;
    let what = match c.targets.as_slice() {
        [p] => format!("{} (PID {})", clip(&c.name, room.saturating_sub(18)), p.pid),
        many => {
            let tail = format!(" 프로세스 {}개 모두", many.len());
            format!("{}{tail}", clip(&c.name, room.saturating_sub(width(&tail))))
        }
    };
    let mut lines = vec![
        Line::styled(what, Style::new().fg(TEXT).add_modifier(Modifier::BOLD)),
        Line::raw(""),
    ];
    lines.extend(c.warnings.iter().map(|w| Line::styled(*w, CPU)));
    if c.targets.len() > 1 {
        lines.push(Line::styled("하나만 끝내려면 g로 풀고 고르세요.", DIM));
    }
    lines.push(Line::raw(""));
    lines.push(Line::from(vec![
        Span::styled(" y ", Style::new().fg(BG).bg(DANGER)),
        Span::styled(" 끝내기    ", TEXT),
        Span::styled("다른 키", MEM),
        Span::styled(" 취소", TEXT),
    ]));
    let h = (lines.len() as u16 + 2).min(area.height);
    let spot = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, spot);
    f.buffer_mut().set_style(spot, Style::new().fg(TEXT).bg(BG));
    let inner = panel(f, spot, "프로세스를 끝낼까요?", "", DANGER);
    f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), inner);
}

fn help(f: &mut Frame, area: Rect) {
    let w = 62.min(area.width);
    let h = (HELP.len() as u16 + 2).min(area.height);
    let spot = Rect::new((area.width - w) / 2, (area.height - h) / 2, w, h);
    f.render_widget(Clear, spot);
    f.buffer_mut().set_style(spot, Style::new().fg(TEXT).bg(BG));
    let inner = panel(f, spot, "도움말", "아무 키나 누르면 닫힘", MEM);
    let lines: Vec<Line> = HELP
        .iter()
        .map(|(key, what)| {
            Line::from(vec![Span::styled(pad(&format!(" {key}"), 17), MEM), Span::styled(*what, TEXT)])
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

/// 목록의 칸 배치. 넓을수록 막대와 I/O, 스레드를 더한다.
struct Columns {
    name: usize,
    bars: usize,
    io: bool,
    threads: bool,
    grouped: bool,
}

impl Columns {
    fn fit(room: usize, grouped: bool) -> Self {
        // 색 점 2, PID나 개수 7, CPU 6, 메모리 9
        let mut left = room.saturating_sub(2 + 7 + 6 + 9);
        let mut take = |need: usize| {
            let ok = left >= need + 14;
            if ok {
                left -= need;
            }
            ok
        };
        let bars = if take(10) { 5 } else { 0 };
        let io = take(9);
        let threads = take(7);
        Self { name: left, bars, io, threads, grouped }
    }

    fn header(&self, sort: Sort) -> Line<'static> {
        let style = |on: bool| if on { Style::new().fg(MEM) } else { Style::new().fg(DIM) };
        let count = if self.grouped { "개수" } else { "PID" };
        let mut spans = vec![
            Span::styled(pad("  이름", self.name + 2), style(sort == Sort::Name)),
            Span::styled(pad_left(count, 7), style(false)),
            Span::styled(pad_left("CPU", 6 + self.bars), style(sort == Sort::Cpu)),
            Span::styled(pad_left("메모리", 9 + self.bars), style(sort == Sort::Memory)),
        ];
        if self.io {
            spans.push(Span::styled(pad_left("I/O/s", 9), style(sort == Sort::Io)));
        }
        if self.threads {
            spans.push(Span::styled(pad_left("스레드", 7), style(false)));
        }
        Line::from(spans)
    }

    fn row(&self, r: &Row, top_cpu: f32, top_mem: u64) -> Line<'static> {
        let id = match (self.grouped, r.count) {
            (true, 1) => String::new(),
            (true, n) => n.to_string(),
            (false, _) => r.main.pid.to_string(),
        };
        let idle = r.cpu < 0.05;
        let hot = lerp((150, 165, 190), (255, 110, 50), (r.cpu / 20.0).sqrt());
        let mut spans = vec![
            Span::styled("● ", tank::name_color(&r.name)),
            Span::styled(pad(&clip(&r.name, self.name), self.name), TEXT),
            Span::styled(pad_left(&id, 7), DIM),
        ];
        if self.bars > 0 {
            spans.push(Span::raw(" "));
            spans.extend(bar(r.cpu / top_cpu, self.bars, hot));
        }
        let room = if self.bars > 0 { 5 } else { 6 };
        let cpu = if idle { "-".to_owned() } else { format!("{:.1}", r.cpu) };
        spans.push(Span::styled(pad_left(&cpu, room), if idle { LINE } else { hot }));
        if self.bars > 0 {
            spans.push(Span::raw(" "));
            spans.extend(bar(r.mem as f32 / top_mem as f32, self.bars, MEM));
        }
        spans.push(Span::styled(pad_left(&bytes(r.mem), room + 3), TEXT));
        if self.io {
            let io = if r.io() == 0 { "-".to_owned() } else { bytes(r.io()) };
            spans.push(Span::styled(pad_left(&io, 9), if r.io() == 0 { LINE } else { TEXT }));
        }
        if self.threads {
            spans.push(Span::styled(pad_left(&r.threads.to_string(), 7), DIM));
        }
        Line::from(spans)
    }
}

fn bar(share: f32, room: usize, color: Color) -> [Span<'static>; 1] {
    let eighths = (share.clamp(0.0, 1.0) * room as f32 * 8.0).round() as usize;
    let mut text = "█".repeat(eighths / 8);
    if !eighths.is_multiple_of(8) {
        text.push(['▏', '▎', '▍', '▌', '▋', '▊', '▉'][eighths % 8 - 1]);
    }
    text.push_str(&" ".repeat(room - eighths.div_ceil(8)));
    [Span::styled(text, Style::new().fg(color).bg(TRACK))]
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

type Tint = (u8, u8, u8);

fn lerp(a: Tint, b: Tint, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t) as u8;
    Color::Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// 아래에서 위로 색이 변하는 면 그래프. 새 값이 오른쪽 끝에 온다.
fn graph(f: &mut Frame, area: Rect, history: &VecDeque<f32>, max: f32, ramp: [Tint; 3]) {
    let height = area.height as usize;
    let values = tail(Some(history), area.width as usize);
    let buf = f.buffer_mut();
    for (x, value) in values.into_iter().enumerate() {
        let eighths = value.map_or(0, |v| {
            ((v / max * height as f32 * 8.0).round() as usize).clamp(1, height * 8)
        });
        for row in 0..height {
            let fill = eighths.saturating_sub(row * 8).min(8);
            let cell = &mut buf[(area.x + x as u16, area.bottom() - 1 - row as u16)];
            if fill == 0 {
                // 25% 간격의 옅은 눈금
                if row > 0 && (row * 4).is_multiple_of(height) && x.is_multiple_of(4) {
                    cell.set_symbol("·").set_fg(LINE);
                }
                continue;
            }
            let t = (row as f32 + 0.5) / height as f32 * 2.0;
            let color =
                if t < 1.0 { lerp(ramp[0], ramp[1], t) } else { lerp(ramp[1], ramp[2], t - 1.0) };
            cell.set_symbol(eighth(fill).encode_utf8(&mut [0; 4])).set_fg(color);
        }
    }
}

/// 마지막 n개. 모자라면 앞을 None으로 채운다.
fn tail(history: Option<&VecDeque<f32>>, n: usize) -> Vec<Option<f32>> {
    let have = history.map_or(0, |h| h.len().min(n));
    let mut out = vec![None; n - have];
    if let Some(h) = history {
        out.extend(h.iter().skip(h.len() - have).map(|v| Some(*v)));
    }
    out
}

/// 1~8을 아래에서 차오르는 칸으로 바꾼다.
fn eighth(n: usize) -> char {
    ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][n.clamp(1, 8) - 1]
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
    match (d, h, m) {
        (0, 0, 0) => format!("{secs}초"),
        (0, 0, _) => format!("{m}분"),
        (0, ..) => format!("{h}시간 {m}분"),
        _ => format!("{d}일 {h}시간"),
    }
}

pub fn width(s: &str) -> usize {
    Span::raw(s).width()
}

fn pad(s: &str, room: usize) -> String {
    format!("{s}{}", " ".repeat(room.saturating_sub(width(s))))
}

fn pad_left(s: &str, room: usize) -> String {
    format!("{}{s}", " ".repeat(room.saturating_sub(width(s))))
}

/// 표시 폭을 넘으면 말줄임표로 자른다. 한글은 두 칸으로 센다.
pub fn clip(s: &str, room: usize) -> String {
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

/// 경로는 끝의 파일 이름이 중요해서 앞을 자른다.
fn clip_start(s: &str, room: usize) -> String {
    if width(s) <= room {
        return s.to_owned();
    }
    let reversed: String = s.chars().rev().collect();
    clip(&reversed, room).chars().rev().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    fn sample() -> Snapshot {
        let mut processes: Vec<Process> = (0..60)
            .map(|i| Process {
                pid: 100 + i,
                parent: 100,
                name: format!("프로그램{}", i % 40),
                created: 10 + u64::from(i),
                age: 5000,
                cpu: i as f32 / 10.0,
                mem: (60 - u64::from(i)) << 24,
                working_set: 1 << 30,
                threads: 7,
                handles: 90,
                read_ps: 5 << 20,
                write_ps: 900,
            })
            .collect();
        processes[3].mem = 5 << 30;
        Snapshot {
            cpu: 42.5,
            cores: (0..16).map(|i| i as f32 * 6.6).collect(),
            mem_used: 20 << 30,
            mem_total: 32 << 30,
            processes,
            uptime: 100_000,
        }
    }

    pub fn view(snapshot: Option<Snapshot>) -> View {
        let host = Host { name: "PC".into(), cpu: "AMD Ryzen".into() };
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
        views[0].move_by(1);
        views[2].help = true;
        for w in (1..=260).step_by(7) {
            for h in [1, 5, 19, 20, 24, 30, 36, 61, 90] {
                for view in &mut views {
                    view.step(0.05);
                    screen(w, h, view);
                }
            }
        }
    }

    #[test]
    fn panels_are_shown_at_common_sizes() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (120, 30), (200, 50)] {
            let s = screen(w, h, &mut view(Some(sample())));
            for word in ["수족관", "메모리62%", "CPU42%", "프로그램19", "40개묶음"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
        assert!(screen(50, 10, &mut view(Some(sample()))).contains("터미널을키워"));
    }

    #[test]
    fn selection_follows_the_process() {
        let mut v = view(Some(sample()));
        screen(140, 40, &mut v);
        v.sort_by(Sort::Memory);
        v.move_by(1);
        assert_eq!(v.selected_row().unwrap().name, "프로그램3");
        assert!(screen(140, 40, &mut v).contains("작업집합"));
        v.toggle_group();
        assert_eq!(v.selected_row().unwrap().main.pid, 103);
        v.sort_by(Sort::Name);
        v.move_by(1000);
        screen(140, 40, &mut v);
        assert!(v.selected_index().unwrap() < v.offset + v.list.height as usize);
        // 끝난 프로세스를 고르고 있었다면 선택이 풀린다.
        v.update(Snapshot { processes: vec![], ..sample() });
        assert_eq!(v.selected, None);
    }

    #[test]
    fn filter_and_click() {
        let mut v = view(Some(sample()));
        v.set_filter("램3".into());
        assert_eq!(v.rows.len(), 11);
        screen(140, 40, &mut v);
        v.click(v.list.x + 2, v.list.y + 2);
        assert_eq!(v.selected_index(), Some(2));
        v.set_filter("없는이름".into());
        assert_eq!(v.selected, None);
        assert!(screen(140, 40, &mut v).contains("맞는프로세스가"));
    }

    #[test]
    fn killing_needs_a_yes_and_skips_vital_ones() {
        // PID를 실제로 쓰이지 않는 큰 값으로 바꿔 진짜 프로세스를 건드리지 않는다.
        let mut s = sample();
        for p in &mut s.processes {
            p.pid += 4_000_000_000;
        }
        s.processes.push(Process { name: "lsass".into(), pid: 4_100_000_000, ..Default::default() });
        s.processes.push(Process { name: "me".into(), pid: std::process::id(), ..Default::default() });
        let mut v = view(Some(s));
        v.ask_kill();
        assert!(!v.confirming(), "고른 것이 없다");
        for name in ["lsass", "me"] {
            v.set_filter(name.into());
            v.move_by(1);
            v.ask_kill();
            assert!(!v.confirming(), "{name}");
        }
        v.set_filter("프로그램3".into());
        v.sort_by(Sort::Name);
        v.move_by(1);
        v.ask_kill();
        let text = screen(MIN_WIDTH, MIN_HEIGHT, &mut v);
        assert!(text.contains("프로그램3프로세스2개모두") && text.contains("취소"), "{text}");
        v.answer_kill(false);
        assert!(screen(140, 40, &mut v).contains("끝내지않았습니다"));
        v.ask_kill();
        v.answer_kill(true);
        assert!(screen(140, 40, &mut v).contains("이미끝나있음2개"));
    }

    #[test]
    fn ancestors_stop_at_reused_pids() {
        let p = |pid, parent, created| Process { pid, parent, created, ..Default::default() };
        // 1번은 2번보다 늦게 켜졌으므로 진짜 부모가 아니다.
        let all = [p(4, 3, 40), p(3, 2, 30), p(2, 1, 20), p(1, 0, 90)];
        assert_eq!(ancestors(&all, 4), HashSet::from([3, 2]));
    }

    #[test]
    fn events_list_started_and_ended() {
        let mut v = view(Some(sample()));
        let mut next = sample();
        next.processes.remove(0);
        next.processes.push(Process { pid: 999, name: "새것".into(), ..Default::default() });
        v.update(next);
        let got: Vec<_> = v.events.iter().map(|e| (e.born, e.pid)).collect();
        assert_eq!(got, [(false, 100), (true, 999)]);
    }

    #[test]
    fn rows_fill_the_width_exactly() {
        let all = model::rows(&sample().processes, false);
        for room in [44, 50, 58, 74] {
            let c = Columns::fit(room, false);
            assert_eq!(c.header(Sort::Cpu).width(), room, "제목 {room}");
            assert_eq!(c.row(&all[30], 10.0, 1 << 30).width(), room, "줄 {room}");
        }
    }

    #[test]
    fn formatting() {
        assert_eq!(bytes(1000), "1.0 KB");
        assert_eq!(ratio(20 << 30, 32 << 30), "20.0/32.0 GB");
        assert_eq!(duration(59), "59초");
        assert_eq!(duration(90_000), "1일 1시간");
        assert_eq!(clip("한글이름", 5), "한글…");
        assert_eq!(clip_start(r"C:\a\b.exe", 6), "…b.exe");
    }
}
