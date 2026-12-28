//! 프로세스 수족관. 물고기는 프로세스, 물 높이는 메모리, 바닥의 불기둥은 CPU 스레드다.
//! 글자 한 칸을 가로세로 두 점씩 넷으로 나눠 그린다(▘▚▌ 같은 사분면 글자).
//! 길이 단위는 글자 폭 하나이고, 글자 높이는 그 두 배다. 그래서 점은 폭 0.5, 높이 1이다.

use std::{collections::HashSet, f32::consts::TAU};

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::model::{Row, hash};

type Rgb = [f32; 3];

/// 바닥 두께
const CRUST: f32 = 4.0;
const MAX_BUBBLES: usize = 160;
const HOT: Rgb = [255.0, 96.0, 40.0];
const GB: u64 = 1 << 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Species {
    Fish,
    Angel,
    Slim,
    Jelly,
    Whale,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    /// 새로 켜진 프로세스. 수면 위에서 떨어진다.
    Falling,
    Swimming,
    /// 순위 밖으로 밀려나 흐려진다.
    Leaving,
    /// 끝난 프로세스. 뒤집혀 떠오른다.
    Dead,
}

struct Fish {
    key: u64,
    name: String,
    species: Species,
    color: Rgb,
    state: State,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    /// 머리 방향. -1에서 1까지 부드럽게 바뀌며 도는 모습이 된다.
    face: f32,
    phase: f32,
    alpha: f32,
    size: f32,
    /// 0~1, 메모리로 정해지는 크기
    mass: f32,
    heat: f32,
    heat_to: f32,
    goal: (f32, f32),
    /// 목적지를 바꾸기까지 남은 시간
    patience: f32,
    /// 다음 방울까지 쌓인 양
    breath: f32,
}

struct Bubble {
    x: f32,
    y: f32,
    big: bool,
    drift: f32,
}

pub struct Tank {
    w: f32,
    h: f32,
    time: f32,
    rng: u64,
    fish: Vec<Fish>,
    bubbles: Vec<Bubble>,
    cores: Vec<f32>,
    cores_to: Vec<f32>,
    level: f32,
    level_to: f32,
    started: bool,
    /// 마지막으로 그린 자리(마우스 위치를 물고기로 바꿀 때 쓴다)
    area: Rect,
    pixels: Vec<Rgb>,
}

/// CPU 사용률(전체 대비 %)을 달아오른 정도로 바꾼다. 작은 값도 눈에 띄게 제곱근을 쓴다.
fn heat(cpu: f32) -> f32 {
    if cpu < 0.05 { 0.0 } else { (cpu / 25.0).sqrt().min(1.0) }
}

/// 메모리를 크기로 바꾼다. 8MB부터 8GB까지를 로그 눈금으로 편다.
fn mass(mem: u64) -> f32 {
    let mb = (mem as f32 / (1024.0 * 1024.0)).max(1.0);
    ((mb.log2() - 3.0) / 10.0).clamp(0.0, 1.0).powf(1.5)
}

fn species(name: &str, mem: u64) -> Species {
    if mem >= 2 * GB {
        return Species::Whale;
    }
    match hash(name.to_lowercase()) / 7 % 8 {
        0..=2 => Species::Fish,
        3 | 4 => Species::Angel,
        5 | 6 => Species::Slim,
        _ => Species::Jelly,
    }
}

/// 이름마다 정해진 색. 주황과 빨강은 CPU 열기에 쓰므로 뺀다.
fn color(name: &str) -> Rgb {
    let hue = 50.0 + (hash(name.to_lowercase()) % 24) as f32 * 12.0;
    let part = |shift: f32| {
        let k = (shift + hue / 30.0) % 12.0;
        let (l, a) = (0.70, 0.27);
        (l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0
    };
    [part(0.0), part(8.0), part(4.0)]
}

pub fn name_color(name: &str) -> Color {
    to_color(color(name))
}

fn to_color(c: Rgb) -> Color {
    Color::Rgb(c[0] as u8, c[1] as u8, c[2] as u8)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn add(a: &mut Rgb, b: Rgb, t: f32) {
    for i in 0..3 {
        a[i] = (a[i] + b[i] * t).min(255.0);
    }
}

impl Tank {
    pub fn new() -> Self {
        Self {
            w: 80.0,
            h: 60.0,
            time: 0.0,
            rng: 0x9E37_79B9_7F4A_7C15,
            fish: Vec::new(),
            bubbles: Vec::new(),
            cores: Vec::new(),
            cores_to: Vec::new(),
            level: 0.5,
            level_to: 0.5,
            started: false,
            area: Rect::ZERO,
            pixels: Vec::new(),
        }
    }

    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn floor(&self) -> f32 {
        self.h - CRUST
    }

    /// 메모리 사용률에 해당하는 높이. 0%여도 헤엄칠 물이 남도록 아래 40%는 늘 채운다.
    fn mark(&self, level: f32) -> f32 {
        self.floor() * 0.6 * (1.0 - level)
    }

    /// 물결이 없을 때의 수면 위치
    fn surface(&self) -> f32 {
        self.mark(self.level)
    }

    fn wave(&self, x: f32) -> f32 {
        (x * 0.22 + self.time * 1.3).sin() * 0.7 + (x * 0.09 - self.time * 0.8).sin() * 0.7
    }

    pub fn set_load(&mut self, cores: &[f32], memory: f32) {
        self.cores_to = cores.to_vec();
        self.cores.resize(cores.len(), 0.0);
        self.level_to = memory.clamp(0.0, 1.0);
        if !self.started {
            self.level = self.level_to;
        }
    }

    fn capacity(&self) -> usize {
        let water = self.w * (self.floor() - self.surface());
        ((water / 190.0) as usize).clamp(6, 32)
    }

    /// 보일 만한 프로세스를 골라 물고기를 맞춘다. `alive`는 거르기 전의 모든 줄이다.
    pub fn sync(&mut self, rows: &[&Row], alive: &HashSet<u64>, selected: Option<u64>) {
        let present: HashSet<u64> =
            self.fish.iter().filter(|f| f.state != State::Dead).map(|f| f.key).collect();
        let score = |r: &Row| {
            let mut s = mass(r.mem) + heat(r.cpu) * 1.2;
            // 순위가 비슷할 때 들락거리지 않게 이미 있는 쪽을 조금 봐준다.
            if present.contains(&r.key) {
                s += 0.06;
            }
            if selected == Some(r.key) {
                s += 100.0;
            }
            s
        };
        let mut ranked: Vec<(f32, &Row)> = rows.iter().map(|r| (score(r), *r)).collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        ranked.truncate(self.capacity());
        let chosen: HashSet<u64> = ranked.iter().map(|(_, r)| r.key).collect();

        for f in &mut self.fish {
            if f.state == State::Dead || chosen.contains(&f.key) {
                continue;
            }
            f.state = if alive.contains(&f.key) { State::Leaving } else { State::Dead };
        }
        for (_, r) in ranked {
            if let Some(f) =
                self.fish.iter_mut().find(|f| f.key == r.key && f.state != State::Dead)
            {
                f.mass = mass(r.mem);
                f.heat_to = heat(r.cpu);
                f.species = species(&r.name, r.mem);
                if f.state == State::Leaving {
                    f.state = State::Swimming;
                }
                continue;
            }
            self.spawn(r);
        }
        self.started = true;
    }

    fn spawn(&mut self, r: &Row) {
        let falling = self.started && r.age < 10;
        let x = (0.1 + 0.8 * self.random()) * self.w;
        let depth = self.floor() - self.surface();
        let y = if falling {
            self.surface() - 8.0
        } else {
            self.surface() + depth * (0.15 + 0.7 * self.random())
        };
        let face = if self.random() < 0.5 { -1.0 } else { 1.0 };
        let phase = self.random() * TAU;
        self.fish.push(Fish {
            key: r.key,
            name: r.name.clone(),
            species: species(&r.name, r.mem),
            color: color(&r.name),
            state: if falling { State::Falling } else { State::Swimming },
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            face,
            phase,
            alpha: 0.0,
            size: 4.0,
            mass: mass(r.mem),
            heat: 0.0,
            heat_to: heat(r.cpu),
            goal: (x, y),
            patience: 0.0,
            breath: 0.0,
        });
    }

    pub fn step(&mut self, dt: f32) {
        self.time += dt;
        let ease = 1.0 - (-dt * 3.0).exp();
        for (c, to) in self.cores.iter_mut().zip(&self.cores_to) {
            *c += (to - *c) * ease;
        }
        self.level += (self.level_to - self.level) * ease;

        let (surface, floor, w) = (self.surface(), self.floor(), self.w);
        let biggest = (w * 0.27).min((floor - surface) * 0.8).clamp(6.0, 34.0);
        let mut fish = std::mem::take(&mut self.fish);
        let bodies: Vec<(f32, f32, f32)> = fish.iter().map(|f| (f.x, f.y, f.size)).collect();
        for (i, f) in fish.iter_mut().enumerate() {
            f.heat += (f.heat_to - f.heat) * ease;
            f.size += (5.0 + (biggest - 5.0) * f.mass - f.size) * ease;
            f.phase = (f.phase + dt * (3.0 + 16.0 * f.heat)) % (TAU * 100.0);
            let half = f.size * f.species.half_height();
            let top = surface + half + 1.0;
            let bottom = (floor - half - 1.0).max(top);
            match f.state {
                State::Dead => {
                    f.heat_to = 0.0;
                    f.vx *= 1.0 - ease;
                    f.y += (surface + 1.0 - f.y).signum() * dt * 9.0;
                    f.alpha -= dt * if f.y < surface + 3.0 { 0.45 } else { 0.05 };
                }
                State::Falling => {
                    f.alpha = (f.alpha + dt * 4.0).min(1.0);
                    f.vy += 60.0 * dt;
                    f.y += f.vy * dt;
                    if f.y >= top {
                        f.state = State::Swimming;
                        f.vy = f.vy.min(20.0);
                        for _ in 0..8 {
                            let (dx, dy) = (self.random() - 0.5, self.random());
                            self.bubble(f.x + dx * f.size, f.y + dy * 6.0);
                        }
                    }
                }
                State::Swimming | State::Leaving => {
                    let fade = if f.state == State::Leaving { -1.2 } else { 1.2 };
                    f.alpha = (f.alpha + dt * fade).min(1.0);
                    f.patience -= dt;
                    let (dx, dy) = (f.goal.0 - f.x, f.goal.1 - f.y);
                    let far = dx.hypot(dy);
                    if far < 3.0 || f.patience <= 0.0 {
                        let edge = f.size * 0.5;
                        f.goal = (
                            edge + self.random() * (w - edge * 2.0).max(0.0),
                            top + self.random() * (bottom - top),
                        );
                        f.patience = 4.0 + self.random() * 8.0;
                    }
                    let lazy = if f.species == Species::Whale { 0.7 } else { 1.0 };
                    let speed = (3.0 + 34.0 * f.heat) * lazy;
                    let slow = if f.species == Species::Jelly {
                        // 해파리는 갓을 오므릴 때만 나아간다.
                        0.25 + 0.75 * f.phase.sin().max(0.0)
                    } else {
                        1.0
                    };
                    let far = far.max(0.1);
                    let mut want = (dx / far * speed * slow, dy / far * speed * slow * 0.5);
                    for (j, &(ox, oy, size)) in bodies.iter().enumerate() {
                        let gap = (f.size + size) * 0.45;
                        let (ax, ay) = (f.x - ox, (f.y - oy) * 1.6);
                        let d = ax.hypot(ay);
                        if i != j && d < gap {
                            // 완전히 겹쳤을 때도 갈라지게 순서로 방향을 정한다.
                            let side = if i < j { 1.0 } else { -1.0 };
                            let push = (1.0 - d / gap) * 9.0;
                            want.0 += if d < 0.5 { side } else { ax / d } * push;
                            want.1 += if d < 0.5 { side } else { ay / d } * push;
                        }
                    }
                    let turn = 1.0 - (-dt * 2.5).exp();
                    f.vx += (want.0 - f.vx) * turn;
                    f.vy += (want.1 - f.vy) * turn;
                    f.x += f.vx * dt;
                    f.y += f.vy * dt;
                    // 천천히 다가가는 방향이 자꾸 뒤집히지 않게 목적지 쪽을 본다.
                    if dx.abs() > 2.0 {
                        f.face += (dx.signum() - f.face) * ease;
                    }
                }
            }
            if f.state != State::Falling && f.state != State::Dead {
                f.y = f.y.clamp(top.min(bottom), bottom);
            }
            f.x = f.x.clamp(0.0, w);
            if matches!(f.state, State::Swimming) {
                f.breath += dt * (0.08 + 5.0 * f.heat * f.heat);
                if f.breath >= 1.0 {
                    f.breath = 0.0;
                    self.bubble(f.x + f.face * f.size * 0.5, f.y);
                }
            }
        }
        fish.retain(|f| f.alpha > 0.0 || !matches!(f.state, State::Dead | State::Leaving));
        self.fish = fish;

        // 바쁜 스레드의 분화구에서도 방울이 난다.
        for i in 0..self.cores.len() {
            if self.random() < self.cores[i] / 100.0 * dt * 1.2 {
                let x = (i as f32 + 0.5) / self.cores.len() as f32 * w;
                self.bubble(x, floor - 2.0);
            }
        }
        for b in &mut self.bubbles {
            b.y -= dt * if b.big { 13.0 } else { 9.0 };
            b.x += (b.y * 0.5 + b.drift).sin() * dt * 3.0;
        }
        self.bubbles.retain(|b| b.y > surface + 1.0);
    }

    fn bubble(&mut self, x: f32, y: f32) {
        if self.bubbles.len() < MAX_BUBBLES {
            let (big, drift) = (self.random() < 0.3, self.random() * TAU);
            self.bubbles.push(Bubble { x, y, big, drift });
        }
    }

    pub fn hit(&self, column: u16, row: u16) -> Option<u64> {
        if !self.area.contains((column, row).into()) {
            return None;
        }
        let x = f32::from(column - self.area.x) + 0.5;
        let y = f32::from(row - self.area.y) * 2.0 + 1.0;
        self.fish
            .iter()
            .filter(|f| matches!(f.state, State::Swimming | State::Falling))
            .map(|f| {
                let rx = (f.size * 0.55).max(2.5);
                let ry = (f.size * f.species.half_height()).max(2.5);
                (((f.x - x) / rx).hypot((f.y - y) / ry), f.key)
            })
            .filter(|(d, _)| *d <= 1.15)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, key)| key)
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer, selected: Option<u64>, labels: bool) {
        self.area = area;
        if area.is_empty() {
            return;
        }
        let (w, h) = (f32::from(area.width), f32::from(area.height) * 2.0);
        if (w, h) != (self.w, self.h) {
            for f in &mut self.fish {
                f.x *= w / self.w;
                f.y *= h / self.h;
                f.patience = 0.0;
            }
            self.bubbles.clear();
            (self.w, self.h) = (w, h);
        }
        self.pixels.clear();
        self.pixels.resize(w as usize * 2 * h as usize, [0.0; 3]);
        self.paint_water();
        self.paint_boat();
        // 큰 물고기를 뒤에 두고, 고른 물고기는 맨 앞에 둔다.
        let mut order: Vec<usize> = (0..self.fish.len()).collect();
        order.sort_by(|&a, &b| {
            let rank = |f: &Fish| selected == Some(f.key);
            let (a, b) = (&self.fish[a], &self.fish[b]);
            rank(a).cmp(&rank(b)).then(b.size.total_cmp(&a.size))
        });
        for &i in &order {
            paint_fish(&mut self.pixels, w as i32 * 2, h as i32, &self.fish[i]);
        }
        for b in &self.bubbles {
            let (x, y) = ((b.x * 2.0) as i32, b.y as i32);
            for x in x..x + if b.big { 2 } else { 1 } {
                if x >= 0 && x < w as i32 * 2 && y >= 0 && y < self.floor() as i32 {
                    let p = &mut self.pixels[y as usize * w as usize * 2 + x as usize];
                    *p = mix(*p, [205.0, 240.0, 255.0], if b.big { 0.6 } else { 0.45 });
                }
            }
        }
        self.flush(area, buf);
        self.paint_scale(area, buf);
        self.paint_labels(area, buf, selected, labels, &order);
    }

    fn paint_water(&mut self) {
        let (w, h, t) = (self.w as usize * 2, self.h as usize, self.time);
        let (surface, floor) = (self.surface(), self.floor());
        let depth = (floor - surface).max(1.0);
        let n = self.cores.len().max(1) as f32;
        let tallest = (depth * 0.45).clamp(4.0, 16.0);
        let moon = (self.w * 0.8, surface * 0.42, (surface * 0.2).clamp(1.5, 5.0));
        for x in 0..w {
            let fx = (x as f32 + 0.5) / 2.0;
            let top = surface + self.wave(fx);
            // 스레드마다 한 자리씩. 자리 가운데가 가장 높은 혀 모양이다.
            let slot = fx / self.w * n;
            let core = self.cores.get(slot as usize).copied().unwrap_or(0.0) / 100.0;
            let from_middle = (slot.fract() - 0.5).abs() * 2.0;
            let tongue = if n * 3.0 > self.w { 1.0 } else { 1.0 - from_middle.powi(2) * 0.75 };
            let flicker = 0.80
                + 0.12 * (t * 11.0 + fx * 1.7).sin()
                + 0.08 * (t * 17.0 + fx * 2.9).sin();
            let flame = (core.powf(0.7) * tallest * tongue * flicker).max(core.min(0.05) * 20.0);
            for y in 0..h {
                let fy = y as f32 + 0.5;
                let p = &mut self.pixels[y * w + x];
                if fy >= floor {
                    // 식은 돌 사이로 용암이 비친다. 바쁠수록 밝다.
                    let rock = if hash((x / 4, y)) % 5 < 2 { 34.0 } else { 26.0 };
                    let near = 1.0 - (fy - floor) / CRUST;
                    let glow = (0.12 + core * 0.9) * near * tongue;
                    *p = mix([rock, rock * 0.85, rock * 1.05], [255.0, 92.0, 24.0], glow);
                    continue;
                }
                if fy < top {
                    let up = fy / surface.max(1.0);
                    *p = mix([9.0, 11.0, 26.0], [34.0, 26.0, 62.0], up);
                    let far = (fx - moon.0).hypot(fy - moon.1) / moon.2;
                    add(p, [90.0, 90.0, 110.0], (1.0 - far / 3.5).max(0.0).powi(2) * 0.6);
                    if far < 1.0 {
                        // 비켜난 원으로 가려 초승달을 만든다.
                        let dark = (fx - moon.0 - moon.2 * 0.45).hypot(fy - moon.1 + 0.3) / moon.2;
                        if dark > 0.85 {
                            *p = [250.0, 240.0, 205.0];
                        }
                    } else if hash((x, y, 7u8)) % 130 == 0 {
                        let twinkle = 0.45 + 0.35 * (t * 0.7 + (x * 7 + y) as f32).sin();
                        *p = mix(*p, [230.0, 235.0, 255.0], twinkle);
                    }
                    let edge = top - fy;
                    if edge < 1.0 {
                        *p = mix(*p, [110.0, 210.0, 225.0], 1.0 - edge);
                    }
                    continue;
                }
                let d = ((fy - top) / depth).clamp(0.0, 1.0);
                *p = mix([24.0, 112.0, 146.0], [7.0, 22.0, 58.0], d.powf(0.75));
                // 수면에서 비스듬히 내려오는 빛줄기
                let ray = ((fx + fy * 0.6) * 0.16 + t * 0.25).sin()
                    * ((fx + fy * 0.6) * 0.07 - t * 0.17).sin();
                add(p, [40.0, 80.0, 80.0], ray.max(0.0) * (1.0 - d).powi(2) * 0.7);
                if fy - top < 1.0 {
                    let busy = ((self.level - 0.8) / 0.15).clamp(0.0, 1.0);
                    let crest = mix([150.0, 235.0, 240.0], [255.0, 150.0, 70.0], busy);
                    *p = mix(*p, crest, 0.75);
                }
                // 불기둥과 그 위로 번지는 붉은 빛
                let up = floor - fy;
                add(p, [90.0, 26.0, 8.0], core * (1.0 - up / (tallest * 2.0)).max(0.0) * 0.8);
                if up < flame {
                    let k = 1.0 - up / flame;
                    let hue = if k > 0.6 {
                        mix([255.0, 176.0, 48.0], [255.0, 240.0, 170.0], (k - 0.6) * 2.5)
                    } else {
                        mix([190.0, 36.0, 60.0], [255.0, 176.0, 48.0], k / 0.6)
                    };
                    *p = mix(*p, hue, 0.35 + k * 0.65);
                }
            }
        }
    }

    /// 물결을 따라 흔들리며 천천히 지나가는 돛단배
    fn paint_boat(&mut self) {
        let surface = self.surface();
        if surface < 13.0 {
            return;
        }
        let span = self.w + 24.0;
        let x0 = (self.time * 0.8 + span * 0.35) % span - 12.0;
        let y0 = surface + self.wave(x0) + 0.8;
        let tilt = (self.wave(x0 + 3.0) - self.wave(x0 - 3.0)) / 6.0 * 0.6;
        let w = self.w as usize * 2;
        for y in (y0 - 13.0).max(0.0) as usize..(y0 + 1.0).max(0.0) as usize {
            for x in ((x0 - 9.0).max(0.0) * 2.0) as usize..((x0 + 9.0).max(0.0) * 2.0) as usize {
                if x >= w {
                    break;
                }
                let (dx, dy) = ((x as f32 + 0.5) / 2.0 - x0, y0 - (y as f32 + 0.5));
                let (u, v) = (dx + dy * tilt, dy - dx * tilt);
                let color = if (0.0..2.6).contains(&v) && u.abs() < 4.2 + v * 0.9 {
                    if v > 1.7 { [214.0, 150.0, 96.0] } else { [140.0, 78.0, 56.0] }
                } else if (2.6..12.0).contains(&v) && u.abs() < 0.3 {
                    [150.0, 120.0, 100.0]
                } else if (3.4..11.6).contains(&v) && u > 0.5 && u < 0.5 + (11.6 - v) * 0.62 {
                    [236.0, 232.0, 220.0]
                } else if (3.4..9.6).contains(&v) && u < -0.5 && -u < 0.5 + (9.6 - v) * 0.5 {
                    [226.0, 120.0, 110.0]
                } else {
                    continue;
                };
                self.pixels[y * w + x] = color;
            }
        }
        // 뱃전의 등불
        let (x, y) = (((x0 + 5.0) * 2.0) as i32, (y0 - 4.0) as i32);
        if x >= 0 && (x as usize) < w && y >= 0 {
            self.pixels[y as usize * w + x as usize] = [255.0, 214.0, 120.0];
        }
    }

    fn flush(&self, area: Rect, buf: &mut Buffer) {
        // 색을 조금 뭉치면 바뀌는 칸이 줄어 터미널이 할 일이 준다.
        let round = |c: Rgb| {
            let q = |v: f32| ((v / 4.0).round() * 4.0).clamp(0.0, 255.0) as u8;
            Color::Rgb(q(c[0]), q(c[1]), q(c[2]))
        };
        let w = area.width as usize;
        for row in 0..area.height as usize {
            for x in 0..w {
                let at = row * 4 * w + x * 2;
                let (mask, fg, bg) = two_colors([
                    self.pixels[at],
                    self.pixels[at + 1],
                    self.pixels[at + w * 2],
                    self.pixels[at + w * 2 + 1],
                ]);
                buf[(area.x + x as u16, area.y + row as u16)]
                    .set_symbol([" ", "▘", "▝", "▀", "▖", "▌", "▞", "▛"][mask])
                    .set_fg(round(fg))
                    .set_bg(round(bg));
            }
        }
    }

    /// 메모리 눈금. 물이 어디까지 찰 수 있는지 보여준다.
    fn paint_scale(&self, area: Rect, buf: &mut Buffer) {
        let color = Color::Rgb(112, 132, 164);
        for (level, text) in [(1.0, "100%"), (0.5, "50%"), (0.0, "0%")] {
            let row = ((self.mark(level) / 2.0) as u16).min(area.height - 1);
            let x = area.right().saturating_sub(text.len() as u16);
            self.text(area, buf, x.max(area.x), area.y + row, text, color);
        }
    }

    fn paint_labels(
        &self,
        area: Rect,
        buf: &mut Buffer,
        selected: Option<u64>,
        labels: bool,
        order: &[usize],
    ) {
        let mut taken: Vec<Rect> = Vec::new();
        // 맨 앞에 그린(고른) 물고기부터, 그다음 큰 순서로 이름을 놓는다.
        let first = order.last().copied().filter(|&i| selected == Some(self.fish[i].key));
        let rest = order.iter().copied().filter(|&i| Some(i) != first);
        for i in first.into_iter().chain(rest) {
            let f = &self.fish[i];
            let chosen = first == Some(i);
            let worth = labels && (f.size >= 10.0 || f.heat > 0.3) && f.alpha > 0.6;
            if !chosen && !worth {
                continue;
            }
            let mut text = crate::ui::clip(&f.name, 16);
            if chosen {
                text = format!("▸ {text} ◂");
            }
            let width = crate::ui::width(&text) as u16;
            if width > area.width {
                continue;
            }
            let half = f.size * f.species.half_height();
            let above = (f.y - half) / 2.0 - 1.0;
            let row = if above >= 0.0 { above } else { (f.y + half) / 2.0 + 1.0 };
            let row = (row as u16).min(area.height - 1);
            let col = (f.x - f32::from(width) / 2.0).clamp(0.0, f32::from(area.width - width));
            let spot = Rect::new(area.x + col as u16, area.y + row, width, 1);
            if taken.iter().any(|t| t.intersects(spot)) {
                continue;
            }
            taken.push(spot);
            let fg = if chosen {
                [255.0, 255.0, 255.0]
            } else if f.state == State::Dead {
                [150.0, 156.0, 168.0]
            } else {
                mix(mix(f.color, [255.0; 3], 0.45), HOT, f.heat * 0.6)
            };
            self.text(area, buf, spot.x, spot.y, &text, to_color(fg));
        }
    }

    /// 배경 그림을 살려 둔 채 글자를 얹는다.
    pub fn text(&self, area: Rect, buf: &mut Buffer, x: u16, y: u16, text: &str, fg: Color) {
        let w = area.width as usize * 2;
        let mut at = x;
        for c in text.chars() {
            let c = c.to_string();
            let wide = crate::ui::width(&c) as u16;
            if wide == 0 || y >= area.bottom() || at + wide > area.right() {
                continue;
            }
            for dx in 0..wide {
                let (px, py) = ((at + dx - area.x) as usize * 2, (y - area.y) as usize * 2);
                let under = mix(self.pixels[py * w + px], self.pixels[(py + 1) * w + px], 0.5);
                // 밝은 곳에서도 읽히도록 바탕을 어둡게 누른다.
                buf[(at + dx, y)]
                    .set_symbol(if dx == 0 { &c } else { " " })
                    .set_fg(fg)
                    .set_bg(to_color(mix(under, [6.0, 12.0, 28.0], 0.5)));
            }
            at += wide;
        }
    }

    /// 수면이 있는 글자 줄
    pub fn surface_row(&self) -> u16 {
        (self.surface() / 2.0).max(0.0) as u16
    }

    #[cfg(test)]
    fn states(&self) -> Vec<(u64, State)> {
        self.fish.iter().map(|f| (f.key, f.state)).collect()
    }
}

impl Species {
    /// 몸길이에 대한 반높이
    fn half_height(self) -> f32 {
        match self {
            Self::Fish => 0.26,
            Self::Angel => 0.42,
            Self::Slim => 0.14,
            Self::Jelly => 0.5,
            Self::Whale => 0.24,
        }
    }

    /// 몸 좌표의 한 점이 어떤 색인지. 머리가 u=1, 꼬리가 u=-1, 위가 v<0이다.
    fn sample(self, u: f32, v: f32, phase: f32) -> Option<Part> {
        let sway = |amount: f32| amount * (phase + u * 2.5).sin() * (0.6 - u).max(0.0);
        // 가운데 c, 반길이 r, 반두께 t인 몸통의 u 위치에서의 두께
        let body = |c: f32, r: f32, t: f32| {
            let k = (u - c) / r;
            if k.abs() < 1.0 { t * (1.0 - k * k).powf(0.6) } else { -1.0 }
        };
        let tail = |v: f32, from: f32, spread: f32| {
            let k = (from - u) / (1.0 + from);
            let notch = (k - 0.55).max(0.0) * spread * 1.8;
            (0.0..1.0).contains(&k) && v.abs() < 0.07 + spread * k && v.abs() >= notch
        };
        match self {
            Self::Fish => {
                let v = v - sway(0.09);
                let t = body(0.2, 0.8, 0.40);
                if v.abs() < t {
                    let stripe = (-0.12..0.06).contains(&u) || (0.26..0.42).contains(&u);
                    return Some(match () {
                        () if stripe => Part::Stripe,
                        () if v > t * 0.45 => Part::Belly,
                        () => Part::Body,
                    });
                }
                let fin = (-0.25..0.45).contains(&u) && v < 0.0 && -v < t + 0.16 * (0.5 - u);
                (tail(v, -0.42, 0.40) || fin).then_some(Part::Fin)
            }
            Self::Angel => {
                let v = v - sway(0.05);
                let t = body(0.25, 0.7, 0.46);
                if v.abs() < t {
                    let stripe = (0.0..0.16).contains(&u) || (0.44..0.58).contains(&u);
                    return Some(if stripe { Part::Stripe } else { Part::Body });
                }
                // 위아래로 길게 뒤로 휜 지느러미
                let reach = (v.abs() - 0.25) / 0.65;
                let fin = (0.0..1.0).contains(&reach)
                    && (u - (0.25 - reach * 0.65)).abs() < 0.24 * (1.0 - reach * 0.75);
                (tail(v, -0.38, 0.28) || fin).then_some(Part::Fin)
            }
            Self::Slim => {
                let v = v - sway(0.12);
                let t = body(0.1, 0.9, 0.20);
                if v.abs() < t {
                    return Some(if v < -t * 0.3 {
                        Part::Body
                    } else if v < t * 0.3 {
                        Part::Stripe
                    } else {
                        Part::Belly
                    });
                }
                tail(v, -0.6, 0.24).then_some(Part::Fin)
            }
            Self::Jelly => {
                let squeeze = 0.62 - 0.12 * phase.sin();
                if v < 0.0 {
                    let edge = (u / squeeze).powi(2) + (v / 0.85).powi(2);
                    return (edge < 1.0).then_some(if edge > 0.72 {
                        Part::Stripe
                    } else if v > -0.2 {
                        Part::Fin
                    } else {
                        Part::Body
                    });
                }
                let u = u - 0.12 * (phase * 0.7 - v * 5.0).sin() * v;
                let strand = ((u / squeeze) * 2.5 + 0.5).rem_euclid(1.0) - 0.5;
                (u.abs() < squeeze && strand.abs() < 0.24 && v < 1.0 - u.abs() * 0.5)
                    .then_some(Part::Fin)
            }
            Self::Whale => {
                let v = v - sway(0.05);
                let t = body(0.15, 0.85, 0.36);
                if v.abs() < t {
                    return Some(if v > t * 0.35 { Part::Belly } else { Part::Body });
                }
                // 치켜든 꼬리와 가슴지느러미
                let v2 = v + 0.12;
                let fin = (-0.05..0.3).contains(&u) && v > 0.0 && v < t + 0.16 * (0.3 - u) * 3.0;
                (tail(v2, -0.55, 0.32) || fin).then_some(Part::Fin)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Part {
    Body,
    Stripe,
    Belly,
    Fin,
}

fn paint_fish(pixels: &mut [Rgb], w: i32, h: i32, f: &Fish) {
    let half = f.size / 2.0;
    let alpha = f.alpha.clamp(0.0, 1.0);
    let dead = f.state == State::Dead;
    let base = if dead { [128.0, 134.0, 146.0] } else { f.color };
    let hot = mix(base, HOT, f.heat * 0.7);
    let shade = |part: Part| match part {
        Part::Body => hot,
        Part::Stripe => mix(base, [250.0; 3], 0.55),
        Part::Belly => mix(hot, [255.0; 3], 0.35),
        Part::Fin => mix(hot, [10.0, 20.0, 50.0], 0.28),
    };
    // 도는 중에는 몸이 납작해 보인다. 완전히 사라지지 않게 최소 폭을 둔다.
    let dir = if f.species == Species::Jelly {
        1.0
    } else if f.face.abs() < 0.3 {
        0.3 * if f.face < 0.0 { -1.0 } else { 1.0 }
    } else {
        f.face
    };
    let flip = if dead { -1.0 } else { 1.0 };

    // 가운데에서 `reach` 안의 점을 (칸 번호, 왼쪽 위 좌표)로 훑는다.
    let around = |reach: f32| {
        let ys = ((f.y - reach).floor() as i32).max(0)..((f.y + reach) as i32 + 1).min(h);
        let xs = (((f.x - reach) * 2.0).floor() as i32).max(0)..(((f.x + reach) * 2.0) as i32 + 1).min(w);
        ys.flat_map(move |y| {
            xs.clone().map(move |x| ((y * w + x) as usize, x as f32 / 2.0, y as f32))
        })
    };

    if f.heat > 0.15 {
        let r = f.size * 0.75 + 2.0;
        for (i, x, y) in around(r) {
            let d = (x + 0.25 - f.x).hypot(y + 0.5 - f.y) / r;
            if d < 1.0 {
                add(&mut pixels[i], HOT, (1.0 - d).powi(2) * f.heat * 0.45 * alpha);
            }
        }
    }

    for (i, x, y) in around(half * 1.15) {
        // 점 하나를 여덟 군데 재서 가장자리를 부드럽게 한다.
        let mut sum = [0.0; 3];
        let mut hits = 0.0;
        for s in 0..8 {
            let sx = x + (s % 2) as f32 * 0.25 + 0.125;
            let sy = y + (s / 2) as f32 * 0.25 + 0.125;
            let (u, v) = ((sx - f.x) / half / dir, (sy - f.y) / half * flip);
            if let Some(part) = f.species.sample(u, v, f.phase) {
                let c = shade(part);
                for i in 0..3 {
                    sum[i] += c[i];
                }
                hits += 1.0;
            }
        }
        if hits > 0.0 {
            let c = sum.map(|v| v / hits);
            pixels[i] = mix(pixels[i], c, (hits / 8.0 * 1.25_f32).min(1.0) * alpha);
        }
    }

    if f.species != Species::Jelly && f.size >= 7.0 {
        let place = if f.species == Species::Whale { 0.68 } else { 0.62 };
        let (x, y) = ((f.x + place * half * dir) * 2.0, f.y - 0.1 * half * flip);
        // 눈은 검은 점 하나, 큰 물고기는 그 뒤에 흰자를 붙인다.
        let white = if f.size >= 12.0 { 1 } else { 0 };
        for dx in 0..=white {
            let x = x as i32 - dx * if dir < 0.0 { -1 } else { 1 };
            if x < 0 || y < 0.0 || x >= w || y as i32 >= h {
                continue;
            }
            let eye = if dead || dx == 1 { [240.0, 242.0, 250.0] } else { [8.0, 10.0, 24.0] };
            let p = &mut pixels[(y as i32 * w + x) as usize];
            *p = mix(*p, eye, alpha);
        }
    }
}

/// 네 점(왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래)을 두 색으로 가장 가깝게 나눈다.
/// 돌려주는 숫자의 비트가 켜진 점이 앞쪽 색이다. 오른쪽 아래는 늘 뒤쪽 색이다.
fn two_colors(p: [Rgb; 4]) -> (usize, Rgb, Rgb) {
    let mut best = (f32::MAX, 0, [0.0; 3], [0.0; 3]);
    for mask in 0..8usize {
        let mut sums = [[0.0f32; 3]; 2];
        let mut counts = [0.0f32; 2];
        for (i, c) in p.iter().enumerate() {
            let side = mask >> i & 1;
            counts[side] += 1.0;
            for k in 0..3 {
                sums[side][k] += c[k];
            }
        }
        let mean = [0, 1].map(|s| sums[s].map(|v| v / counts[s].max(1.0)));
        // 거의 한 색이면 나누지 않는 쪽이 이기도록 작은 벌점을 준다.
        let mut error = if mask == 0 { 0.0 } else { 60.0 };
        for (i, c) in p.iter().enumerate() {
            for k in 0..3 {
                error += (c[k] - mean[mask >> i & 1][k]).powi(2);
            }
        }
        if error < best.0 {
            best = (error, mask, mean[1], mean[0]);
        }
    }
    (best.1, best.2, best.3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{collect::Process, model};

    fn row(pid: u32, mem: u64, cpu: f32, age: u64) -> Row {
        let p = Process { pid, name: format!("p{pid}"), mem, cpu, age, ..Default::default() };
        model::rows(&[p], false).remove(0)
    }

    fn sync(tank: &mut Tank, rows: &[Row]) {
        let alive = rows.iter().map(|r| r.key).collect();
        tank.sync(&rows.iter().collect::<Vec<_>>(), &alive, None);
    }

    #[test]
    fn new_fish_fall_and_ended_ones_die() {
        let mut tank = Tank::new();
        tank.set_load(&[50.0; 8], 0.6);
        let (a, b) = (row(1, GB, 1.0, 100), row(2, GB, 1.0, 1));
        // 프로그램을 켤 때 이미 있던 것은 떨어지지 않는다.
        sync(&mut tank, std::slice::from_ref(&a));
        assert_eq!(tank.states(), [(a.key, State::Swimming)]);
        sync(&mut tank, &[a.clone(), b.clone()]);
        assert_eq!(tank.states()[1], (b.key, State::Falling));
        for _ in 0..60 {
            tank.step(0.05);
        }
        assert_eq!(tank.states()[1], (b.key, State::Swimming));
        sync(&mut tank, std::slice::from_ref(&a));
        assert_eq!(tank.states()[1], (b.key, State::Dead));
        for _ in 0..600 {
            tank.step(0.05);
        }
        assert_eq!(tank.states(), [(a.key, State::Swimming)]);
    }

    #[test]
    fn fish_pushed_out_of_the_ranking_only_fade() {
        let mut tank = Tank::new();
        tank.set_load(&[0.0], 0.0);
        let full = tank.capacity();
        let mut rows: Vec<Row> = (0..full as u32).map(|i| row(i, 100 << 20, 0.0, 100)).collect();
        sync(&mut tank, &rows);
        rows.push(row(99, 4 * GB, 20.0, 100));
        sync(&mut tank, &rows);
        let leaving = tank.states().iter().filter(|s| s.1 == State::Leaving).count();
        assert_eq!((leaving, tank.states().len()), (1, full + 1));
    }

    #[test]
    fn swimmers_stay_in_the_water_and_can_be_clicked() {
        let mut tank = Tank::new();
        tank.set_load(&[80.0; 16], 0.7);
        let rows: Vec<Row> =
            (0..12).map(|i| row(i, (20 << 20) << (i % 9), i as f32 * 3.0, 100)).collect();
        sync(&mut tank, &rows);
        let area = Rect::new(3, 2, 90, 30);
        let mut buf = Buffer::empty(Rect::new(0, 0, 100, 40));
        for _ in 0..400 {
            tank.step(0.05);
            tank.render(area, &mut buf, Some(rows[3].key), true);
            for f in &tank.fish {
                assert!(f.y >= tank.surface() && f.y <= tank.floor(), "{} {}", f.name, f.y);
                assert!((0.0..=90.0).contains(&f.x));
            }
        }
        let f = &tank.fish[0];
        assert!(tank.hit(3 + f.x as u16, 2 + (f.y / 2.0) as u16).is_some());
        assert_eq!(tank.hit(0, 0), None);
    }

    #[test]
    fn cells_keep_the_shape() {
        let (a, b) = ([200.0; 3], [10.0; 3]);
        assert_eq!(two_colors([a, b, b, b]), (1, a, b));
        assert_eq!(two_colors([a, a, b, b]), (3, a, b));
        assert_eq!(two_colors([a, b, b, a]), (6, b, a));
        assert_eq!(two_colors([a; 4]).0, 0);
    }

    #[test]
    fn size_and_heat_follow_usage() {
        assert!(mass(50 << 20) < mass(500 << 20) && mass(500 << 20) < mass(5 * GB));
        assert_eq!((heat(0.0), heat(100.0)), (0.0, 1.0));
        assert_eq!(species("x", 3 * GB), Species::Whale);
    }
}
