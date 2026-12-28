//! 산호초 수족관. 물고기와 작은 물고기 떼가 헤엄치고 가끔 고래가 지나간다.
//! 물고기 모양은 arba-process-monitor-tui의 수족관에서 가져왔다.

use std::f32::consts::TAU;

use super::Scene;
use crate::canvas::{Canvas, Rgb, Rng, hash, hsl, mix, noise, scale, smooth};

const DEEP: Rgb = [6.0, 28.0, 70.0];
/// 푸른 물에서 잘 보이는 물고기 색상
const HUES: [f32; 8] = [22.0, 275.0, 48.0, 340.0, 205.0, 8.0, 160.0, 310.0];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Species {
    Fish,
    Angel,
    Slim,
    Jelly,
    Whale,
}

#[derive(Clone, Copy)]
enum Part {
    Body,
    Stripe,
    Belly,
    Fin,
}

struct Swimmer {
    species: Species,
    color: Rgb,
    /// 창 크기에 대한 몸길이(0~1)
    bulk: f32,
    size: f32,
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    face: f32,
    phase: f32,
    goal: (f32, f32),
    patience: f32,
    /// 물빛에 묻히는 정도. 멀리 있을수록 크다.
    far: f32,
}

struct School {
    color: Rgb,
    seed: f32,
    fry: Vec<(f32, f32, f32)>,
}

struct Weed {
    x: f32,
    tall: f32,
    color: Rgb,
    seed: f32,
}

struct Twig {
    a: (f32, f32),
    b: (f32, f32),
    color: Rgb,
}

pub struct Aquarium {
    t: f32,
    rng: Rng,
    size: (f32, f32),
    fish: Vec<Swimmer>,
    whale: Option<Swimmer>,
    whale_in: f32,
    schools: Vec<School>,
    weeds: Vec<Weed>,
    coral: Vec<Twig>,
    bubbles: Vec<(f32, f32, f32)>,
}

impl Aquarium {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            t: rng.range(0.0, 200.0),
            size: (0.0, 0.0),
            fish: Vec::new(),
            whale: None,
            whale_in: rng.range(12.0, 25.0),
            schools: Vec::new(),
            weeds: Vec::new(),
            coral: Vec::new(),
            bubbles: Vec::new(),
            rng,
        }
    }

    fn settle(&mut self, w: f32, h: f32) {
        self.size = (w, h);
        self.fish.clear();
        self.schools.clear();
        self.weeds.clear();
        self.coral.clear();
        self.bubbles.clear();
        self.whale = None;
        let count = ((w * h / 850.0) as usize).clamp(4, 22);
        for i in 0..count {
            let species = match i % 7 {
                0 | 3 => Species::Angel,
                1 | 5 => Species::Slim,
                6 => Species::Jelly,
                _ => Species::Fish,
            };
            let bulk = 0.35 + 0.65 * self.rng.unit().powf(1.6);
            let color = {
                let hue = HUES[(i * 3 + self.rng.below(2)) % HUES.len()];
                hsl(hue + self.rng.range(-8.0, 8.0), 0.88, 0.60)
            };
            let (x, y) = (self.rng.unit() * w, self.rng.range(0.1, 0.8) * h);
            let far = (1.0 - bulk) * 0.45;
            let phase = self.rng.unit() * TAU;
            let face = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            let size = bulk * (w * 0.17).min(h * 0.32).clamp(3.0, 24.0);
            self.fish.push(Swimmer {
                species, color, bulk, size, x, y, vx: 0.0, vy: 0.0, face, phase,
                goal: (x, y), patience: 0.0, far,
            });
        }
        // 멀리 있는 작은 것부터 그린다.
        self.fish.sort_by(|a, b| a.bulk.total_cmp(&b.bulk));
        for i in 0..1 + (w / 90.0) as usize {
            let n = ((w * h / 260.0) as usize).clamp(6, 34);
            self.schools.push(School {
                color: hsl([48.0, 190.0, 330.0][i % 3], 0.9, 0.68),
                seed: self.rng.range(0.0, 300.0),
                fry: (0..n)
                    .map(|_| (self.rng.range(-1.0, 1.0), self.rng.range(-1.0, 1.0), self.rng.unit() * TAU))
                    .collect(),
            });
        }
        let mut x = self.rng.range(0.0, 4.0);
        while x < w {
            // 몇 가닥씩 무리 지어 난다.
            for _ in 0..2 + self.rng.below(3) {
                self.weeds.push(Weed {
                    x: x + self.rng.range(-2.0, 2.0),
                    tall: h * self.rng.range(0.14, 0.42),
                    color: hsl(self.rng.range(95.0, 165.0), 0.6, 0.32),
                    seed: self.rng.unit() * TAU,
                });
            }
            x += self.rng.range(7.0, 20.0);
        }
        let mut x = self.rng.range(3.0, 10.0);
        while x < w {
            let hue = [345.0, 18.0, 285.0, 40.0][self.rng.below(4)];
            let tall = h * self.rng.range(0.05, 0.085);
            let spots = 2 + self.rng.below(2);
            for i in 0..spots {
                let lean = (i as f32 + 0.5) / spots as f32 - 0.5;
                self.grow((x + lean * 2.0, 0.0), -TAU / 4.0 + lean * 1.3, tall, hue, 4);
            }
            x += self.rng.range(12.0, 26.0);
        }
    }

    /// 산호 가지. 바닥을 0으로 둔 높이로 저장한다.
    fn grow(&mut self, a: (f32, f32), angle: f32, long: f32, hue: f32, left: u32) {
        if left == 0 || long < 0.7 {
            return;
        }
        let b = (a.0 + angle.cos() * long, a.1 + angle.sin() * long);
        self.coral.push(Twig { a, b, color: hsl(hue, 0.75, 0.68 - left as f32 * 0.06) });
        for side in [-1.0, 1.0] {
            let turn = side * self.rng.range(0.25, 0.65);
            let next = long * self.rng.range(0.68, 0.88);
            self.grow(b, angle + turn, next, hue, left - 1);
        }
    }
}

/// 모래 바닥의 높이
fn sand(x: f32, h: f32) -> f32 {
    h * 0.87 + (noise(x * 0.06, 8.0) - 0.5) * h * 0.09
}

impl Scene for Aquarium {
    fn frame(&mut self, c: &mut Canvas, dt: f32) {
        self.t += dt;
        let t = self.t;
        let (w, h) = (c.w, c.h);
        if self.size != (w, h) {
            self.settle(w, h);
        }
        let floors: Vec<f32> = (0..c.cols).map(|x| sand((x as f32 + 0.5) / 2.0, h)).collect();
        // 뒤쪽 바위 능선
        let ridge: Vec<f32> = (0..c.cols)
            .map(|x| h * (0.92 - 0.38 * smooth(0.3, 0.9, noise(x as f32 * 0.022, 77.0))))
            .collect();
        let cols = c.cols;
        for (i, p) in c.px.iter_mut().enumerate() {
            let (px, py) = (i % cols, i / cols);
            let (x, y) = ((px as f32 + 0.5) / 2.0, py as f32 + 0.5);
            let d = y / h;
            let slant = x + y * 0.55;
            if y >= floors[px] {
                // 바닥에 어른거리는 물결 빛
                let net = (x * 0.55 + (y * 1.1 + t * 0.9).sin() + t * 0.5).sin()
                    * (x * 0.31 - y * 0.9 - t * 0.7).sin();
                let grain = 0.88 + (hash(px as i32, py as i32) % 100) as f32 / 420.0;
                let lit = 0.62 + 0.25 * net.max(0.0);
                *p = scale([196.0, 166.0, 122.0], grain * lit);
                continue;
            }
            let mut water = mix([44.0, 156.0, 196.0], DEEP, d.powf(0.7));
            if y >= ridge[px] {
                let rough = (hash(px as i32 / 3, py as i32 / 2) % 100) as f32 / 100.0;
                water = mix(water, [10.0, 34.0, 62.0], 0.55 + rough * 0.12);
            }
            let ray = (slant * 0.13 + t * 0.21).sin() * (slant * 0.057 - t * 0.13).sin();
            let ray = ray.max(0.0) * (1.0 - d).powf(1.5);
            for (k, v) in [70.0, 105.0, 95.0].iter().enumerate() {
                water[k] += v * ray;
            }
            if y < 1.5 {
                let shine = 0.35 + 0.3 * (x * 0.5 + t * 1.8).sin() * (x * 0.21 - t).sin();
                water = mix(water, [200.0, 245.0, 250.0], shine);
            }
            *p = water;
        }

        self.whale_in -= dt;
        if self.whale_in < 0.0 && self.whale.is_none() && h >= 16.0 {
            let face = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            let size = (w * 0.42).min(h * 0.75).min(64.0);
            self.whale = Some(Swimmer {
                species: Species::Whale,
                color: [92.0, 128.0, 176.0],
                bulk: 1.0,
                size,
                x: if face > 0.0 { -size * 0.6 } else { w + size * 0.6 },
                y: h * self.rng.range(0.28, 0.5),
                vx: face * 5.0,
                vy: 0.0,
                face,
                phase: 0.0,
                goal: (0.0, 0.0),
                patience: 0.0,
                far: 0.45,
            });
        }
        if let Some(f) = &mut self.whale {
            f.x += f.vx * dt;
            f.y += (t * 0.4).sin() * dt * 0.8;
            f.phase = (f.phase + dt * 1.4) % (TAU * 100.0);
            paint(c, f);
            if f.x < -f.size * 0.7 || f.x > w + f.size * 0.7 {
                self.whale = None;
                self.whale_in = self.rng.range(35.0, 80.0);
            }
        }

        for s in &self.schools {
            // 떼 전체가 느린 8자를 그린다.
            let path = |t: f32| {
                let k = t * 0.11 + s.seed;
                (w * (0.5 + 0.44 * k.sin()), h * (0.42 + 0.24 * (k * 1.7 + 1.0).sin()))
            };
            let (at, next) = (path(t), path(t + 0.1));
            let dir = if next.0 >= at.0 { 1.0 } else { -1.0 };
            let spread = (w * 0.09).min(h * 0.22);
            for &(ox, oy, phase) in &s.fry {
                let x = at.0 + ox * spread * 1.4 + (t * 1.3 + phase).sin() * 0.9;
                let y = at.1 + oy * spread * 0.7 + (t * 1.7 + phase * 2.0).cos() * 0.7;
                let shade = mix(s.color, [30.0, 110.0, 160.0], 0.25);
                c.blend(x + dir * 0.5, y, [255.0; 3], 0.55);
                c.blend(x, y, s.color, 0.95);
                c.blend(x - dir * 0.5, y, shade, 0.9);
                c.blend(x - dir, y + (t * 9.0 + phase).sin() * 0.6, shade, 0.5);
            }
        }

        let bodies: Vec<(f32, f32, f32)> = self.fish.iter().map(|f| (f.x, f.y, f.size)).collect();
        for i in 0..self.fish.len() {
            let f = &mut self.fish[i];
            f.phase = (f.phase + dt * (2.5 + f.vx.abs() * 0.5)) % (TAU * 100.0);
            let half = f.size * f.species.half_height();
            let (top, bottom) = (half + 2.0, (h * 0.84 - half).max(half + 2.0));
            f.patience -= dt;
            let (dx, dy) = (f.goal.0 - f.x, f.goal.1 - f.y);
            let away = dx.hypot(dy).max(0.1);
            if away < 3.0 || f.patience <= 0.0 {
                f.goal = (self.rng.unit() * w, self.rng.range(top, bottom));
                f.patience = self.rng.range(5.0, 14.0);
                if self.rng.chance(0.5) && self.bubbles.len() < 90 {
                    self.bubbles.push((f.x + f.face * f.size * 0.5, f.y, self.rng.unit() * TAU));
                }
            }
            let pace = match f.species {
                Species::Jelly => 2.6 * (0.3 + f.phase.sin().max(0.0)),
                Species::Slim => 8.0,
                _ => 5.0,
            };
            let mut want = (dx / away * pace, dy / away * pace * 0.45);
            for (j, &(ox, oy, size)) in bodies.iter().enumerate() {
                let gap = (f.size + size) * 0.42;
                let (ax, ay) = (f.x - ox, (f.y - oy) * 1.6);
                let d = ax.hypot(ay);
                if i != j && d < gap {
                    let push = (1.0 - d / gap) * 5.0;
                    // 완전히 겹쳤을 때도 갈라지게 순서로 방향을 정한다.
                    let side = if i < j { 1.0 } else { -1.0 };
                    want.0 += if d < 0.5 { side } else { ax / d } * push;
                    want.1 += if d < 0.5 { side } else { ay / d } * push;
                }
            }
            let turn = 1.0 - (-dt * 1.8).exp();
            f.vx += (want.0 - f.vx) * turn;
            f.vy += (want.1 - f.vy) * turn;
            f.x = (f.x + f.vx * dt).clamp(0.0, w);
            f.y = (f.y + f.vy * dt).clamp(top, bottom);
            if dx.abs() > 2.0 {
                f.face += (dx.signum() - f.face) * (1.0 - (-dt * 3.0).exp());
            }
            paint(c, f);
        }

        for s in &self.coral {
            let floor = sand((s.a.0 + s.b.0) / 2.0, h) + 0.5;
            // 끝가지일수록 물살에 조금 흔들린다.
            let bend = |p: (f32, f32)| (p.0 + (t * 0.8 + p.0 * 0.3).sin() * -p.1 * 0.03, floor + p.1);
            let (a, b) = (bend(s.a), bend(s.b));
            c.line(a, b, s.color, 0.95);
            c.line((a.0 + 0.5, a.1), (b.0 + 0.5, b.1), scale(s.color, 0.72), 0.95);
        }
        for s in &self.weeds {
            let floor = sand(s.x, h) + 0.5;
            let mut y = 0.0;
            while y < s.tall {
                let k = y / s.tall;
                let x = s.x + (t * 0.9 + s.seed + y * 0.16).sin() * k * (1.0 + s.tall * 0.09);
                let color = mix(scale(s.color, 0.55), mix(s.color, [190.0, 235.0, 120.0], 0.35), k);
                c.blend(x, floor - y, color, 0.9);
                // 잎이 번갈아 달린다.
                let leaf = if (y as i32) % 4 < 2 { 0.5 } else { -0.5 };
                if k < 0.92 {
                    c.blend(x + leaf, floor - y, scale(color, 0.85), 0.85);
                }
                y += 1.0;
            }
        }

        if self.rng.chance(dt * (0.4 + w * 0.012)) && self.bubbles.len() < 90 {
            // 바닥의 정해진 구멍 몇 곳에서 올라온다.
            let vent = (self.rng.below(3) as f32 + 0.6) / 3.4 * w;
            self.bubbles.push((vent, sand(vent, h), self.rng.unit() * TAU));
        }
        self.bubbles.retain_mut(|b| {
            b.1 -= dt * (7.0 + 4.0 * (b.2 / TAU));
            let x = b.0 + (b.1 * 0.45 + b.2).sin() * 0.8;
            c.blend(x, b.1, [215.0, 245.0, 255.0], 0.6);
            if b.2 > 4.0 {
                c.blend(x + 0.5, b.1, [170.0, 220.0, 245.0], 0.45);
            }
            b.1 > 1.0
        });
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

fn paint(c: &mut Canvas, f: &Swimmer) {
    let half = f.size / 2.0;
    let shade = |part: Part| {
        let color = match part {
            Part::Body => f.color,
            Part::Stripe => mix(f.color, [250.0; 3], 0.6),
            Part::Belly => mix(f.color, [255.0; 3], 0.4),
            Part::Fin => mix(f.color, [10.0, 20.0, 50.0], 0.25),
        };
        mix(color, [26.0, 92.0, 140.0], f.far)
    };
    // 도는 중에는 몸이 납작해 보인다. 완전히 사라지지 않게 최소 폭을 둔다.
    let dir = match f.species {
        Species::Jelly => 1.0,
        _ if f.face.abs() < 0.3 => 0.3f32.copysign(f.face),
        _ => f.face,
    };
    let clear = if f.species == Species::Jelly { 0.72 } else { 1.0 };
    // 꼬리가 흔들리는 폭까지 넣은 높이. 빈 곳을 재지 않아야 빠르다.
    let high = match f.species {
        Species::Slim => 0.55,
        Species::Fish | Species::Whale => 0.75,
        _ => 1.1,
    };
    c.around((f.x, f.y), (half * 1.1, half * high), |p, x, y| {
        // 점 하나를 여덟 군데 재서 가장자리를 부드럽게 한다.
        let mut sum = [0.0; 3];
        let mut hits = 0.0;
        for s in 0..8 {
            let sx = x - 0.125 + (s % 2) as f32 * 0.25;
            let sy = y - 0.375 + (s / 2) as f32 * 0.25;
            let (u, v) = ((sx - f.x) / half / dir, (sy - f.y) / half);
            if let Some(part) = f.species.sample(u, v, f.phase) {
                let color = shade(part);
                for i in 0..3 {
                    sum[i] += color[i];
                }
                hits += 1.0;
            }
        }
        if hits > 0.0 {
            *p = mix(*p, scale(sum, 1.0 / hits), (hits / 8.0 * 1.25_f32).min(1.0) * clear);
        }
    });
    if f.species != Species::Jelly && f.size >= 6.0 {
        let place = if f.species == Species::Whale { 0.68 } else { 0.62 };
        let (x, y) = (f.x + place * half * dir, f.y - 0.1 * half);
        c.blend(x, y, [8.0, 10.0, 24.0], 1.0);
        if f.size >= 12.0 {
            c.blend(x - 0.5f32.copysign(dir), y, [240.0, 242.0, 250.0], 1.0 - f.far);
        }
    }
}
