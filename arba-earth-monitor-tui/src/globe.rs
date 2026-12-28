//! 회전하는 지구본. 구의 기하는 크기나 기울기가 바뀔 때만 계산하고, 매 프레임에는
//! 경도만 밀어 색을 읽는다. 지진파와 바람처럼 움직이는 빛은 사분면 해상도의 덧그림에 그린다.

use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Color,
};

use crate::sky::Grid;

const TEX_W: usize = 1440;
const TEX_H: usize = 720;
/// 1비트 육지 마스크(정거원통도법, 왼쪽 위가 경도 -180, 위도 90).
static LAND: &[u8; TEX_W * TEX_H / 8] = include_bytes!("../assets/land-1440x720.bin");
/// 날씨 덧칠은 가로세로 절반 크기
const OVER_W: usize = TEX_W / 2;
const OVER_H: usize = TEX_H / 2;

/// 셀 하나를 나누는 표본 수
const SX: usize = 4;
const SY: usize = 4;

pub const BACKGROUND: Rgb = [8, 13, 20];

pub type Rgb = [u8; 3];
pub type V3 = [f32; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    Clouds,
    Temperature,
    Wind,
}

impl Layer {
    pub fn next(self) -> Self {
        match self {
            Self::Clouds => Self::Temperature,
            Self::Temperature => Self::Wind,
            Self::Wind => Self::Clouds,
        }
    }
}

#[derive(Clone, Copy)]
enum Sample {
    Sphere {
        row: u16,
        /// 화면 중심 경도를 뺀 텍스처 열
        col: f32,
        normal: V3,
        rim: f32,
    },
    /// 가장자리 방향과 거리에 따른 대기 빛의 세기, 별의 밝기
    Sky { dir: [f32; 2], glow: f32, star: f32 },
}

/// 화면 가운데의 경도와 위도(도), 그릴 자리
#[derive(Clone, Copy)]
pub struct View {
    area: Rect,
    lon: f32,
    sin_t: f32,
    cos_t: f32,
    /// 셀 높이를 1로 본 반지름
    radius: f32,
}

impl View {
    pub fn new(area: Rect, lon: f64, tilt: f32) -> Self {
        let (sin_t, cos_t) = tilt.to_radians().sin_cos();
        Self { area, lon: lon as f32, sin_t, cos_t, radius: radius(area.width, area.height) }
    }

    /// 지구 좌표의 단위벡터를 시점 좌표(오른쪽, 위, 보는 이 쪽)로 돌린다.
    fn turn(&self, p: V3) -> V3 {
        let (s, c) = self.lon.to_radians().sin_cos();
        let right = p[0] * c - p[2] * s;
        let toward = p[0] * s + p[2] * c;
        [right, p[1] * self.cos_t - toward * self.sin_t, p[1] * self.sin_t + toward * self.cos_t]
    }

    /// 사분면 좌표. 뒤쪽이면 None
    fn quad(&self, p: V3) -> Option<(usize, usize)> {
        let v = self.turn(p);
        if v[2] < 0.03 {
            return None;
        }
        let x = (f32::from(self.area.width) / 2.0 + v[0] * self.radius * 2.0) * 2.0;
        let y = (f32::from(self.area.height) / 2.0 - v[1] * self.radius) * 2.0;
        (x >= 0.0 && y >= 0.0).then_some((x as usize, y as usize))
    }

    /// 지점이 놓이는 셀. 가장자리 너머는 None
    pub fn cell(&self, lat: f32, lon: f32) -> Option<Position> {
        let (x, y) = self.quad(unit(lat, lon))?;
        let p = Position::new(self.area.x + x as u16 / 2, self.area.y + y as u16 / 2);
        self.area.contains(p).then_some(p)
    }
}

fn radius(w: u16, h: u16) -> f32 {
    (f32::from(w) / 2.0).min(f32::from(h)) / 2.0 * 0.94
}

/// 경도 0, 위도 0 이 [0, 0, 1], 동쪽이 +x, 북극이 +y
pub fn unit(lat: f32, lon: f32) -> V3 {
    let (slat, clat) = lat.to_radians().sin_cos();
    let (slon, clon) = lon.to_radians().sin_cos();
    [clat * slon, slat, clat * clon]
}

/// 움직이는 빛을 모아 두는 사분면 해상도의 판. 값은 색과 불투명도다.
pub struct Light<'a> {
    view: View,
    width: usize,
    quads: &'a mut Vec<([f32; 3], f32)>,
}

impl Light<'_> {
    pub fn dot(&mut self, at: V3, color: Rgb, alpha: f32) {
        if let Some((x, y)) = self.view.quad(at)
            && x < self.width
            && let Some(q) = self.quads.get_mut(y * self.width + x)
            && alpha > q.1
        {
            *q = (color.map(f32::from), alpha.min(1.0));
        }
    }

    /// 중심에서 각거리 `size`(도)인 원. `from`~`to`(바퀴 수)만 그릴 수 있다.
    pub fn arc(&mut self, lat: f32, lon: f32, size: f32, range: (f32, f32), color: Rgb, alpha: f32) {
        // 한 사분면이 비지 않을 만큼 촘촘히 찍는다.
        let around = size.to_radians().sin() * self.view.radius * 2.0 * std::f32::consts::TAU;
        let n = (around * (range.1 - range.0) * 1.3).max(6.0) as usize;
        for i in 0..n {
            let turn = range.0 + (range.1 - range.0) * i as f32 / n as f32;
            self.dot(offset(lat, lon, size, turn * 360.0), color, alpha);
        }
    }

    pub fn ring(&mut self, lat: f32, lon: f32, size: f32, color: Rgb, alpha: f32) {
        self.arc(lat, lon, size, (0.0, 1.0), color, alpha);
    }

    /// 안이 옅어지는 둥근 빛
    pub fn blob(&mut self, lat: f32, lon: f32, size: f32, color: Rgb, alpha: f32) {
        let step = 28.0 / self.view.radius.max(1.0);
        let mut r = 0.0;
        while r <= size {
            self.ring(lat, lon, r, color, alpha * (1.0 - r / size * 0.8));
            r += step;
        }
    }

    pub fn path(&mut self, points: &[(f32, f32)], color: Rgb, alpha: f32) {
        for w in points.windows(2) {
            let (a, b) = (unit(w[0].0, w[0].1), unit(w[1].0, w[1].1));
            for i in 0..=12 {
                let t = i as f32 / 12.0;
                self.dot(normalize(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)), color, alpha);
            }
        }
    }
}

/// 한 지점에서 방위각 `bearing`(도, 북쪽 0) 쪽으로 `size`(도) 떨어진 곳
fn offset(lat: f32, lon: f32, size: f32, bearing: f32) -> V3 {
    let c = unit(lat, lon);
    let north = unit(lat + 90.0, lon);
    let east = unit(0.0, lon + 90.0);
    let (ss, cs) = size.to_radians().sin_cos();
    let (sb, cb) = bearing.to_radians().sin_cos();
    std::array::from_fn(|i| c[i] * cs + (north[i] * cb + east[i] * sb) * ss)
}

pub struct Globe {
    texture: Vec<Rgb>,
    noise: Vec<f32>,
    /// 색과 불투명도. 비어 있으면 덧칠이 없다.
    overlay: Vec<[u8; 4]>,
    /// 밤 쪽의 최소 밝기. 기온 색은 밤에도 읽혀야 한다.
    night: f32,
    samples: Vec<Sample>,
    key: (u16, u16, f32),
    quads: Vec<([f32; 3], f32)>,
}

impl Globe {
    pub fn new() -> Self {
        Self {
            texture: paint_texture(),
            noise: cloud_noise(),
            overlay: Vec::new(),
            night: 0.0,
            samples: Vec::new(),
            key: (0, 0, 0.0),
            quads: Vec::new(),
        }
    }

    /// 날씨 격자나 보기 방식이 바뀔 때만 부른다.
    pub fn paint(&mut self, grid: &Grid, layer: Layer) {
        self.overlay.clear();
        self.night = if layer == Layer::Temperature { 0.5 } else { 0.0 };
        for y in 0..OVER_H {
            let lat = 90.0 - (y as f32 + 0.5) / OVER_H as f32 * 180.0;
            for x in 0..OVER_W {
                let air = grid.at(lat, (x as f32 + 0.5) / OVER_W as f32 * 360.0 - 180.0);
                self.overlay.push(match layer {
                    Layer::Clouds => cloud(air.cloud, air.rain, self.noise[y * OVER_W + x]),
                    Layer::Temperature => {
                        let [r, g, b] = temperature(air.temp);
                        [r, g, b, 178]
                    }
                    Layer::Wind => [6, 18, 30, 130],
                });
            }
        }
    }

    /// `sun`은 태양이 바로 위에 있는 위도와 경도. None이면 전체를 밝게 그린다.
    pub fn render(
        &mut self,
        view: View,
        buf: &mut Buffer,
        sun: Option<(f32, f32)>,
        lights: impl FnOnce(&mut Light),
    ) {
        let area = view.area;
        if area.is_empty() {
            return;
        }
        let tilt = view.sin_t;
        if self.key != (area.width, area.height, tilt) {
            self.samples = project(&view);
            self.key = (area.width, area.height, tilt);
        }
        let width = area.width as usize * 2;
        self.quads.clear();
        self.quads.resize(width * area.height as usize * 2, ([0.0; 3], 0.0));
        lights(&mut Light { view, width, quads: &mut self.quads });

        let sun = sun.map(|(lat, lon)| view.turn(unit(lat, lon)));
        let shift = (view.lon + 180.0).rem_euclid(360.0) / 360.0 * TEX_W as f32;
        let stride = area.width as usize * SX;
        for cy in 0..area.height as usize {
            for cx in 0..area.width as usize {
                let origin = cy * SY * stride + cx * SX;
                let mut quad = [[0.0f32; 3]; 4];
                for y in 0..SY {
                    for x in 0..SX {
                        let c = self.shade(self.samples[origin + y * stride + x], shift, sun);
                        let q = &mut quad[(y / (SY / 2)) * 2 + x / (SX / 2)];
                        for i in 0..3 {
                            q[i] += c[i] / (SX * SY / 4) as f32;
                        }
                    }
                }
                for (i, q) in quad.iter_mut().enumerate() {
                    let (c, a) = self.quads[(cy * 2 + i / 2) * width + cx * 2 + i % 2];
                    *q = mix(*q, c, a);
                }
                let (glyph, fg, bg) = fit_quadrants(quad);
                buf[(area.x + cx as u16, area.y + cy as u16)]
                    .set_char(glyph)
                    .set_fg(color(fg))
                    .set_bg(color(bg));
            }
        }
    }

    fn shade(&self, sample: Sample, shift: f32, sun: Option<V3>) -> V3 {
        const AIR: V3 = [96.0, 226.0, 214.0];
        match sample {
            Sample::Sky { dir, glow, star } => {
                let side = sun.map_or(0.7, |s| (0.45 + 0.6 * (dir[0] * s[0] + dir[1] * s[1])).clamp(0.12, 1.0));
                let c = mix(BACKGROUND.map(f32::from), AIR.map(|v| v * 0.8), glow * side);
                c.map(|v| (v + star).min(255.0))
            }
            Sample::Sphere { row, col, normal, rim } => {
                let mut c = col + shift;
                if c < 0.0 {
                    c += TEX_W as f32;
                }
                let (row, c) = (row as usize, c as usize % TEX_W);
                let mut base = self.texture[row * TEX_W + c].map(f32::from);
                if let Some(o) = self.overlay.get(row / 2 * OVER_W + c / 2) {
                    base = mix(base, [o[0], o[1], o[2]].map(f32::from), f32::from(o[3]) / 255.0);
                }
                // 낮밤을 끄면 보는 쪽에서 비춘다. 밤에도 땅 모양은 알아볼 만큼 남긴다.
                let day = match sun {
                    Some(s) => smoothstep(-0.16, 0.45, dot(normal, s)).max(self.night),
                    None => 0.55 + 0.45 * normal[2],
                };
                let lit: V3 = [
                    base[0] * (0.36 + 0.70 * day),
                    base[1] * (0.41 + 0.65 * day),
                    base[2] * (0.54 + 0.52 * day),
                ];
                mix(lit, AIR.map(|v| v * (0.3 + 0.7 * day)), rim)
            }
        }
    }
}

/// 구름은 격자 값(10도 간격)만큼의 넓이를 무늬로 채운 것이라 낱낱의 모양은 실제와 다르다.
fn cloud(cover: f32, rain: f32, noise: f32) -> [u8; 4] {
    let edge = 1.0 - cover;
    let thick = smoothstep(edge - 0.05, edge + 0.4, noise) * smoothstep(0.02, 0.2, cover);
    let wet = smoothstep(0.05, 1.5, rain);
    let c = mix([238.0, 244.0, 248.0], [64.0, 132.0, 226.0], wet);
    [c[0] as u8, c[1] as u8, c[2] as u8, (thick * 165.0) as u8]
}

pub fn temperature(celsius: f32) -> Rgb {
    gradient(
        celsius,
        &[
            (-40.0, [150, 110, 220]),
            (-20.0, [84, 104, 226]),
            (-5.0, [70, 170, 240]),
            (5.0, [80, 214, 204]),
            (15.0, [112, 210, 104]),
            (24.0, [240, 214, 84]),
            (32.0, [244, 138, 56]),
            (42.0, [222, 50, 50]),
        ],
    )
}

pub fn wind(speed: f32) -> Rgb {
    gradient(
        speed,
        &[
            (0.0, [70, 130, 140]),
            (6.0, [110, 226, 206]),
            (12.0, [246, 240, 150]),
            (18.0, [250, 150, 70]),
            (28.0, [250, 70, 120]),
        ],
    )
}

pub fn magnitude(mag: f32) -> Rgb {
    gradient(
        mag,
        &[
            (2.5, [250, 226, 120]),
            (4.5, [255, 176, 64]),
            (5.5, [255, 104, 64]),
            (6.5, [255, 48, 84]),
            (7.5, [255, 60, 220]),
        ],
    )
}

fn gradient(v: f32, stops: &[(f32, Rgb)]) -> Rgb {
    let i = stops.iter().rposition(|s| s.0 <= v).unwrap_or(0).min(stops.len() - 2);
    let ((from, a), (to, b)) = (stops[i], stops[i + 1]);
    to_rgb(mix(a.map(f32::from), b.map(f32::from), ((v - from) / (to - from)).clamp(0.0, 1.0)))
}

pub fn color([r, g, b]: Rgb) -> Color {
    Color::Rgb(r, g, b)
}

fn to_rgb(c: V3) -> Rgb {
    c.map(|v| v.clamp(0.0, 255.0) as u8)
}

fn is_land(index: usize) -> bool {
    LAND[index / 8] & (0x80 >> (index % 8)) != 0
}

/// 네 칸의 색을 글자색과 배경색 두 개로 나누는 방법 중 오차가 가장 작은 것을 고른다.
fn fit_quadrants(quad: [V3; 4]) -> (char, Rgb, Rgb) {
    // 비트: 1 왼쪽 위, 2 오른쪽 위, 4 왼쪽 아래, 8 오른쪽 아래
    const GLYPHS: [char; 8] = [' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛'];
    let mut best = (f32::MAX, 0, [0.0; 3], [0.0; 3]);
    for mask in 0..8usize {
        let mean = |on: bool| {
            let mut sum = [0.0f32; 3];
            let mut n = 0.0f32;
            for (i, q) in quad.iter().enumerate() {
                if (mask >> i & 1 == 1) == on {
                    n += 1.0;
                    for k in 0..3 {
                        sum[k] += q[k];
                    }
                }
            }
            sum.map(|v| v / n.max(1.0))
        };
        let (fg, bg) = (mean(true), mean(false));
        let error: f32 = quad
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let c = if mask >> i & 1 == 1 { fg } else { bg };
                (0..3).map(|k| (q[k] - c[k]).powi(2)).sum::<f32>()
            })
            .sum();
        if error + 0.5 < best.0 {
            best = (error, mask, fg, bg);
        }
    }
    (GLYPHS[best.1], to_rgb(best.2), to_rgb(best.3))
}

fn project(view: &View) -> Vec<Sample> {
    let (w, h) = (view.area.width as usize, view.area.height as usize);
    let mut out = Vec::with_capacity(w * h * SX * SY);
    for py in 0..h * SY {
        for px in 0..w * SX {
            let x = ((px as f32 + 0.5) / SX as f32 - w as f32 / 2.0) / (view.radius * 2.0);
            let y = -((py as f32 + 0.5) / SY as f32 - h as f32 / 2.0) / view.radius;
            let r2 = x * x + y * y;
            if r2 >= 1.0 {
                let r = r2.sqrt();
                // 별은 사분면 하나를 통째로 써서 번지지 않게 한다.
                let seed = hash((py / 2 * 7919 + px / 2) as u32);
                let star = if seed.is_multiple_of(170) { 40.0 + (seed >> 8 & 127) as f32 } else { 0.0 };
                let glow = (-(r - 1.0) * 15.0).exp() * 0.8;
                out.push(Sample::Sky { dir: [x / r, y / r], glow, star });
                continue;
            }
            let z = (1.0 - r2).sqrt();
            // 시점에서 지구 좌표로: x축을 중심으로 기울기만큼 되돌린다.
            let up = y * view.cos_t + z * view.sin_t;
            let toward = z * view.cos_t - y * view.sin_t;
            let lat = up.clamp(-1.0, 1.0).asin().to_degrees();
            let lon = x.atan2(toward).to_degrees();
            out.push(Sample::Sphere {
                row: (((90.0 - lat) / 180.0 * TEX_H as f32) as usize).min(TEX_H - 1) as u16,
                col: lon / 360.0 * TEX_W as f32,
                normal: [x, y, z],
                rim: (1.0 - z).powi(3) * 0.7,
            });
        }
    }
    out
}

fn mix(a: V3, b: V3, t: f32) -> V3 {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normalize(v: V3) -> V3 {
    let len = dot(v, v).sqrt().max(1e-6);
    v.map(|c| c / len)
}

fn smoothstep(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn hash(mut v: u32) -> u32 {
    v = (v ^ 61 ^ (v >> 16)).wrapping_mul(9);
    v = (v ^ (v >> 4)).wrapping_mul(0x27d4_eb2d);
    v ^ (v >> 15)
}

/// 구 위에서 이어지는 구름 무늬(0~1). 3차원 잡음이라 날짜변경선에 이음매가 없다.
fn cloud_noise() -> Vec<f32> {
    let value = |p: V3| {
        let cell = p.map(f32::floor);
        let t: V3 = std::array::from_fn(|i| smoothstep(0.0, 1.0, p[i] - cell[i]));
        let mut sum = 0.0;
        for corner in 0..8u32 {
            let mut weight = 1.0;
            let mut key = 0u32;
            for i in 0..3 {
                let on = corner >> i & 1;
                weight *= if on == 1 { t[i] } else { 1.0 - t[i] };
                key = key.wrapping_mul(1621).wrapping_add((cell[i] as i32 + on as i32 + 512) as u32);
            }
            sum += weight * (hash(key) & 0xffff) as f32 / 65535.0;
        }
        sum
    };
    let mut out = Vec::with_capacity(OVER_W * OVER_H);
    for y in 0..OVER_H {
        let lat = 90.0 - (y as f32 + 0.5) / OVER_H as f32 * 180.0;
        for x in 0..OVER_W {
            let p = unit(lat, (x as f32 + 0.5) / OVER_W as f32 * 360.0 - 180.0);
            // 위도 방향으로 눌러서 동서로 흐르는 띠처럼 보이게 한다.
            let (mut sum, mut size, mut freq) = (0.0, 0.5, 5.0);
            for _ in 0..4 {
                sum += size * value([p[0] * freq + 9.0, p[1] * freq * 1.7 + 3.0, p[2] * freq + 5.0]);
                size *= 0.5;
                freq *= 2.1;
            }
            out.push(((sum / 0.9375 - 0.5) * 1.9 + 0.5).clamp(0.0, 1.0));
        }
    }
    out
}

/// 청록 바다와 모래빛 땅
fn paint_texture() -> Vec<Rgb> {
    let mut out = Vec::with_capacity(TEX_W * TEX_H);
    for y in 0..TEX_H {
        let lat = 90.0 - (y as f32 + 0.5) / TEX_H as f32 * 180.0;
        for x in 0..TEX_W {
            let lon = (x as f32 + 0.5) / TEX_W as f32 * 360.0 - 180.0;
            let a = lat.abs();
            out.push(to_rgb(if is_land(y * TEX_W + x) {
                let c = mix([206.0, 162.0, 96.0], [172.0, 140.0, 104.0], smoothstep(15.0, 60.0, a));
                let greenland = lat > 60.0 && (-58.0..-18.0).contains(&lon);
                let ice = if lat < -60.0 || greenland { 1.0 } else { smoothstep(70.0, 80.0, a) };
                mix(c, [226.0, 236.0, 238.0], ice)
            } else {
                let c = mix([10.0, 112.0, 118.0], [8.0, 74.0, 92.0], smoothstep(10.0, 65.0, a));
                mix(c, [190.0, 216.0, 222.0], smoothstep(77.0, 84.0, lat) * 0.85)
            }));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sky::sample_grid;

    const AREA: Rect = Rect { x: 0, y: 0, width: 40, height: 20 };

    /// 이름표를 찍는 셀과 그 셀에 그려지는 텍스처 위치가 같은 곳이어야 한다.
    #[test]
    fn marks_land_on_their_texture() {
        for (lat, lon) in [(37.0, 127.0), (0.0, 100.0), (-30.0, 150.0), (60.0, 170.0)] {
            let view = View::new(AREA, 130.0, 20.0);
            let p = view.cell(lat, lon).unwrap();
            let samples = project(&view);
            let i = (p.y as usize * SY + SY / 2) * 40 * SX + p.x as usize * SX + SX / 2;
            let Sample::Sphere { row, col, .. } = samples[i] else { panic!("{lat} {lon}") };
            let got_lat = 90.0 - f32::from(row) / TEX_H as f32 * 180.0;
            let got_lon = 130.0 + col / TEX_W as f32 * 360.0;
            assert!((got_lat - lat).abs() < 9.0, "{got_lat} {lat}");
            assert!((got_lon - lon).abs() < 14.0, "{got_lon} {lon}");
        }
    }

    #[test]
    fn far_side_is_hidden() {
        let view = View::new(AREA, 0.0, 0.0);
        assert!(view.cell(0.0, 180.0).is_none());
        let center = view.cell(0.0, 0.0).unwrap();
        assert_eq!((center.x, center.y), (20, 10));
        assert!(view.cell(0.0, 45.0).unwrap().x > 20);
        assert!(view.cell(45.0, 0.0).unwrap().y < 10);
    }

    #[test]
    fn offset_moves_along_the_bearing() {
        let north = offset(10.0, 50.0, 20.0, 0.0);
        let east = offset(0.0, 50.0, 20.0, 90.0);
        for i in 0..3 {
            assert!((north[i] - unit(30.0, 50.0)[i]).abs() < 1e-4);
            assert!((east[i] - unit(0.0, 70.0)[i]).abs() < 1e-4);
        }
    }

    #[test]
    fn every_layer_and_daylight_changes_the_picture() {
        let mut globe = Globe::new();
        let mut draw = |sun, light: bool| {
            let mut buf = Buffer::empty(AREA);
            globe.render(View::new(AREA, 127.0, 15.0), &mut buf, sun, |l| {
                if light {
                    l.ring(15.0, 127.0, 20.0, [255, 0, 0], 1.0);
                }
            });
            buf
        };
        let plain = draw(None, false);
        assert_ne!(plain, draw(None, true));
        assert_ne!(plain, draw(Some((0.0, 40.0)), false));
        let grid = sample_grid();
        let mut seen = vec![plain];
        let mut layer = Layer::Clouds;
        for _ in 0..3 {
            globe.paint(&grid, layer);
            let mut buf = Buffer::empty(AREA);
            globe.render(View::new(AREA, 127.0, 15.0), &mut buf, None, |_| {});
            assert!(!seen.contains(&buf), "{layer:?}");
            seen.push(buf);
            layer = layer.next();
        }
        assert_eq!(layer, Layer::Clouds);
    }

    #[test]
    fn gradients_clamp() {
        assert_eq!(temperature(-90.0), [150, 110, 220]);
        assert_eq!(temperature(90.0), [222, 50, 50]);
        assert_eq!(magnitude(4.5), [255, 176, 64]);
    }

    #[test]
    fn cloud_cover_controls_opacity() {
        assert_eq!(cloud(0.0, 0.0, 1.0)[3], 0);
        assert!(cloud(1.0, 0.0, 0.5)[3] > 150);
        assert!(cloud(0.5, 0.0, 0.9)[3] > cloud(0.5, 0.0, 0.3)[3]);
    }
}
