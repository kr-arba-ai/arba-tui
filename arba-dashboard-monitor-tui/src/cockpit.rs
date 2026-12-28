//! 조종석 앞 유리: 별, 지구, 창틀. 글자는 `ui`가 그 위에 쓴다.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::globe::{self, Globe, Place, fit_quadrants};

pub type Rgb = [f32; 3];

const SPACE: Rgb = [5.0, 8.0, 18.0];
const STARS: usize = 260;
/// 지구가 한 바퀴 도는 시간(초)
const TURN: f32 = 90.0;
const TILT: f32 = 22.0;

/// 셀마다 가로 2, 세로 2로 나눈 점.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    dots: Vec<Rgb>,
}

impl Canvas {
    fn new(area: Rect) -> Self {
        let (width, height) = (area.width as usize * 2, area.height as usize * 2);
        Self { width, height, dots: vec![SPACE; width * height] }
    }

    pub fn change(&mut self, x: usize, y: usize, f: impl FnOnce(Rgb) -> Rgb) {
        if x < self.width && y < self.height {
            let dot = &mut self.dots[y * self.width + x];
            *dot = f(*dot);
        }
    }

    fn blend(&mut self, x: f32, y: f32, color: Rgb, alpha: f32) {
        if x >= 0.0 && y >= 0.0 {
            self.change(x as usize, y as usize, |old| mix(old, color, alpha.clamp(0.0, 1.0)));
        }
    }

    fn show(&self, area: Rect, buf: &mut Buffer) {
        for cy in 0..area.height as usize {
            for cx in 0..area.width as usize {
                let at = |dx, dy| self.dots[(cy * 2 + dy) * self.width + cx * 2 + dx];
                let (glyph, fg, bg) = fit_quadrants([at(0, 0), at(1, 0), at(0, 1), at(1, 1)]);
                let color = |c: [u8; 3]| Color::Rgb(c[0], c[1], c[2]);
                buf[(area.x + cx as u16, area.y + cy as u16)]
                    .set_char(glyph)
                    .set_fg(color(fg))
                    .set_bg(color(bg));
            }
        }
    }
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

struct Star {
    x: f32,
    y: f32,
    z: f32,
    seed: u32,
}

/// 지구 위에 찍을 지진
pub struct Mark {
    pub lat: f32,
    pub lon: f32,
    pub mag: f32,
}

pub struct Cockpit {
    globe: Globe,
    stars: Vec<Star>,
    lon: f32,
    clock: f32,
    speed: f32,
}

impl Cockpit {
    pub fn new() -> Self {
        let mut stars: Vec<Star> =
            (0..STARS as u32).map(|seed| Star { x: 0.0, y: 0.0, z: 0.0, seed }).collect();
        for s in &mut stars {
            s.respawn();
            s.z = 0.05 + 0.95 * unit(s.seed ^ 0x5bd1);
        }
        Self { globe: Globe::new(), stars, lon: 127.0, clock: 0.0, speed: 0.0 }
    }

    /// `load`는 0에서 1. PC가 바쁠수록 빨리 난다.
    pub fn advance(&mut self, secs: f32, load: f32) {
        self.clock += secs;
        self.lon = (self.lon - 360.0 / TURN * secs).rem_euclid(360.0);
        let want = 0.03 + 0.55 * load.clamp(0.0, 1.0).powf(1.4);
        self.speed += (want - self.speed) * (secs * 1.5).min(1.0);
        for s in &mut self.stars {
            s.z -= self.speed * secs;
            if s.z < 0.04 {
                s.respawn();
            }
        }
    }

    /// `glow`는 상태 색. 창틀의 불빛에 쓴다.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, marks: &[Mark], glow: Rgb) {
        if area.is_empty() {
            return;
        }
        let mut c = Canvas::new(area);
        let (w, h) = (c.width as f32, c.height as f32);
        let place = Place { x: w / 2.0, y: h * 0.52, radius: (h * 0.42).min(w * 0.11), tilt: TILT };
        self.stars(&mut c, place);
        self.globe.draw(&mut c, place, self.lon);
        for m in marks {
            if let Some((x, y)) = globe::locate(place, self.lon, m.lat, m.lon) {
                self.mark(&mut c, x, y, m.mag);
            }
        }
        frame(&mut c, glow);
        c.show(area, buf);
    }

    fn stars(&self, c: &mut Canvas, place: Place) {
        let reach = c.width as f32 * 0.5;
        for s in &self.stars {
            let near = 1.0 - s.z;
            let bright = (near * 1.3).min(1.0) * (0.55 + 0.45 * unit(s.seed ^ 77));
            let color = if s.seed.is_multiple_of(5) { [255.0, 214.0, 170.0] } else { [190.0, 215.0, 255.0] };
            // 빠를수록 꼬리가 길다.
            let tail = s.z + self.speed * 0.09;
            for i in 0..8 {
                let t = i as f32 / 7.0;
                let z = s.z + (tail - s.z) * t;
                let (x, y) = (place.x + s.x / z * reach * 0.25, place.y + s.y / z * reach * 0.125);
                c.blend(x, y, color, bright * (1.0 - t * 0.85));
            }
        }
    }

    /// 지진은 규모만큼 큰 고리로 퍼진다.
    fn mark(&self, c: &mut Canvas, x: f32, y: f32, mag: f32) {
        let color = if mag >= 6.0 { [255.0, 80.0, 80.0] } else { [255.0, 190.0, 80.0] };
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0)] {
            c.blend(x + dx, y + dy, color, 0.95);
        }
        let phase = (self.clock * 0.6 + x * 0.13).fract();
        let r = phase * (mag - 3.0).clamp(0.8, 4.0);
        for i in 0..24 {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            c.blend(x + a.cos() * r * 2.0, y + a.sin() * r, color, (1.0 - phase) * 0.6);
        }
    }
}

impl Star {
    fn respawn(&mut self) {
        self.seed = hash(self.seed);
        self.x = unit(self.seed ^ 1) * 2.0 - 1.0;
        self.y = unit(self.seed ^ 2) * 2.0 - 1.0;
        self.z = 1.0;
    }
}

fn hash(mut v: u32) -> u32 {
    v = v.wrapping_add(0x9e37_79b9);
    v = (v ^ (v >> 16)).wrapping_mul(0x85eb_ca6b);
    v = (v ^ (v >> 13)).wrapping_mul(0xc2b2_ae35);
    v ^ (v >> 16)
}

fn unit(v: u32) -> f32 {
    hash(v) as f32 / u32::MAX as f32
}

/// 창 기둥의 가운데 x. 위로 갈수록 안쪽으로 기운다. 0에서 1.
fn pillar(y: f32) -> f32 {
    0.335 - 0.05 * y
}

/// 옆 유리에서 글자를 쓸 수 있는 폭(셀).
pub fn side(width: u16) -> u16 {
    (f32::from(width) * pillar(1.0)) as u16 - 4
}

fn frame(c: &mut Canvas, glow: Rgb) {
    const METAL: Rgb = [38.0, 46.0, 62.0];
    let (w, h) = (c.width as f32, c.height as f32);
    for py in 0..c.height {
        for px in 0..c.width {
            let (x, y) = ((px as f32 + 0.5) / w, (py as f32 + 0.5) / h);
            let half = (x - 0.5).abs();
            // 유리 가장자리까지의 거리. 음수면 틀 안쪽이다. 단위는 점의 세로 크기.
            let roof = py as f32 + 0.5 - 2.0;
            let floor = h - 1.0 - 2.0 * (half * 2.0).powi(4) - (py as f32 + 0.5);
            let wall = (0.5 - half) * w * 0.5 - 1.0;
            let corner = wall + roof - 3.0;
            let post = (x - if x < 0.5 { pillar(y) } else { 1.0 - pillar(y) }).abs() * w * 0.5 - 1.0;
            let edge = roof.min(floor).min(wall).min(corner).min(post);
            if edge < 0.0 {
                let light = 0.75 + 0.5 * (1.0 - y) + if post < 0.0 { 0.15 } else { 0.0 };
                let metal = METAL.map(|v| v * light);
                // 유리와 만나는 선에 상태 색 불빛이 흐른다.
                let line = (1.0 - (edge + 0.5).abs() * 1.6).max(0.0) * 0.55;
                c.change(px, py, |_| mix(metal, glow, line));
            } else if edge < 3.0 {
                c.change(px, py, |old| mix(old, glow, (1.0 - edge / 3.0) * 0.12));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_at_any_size_and_moves() {
        let mut cockpit = Cockpit::new();
        let marks = [Mark { lat: 36.0, lon: 127.0, mag: 6.5 }];
        for (w, h) in [(1, 1), (30, 3), (80, 8), (150, 20), (300, 60)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            cockpit.render(area, &mut buf, &marks, [90.0, 220.0, 200.0]);
        }
        let area = Rect::new(0, 0, 100, 16);
        let (mut a, mut b) = (Buffer::empty(area), Buffer::empty(area));
        cockpit.render(area, &mut a, &marks, [0.0; 3]);
        for _ in 0..60 {
            cockpit.advance(0.05, 1.0);
        }
        cockpit.render(area, &mut b, &marks, [0.0; 3]);
        assert_ne!(a, b);
    }
}
