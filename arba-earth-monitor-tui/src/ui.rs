//! 화면 배치와 그리기. 가운데에 지구본, 왼쪽에 지진, 오른쪽에 날씨를 둔다.

use std::collections::{HashSet, VecDeque};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

use crate::{
    globe::{self, Globe, Layer, Rgb, V3, color, hash, magnitude, temperature, unit},
    net::{CityAir, Data, Quake, Source, Storm, Update},
    places::{self, CITIES},
    sky::{Grid, subsolar},
};

pub const MIN_WIDTH: u16 = 84;
pub const MIN_HEIGHT: u16 = 22;
const MIN_SIDE: u16 = 28;
const DAY: f64 = 86400.0;
/// 회전 속도(초당 도). 한 바퀴에 45초
const SPIN: f64 = 8.0;
/// 새 지진 알림이 떠 있는 시간(초)
const ALERT: f64 = 20.0;
/// 이 규모부터 지구본을 돌려서 알린다.
const ALERT_MAG: f32 = 4.5;
const PARTICLES: usize = 900;
const TRAIL: usize = 14;

const BG: Color = Color::Rgb(globe::BACKGROUND[0], globe::BACKGROUND[1], globe::BACKGROUND[2]);
const LINE: Color = Color::Rgb(38, 72, 80);
const TEXT: Color = Color::Rgb(222, 230, 228);
const DIM: Color = Color::Rgb(128, 154, 158);
const FAINT: Color = Color::Rgb(66, 90, 96);
const SEA: Color = Color::Rgb(84, 220, 206);
const QUAKE: Color = Color::Rgb(255, 150, 84);
const SUN: Color = Color::Rgb(246, 206, 110);
const RAIN: Color = Color::Rgb(108, 172, 250);
const SNOW: Color = Color::Rgb(214, 232, 255);
const BOLT: Color = Color::Rgb(255, 236, 90);
const STORM: Rgb = [226, 140, 255];
const BAD: Color = Color::Rgb(255, 104, 104);

#[derive(Clone, PartialEq, Debug)]
pub enum Pick {
    Quake(String),
    City(usize),
}

struct Alert {
    quake: Quake,
    until: f64,
    /// 알림이 끝난 뒤 되돌릴 회전 상태
    spinning: bool,
}

pub struct View {
    pub lon: f64,
    pub tilt: f32,
    pub spinning: bool,
    pub layer: Layer,
    pub labels: bool,
    pub daylight: bool,
    pub pick: Option<Pick>,
    target: Option<(f32, f32)>,
    alert: Option<Alert>,
    globe: Globe,
    quakes: Vec<Quake>,
    known: HashSet<String>,
    cities: Vec<CityAir>,
    grid: Option<Grid>,
    storms: Vec<Storm>,
    /// 자료별 마지막으로 받은 시각과 마지막 오류. 순서는 `Source`와 같다.
    fresh: [Option<f64>; 4],
    errors: [Option<String>; 4],
    wind: Vec<Particle>,
    seed: u32,
    /// 켠 뒤로 흐른 시간(초)
    clock: f64,
    pub now: f64,
}

struct Particle {
    lat: f32,
    lon: f32,
    speed: f32,
    life: f32,
    trail: VecDeque<V3>,
}

impl View {
    pub fn new(now: f64) -> Self {
        Self {
            lon: 127.0,
            tilt: 25.0,
            spinning: true,
            layer: Layer::Clouds,
            labels: true,
            daylight: true,
            pick: None,
            target: None,
            alert: None,
            globe: Globe::new(),
            quakes: Vec::new(),
            known: HashSet::new(),
            cities: Vec::new(),
            grid: None,
            storms: Vec::new(),
            fresh: [None; 4],
            errors: [const { None }; 4],
            wind: Vec::new(),
            seed: now as u32,
            clock: 0.0,
            now,
        }
    }

    pub fn update(&mut self, u: Update) {
        let slot = u.source as usize;
        let (at, data) = match u.result {
            Ok(ok) => ok,
            Err(e) => {
                self.errors[slot] = Some(e);
                return;
            }
        };
        let first = self.fresh[slot].is_none();
        self.fresh[slot] = Some(at);
        self.errors[slot] = None;
        match data {
            Data::Quakes(q) => {
                let new = q
                    .iter()
                    .filter(|q| !first && !self.known.contains(&q.id) && q.mag >= ALERT_MAG)
                    .max_by(|a, b| a.mag.total_cmp(&b.mag))
                    .cloned();
                self.known.extend(q.iter().map(|q| q.id.clone()));
                self.quakes = q;
                if let Some(Pick::Quake(id)) = &self.pick
                    && !self.quakes.iter().any(|q| q.id == *id)
                {
                    self.pick = None;
                }
                if let Some(quake) = new {
                    let spinning = self.alert.as_ref().map_or(self.spinning, |a| a.spinning);
                    self.select(Pick::Quake(quake.id.clone()));
                    self.alert = Some(Alert { quake, until: self.clock + ALERT, spinning });
                }
            }
            Data::Cities(c) => self.cities = c,
            Data::Grid(g) => {
                self.globe.paint(&g, self.layer);
                self.grid = Some(g);
            }
            Data::Storms(s) => self.storms = s,
        }
    }

    pub fn next_layer(&mut self) {
        self.layer = self.layer.next();
        if let Some(g) = &self.grid {
            self.globe.paint(g, self.layer);
        }
    }

    /// 고른 곳으로 지구본을 돌린다.
    fn select(&mut self, pick: Pick) {
        self.target = match &pick {
            Pick::Quake(id) => self.quakes.iter().find(|q| q.id == *id).map(|q| (q.lat, q.lon)),
            Pick::City(i) => Some((CITIES[*i].lat, CITIES[*i].lon)),
        };
        self.pick = Some(pick);
        self.spinning = false;
        self.alert = None;
    }

    pub fn step_quake(&mut self, step: isize) {
        if self.quakes.is_empty() {
            return;
        }
        let at = match &self.pick {
            Some(Pick::Quake(id)) => self.quakes.iter().position(|q| q.id == *id),
            _ => None,
        };
        let id = self.quakes[wrap(at, step, self.quakes.len())].id.clone();
        self.select(Pick::Quake(id));
    }

    pub fn step_city(&mut self, step: isize) {
        let at = match self.pick {
            Some(Pick::City(i)) => Some(i),
            _ => None,
        };
        self.select(Pick::City(wrap(at, step, CITIES.len())));
    }

    /// 한국으로 돌아가 다시 돈다.
    pub fn home(&mut self) {
        self.alert = None;
        self.pick = None;
        self.target = Some((25.0, 127.0));
        self.spinning = true;
    }

    /// 손으로 돌리면 날아가던 것을 멈춘다.
    pub fn nudge(&mut self, lon: f64, tilt: f32) {
        self.target = None;
        self.lon = (self.lon + lon).rem_euclid(360.0);
        self.tilt = (self.tilt + tilt).clamp(-80.0, 80.0);
    }

    pub fn toggle_spin(&mut self) {
        self.spinning = !self.spinning;
        self.alert = None;
        if self.spinning {
            self.target = None;
            self.pick = None;
        }
    }

    pub fn advance(&mut self, dt: f64, now: f64) {
        // 절전에서 깨어나도 한 번에 크게 튀지 않게 한다.
        let dt = dt.min(0.5);
        self.clock += dt;
        self.now = now;
        if self.alert.as_ref().is_some_and(|a| self.clock > a.until)
            && let Some(a) = self.alert.take()
            && a.spinning
        {
            self.pick = None;
            self.target = None;
            self.spinning = true;
        }
        if let Some((lat, lon)) = self.target {
            let ease = 1.0 - (-4.0 * dt).exp();
            let turn = (f64::from(lon) - self.lon + 180.0).rem_euclid(360.0) - 180.0;
            let lean = lat.clamp(-80.0, 80.0) - self.tilt;
            self.lon = (self.lon + turn * ease).rem_euclid(360.0);
            self.tilt += lean * ease as f32;
            if turn.abs() < 0.1 && lean.abs() < 0.1 {
                self.target = None;
            }
        } else if self.spinning {
            // 지구는 서쪽에서 동쪽으로 돌아서 가운데 경도가 줄어든다.
            self.lon = (self.lon - SPIN * dt).rem_euclid(360.0);
        }
        self.blow(dt as f32);
    }

    /// 바람 알갱이를 실제 풍향과 풍속으로 옮긴다. 보이도록 속도는 크게 과장한다.
    fn blow(&mut self, dt: f32) {
        let (Layer::Wind, Some(grid)) = (self.layer, &self.grid) else {
            self.wind.clear();
            return;
        };
        let seed = &mut self.seed;
        let mut random = || {
            *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (*seed >> 8) as f32 / (1u32 << 24) as f32
        };
        while self.wind.len() < PARTICLES {
            self.wind.push(Particle { lat: 0.0, lon: 0.0, speed: 0.0, life: 0.0, trail: VecDeque::new() });
        }
        for p in &mut self.wind {
            p.life -= dt;
            if p.life <= 0.0 || p.lat.abs() > 84.0 {
                p.lat = (random() * 2.0 - 1.0).asin().to_degrees();
                p.lon = random() * 360.0 - 180.0;
                p.life = 1.5 + random() * 4.0;
                p.trail.clear();
            }
            let air = grid.at(p.lat, p.lon);
            p.speed = air.wind();
            p.lat += air.v * 1.8 * dt;
            p.lon += air.u * 1.8 * dt / p.lat.to_radians().cos().max(0.1);
            if p.trail.len() == TRAIL {
                p.trail.pop_front();
            }
            p.trail.push_back(unit(p.lat, p.lon));
        }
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
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1), Constraint::Length(1)]).areas(area);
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
        let [globe, caption] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(middle);

        self.header(f, head);
        self.footer(f, foot);
        self.earth(f, globe);
        self.legend(f, middle);
        self.caption(f, caption);

        let wave = (left.height / 4).clamp(6, 12);
        let [list, wave] = Layout::vertical([Constraint::Fill(1), Constraint::Length(wave)]).areas(left);
        self.quake_panel(f, list);
        self.wave_panel(f, wave);

        let storms = (self.storms.len() as u16).clamp(1, 4) + 2;
        let [cities, facts, storm] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(7), Constraint::Length(storms)]).areas(right);
        self.city_panel(f, cities);
        self.fact_panel(f, facts);
        self.storm_panel(f, storm);
        self.alert_box(f, globe);
    }

    fn earth(&mut self, f: &mut Frame, area: Rect) {
        let view = globe::View::new(area, self.lon, self.tilt);
        let sun = self.daylight.then(|| subsolar(self.now));
        let (clock, now) = (self.clock as f32, self.now);
        let picked = self.picked_place();
        let (quakes, storms, wind) = (&self.quakes, &self.storms, &self.wind);
        let thunder = self.grid.as_ref().filter(|_| self.layer == Layer::Clouds).map_or(&[][..], |g| &g.thunder);
        self.globe.render(view, f.buffer_mut(), sun, |light| {
            for p in wind {
                for (i, &at) in p.trail.iter().enumerate() {
                    let tail = (i + 1) as f32 / p.trail.len() as f32;
                    light.dot(at, globe::wind(p.speed), tail * tail * 0.95);
                }
            }
            // 천둥번개: 지점마다 다른 순간에 짧게 번쩍인다.
            for (i, &(lat, lon)) in thunder.iter().enumerate() {
                let tick = (self.clock * 8.0) as u32;
                if hash(tick.wrapping_mul(977).wrapping_add(i as u32 * 131)).is_multiple_of(23) {
                    light.blob(lat, lon, 4.0, [255, 250, 200], 0.95);
                }
            }
            for s in storms {
                light.path(&s.track, STORM, 0.55);
                if let Some(&(lat, lon)) = s.track.last() {
                    // 북반구 폭풍은 시계 반대 방향으로 돈다.
                    let way = if lat >= 0.0 { -1.0 } else { 1.0 };
                    for arm in 0..3 {
                        for i in 0..14 {
                            let t = i as f32 / 14.0;
                            let turn = way * (clock * 0.45 - t * 0.55) + arm as f32 / 3.0;
                            light.arc(lat, lon, 1.0 + t * 6.0, (turn, turn + 0.03), STORM, 1.0 - t * 0.6);
                        }
                    }
                }
            }
            // 오래된 것부터 그려 새 지진이 위에 온다.
            for (i, q) in quakes.iter().enumerate().rev() {
                let age = ((now - q.time) / DAY).clamp(0.0, 1.0) as f32;
                let c = magnitude(q.mag);
                let reach = ((q.mag - 1.5) * 2.6).clamp(2.0, 18.0);
                light.dot(unit(q.lat, q.lon), c, 1.0 - age * 0.35);
                let waves = if q.mag >= 4.5 { 2 } else { 1 };
                for w in 0..waves {
                    let phase = (clock / 2.8 + i as f32 * 0.37 + w as f32 / waves as f32).fract();
                    light.ring(q.lat, q.lon, phase * reach, c, (1.0 - phase) * (0.95 - age * 0.55));
                }
            }
            if let Some((lat, lon)) = picked {
                let size = 7.0 + (clock * 3.0).sin();
                for i in 0..4 {
                    let a = i as f32 / 4.0 + clock * 0.08;
                    light.arc(lat, lon, size, (a, a + 0.13), [255, 255, 255], 0.95);
                }
            }
        });
        if self.labels {
            self.marks(f.buffer_mut(), &view, area);
        }
    }

    /// 지구본 위 이름표. 먼저 놓인 것과 겹치면 건너뛴다.
    fn marks(&self, buf: &mut Buffer, view: &globe::View, area: Rect) {
        let mut taken: Vec<Rect> = Vec::new();
        let mut put = |lat: f32, lon: f32, mark: char, text: &str, c: Color| {
            let Some(p) = view.cell(lat, lon) else { return };
            let w = width(text) as u16 + 2;
            let x = if p.x + w <= area.right() { p.x } else { p.x.saturating_sub(w - 1).max(area.x) };
            // 옆 글자와 붙어 읽히지 않게 양옆 한 칸을 더 본다.
            let need = Rect::new(x.saturating_sub(1), p.y, w + 2, 1);
            if taken.iter().any(|t| t.intersects(need)) {
                return;
            }
            taken.push(need);
            let text = if x == p.x { format!("{mark}{text}") } else { format!("{text}{mark}") };
            let mut x = x;
            for ch in text.chars() {
                let cw = width(ch.encode_utf8(&mut [0; 4])) as u16;
                if x + cw > area.right() {
                    break;
                }
                for i in 0..cw {
                    let cell = &mut buf[(x + i, p.y)];
                    if let Color::Rgb(r, g, b) = cell.bg {
                        cell.set_bg(Color::Rgb(r / 3, g / 3, b / 3));
                    }
                    cell.set_char(if i == 0 { ch } else { ' ' }).set_fg(c);
                }
                x += cw;
            }
        };
        if let Some((lat, lon)) = self.picked_place() {
            match &self.pick {
                Some(Pick::City(i)) => put(lat, lon, '◆', CITIES[*i].name, Color::White),
                _ => put(lat, lon, '◆', &self.picked_quake().map_or(String::new(), |q| format!("M{:.1}", q.mag)), Color::White),
            }
        }
        for s in &self.storms {
            if let Some(&(lat, lon)) = s.track.last() {
                put(lat, lon, '◎', &s.name, color(STORM));
            }
        }
        for q in self.quakes.iter().filter(|q| q.mag >= 5.0) {
            put(q.lat, q.lon, '●', &format!("M{:.1}", q.mag), color(magnitude(q.mag)));
        }
        for (c, a) in CITIES.iter().zip(&self.cities) {
            let text = match self.layer {
                Layer::Wind => format!("{} {:.0}㎧", c.name, a.wind),
                _ => format!("{} {}°", c.name, degrees(a.temp)),
            };
            put(c.lat, c.lon, '•', &text, color(temperature(a.temp)));
        }
    }

    fn picked_quake(&self) -> Option<&Quake> {
        match &self.pick {
            Some(Pick::Quake(id)) => self.quakes.iter().find(|q| q.id == *id),
            _ => None,
        }
    }

    fn picked_place(&self) -> Option<(f32, f32)> {
        match self.pick {
            Some(Pick::City(i)) => Some((CITIES[i].lat, CITIES[i].lon)),
            _ => self.picked_quake().map(|q| (q.lat, q.lon)),
        }
    }

    fn header(&self, f: &mut Frame, area: Rect) {
        let secs = self.now as u64 % 86400;
        let left = Line::from(vec![
            Span::styled(" ARBA Earth Monitor", Style::new().fg(SEA).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {:02}:{:02}:{:02} UTC", secs / 3600, secs / 60 % 60, secs % 60), TEXT),
        ]);
        let mut spans = Vec::new();
        for (source, name) in
            [(Source::Quakes, "지진"), (Source::Cities, "날씨"), (Source::Grid, "구름·바람"), (Source::Storms, "폭풍")]
        {
            let slot = source as usize;
            let (text, c) = match (&self.errors[slot], self.fresh[slot]) {
                (Some(e), _) => (e.clone(), BAD),
                (None, Some(at)) => (ago(self.now - at), DIM),
                (None, None) => ("받는 중".to_owned(), SUN),
            };
            spans.push(Span::styled(format!(" {name} "), FAINT));
            spans.push(Span::styled(format!("{text} "), c));
        }
        let status = Line::from(spans);
        let room = (area.width as usize).saturating_sub(left.width() + 1);
        let area_right = Rect { x: area.right() - status.width().min(room) as u16, width: status.width().min(room) as u16, ..area };
        f.render_widget(left, area);
        f.render_widget(status, area_right);
    }

    fn footer(&self, f: &mut Frame, area: Rect) {
        let keys = [
            ("q", "끝내기"),
            ("space", if self.spinning { "멈춤" } else { "회전" }),
            ("방향키", "돌리기"),
            ("Tab", "다음 지진"),
            ("w", "다음 도시"),
            ("l", "구름/기온/바람"),
            ("d", "낮밤"),
            ("t", "이름표"),
            ("h", "처음으로"),
        ];
        let mut spans = Vec::new();
        let mut used = 0;
        for (key, what) in keys {
            used += width(key) + width(what) + 3;
            if used > area.width as usize {
                break;
            }
            spans.push(Span::styled(format!(" {key} "), Style::new().fg(SEA)));
            spans.push(Span::styled(format!("{what} "), DIM));
        }
        f.render_widget(Line::from(spans).alignment(Alignment::Center), area);
    }

    /// 지구본 왼쪽 위의 색 설명
    fn legend(&self, f: &mut Frame, area: Rect) {
        let scale = |name: &str, from: f32, to: f32, unit: &str, c: fn(f32) -> Rgb| {
            let mut spans = vec![Span::styled(format!(" {name} {from:.0}"), DIM)];
            spans.extend((0..10).map(|i| Span::styled("█", color(c(from + (to - from) * i as f32 / 9.0)))));
            spans.push(Span::styled(format!("{to:.0}{unit}"), DIM));
            Line::from(spans)
        };
        let line = match self.layer {
            Layer::Clouds => Line::from(vec![
                Span::styled(" █", Color::Rgb(238, 244, 248)),
                Span::styled("구름 ", DIM),
                Span::styled("█", RAIN),
                Span::styled("비·눈", DIM),
            ]),
            Layer::Temperature => scale("기온", -30.0, 40.0, "°C", temperature),
            Layer::Wind => scale("바람", 0.0, 28.0, "m/s", globe::wind),
        };
        f.render_widget(line, Rect { height: 1, ..area });
    }

    /// 고른 지진이나 도시의 자세한 정보
    fn caption(&self, f: &mut Frame, area: Rect) {
        let line = match &self.pick {
            Some(Pick::City(i)) => {
                let name = Span::styled(CITIES[*i].name, Style::new().add_modifier(Modifier::BOLD));
                match self.cities.get(*i) {
                    Some(a) => Line::from(vec![
                        name,
                        Span::styled(format!("  {:.1}°C", a.temp), color(temperature(a.temp))),
                        Span::styled(format!("  {}", places::condition(a.code)), condition_color(a.code)),
                        Span::styled(
                            format!(
                                "  습도 {:.0}%  바람 {} {:.1}m/s  강수 {:.1}mm  {}",
                                a.humidity,
                                places::arrow(a.from),
                                a.wind,
                                a.rain,
                                if a.day { "낮" } else { "밤" }
                            ),
                            DIM,
                        ),
                    ]),
                    None => Line::from(vec![name, Span::styled("  날씨를 아직 받지 못함", DIM)]),
                }
            }
            _ => match self.picked_quake() {
                Some(q) => Line::from(vec![
                    Span::styled(
                        format!("M{:.1} ", q.mag),
                        Style::new().fg(color(magnitude(q.mag))).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("{}  ", q.place), TEXT),
                    Span::styled(format!("깊이 {:.0}km  {}", q.depth, ago(self.now - q.time)), DIM),
                ]),
                None => return,
            },
        };
        // 가운데 칸보다 길면 왼쪽부터 보인다.
        let fits = line.width() <= area.width as usize;
        f.render_widget(Clear, area);
        f.buffer_mut().set_style(area, Style::new().bg(BG));
        f.render_widget(line.alignment(if fits { Alignment::Center } else { Alignment::Left }), area);
    }

    fn alert_box(&self, f: &mut Frame, area: Rect) {
        let Some(a) = &self.alert else { return };
        let text = format!("새 지진 M{:.1}", a.quake.mag);
        let w = (width(&a.quake.place).max(width(&text)) as u16 + 4).min(area.width);
        let at = Rect { x: area.x + (area.width - w) / 2, y: area.y + 1, width: w, height: 4.min(area.height) };
        // 1초에 두 번 깜박인다.
        let c = if ((self.clock * 4.0) as u32).is_multiple_of(2) { BAD } else { SUN };
        let block = Block::bordered().border_type(BorderType::Double).border_style(c);
        let lines = vec![
            Line::styled(text, Style::new().fg(c).add_modifier(Modifier::BOLD)),
            Line::styled(clip(&a.quake.place, w as usize - 2), TEXT),
        ];
        f.render_widget(Clear, at);
        f.render_widget(
            Paragraph::new(lines).alignment(Alignment::Center).block(block).style(Style::new().bg(BG)),
            at,
        );
    }

    fn quake_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "지진", &format!("24시간 {}건 USGS", self.quakes.len()), QUAKE);
        if self.quakes.is_empty() {
            f.render_widget(Line::styled(self.waiting(Source::Quakes, "24시간 안에 지진 없음"), DIM), inner);
            return;
        }
        let picked = match &self.pick {
            Some(Pick::Quake(id)) => self.quakes.iter().position(|q| q.id == *id),
            _ => None,
        };
        let shown = inner.height as usize;
        let from = scroll(picked, shown, self.quakes.len());
        for (row, (i, q)) in inner.rows().zip(self.quakes.iter().enumerate().skip(from)) {
            let c = color(magnitude(q.mag));
            let time = short_ago(self.now - q.time);
            let room = (row.width as usize).saturating_sub(6 + width(&time) + 1);
            let place = clip(&q.place, room);
            let gap = " ".repeat(room - width(&place) + 1);
            let place_color = if q.mag >= 4.5 { TEXT } else { DIM };
            let mut line = Line::from(vec![
                Span::styled(format!("M{:.1}  ", q.mag), Style::new().fg(c).add_modifier(Modifier::BOLD)),
                Span::styled(place, place_color),
                Span::raw(gap),
                Span::styled(time, if self.now - q.time < 3600.0 { SUN } else { DIM }),
            ]);
            if picked == Some(i) {
                line = line.style(Style::new().bg(LINE));
            }
            f.render_widget(line, row);
        }
    }

    /// 24시간 지진 시각과 규모로 그린 지진계. 실제 파형은 아니다.
    fn wave_panel(&self, f: &mut Frame, area: Rect) {
        let top = self.quakes.iter().map(|q| q.mag).fold(0.0, f32::max);
        let note = if top > 0.0 { format!("최대 M{top:.1}") } else { String::new() };
        let inner = panel(f, area, "지진계", &note, QUAKE);
        let [plot, axis] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(inner);
        let (w, h) = (plot.width as usize * 2, plot.height as usize * 4);
        if w == 0 || h == 0 {
            return;
        }
        let middle = (h / 2) as i32;
        let mut dots = vec![false; w * h];
        for x in 0..w {
            // 이 칸의 시각. 오른쪽 끝이 지금이다.
            let t = self.now - DAY * (1.0 - (x as f64 + 1.0) / w as f64);
            let size = self
                .quakes
                .iter()
                .map(|q| (t - q.time, q.mag))
                .filter(|(since, _)| *since >= 0.0)
                .map(|(since, mag)| ((mag - 1.5) / 5.0).clamp(0.05, 1.0) * (-since / 1500.0).exp() as f32)
                .fold(0.0, f32::max);
            let shake = 0.45 + 0.55 * (hash((t / DAY * w as f64) as u32) % 100) as f32 / 100.0;
            let reach = (size * shake * h as f32 / 2.0) as i32;
            for y in (middle - reach)..=(middle + reach) {
                if (0..h as i32).contains(&y) {
                    dots[y as usize * w + x] = true;
                }
            }
        }
        const BITS: [u32; 8] = [0x01, 0x08, 0x02, 0x10, 0x04, 0x20, 0x40, 0x80];
        for cy in 0..plot.height {
            for cx in 0..plot.width {
                let on = (0..8).filter(|i| dots[(cy as usize * 4 + i / 2) * w + cx as usize * 2 + i % 2]);
                let mask: u32 = on.map(|i| BITS[i]).sum();
                let far = (f32::from(cy) + 0.5 - f32::from(plot.height) / 2.0).abs() / f32::from(plot.height) * 2.0;
                buf_set(f.buffer_mut(), plot.x + cx, plot.y + cy, 0x2800 + mask, magnitude(3.0 + far * 4.5));
            }
        }
        f.render_widget(Line::styled("24시간 전", FAINT), axis);
        f.render_widget(Line::styled("12시간", FAINT).alignment(Alignment::Center), axis);
        f.render_widget(Line::styled("지금", FAINT).alignment(Alignment::Right), axis);
    }

    fn city_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "세계 날씨", "Open-Meteo", SUN);
        if self.cities.is_empty() {
            f.render_widget(Line::styled(self.waiting(Source::Cities, ""), DIM), inner);
            return;
        }
        let shown = (inner.height as usize).max(1);
        let picked = match self.pick {
            Some(Pick::City(i)) => Some(i),
            _ => None,
        };
        // 고른 도시가 없으면 8초마다 다음 쪽으로 넘긴다.
        let from = match picked {
            Some(_) => scroll(picked, shown, CITIES.len()),
            None => {
                let page = (self.clock / 8.0) as usize % CITIES.len().div_ceil(shown);
                // 마지막 쪽도 빈 줄 없이 채운다.
                (page * shown).min(CITIES.len().saturating_sub(shown))
            }
        };
        for (row, i) in inner.rows().zip(from..CITIES.len()) {
            let a = &self.cities[i];
            // 좁으면 바람을 빼고 이름과 날씨를 남긴다.
            let wind = if row.width < 32 {
                String::new()
            } else {
                format!("{}{:>3.0}㎧", places::arrow(a.from), a.wind)
            };
            let temp = format!("{:>4}° ", degrees(a.temp));
            let room = (row.width as usize).saturating_sub(width(&wind) + width(&temp));
            let name_room = (room * 11 / 20).min(18);
            let name = pad(CITIES[i].name, name_room);
            let sky = pad(places::condition(a.code), room - name_room);
            let mut line = Line::from(vec![
                Span::styled(name, TEXT),
                Span::styled(sky, condition_color(a.code)),
                Span::styled(temp, Style::new().fg(color(temperature(a.temp))).add_modifier(Modifier::BOLD)),
                Span::styled(wind, color(globe::wind(a.wind))),
            ]);
            if picked == Some(i) {
                line = line.style(Style::new().bg(LINE));
            }
            f.render_widget(line, row);
        }
    }

    fn fact_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "지금 지구는", "", SEA);
        let by = |key: fn(&CityAir) -> f32| {
            self.cities.iter().enumerate().max_by(|a, b| key(a.1).total_cmp(&key(b.1)))
        };
        let mut rows: Vec<(&str, String, Color)> = Vec::new();
        if let (Some((h, hot)), Some((c, cold)), Some((w, windy))) = (by(|a| a.temp), by(|a| -a.temp), by(|a| a.wind)) {
            rows.push(("최고", format!("{} {}°", CITIES[h].name, degrees(hot.temp)), color(temperature(hot.temp))));
            rows.push(("최저", format!("{} {}°", CITIES[c].name, degrees(cold.temp)), color(temperature(cold.temp))));
            rows.push(("강풍", format!("{} {:.0}m/s", CITIES[w].name, windy.wind), color(globe::wind(windy.wind))));
            let wet = self.cities.iter().filter(|a| a.code >= 51).count();
            rows.push(("비·눈 오는 도시", format!("{wet}/{}", CITIES.len()), RAIN));
        }
        if let Some(g) = &self.grid {
            let text = format!("{:.0}%, 최대 바람 {:.0}m/s", g.cloudiness() * 100.0, g.strongest_wind());
            rows.push(("구름", text, TEXT));
        }
        if rows.is_empty() {
            f.render_widget(Line::styled(self.waiting(Source::Grid, ""), DIM), inner);
        }
        for (row, (name, value, c)) in inner.rows().zip(rows) {
            pair(f, row, name, &value, c);
        }
    }

    fn storm_panel(&self, f: &mut Frame, area: Rect) {
        let inner = panel(f, area, "태풍·폭풍", "NASA EONET", color(STORM));
        if self.storms.is_empty() {
            f.render_widget(Line::styled(self.waiting(Source::Storms, "활동 중인 폭풍 없음"), DIM), inner);
        }
        for (row, s) in inner.rows().zip(&self.storms) {
            let wind = s.wind.map_or(String::new(), |w| format!("{w:.0}m/s "));
            pair(f, row, &s.name, &format!("{wind}{}", ago(self.now - s.time)), color(STORM));
        }
    }

    /// 빈 패널에 쓸 말. 받지 못한 것과 정말 없는 것을 구분한다.
    fn waiting(&self, source: Source, empty: &str) -> String {
        match (&self.errors[source as usize], self.fresh[source as usize]) {
            (Some(e), None) => format!("받지 못함: {e}"),
            (None, None) => "받는 중...".to_owned(),
            _ => empty.to_owned(),
        }
    }
}

fn wrap(at: Option<usize>, step: isize, len: usize) -> usize {
    match at {
        Some(i) => (i as isize + step).rem_euclid(len as isize) as usize,
        None if step < 0 => len - 1,
        None => 0,
    }
}

/// 고른 줄이 가운데쯤 보이게 하는 첫 줄 번호
fn scroll(picked: Option<usize>, shown: usize, len: usize) -> usize {
    picked.map_or(0, |i| i.saturating_sub(shown / 2).min(len.saturating_sub(shown)))
}

fn buf_set(buf: &mut Buffer, x: u16, y: u16, code: u32, c: Rgb) {
    buf[(x, y)].set_char(char::from_u32(code).unwrap_or(' ')).set_fg(color(c));
}

fn condition_color(code: u8) -> Color {
    match code {
        0..=2 => SUN,
        51..=67 | 80..=82 => RAIN,
        71..=77 | 85 | 86 => SNOW,
        95.. => BOLT,
        _ => DIM,
    }
}

fn pair(f: &mut Frame, row: Rect, left: &str, right: &str, c: Color) {
    let right = clip(right, row.width as usize);
    let room = (row.width as usize).saturating_sub(width(&right) + 1);
    f.render_widget(Line::styled(clip(left, room), DIM), row);
    f.render_widget(Line::styled(right, c).alignment(Alignment::Right), row);
}

fn panel(f: &mut Frame, area: Rect, title: &str, note: &str, c: Color) -> Rect {
    let room = (area.width as usize).saturating_sub(width(title) + 7);
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(LINE)
        .title(Line::styled(format!(" {title} "), Style::new().fg(c).add_modifier(Modifier::BOLD)));
    if !note.is_empty() {
        block = block.title(Line::styled(format!(" {} ", clip(note, room)), DIM).alignment(Alignment::Right));
    }
    let inner = block.inner(area);
    f.render_widget(block, area);
    inner
}

/// 반올림한 기온. "-0"이 나오지 않게 정수로 바꾼다.
fn degrees(celsius: f32) -> i32 {
    celsius.round() as i32
}

fn ago(secs: f64) -> String {
    match short_ago(secs) {
        s if s == "방금" => s,
        s => format!("{s} 전"),
    }
}

fn short_ago(secs: f64) -> String {
    let minutes = (secs.max(0.0) / 60.0) as u64;
    match minutes {
        0 => "방금".to_owned(),
        1..60 => format!("{minutes}분"),
        60..2880 => format!("{}시간", minutes / 60),
        _ => format!("{}일", minutes / 1440),
    }
}

fn width(s: &str) -> usize {
    Span::raw(s).width()
}

fn pad(s: &str, room: usize) -> String {
    let s = clip(s, room.saturating_sub(1));
    let gap = room - width(&s);
    s + &" ".repeat(gap)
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
pub use tests::feed as feed_sample;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sky::sample_grid;
    use ratatui::{Terminal, backend::TestBackend};

    const NOW: f64 = 1_798_140_000.0;

    fn quake(i: usize) -> Quake {
        Quake {
            id: format!("q{i}"),
            mag: 2.5 + (i % 6) as f32,
            place: format!("파푸아뉴기니 Kokopo{i} 남쪽 130km"),
            time: NOW - i as f64 * 1800.0,
            lat: -60.0 + i as f32 * 3.0,
            lon: i as f32 * 9.0,
            depth: 10.0,
        }
    }

    fn send(view: &mut View, source: Source, data: Data) {
        view.update(Update { source, result: Ok((NOW, data)) });
    }

    fn full() -> View {
        let mut v = View::new(NOW);
        feed(&mut v);
        v
    }

    pub fn feed(v: &mut View) {
        send(v, Source::Quakes, Data::Quakes((0..40).map(quake).collect()));
        let air = CityAir { temp: -0.4, humidity: 50.0, rain: 0.2, code: 71, wind: 3.0, from: 270.0, day: false };
        send(v, Source::Cities, Data::Cities(vec![air; CITIES.len()]));
        send(v, Source::Grid, Data::Grid(sample_grid()));
        let storm = Storm { name: "태풍 시험".into(), wind: Some(40.0), track: vec![(10.0, 140.0), (15.0, 130.0)], time: NOW - 7200.0 };
        send(v, Source::Storms, Data::Storms(vec![storm]));
    }

    fn screen(w: u16, h: u16, view: &mut View) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| view.draw(f)).unwrap();
        // 두 칸짜리 글자의 뒤 칸은 빈칸으로 나오므로 비교할 때 빈칸을 뺀다.
        t.backend().buffer().content().iter().map(|c| c.symbol()).filter(|s| *s != " ").collect()
    }

    #[test]
    fn every_size_draws_without_panic() {
        let mut picked = full();
        picked.step_quake(-1);
        picked.next_layer();
        let mut windy = full();
        windy.step_city(1);
        windy.next_layer();
        windy.next_layer();
        for v in [&mut View::new(NOW), &mut full(), &mut picked, &mut windy] {
            v.advance(0.05, NOW);
            for w in (1..=260).step_by(13) {
                for h in [1, 5, 21, 22, 24, 30, 61, 90] {
                    screen(w, h, v);
                }
            }
        }
    }

    #[test]
    fn panels_show_the_data() {
        for (w, h) in [(MIN_WIDTH, MIN_HEIGHT), (100, 30), (160, 45), (220, 60)] {
            let s = screen(w, h, &mut full());
            for word in ["24시간40건", "세계날씨", "약한눈", "서울", "태풍시험", "40/40", "M2.5", "최대M7.5"] {
                assert!(s.contains(word), "{w}x{h}: {word}\n{s}");
            }
        }
    }

    #[test]
    fn failure_is_visible_and_keeps_old_data() {
        let mut v = View::new(NOW);
        v.update(Update { source: Source::Quakes, result: Err("연결 실패".into()) });
        assert!(screen(160, 45, &mut v).contains("받지못함:연결실패"));
        let mut v = full();
        v.update(Update { source: Source::Quakes, result: Err("연결 실패".into()) });
        let s = screen(160, 45, &mut v);
        assert!(s.contains("연결실패") && s.contains("24시간40건"));
    }

    #[test]
    fn new_big_quake_raises_an_alert_once() {
        let mut v = full();
        assert!(v.alert.is_none(), "처음 받은 목록은 알리지 않는다");
        let mut list: Vec<Quake> = (0..40).map(quake).collect();
        list.insert(0, Quake { id: "small".into(), mag: 3.0, ..quake(0) });
        send(&mut v, Source::Quakes, Data::Quakes(list.clone()));
        assert!(v.alert.is_none());
        list.insert(0, Quake { id: "big".into(), mag: 6.1, lat: 30.0, lon: 140.0, ..quake(0) });
        send(&mut v, Source::Quakes, Data::Quakes(list.clone()));
        assert!(screen(160, 45, &mut v).contains("새지진M6.1"));
        for _ in 0..100 {
            v.advance(0.05, NOW);
        }
        assert!((v.lon - 140.0).abs() < 0.5 && (v.tilt - 30.0).abs() < 0.5);
        for _ in 0..500 {
            v.advance(0.05, NOW);
        }
        assert!(v.alert.is_none() && v.spinning && v.pick.is_none());
        send(&mut v, Source::Quakes, Data::Quakes(list));
        assert!(v.alert.is_none());
    }

    #[test]
    fn stepping_wraps() {
        let mut v = full();
        v.step_quake(1);
        assert_eq!(v.pick, Some(Pick::Quake("q0".into())));
        v.step_quake(-1);
        assert_eq!(v.pick, Some(Pick::Quake("q39".into())));
        v.step_city(1);
        assert_eq!(v.pick, Some(Pick::City(0)));
        assert!(!v.spinning);
        v.toggle_spin();
        assert!(v.spinning && v.pick.is_none());
        View::new(NOW).step_quake(1);
    }

    #[test]
    fn formatting() {
        assert_eq!(ago(-5.0), "방금");
        assert_eq!(ago(125.0), "2분 전");
        assert_eq!(ago(7300.0), "2시간 전");
        assert_eq!(ago(3.0 * DAY), "3일 전");
        assert_eq!(degrees(-0.4).to_string(), "0");
        assert_eq!(pad("서울", 7), "서울   ");
        assert_eq!(clip("한글이름", 5), "한글…");
    }
}
