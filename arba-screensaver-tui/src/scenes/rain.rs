//! 비 오는 밤 도시. 건물과 네온이 젖은 길에 비치고 가끔 번개가 친다.

use super::Scene;
use crate::canvas::{Canvas, Rgb, Rng, cloud, hash, mix, scale, smooth};

struct Drop {
    x: f32,
    y: f32,
    /// 0은 멀리, 1은 눈앞
    near: f32,
    land: f32,
}

struct Ripple {
    x: f32,
    y: f32,
    age: f32,
    near: f32,
}

/// 시작, 끝, 세기
type Bolt = ((f32, f32), (f32, f32), f32);

struct Window {
    at: (usize, usize),
    size: (usize, usize),
    color: Rgb,
    on: bool,
}

struct Neon {
    x: f32,
    top: f32,
    bottom: f32,
    color: Rgb,
    broken: bool,
}

pub struct Rain {
    t: f32,
    rng: Rng,
    size: (usize, usize),
    /// 하늘과 건물 벽. 창 크기가 바뀔 때만 다시 그린다.
    city: Vec<Rgb>,
    sky: Vec<bool>,
    windows: Vec<Window>,
    neons: Vec<Neon>,
    beacon: (f32, f32),
    drops: Vec<Drop>,
    ripples: Vec<Ripple>,
    flash: f32,
    bolt: Vec<Bolt>,
    bolt_in: f32,
}

impl Rain {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            t: rng.range(0.0, 100.0),
            size: (0, 0),
            city: Vec::new(),
            sky: Vec::new(),
            windows: Vec::new(),
            neons: Vec::new(),
            beacon: (0.0, 0.0),
            drops: Vec::new(),
            ripples: Vec::new(),
            flash: 0.0,
            bolt: Vec::new(),
            bolt_in: rng.range(5.0, 9.0),
            rng,
        }
    }

    fn build(&mut self, c: &mut Canvas, horizon: f32) {
        self.size = (c.cols, c.rows);
        self.drops.clear();
        self.ripples.clear();
        self.bolt.clear();
        self.windows.clear();
        self.neons.clear();
        let shift = self.rng.range(0.0, 99.0);
        c.fill(|x, y| {
            let up = (y / horizon).clamp(0.0, 1.0);
            let gloom = cloud(x * 0.035 + shift, y * 0.09, 4);
            let base = mix([10.0, 13.0, 30.0], [62.0, 44.0, 84.0], up * up);
            scale(base, 0.55 + gloom * 0.9)
        });
        self.sky = vec![true; c.px.len()];
        self.beacon = (0.0, horizon);
        let floor = horizon as usize;
        for layer in 0..3 {
            let near = layer as f32 / 2.0;
            let wall = [[38.0, 34.0, 66.0], [23.0, 23.0, 46.0], [11.0, 12.0, 25.0]][layer];
            let mut x = -self.rng.range(0.0, 6.0);
            while x < c.w {
                let wide = self.rng.range(6.0, 13.0) * (0.75 + near * 0.5);
                let tall = horizon * self.rng.range(0.28, 0.80) * (1.0 - near * 0.38);
                let top = horizon - tall;
                let (left, right) = ((x.max(0.0) * 2.0) as usize, ((x + wide) * 2.0) as usize);
                let right = right.min(c.cols);
                for py in top as usize..floor {
                    for px in left..right {
                        let up = (horizon - py as f32) / horizon;
                        // 아래로 갈수록 거리 불빛이 안개에 번진다.
                        let haze = (1.0 - up * 1.8).max(0.0) * (1.0 - near) * 0.5;
                        c.px[py * c.cols + px] = mix(wall, [92.0, 60.0, 100.0], haze);
                        self.sky[py * c.cols + px] = false;
                    }
                }
                // 이 건물이 가리는 창과 간판은 없앤다.
                self.windows.retain(|n| {
                    !((left..right).contains(&(n.at.0 + n.size.0 - 1)) || (left..right).contains(&n.at.0))
                        || (n.at.1 as f32) < top - 1.0
                });
                self.neons.retain(|n| n.x < x - 1.0 || n.x > x + wide || n.bottom < top);
                if top < self.beacon.1 {
                    self.beacon = (x + wide / 2.0, top);
                }
                let lit = self.rng.range(0.15, 0.5);
                let (gap, size) = if layer == 0 { ((3, 3), (1, 1)) } else { ((4, 3), (2, 1)) };
                for py in (top as usize + 2..floor.saturating_sub(2)).step_by(gap.1) {
                    for px in (left + 2..right.saturating_sub(size.0 + 1)).step_by(gap.0) {
                        let color = match self.rng.below(8) {
                            0 => [150.0, 205.0, 255.0],
                            1 => [255.0, 160.0, 120.0],
                            _ => [255.0, 208.0, 128.0],
                        };
                        let on = self.rng.chance(lit);
                        let color = scale(color, 0.45 + near * 0.3);
                        self.windows.push(Window { at: (px, py), size, color, on });
                    }
                }
                if layer > 0 && tall > 12.0 && wide > 6.0 && self.rng.chance(0.5) {
                    let colors = [
                        [255.0, 60.0, 150.0],
                        [60.0, 225.0, 255.0],
                        [255.0, 170.0, 40.0],
                        [130.0, 255.0, 140.0],
                        [175.0, 95.0, 255.0],
                    ];
                    let from = top + 3.0 + self.rng.range(0.0, tall * 0.25);
                    self.neons.push(Neon {
                        x: x + if self.rng.chance(0.5) { 1.5 } else { wide - 1.5 },
                        top: from,
                        bottom: (from + tall * self.rng.range(0.3, 0.5)).min(horizon - 3.0),
                        color: colors[self.rng.below(colors.len())],
                        broken: self.rng.chance(0.25),
                    });
                }
                x += wide + self.rng.range(-0.5, 2.5) * (1.0 + near * 2.0);
            }
        }
        self.city.clone_from(&c.px);
    }

    fn strike(&mut self, w: f32, horizon: f32) {
        self.flash = 1.0;
        self.bolt.clear();
        let mut at = (self.rng.range(0.1, 0.9) * w, 0.0);
        let stride = (horizon / 11.0).max(1.0);
        while at.1 < horizon * 0.9 {
            let to = (at.0 + self.rng.range(-1.0, 1.0) * stride, at.1 + self.rng.range(0.6, 1.2) * stride);
            self.bolt.push((at, to, 1.0));
            if self.rng.chance(0.35) {
                // 옆으로 갈라지는 가지
                let side = if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                let mut from = to;
                for _ in 0..3 {
                    let next = (
                        from.0 + side * self.rng.range(0.4, 1.3) * stride,
                        from.1 + self.rng.range(0.3, 0.9) * stride,
                    );
                    self.bolt.push((from, next, 0.45));
                    from = next;
                }
            }
            at = to;
        }
    }
}

impl Scene for Rain {
    fn frame(&mut self, c: &mut Canvas, dt: f32) {
        self.t += dt;
        let t = self.t;
        let horizon = (c.h * 0.74).floor().max(1.0);
        if self.size != (c.cols, c.rows) {
            self.build(c, horizon);
        }
        self.bolt_in -= dt;
        if self.bolt_in < 0.0 {
            self.bolt_in = self.rng.range(9.0, 24.0);
            self.strike(c.w, horizon);
        }
        self.flash = (self.flash - dt * 1.5).max(0.0);
        // 번개는 한 번 밝고 끝나지 않고 깜빡인다.
        let flash = self.flash * if (self.flash * 9.0) as i32 % 3 == 1 { 0.35 } else { 1.0 };

        c.px.copy_from_slice(&self.city);
        if flash > 0.0 {
            for (p, sky) in c.px.iter_mut().zip(&self.sky) {
                let k = if *sky { 0.55 } else { 0.12 };
                *p = mix(*p, [165.0, 175.0, 235.0], flash * k);
            }
            for &(a, b, power) in &self.bolt {
                let steps = ((b.1 - a.1).abs().max((b.0 - a.0).abs() * 2.0)).ceil().max(1.0);
                for i in 0..=steps as usize {
                    let k = i as f32 / steps;
                    let (x, y) = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
                    if c.index(x, y).is_some_and(|i| self.sky[i]) {
                        c.blend(x, y, [250.0, 250.0, 255.0], flash * power * 1.6);
                    }
                }
            }
        }
        if !self.windows.is_empty() && self.rng.chance(dt * 1.5) {
            let i = self.rng.below(self.windows.len());
            self.windows[i].on ^= true;
        }
        for n in self.windows.iter().filter(|n| n.on) {
            for y in n.at.1..n.at.1 + n.size.1 {
                c.px[y * c.cols + n.at.0..][..n.size.0].fill(n.color);
            }
        }
        for (i, n) in self.neons.iter().enumerate() {
            let beat = hash((t * 14.0) as i32, i as i32) % 10;
            let on = if n.broken && beat < 4 { 0.25 } else { 1.0 };
            let middle = (n.top + n.bottom) / 2.0;
            c.glow(n.x, middle, (n.bottom - n.top) * 0.9 + 3.0, n.color, 0.28 * on);
            let mut y = n.top;
            while y < n.bottom {
                // 글자처럼 보이게 칸마다 모양을 달리한다.
                let shape = hash(i as i32, (y - n.top) as i32);
                for k in 0..3 {
                    if shape >> k & 1 == 1 || (y - n.top) as i32 % 4 == 0 {
                        let x = n.x - 0.5 + k as f32 * 0.5;
                        c.blend(x, y, mix(n.color, [255.0; 3], 0.25), 0.95 * on);
                    }
                }
                y += 1.0;
            }
        }
        let blink = smooth(0.5, 1.0, (t * 2.4).sin());
        c.glow(self.beacon.0, self.beacon.1 - 1.0, 3.0, [255.0, 40.0, 40.0], blink);

        // 젖은 길. 위쪽 그림을 뒤집어 흔들리게 비춘다.
        let (cols, rows, edge) = (c.cols, c.rows, horizon as usize);
        let deep = (rows - edge).max(1) as f32;
        for y in edge..rows {
            let down = (y - edge) as f32;
            let from = (horizon - 1.0 - down * (horizon / deep).min(2.4)).max(0.0) as usize;
            let sway = 0.4 + down * 0.10;
            let wave = (down * 1.9 - t * 2.3).sin() + (down * 0.8 + t * 1.4).sin();
            for x in 0..cols {
                let bend = wave * sway + (x as f32 * 0.21 + down + t * 1.7).sin() * sway * 0.5;
                let sx = (x as f32 + bend).clamp(0.0, cols as f32 - 1.0) as usize;
                let seen = c.px[from * cols + sx];
                let fade = 0.62 - 0.30 * down / deep;
                c.px[y * cols + x] = mix([9.0, 11.0, 22.0], seen, fade);
            }
        }

        for r in &mut self.ripples {
            r.age += dt * 1.8;
        }
        self.ripples.retain(|r| r.age < 1.0);
        for r in &self.ripples {
            let wide = (0.8 + r.near * 4.0) * r.age + 0.4;
            let high = wide * 0.42;
            let power = (1.0 - r.age) * (0.16 + 0.26 * r.near);
            c.around((r.x, r.y), (wide + 0.5, high + 0.5), |p, x, y| {
                let d = ((x - r.x) / wide).hypot((y - r.y) / high);
                if (0.7..1.25).contains(&d) && y >= horizon {
                    *p = mix(*p, [175.0, 200.0, 240.0], power);
                }
            });
        }

        let want = ((c.w * c.h / 26.0) as usize).clamp(12, 900);
        self.drops.truncate(want);
        while self.drops.len() < want {
            let y = self.rng.range(0.0, c.h);
            let d = new_drop(&mut self.rng, c, horizon, y);
            self.drops.push(d);
        }
        let wind = 0.10 + 0.10 * (t * 0.13).sin();
        for i in 0..self.drops.len() {
            let d = &mut self.drops[i];
            let fall = (48.0 + 75.0 * d.near) * dt;
            d.y += fall;
            d.x += fall * wind;
            if d.y > d.land {
                if d.near > 0.1 && self.rng.chance(0.45) && self.ripples.len() < 160 {
                    self.ripples.push(Ripple { x: d.x, y: d.land, age: 0.0, near: d.near });
                }
                let y = -self.rng.range(0.0, 10.0);
                self.drops[i] = new_drop(&mut self.rng, c, horizon, y);
                continue;
            }
            let long = 1.5 + 5.0 * d.near;
            let power = 0.10 + 0.30 * d.near * d.near + flash * 0.2;
            c.streak((d.x - long * wind, d.y - long), (d.x, d.y), [150.0, 180.0, 225.0], power);
        }
    }
}

fn new_drop(rng: &mut Rng, c: &Canvas, horizon: f32, y: f32) -> Drop {
    let near = rng.unit();
    let x = rng.range(-c.h * 0.25, c.w);
    Drop { x, y, near, land: horizon + near * (c.h - horizon) * 0.98 }
}
