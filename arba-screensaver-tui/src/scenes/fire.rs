//! 숲속 모닥불. 나무 너머 하늘에서는 이따금 불꽃놀이가 터진다.

use std::f32::consts::TAU;

use super::Scene;
use crate::canvas::{Canvas, Rgb, Rng, cloud, hash, hsl, mix, noise, scale, smooth};

struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    seed: f32,
}

struct Rocket {
    x: f32,
    y: f32,
    vx: f32,
    goal: f32,
    hue: f32,
}

struct Ember {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    color: Rgb,
}

pub struct Fire {
    t: f32,
    rng: Rng,
    size: (usize, usize),
    /// 점 열마다 나무 꼭대기 높이
    trees: Vec<f32>,
    sparks: Vec<Spark>,
    rockets: Vec<Rocket>,
    embers: Vec<Ember>,
    rocket_in: f32,
    /// 터질 때 하늘이 잠깐 물드는 색과 세기
    boom: (Rgb, f32),
}

impl Fire {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            t: rng.range(0.0, 100.0),
            rng,
            size: (0, 0),
            trees: Vec::new(),
            sparks: Vec::new(),
            rockets: Vec::new(),
            embers: Vec::new(),
            rocket_in: 1.5,
            boom: ([0.0; 3], 0.0),
        }
    }

    fn plant(&mut self, c: &Canvas, ground: f32) {
        self.size = (c.cols, c.rows);
        self.sparks.clear();
        self.rockets.clear();
        self.embers.clear();
        self.trees = vec![ground - 1.0; c.cols];
        let mut x = -2.0;
        while x < c.w + 4.0 {
            // 가운데는 하늘이 트이게 나무를 낮춘다.
            let side = ((x - c.w / 2.0).abs() / (c.w / 2.0)).min(1.0);
            let tall = ground * self.rng.range(0.22, 0.42) * (0.45 + 0.9 * side * side);
            let wide = (tall * 0.24).max(1.5);
            for (i, top) in self.trees.iter_mut().enumerate() {
                let d = ((i as f32 + 0.5) / 2.0 - x).abs() / wide;
                if d < 1.0 {
                    // 가지가 층층이 처진 침엽수 모양
                    let step = (d * 5.0).floor() / 5.0;
                    let y = ground - tall * (1.0 - (d * 0.55 + step * 0.45));
                    *top = top.min(y);
                }
            }
            x += wide * self.rng.range(0.7, 1.5);
        }
    }

    fn burst(&mut self, x: f32, y: f32, hue: f32, power: f32) {
        let n = 34 + self.rng.below(30);
        let two = self.rng.chance(0.4);
        let ring = self.rng.chance(0.3);
        for i in 0..n {
            let angle = (i as f32 + self.rng.unit() * 0.6) / n as f32 * TAU;
            let speed = power * if ring { 1.0 } else { self.rng.unit().sqrt() * 1.1 };
            let hue = if two && i % 2 == 0 { hue + 150.0 } else { hue + self.rng.range(-12.0, 12.0) };
            self.embers.push(Ember {
                x,
                y,
                vx: angle.cos() * speed,
                vy: angle.sin() * speed,
                life: self.rng.range(0.75, 1.0),
                color: hsl(hue, 0.95, 0.62),
            });
        }
        self.boom = (hsl(hue, 0.8, 0.6), 1.0);
    }
}

/// 0(가장자리)에서 1(속)까지의 불빛
fn flame(i: f32) -> Rgb {
    let stops: [(f32, Rgb); 5] = [
        (0.0, [90.0, 10.0, 12.0]),
        (0.22, [205.0, 42.0, 14.0]),
        (0.5, [255.0, 128.0, 24.0]),
        (0.78, [255.0, 214.0, 90.0]),
        (1.0, [255.0, 250.0, 214.0]),
    ];
    let k = stops.iter().skip(1).position(|s| i <= s.0).unwrap_or(3);
    let (a, b) = (stops[k], stops[k + 1]);
    mix(a.1, b.1, (i - a.0) / (b.0 - a.0))
}

impl Scene for Fire {
    fn frame(&mut self, c: &mut Canvas, dt: f32) {
        self.t += dt;
        let t = self.t;
        let (w, h) = (c.w, c.h);
        let ground = (h * 0.80).floor().max(1.0);
        if self.size != (c.cols, c.rows) {
            self.plant(c, ground);
        }
        let flicker = 0.78 + 0.32 * noise(t * 5.0, 3.0);
        let (mid, base) = (w / 2.0, ground + (h - ground) * 0.36);
        let tall = (h * 0.62).min(w * 0.7).max(2.0);
        let wide = tall * 0.40;

        // 하늘
        let boom = self.boom;
        let cols = c.cols;
        c.fill(|x, y| {
            let up = (y / ground).clamp(0.0, 1.0);
            let mut p = mix([7.0, 9.0, 26.0], [40.0, 30.0, 58.0], up * up);
            let id = hash((x * 2.0) as i32, y as i32 + 900);
            if id.is_multiple_of(420) {
                let blink = 0.4 + 0.3 * (t * 0.9 + (id >> 9) as f32).sin();
                p = mix(p, [225.0, 230.0, 255.0], blink);
            }
            mix(p, boom.0, boom.1 * 0.12)
        });
        self.boom.1 = (self.boom.1 - dt * 1.8).max(0.0);

        // 불꽃놀이는 모닥불에 가리지 않게 양옆 하늘에서 터진다.
        self.rocket_in -= dt;
        if self.rocket_in < 0.0 {
            let again = self.rng.chance(0.35);
            self.rocket_in = if again { 0.5 } else { self.rng.range(4.0, 9.0) };
            let side = if self.rng.chance(0.5) { self.rng.range(0.08, 0.32) } else { self.rng.range(0.68, 0.92) };
            self.rockets.push(Rocket {
                x: side * w,
                y: ground,
                vx: self.rng.range(-0.03, 0.03) * w,
                goal: ground * self.rng.range(0.14, 0.38),
                hue: self.rng.range(0.0, 360.0),
            });
        }
        let mut blown = Vec::new();
        self.rockets.retain_mut(|r| {
            let from = (r.x, r.y);
            // 높이 오를수록 느려진다.
            r.y -= ((r.y - r.goal) * 1.6 + h * 0.06) * dt;
            r.x += r.vx * dt;
            let tail = (from.0 - r.vx * 0.08, from.1 + h * 0.05);
            c.streak(tail, (r.x, r.y), [255.0, 205.0, 140.0], 0.8);
            if r.y <= r.goal {
                blown.push((r.x, r.y, r.hue));
            }
            r.y > r.goal
        });
        for (x, y, hue) in blown {
            let power = h.min(w) * self.rng.range(0.24, 0.38);
            self.burst(x, y, hue, power);
        }
        let drag = (-dt * 1.7).exp();
        self.embers.retain_mut(|e| {
            e.vx *= drag;
            e.vy = e.vy * drag + h * 0.07 * dt;
            e.x += e.vx * dt;
            e.y += e.vy * dt;
            e.life -= dt * 0.5;
            let hot = mix(e.color, [255.0; 3], smooth(0.75, 1.0, e.life));
            let glitter = if e.life < 0.35 { 0.5 + 0.5 * (e.life * 90.0 + e.x).sin() } else { 1.0 };
            let tail = (e.x - e.vx * 0.14, e.y - e.vy * 0.14);
            c.streak(tail, (e.x, e.y), hot, smooth(0.0, 0.45, e.life) * glitter);
            e.life > 0.0
        });

        // 나무와 땅. 모닥불에 가까울수록 밝다.
        for (i, p) in c.px.iter_mut().enumerate() {
            let (px, py) = (i % cols, i / cols);
            let (x, y) = ((px as f32 + 0.5) / 2.0, py as f32 + 0.5);
            let (dx, dy) = ((x - mid) / tall, (y - base) / tall);
            if y >= ground {
                let near = (1.0 - dx.abs().hypot(dy * 2.6) / 1.5).max(0.0).powi(2) * flicker;
                let grain = 0.75 + (hash(px as i32 / 2, py as i32) % 100) as f32 / 200.0;
                let soil = mix([15.0, 17.0, 24.0], [178.0, 92.0, 38.0], near * 0.9);
                *p = scale(soil, grain);
            } else if y >= self.trees[px] {
                let near = (1.0 - dx.hypot(dy) / 1.7).max(0.0).powi(2) * flicker;
                let leaf = 0.7 + (hash(px as i32, py as i32) % 100) as f32 / 160.0;
                *p = mix([9.0, 13.0, 19.0], scale([112.0, 62.0, 30.0], leaf), near * 0.75);
            }
        }
        c.glow(mid, base - tall * 0.3, tall * 1.15, [255.0, 105.0, 30.0], 0.42 * flicker);

        // 돌과 장작
        let stone = (tall * 0.055).max(0.6);
        for back in [true, false] {
            for i in 0..9 {
                let angle = i as f32 / 9.0 * TAU + 0.2;
                if (angle.sin() < 0.0) != back {
                    continue;
                }
                let (sx, sy) = (mid + angle.cos() * wide * 1.02, base + angle.sin() * wide * 0.24 + stone * 0.7);
                c.around((sx, sy), (stone * 1.5, stone), |p, x, y| {
                    let (u, v) = ((x - sx) / stone / 1.5, (y - sy) / stone);
                    if u.hypot(v) < 1.0 {
                        let toward = (u * (mid - sx).signum() - v).max(0.0);
                        *p = mix([44.0, 42.0, 50.0], [210.0, 122.0, 66.0], toward * 0.6 * flicker);
                    }
                });
            }
            if back {
                self.logs(c, mid, base, wide, tall);
                paint_flame(c, t, (mid, base + tall * 0.01), wide, tall);
            }
        }

        // 불티
        let rate = 5.0 + tall * 0.25;
        if self.rng.chance((dt * rate).min(1.0)) && self.sparks.len() < 200 {
            self.sparks.push(Spark {
                x: mid + self.rng.range(-0.5, 0.5) * wide,
                y: base - tall * self.rng.range(0.1, 0.5),
                vx: self.rng.range(-0.05, 0.05) * tall,
                vy: -tall * self.rng.range(0.25, 0.55),
                life: 1.0,
                seed: self.rng.range(0.0, 50.0),
            });
        }
        self.sparks.retain_mut(|s| {
            s.vx += (noise(s.seed, t * 1.6) - 0.5) * tall * 0.7 * dt;
            s.x += s.vx * dt;
            s.y += s.vy * dt;
            s.life -= dt * 0.42;
            let blink = 0.65 + 0.35 * (t * 13.0 + s.seed * 9.0).sin();
            c.blend(s.x, s.y, mix([225.0, 60.0, 20.0], [255.0, 225.0, 130.0], s.life), s.life.max(0.0).sqrt() * blink);
            s.life > 0.0 && s.y > 0.0
        });
    }
}

impl Fire {
    fn logs(&self, c: &mut Canvas, mid: f32, base: f32, wide: f32, tall: f32) {
        let thick = (tall * 0.045).max(0.7);
        for (side, lift) in [(1.0, 0.0), (-1.0, 0.0), (0.55, 0.02), (-0.5, 0.03)] {
            let a = (mid - side * wide * 0.88, base + tall * 0.05);
            let b = (mid + side * wide * 0.42, base - tall * (0.12 + lift));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let long = dx.hypot(dy).max(0.1);
            let center = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            c.around(center, (dx.abs() / 2.0 + thick, dy.abs() / 2.0 + thick), |p, x, y| {
                let along = ((x - a.0) * dx + (y - a.1) * dy) / long;
                let off = ((x - a.0) * dy - (y - a.1) * dx) / long * dx.signum();
                if !(0.0..long).contains(&along) || off.abs() > thick {
                    return;
                }
                let k = along / long;
                // 불에 가까운 끝은 숯이 되어 속에서 빛난다.
                let coal = cloud(along * 0.5 + side * 20.0, off + self.t * 0.25, 2);
                let bark = mix([104.0, 62.0, 36.0], [40.0, 24.0, 22.0], k + off / thick * 0.3);
                *p = mix(bark, [255.0, 104.0, 26.0], smooth(0.4, 0.75, coal) * smooth(0.25, 0.8, k));
            });
        }
    }
}

fn paint_flame(c: &mut Canvas, t: f32, (mid, base): (f32, f32), wide: f32, tall: f32) {
    let center = (mid, base - tall * 0.55);
    c.around(center, (wide * 1.6, tall * 0.56), |p, x, y| {
        let (u, v) = ((x - mid) / wide, (base - y) / tall);
        if v < 0.0 {
            return;
        }
        let sway = (noise(v * 1.4 - t * 1.1, 5.0) - 0.5) * v * 0.9;
        let curl = (cloud(u * 1.8 + 30.0, v * 2.6 - t * 1.9, 2) - 0.5) * (0.25 + v) * 1.1;
        let at = u + sway + curl;
        let half = 0.86 * (1.0 - v).max(0.0).powf(0.7) * smooth(-0.14, 0.14, v) + 0.02;
        // 끝으로 갈수록 가운데도 약해져야 실처럼 가늘게 남지 않는다.
        let body = 1.0 - at.abs() / half;
        let body = if body > 0.0 { body * smooth(0.0, 0.5, 1.0 - v) } else { body - 0.3 * v };
        // 위로 갈수록 잡음이 불길을 갈라 혀 모양을 만든다.
        let tear = smooth(0.22, 0.78, cloud(u * 3.6 + 11.0, v * 3.4 - t * 2.6, 3));
        let i = body * 1.2 + 0.16 - tear * (0.30 + 0.95 * v);
        if i > 0.0 {
            *p = mix(*p, flame((i * (0.98 - v * 0.3)).min(1.0)), smooth(0.0, 0.16, i));
        }
    });
}
