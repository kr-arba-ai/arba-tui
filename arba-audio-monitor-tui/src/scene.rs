//! 소리에 따라 움직이는 장면. 한 칸을 위아래 두 픽셀로 나눠 그린다.
//! 네온 계곡과 소리 태양은 화면 왼쪽이 왼쪽 소리, 오른쪽이 오른쪽 소리다.

use std::{
    collections::VecDeque,
    f32::consts::{PI, TAU},
};

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::sound::{BANDS, Bands, Sound};

type Rgb = [f32; 3];

/// 지형과 폭포가 한 줄 나아가는 시간(초).
const STEP: f32 = 0.05;
const HISTORY: usize = 240;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Valley,
    Star,
    Fall,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Valley, Self::Star, Self::Fall];

    pub fn name(self) -> &'static str {
        match self {
            Self::Valley => "네온 계곡",
            Self::Star => "소리 태양",
            Self::Fall => "소리 폭포",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    Neon,
    Fire,
    Ocean,
}

impl Theme {
    pub fn next(self) -> Self {
        match self {
            Self::Neon => Self::Fire,
            Self::Fire => Self::Ocean,
            Self::Ocean => Self::Neon,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Neon => "네온",
            Self::Fire => "불꽃",
            Self::Ocean => "바다",
        }
    }

    /// 0은 조용한 색, 1은 가장 큰 소리의 색.
    fn ramp(self, t: f32) -> Rgb {
        let stops: [Rgb; 5] = match self {
            Self::Neon => [[52., 36., 150.], [140., 48., 220.], [255., 56., 172.], [255., 136., 96.], [255., 232., 150.]],
            Self::Fire => [[96., 22., 30.], [186., 36., 26.], [250., 98., 24.], [255., 176., 48.], [255., 244., 190.]],
            Self::Ocean => [[20., 56., 130.], [20., 110., 196.], [22., 186., 214.], [90., 236., 190.], [226., 255., 226.]],
        };
        let x = t.clamp(0.0, 1.0) * 4.0;
        let i = (x as usize).min(3);
        mix(stops[i], stops[i + 1], x - i as f32)
    }

    pub fn color(self, t: f32) -> Color {
        rgb(self.ramp(t))
    }

    fn sky(self) -> (Rgb, Rgb) {
        match self {
            Self::Neon => ([9., 7., 26.], [74., 20., 92.]),
            Self::Fire => ([14., 6., 10.], [92., 24., 16.]),
            Self::Ocean => ([4., 10., 26.], [10., 66., 96.]),
        }
    }
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn rgb(c: Rgb) -> Color {
    let [r, g, b] = c.map(|v| v.clamp(0.0, 255.0) as u8);
    Color::Rgb(r, g, b)
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<Rgb>,
}

impl Canvas {
    fn blend(&mut self, x: usize, y: usize, c: Rgb, t: f32) {
        let p = &mut self.px[y * self.w + x];
        *p = mix(*p, c, t.clamp(0.0, 1.0));
    }

    /// 실수 좌표의 점 하나를 가까운 픽셀에 찍는다.
    fn dot(&mut self, x: f32, y: f32, c: Rgb, t: f32) {
        if x >= 0.0 && y >= 0.0 && x < self.w as f32 && y < self.h as f32 {
            self.blend(x as usize, y as usize, c, t);
        }
    }
}

pub struct Scene {
    history: VecDeque<[Bands; 2]>,
    /// 다음 줄까지 지난 시간.
    phase: f32,
    time: f32,
    /// 소리가 클수록 빨리 흐르는 시간.
    travel: f32,
    /// 박자마다 퍼지는 고리의 나이.
    rings: Vec<f32>,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            history: VecDeque::from(vec![[[0.0; BANDS]; 2]; HISTORY]),
            phase: 0.0,
            time: 0.0,
            travel: 0.0,
            rings: Vec::new(),
        }
    }

    pub fn update(&mut self, sound: &Sound, dt: f32) {
        self.time += dt;
        self.travel += dt * (0.05 + 0.3 * sound.bass + 0.3 * sound.beat);
        self.phase += dt;
        while self.phase >= STEP {
            self.phase -= STEP;
            self.history.pop_back();
            self.history.push_front(sound.scene);
        }
        for age in &mut self.rings {
            *age += dt;
        }
        self.rings.retain(|&age| age < 1.6);
        if sound.struck {
            self.rings.push(0.0);
        }
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, sound: &Sound, kind: Kind, theme: Theme) {
        if area.is_empty() {
            return;
        }
        let (w, h) = (area.width as usize, area.height as usize * 2);
        let mut c = Canvas { w, h, px: vec![[0.0; 3]; w * h] };
        match kind {
            Kind::Valley => self.valley(&mut c, sound, theme),
            Kind::Star => self.star(&mut c, sound, theme),
            Kind::Fall => self.fall(&mut c, theme),
        }
        for row in 0..area.height {
            for col in 0..area.width {
                let i = row as usize * 2 * w + col as usize;
                buf[(area.x + col, area.y + row)]
                    .set_char('▀')
                    .set_fg(rgb(c.px[i]))
                    .set_bg(rgb(c.px[i + w]));
            }
        }
    }

    /// 해가 지는 지평선으로 스펙트럼 산맥이 흘러간다. 바깥이 저음, 가운데가 고음.
    fn valley(&self, c: &mut Canvas, sound: &Sound, theme: Theme) {
        let (w, h) = (c.w as f32, c.h as f32);
        let horizon = h * 0.52;
        let (top, low) = theme.sky();
        let (sx, sy) = (w / 2.0, horizon - h * 0.12);
        let radius = h * 0.30 * (1.0 + 0.10 * sound.beat);
        for y in 0..c.h {
            let fy = y as f32 + 0.5;
            let sky = mix(top, low, (fy / horizon).min(1.0).powi(2));
            for x in 0..c.w {
                let fx = x as f32 + 0.5;
                let d = (fx - sx).hypot(fy - sy);
                let glow = (-(d - radius).max(0.0) / (h * 0.16)).exp() * (0.25 + 0.35 * sound.bass);
                c.px[y * c.w + x] = mix(sky, theme.ramp(0.5), glow);
                // 아래로 갈수록 넓어지는 가로 틈이 해를 자른다.
                let down = (fy - sy) / radius;
                let cut = down > 0.0 && (down * 5.0 + self.time * 0.25).fract() < 0.15 + 0.4 * down;
                if !cut {
                    let color = theme.ramp(0.95 - 0.28 * (down + 1.0));
                    c.blend(x, y, color, radius - d + 0.5);
                }
            }
        }
        for i in 0..(c.w * c.h / 90) {
            let (x, y) = (hash(i, 1) * w, hash(i, 2) * horizon * 0.8);
            if (x - sx).hypot(y - sy) > radius * 1.15 {
                let twinkle = 0.5 + 0.5 * (self.time * (1.0 + 3.0 * hash(i, 3)) + hash(i, 4) * TAU).sin();
                c.dot(x, y, [225., 230., 255.], 0.12 + 0.35 * twinkle + 0.5 * sound.treble);
            }
        }

        let ground = h - horizon;
        let lines = ((ground * 0.85) as usize).clamp(8, 36);
        let scroll = self.phase / STEP;
        const FAR: f32 = 4.0;
        for i in (0..lines).rev() {
            let t = (i as f32 + scroll) / lines as f32;
            // 1은 맨 앞, 0은 지평선.
            let near = (1.0 / (1.0 + t * (FAR - 1.0)) - 1.0 / FAR) / (1.0 - 1.0 / FAR);
            let base = horizon + 1.0 + ground * near;
            let half = w * (0.34 + 0.17 * near);
            let tall = h * (0.16 + 0.30 * near);
            let row = &self.history[i];
            let mut before: Option<f32> = None;
            for x in 0..c.w {
                let dx = x as f32 + 0.5 - w / 2.0;
                let side = usize::from(dx > 0.0);
                let v = at(&row[side], 1.0 - dx.abs() / half);
                let y = base - v.powf(1.4) * tall;
                // 앞 산이 뒤 산을 가린다.
                let shade = mix(mix(top, low, 0.4 * (1.0 - near)), theme.ramp(v * 0.8), 0.10 + 0.30 * v);
                for py in (y.max(0.0) as usize)..c.h.min((base + 2.0) as usize) {
                    c.blend(x, py, shade, py as f32 + 1.0 - y);
                }
                let line = mix(low, theme.ramp(0.15 + 0.85 * v), 0.35 + 0.65 * near.max(v));
                let from = before.map_or(y, |b| if b < y { (b + 1.0).min(y) } else { y });
                let to = before.map_or(y, |b| if b > y { (b - 1.0).max(y) } else { y }) + 1.0;
                for py in from.max(0.0) as usize..c.h.min(to.ceil().max(0.0) as usize) {
                    let cover = (py as f32 + 1.0).min(to) - (py as f32).max(from);
                    c.blend(x, py, line, cover);
                }
                before = Some(y);
            }
        }
    }

    /// 가운데 별에서 소리가 뻗는다. 아래가 저음, 위가 고음. 박자마다 고리가 퍼진다.
    fn star(&self, c: &mut Canvas, sound: &Sound, theme: Theme) {
        let (w, h) = (c.w as f32, c.h as f32);
        let (cx, cy) = (w / 2.0, h / 2.0);
        let reach = h.min(w) / 2.0;
        let core = reach * (0.26 + 0.08 * sound.beat);
        let far = cx.hypot(cy);
        let (top, low) = theme.sky();
        // 작은 화면에서는 살을 줄여 틈이 보이게 한다.
        let rays = (reach * 0.9).round().clamp(12.0, 48.0);
        for y in 0..c.h {
            for x in 0..c.w {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d = dx.hypot(dy);
                let mut p = mix(low, top, (d / far * 1.6).min(1.0));
                for &age in &self.rings {
                    let front = core + age * far * 0.75;
                    let wave = (-((d - front) / 1.6).powi(2)).exp() * (1.0 - age / 1.6).powi(2);
                    p = mix(p, theme.ramp(0.45), wave * 0.8);
                }
                c.px[y * c.w + x] = p;
            }
        }
        for i in 0..(c.w * c.h / 70) {
            // 별이 가운데에서 바깥으로 날아간다.
            let depth = (hash(i, 5) + self.travel * (0.3 + 0.7 * hash(i, 6))).fract();
            let (sin, cos) = (hash(i, 7) * TAU).sin_cos();
            let d = core + depth * depth * far;
            c.dot(cx + cos * d, cy + sin * d, [215., 225., 255.], depth * 0.8);
        }
        for y in 0..c.h {
            for x in 0..c.w {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let d = dx.hypot(dy);
                let turn = dx.abs().atan2(dy) / PI; // 아래 0, 위 1
                let ray = (turn * rays).min(rays - 0.01);
                let v = at(&sound.scene[usize::from(dx > 0.0)], (ray.floor() + 0.5) / rays);
                let length = (reach - core - 1.0) * (0.03 + 0.97 * v);
                let out = d - core;
                if out > 0.0 {
                    // 살 사이 틈은 간격이 픽셀보다 넓을 때만 보인다.
                    let width = d * PI / rays;
                    let edge = ((0.5 - (ray.fract() - 0.5).abs()) * width).min(1.0);
                    let gap = if width > 1.6 { 0.2 + 0.8 * edge } else { 1.0 };
                    let color = theme.ramp(0.2 + 0.8 * out / (reach - core));
                    c.blend(x, y, color, (length - out + 0.5).clamp(0.0, 1.0) * gap);
                }
                let heart = mix(theme.ramp(1.0), theme.ramp(0.55), (d / core).powi(2));
                c.blend(x, y, heart, core - d + 0.5);
            }
        }
    }

    /// 스펙트로그램. 왼쪽이 저음이고, 새 소리가 위에서 나와 아래로 흐른다.
    fn fall(&self, c: &mut Canvas, theme: Theme) {
        let (dark, _) = theme.sky();
        for y in 0..c.h {
            let row = &self.history[y.min(HISTORY - 1)];
            let fade = 1.0 - 0.45 * y as f32 / c.h as f32;
            for x in 0..c.w {
                let u = (x as f32 + 0.5) / c.w as f32;
                let v = at(&row[0], u).max(at(&row[1], u));
                c.px[y * c.w + x] = mix(dark, theme.ramp(v), (v * 1.5).min(1.0) * fade);
            }
        }
    }
}

/// 띠 전체를 0에서 1로 본 위치의 값. 밖이면 0.
fn at(bands: &Bands, u: f32) -> f32 {
    if !(0.0..=1.0).contains(&u) {
        return 0.0;
    }
    let x = (u * BANDS as f32 - 0.5).clamp(0.0, (BANDS - 1) as f32);
    let i = (x as usize).min(BANDS - 2);
    bands[i] + (bands[i + 1] - bands[i]) * (x - i as f32)
}

/// 0 이상 1 미만의 고정된 난수.
fn hash(i: usize, salt: u64) -> f32 {
    let mut x = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    x = (x ^ (x >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    x ^= x >> 32;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sound::tests::after;

    #[test]
    fn band_lookup() {
        let b: Bands = std::array::from_fn(|i| i as f32);
        assert_eq!(at(&b, 0.0), 0.0);
        assert_eq!(at(&b, 1.0), 63.0);
        assert_eq!(at(&b, 0.5), 31.5);
        assert_eq!(at(&b, 1.01), 0.0);
    }

    #[test]
    fn hash_stays_in_range() {
        assert!((0..10_000).all(|i| (0.0..1.0).contains(&hash(i, 3))));
    }

    #[test]
    fn scenes_react_to_sound() {
        let (mut loud, still) = (Scene::new(), Scene::new());
        let sound = after(3.0, |s, dt| loud.update(s, dt));
        let quiet = Sound::new();
        let area = Rect::new(0, 0, 80, 20);
        for kind in Kind::ALL {
            let (mut a, mut b) = (Buffer::empty(area), Buffer::empty(area));
            loud.render(area, &mut a, &sound, kind, Theme::Neon);
            still.render(area, &mut b, &quiet, kind, Theme::Neon);
            let changed = a.content().iter().zip(b.content()).filter(|(a, b)| a != b).count();
            assert!(changed > 400, "{kind:?}: {changed}");
        }
    }
}
