//! 별 사이를 나는 우주. 가끔 속도를 올리고 행성을 스쳐 지나간다.

use std::f32::consts::TAU;

use super::Scene;
use crate::canvas::{Canvas, Rgb, Rng, cloud, hsl, mix, noise, scale, smooth};

/// 가장 가까운 거리. 여기까지 오면 새 별로 바꾼다.
const NEAR: f32 = 0.05;

struct Star {
    x: f32,
    y: f32,
    z: f32,
    color: Rgb,
}

struct Planet {
    angle: f32,
    z: f32,
    r: f32,
    colors: [Rgb; 2],
    /// 가스 행성처럼 가로줄 무늬인지
    banded: bool,
    ring: bool,
    tilt: f32,
    seed: f32,
}

pub struct Space {
    t: f32,
    rng: Rng,
    stars: Vec<Star>,
    planet: Option<Planet>,
    planet_in: f32,
    warp: f32,
    warp_in: f32,
}

impl Space {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            t: rng.range(0.0, 500.0),
            stars: Vec::new(),
            planet: None,
            planet_in: 1.5,
            warp: 0.0,
            warp_in: rng.range(18.0, 30.0),
            rng,
        }
    }

    fn star(&mut self, z: f32) -> Star {
        let color = match self.rng.below(6) {
            0 => [255.0, 205.0, 160.0],
            1 | 2 => [165.0, 195.0, 255.0],
            _ => [235.0, 238.0, 255.0],
        };
        Star { x: self.rng.range(-1.1, 1.1), y: self.rng.range(-1.1, 1.1), z, color }
    }

    fn new_planet(&mut self) -> Planet {
        let hue = self.rng.range(0.0, 360.0);
        let other = hue + self.rng.range(25.0, 70.0);
        Planet {
            angle: self.rng.range(0.0, TAU),
            z: 1.6,
            r: self.rng.range(0.055, 0.095),
            colors: [hsl(hue, 0.55, 0.62), hsl(other, 0.6, 0.36)],
            banded: self.rng.chance(0.55),
            ring: self.rng.chance(0.5),
            tilt: self.rng.range(-0.6, 0.6),
            seed: self.rng.range(0.0, 90.0),
        }
    }
}

impl Scene for Space {
    fn frame(&mut self, c: &mut Canvas, dt: f32) {
        self.t += dt;
        self.warp_in -= dt;
        if self.warp_in < -4.5 {
            self.warp_in = self.rng.range(30.0, 60.0);
        }
        let goal = if self.warp_in < 0.0 { 1.0 } else { 0.0 };
        self.warp += (goal - self.warp) * (1.0 - (-dt * 1.6).exp());

        let (w, h) = (c.w, c.h);
        let mid = (w / 2.0, h / 2.0);
        let size = w.max(h) / 2.0;
        let (sin, cos) = (self.t * 0.03).sin_cos();
        let t = self.t;

        c.wash(4, |x, y| {
            let (dx, dy) = ((x - mid.0) / size, (y - mid.1) / size);
            let (u, v) = (dx * cos - dy * sin, dx * sin + dy * cos);
            let gas = cloud(u * 1.9 + t * 0.012, v * 1.9 + 40.0, 4);
            let dust = cloud(u * 2.6 + 9.0, v * 2.6 - t * 0.01, 3);
            let tint = noise(u * 1.3 + 70.0, v * 1.3 + t * 0.02);
            let hue = if tint < 0.5 {
                mix([40.0, 90.0, 170.0], [96.0, 48.0, 168.0], tint * 2.0)
            } else {
                mix([96.0, 48.0, 168.0], [205.0, 62.0, 120.0], tint * 2.0 - 1.0)
            };
            let thick = smooth(0.42, 0.82, gas) * (1.0 - smooth(0.5, 0.8, dust) * 0.8);
            mix([4.0, 5.0, 14.0], hue, thick * 0.75)
        });

        let want = ((w * h / 14.0) as usize).clamp(40, 1500);
        self.stars.truncate(want);
        while self.stars.len() < want {
            let z = self.rng.range(NEAR, 1.0);
            let s = self.star(z);
            self.stars.push(s);
        }
        let speed = 0.09 + 0.85 * self.warp * self.warp;
        for i in 0..self.stars.len() {
            let s = &mut self.stars[i];
            s.z -= speed * dt;
            let place = |z: f32| {
                let k = size / z.max(NEAR);
                (mid.0 + (s.x * cos + s.y * sin) * k, mid.1 + (s.y * cos - s.x * sin) * k)
            };
            let head = place(s.z);
            let gone = s.z <= NEAR || (head.0 - mid.0).abs() > w || (head.1 - mid.1).abs() > h;
            if gone {
                let z = self.rng.range(0.8, 1.0);
                self.stars[i] = self.star(z);
                continue;
            }
            let bright = ((1.0 - s.z) * 1.5).clamp(0.0, 1.0) * (0.35 + 0.65 * (1.0 - s.z));
            let tail = place(s.z + speed * (0.05 + 0.10 * self.warp));
            let color = mix(s.color, [150.0, 185.0, 255.0], self.warp * 0.6);
            c.streak(tail, head, color, bright);
            if s.z < 0.22 {
                c.light(head.0 + 0.5, head.1, color, bright * 0.6);
                c.glow(head.0, head.1, 2.2, color, 0.25);
            }
        }
        if self.warp > 0.05 {
            c.glow(mid.0, mid.1, size * 0.5, [110.0, 140.0, 255.0], self.warp * 0.5);
        }

        match &mut self.planet {
            Some(p) => {
                p.z -= dt * (0.05 + 0.35 * self.warp) * (0.35 + p.z);
                let k = size / p.z.max(0.01);
                let at = (mid.0 + p.angle.cos() * 0.2 * k, mid.1 + p.angle.sin() * 0.2 * k);
                let r = p.r * k;
                let reach = r * 2.3;
                let away = (at.0 - mid.0).abs() > mid.0 + reach || (at.1 - mid.1).abs() > mid.1 + reach;
                if away || p.z < NEAR {
                    self.planet = None;
                    self.planet_in = self.rng.range(6.0, 16.0);
                } else {
                    paint_planet(c, p, at, r, t);
                }
            }
            None => {
                self.planet_in -= dt;
                if self.planet_in < 0.0 {
                    self.planet = Some(self.new_planet());
                }
            }
        }
    }
}

fn paint_planet(c: &mut Canvas, p: &Planet, at: (f32, f32), r: f32, t: f32) {
    // 멀리서 갑자기 나타나지 않게 서서히 드러낸다.
    let show = smooth(1.6, 1.25, p.z);
    let (sin, cos) = p.tilt.sin_cos();
    c.glow(at.0, at.1, r * 1.35, p.colors[0], 0.35 * show);
    let reach = if p.ring { r * 2.25 } else { r + 1.0 };
    c.around(at, (reach, reach), |px, x, y| {
        let (dx, dy) = ((x - at.0) / r, (y - at.1) / r);
        // 기울기를 되돌린 좌표에서 무늬와 고리를 그린다.
        let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let d = u.hypot(v);
        let cover = ((1.0 - d) * r + 0.5).clamp(0.0, 1.0);
        if cover > 0.0 {
            let z = (1.0 - d * d).max(0.0).sqrt();
            let turn = u.clamp(-1.0, 1.0).atan2(z.max(0.05)) + t * 0.12;
            let skin = if p.banded {
                let wave = noise(turn * 2.0 + p.seed, v * 4.0) * 0.35;
                noise(p.seed, (v + wave) * 6.0 + 50.0) * 0.8 + noise(p.seed, v * 17.0) * 0.2
            } else {
                smooth(0.4, 0.6, cloud(turn * 2.2 + p.seed, v * 2.2 + 30.0, 4))
            };
            let sun = (-dx * 0.62 - dy * 0.5 + z * 0.6).max(0.0);
            let mut color = scale(mix(p.colors[1], p.colors[0], skin), 0.05 + sun * 1.1);
            let rim = (1.0 - z).powi(3) * sun;
            for i in 0..3 {
                color[i] += (150.0 + p.colors[0][i] * 0.4) * rim * 0.7;
            }
            *px = mix(*px, color, cover * show);
        }
        let ring = u.hypot(v / 0.27);
        if p.ring && (1.3..2.2).contains(&ring) && (v > 0.0 || d > 1.0) {
            let gap = noise(ring * 14.0, p.seed);
            let edge = smooth(1.3, 1.4, ring) * smooth(2.2, 2.05, ring);
            // 행성 뒤쪽 고리에는 그림자가 진다.
            let shade = if v < 0.0 && u > 0.0 && u < 1.1 { 0.35 } else { 1.0 };
            let color = scale(mix(p.colors[0], [240.0, 225.0, 200.0], 0.6), shade);
            *px = mix(*px, color, edge * (0.2 + gap * 0.7) * show);
        }
    });
}
