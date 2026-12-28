//! 회전하는 지구본. 구의 기하(각 표본이 어느 위도·경도인지, 얼마나 밝은지)는
//! 크기나 기울기가 바뀔 때만 계산하고, 매 프레임에는 경도만 밀어서 색을 읽는다.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

const TEX_W: usize = 1440;
const TEX_H: usize = 720;
/// 1비트 육지 마스크(정거원통도법, 왼쪽 위가 경도 -180, 위도 90).
static LAND: &[u8; TEX_W * TEX_H / 8] = include_bytes!("../assets/land-1440x720.bin");

/// 셀 하나를 나누는 표본 수. 셀은 세로가 두 배 길어서 4x8이면 정사각 표본이 된다.
const SX: usize = 4;
const SY: usize = 8;

pub const BACKGROUND: Rgb = [9, 12, 22];

type Rgb = [u8; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    /// 사분면 블록 문자로 채운 입체 지구
    Solid,
    /// 점자 문자로 찍은 점 지구
    Dots,
}

#[derive(Clone, Copy)]
enum Sample {
    Sphere {
        row: u16,
        /// 화면 중심 경도를 뺀 텍스처 열
        col: f32,
        light: f32,
        rim: f32,
        glint: f32,
    },
    Sky(Rgb),
}

pub struct Globe {
    texture: Vec<Rgb>,
    samples: Vec<Sample>,
    key: (u16, u16, f32),
}

impl Globe {
    pub fn new() -> Self {
        Self {
            texture: paint_texture(),
            samples: Vec::new(),
            key: (0, 0, 0.0),
        }
    }

    /// `lon`은 화면 가운데의 경도, `tilt`는 가운데의 위도(도).
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, lon: f64, tilt: f32, style: Style) {
        if area.is_empty() {
            return;
        }
        let key = (area.width, area.height, tilt);
        if self.key != key {
            self.samples = project(area.width as usize, area.height as usize, tilt);
            self.key = key;
        }
        let shift = ((lon + 180.0).rem_euclid(360.0) / 360.0 * TEX_W as f64) as f32;
        let stride = area.width as usize * SX;
        for cy in 0..area.height as usize {
            for cx in 0..area.width as usize {
                let origin = cy * SY * stride + cx * SX;
                let cell = &mut buf[(area.x + cx as u16, area.y + cy as u16)];
                let (glyph, fg, bg) = match style {
                    Style::Solid => self.solid_cell(origin, stride, shift),
                    Style::Dots => self.dots_cell(origin, stride, shift),
                };
                cell.set_char(glyph).set_fg(color(fg)).set_bg(color(bg));
            }
        }
    }

    fn texel(&self, row: u16, col: f32, shift: f32) -> (usize, Rgb) {
        let mut c = col + shift;
        if c < 0.0 {
            c += TEX_W as f32;
        }
        let index = row as usize * TEX_W + c as usize % TEX_W;
        (index, self.texture[index])
    }

    fn shade(&self, sample: Sample, shift: f32) -> [f32; 3] {
        match sample {
            Sample::Sky(c) => c.map(f32::from),
            Sample::Sphere { row, col, light, rim, glint } => {
                let (index, base) = self.texel(row, col, shift);
                let glint = if is_land(index) { 0.0 } else { glint };
                let air = [96.0, 168.0, 255.0];
                std::array::from_fn(|i| {
                    let lit = f32::from(base[i]) * light + 255.0 * glint;
                    lit + (air[i] * light.max(0.25) - lit) * rim
                })
            }
        }
    }

    fn solid_cell(&self, origin: usize, stride: usize, shift: f32) -> (char, Rgb, Rgb) {
        let mut quad = [[0.0f32; 3]; 4];
        for y in 0..SY {
            for x in 0..SX {
                let c = self.shade(self.samples[origin + y * stride + x], shift);
                let q = &mut quad[(y / (SY / 2)) * 2 + x / (SX / 2)];
                for i in 0..3 {
                    q[i] += c[i];
                }
            }
        }
        let per_quad = (SX * SY / 4) as f32;
        fit_quadrants(quad.map(|q| q.map(|v| v / per_quad)))
    }

    fn dots_cell(&self, origin: usize, stride: usize, shift: f32) -> (char, Rgb, Rgb) {
        let mut land = [0.0f32; 3];
        let mut land_n = 0.0;
        let mut back = [0.0f32; 3];
        let mut dots = [0u8; 8];
        for y in 0..SY {
            for x in 0..SX {
                let sample = self.samples[origin + y * stride + x];
                let c = self.shade(sample, shift);
                let on_land = matches!(sample, Sample::Sphere { row, col, .. }
                    if is_land(self.texel(row, col, shift).0));
                // 바다와 육지 바탕은 어둡게 깔고 하늘은 그대로 둔다.
                let dim = if matches!(sample, Sample::Sphere { .. }) { 0.38 } else { 1.0 };
                let sea = if on_land { [14.0, 40.0, 84.0] } else { c };
                for i in 0..3 {
                    back[i] += sea[i] * dim;
                    if on_land {
                        land[i] += c[i];
                    }
                }
                if on_land {
                    land_n += 1.0;
                    dots[(y / 2) * 2 + x / 2] += 1;
                }
            }
        }
        // 점자 점의 비트 순서: 왼쪽 열 1,2,3,7번, 오른쪽 열 4,5,6,8번
        const BITS: [u32; 8] = [0x01, 0x08, 0x02, 0x10, 0x04, 0x20, 0x40, 0x80];
        let mask: u32 = (0..8).filter(|&i| dots[i] >= 2).map(|i| BITS[i]).sum();
        let glyph = char::from_u32(0x2800 + mask).unwrap_or(' ');
        let fg = land.map(|v| (v / f32::max(land_n, 1.0) * 1.25).min(255.0) as u8);
        (glyph, fg, back.map(|v| (v / (SX * SY) as f32) as u8))
    }
}

fn color([r, g, b]: Rgb) -> Color {
    Color::Rgb(r, g, b)
}

fn is_land(index: usize) -> bool {
    LAND[index / 8] & (0x80 >> (index % 8)) != 0
}

/// 네 칸의 색을 글자색과 배경색 두 개로 나누는 방법 중 오차가 가장 작은 것을 고른다.
fn fit_quadrants(quad: [[f32; 3]; 4]) -> (char, Rgb, Rgb) {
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
    let to_rgb = |c: [f32; 3]| c.map(|v| v.clamp(0.0, 255.0) as u8);
    (GLYPHS[best.1], to_rgb(best.2), to_rgb(best.3))
}

fn project(w: usize, h: usize, tilt: f32) -> Vec<Sample> {
    let (pw, ph) = (w * SX, h * SY);
    let radius = pw.min(ph) as f32 / 2.0 * 0.93;
    let (sin_t, cos_t) = tilt.to_radians().sin_cos();
    let sun = normalize([-0.55, 0.45, 0.72]);
    let half = normalize([sun[0], sun[1], sun[2] + 1.0]);
    let mut out = Vec::with_capacity(pw * ph);
    for py in 0..ph {
        for px in 0..pw {
            let x = (px as f32 + 0.5 - pw as f32 / 2.0) / radius;
            let y = -(py as f32 + 0.5 - ph as f32 / 2.0) / radius;
            let r2 = x * x + y * y;
            if r2 >= 1.0 {
                out.push(Sample::Sky(sky(x, y, r2.sqrt(), sun)));
                continue;
            }
            let z = (1.0 - r2).sqrt();
            // 시점에서 지구 좌표로: x축을 중심으로 기울기만큼 되돌린다.
            let up = y * cos_t + z * sin_t;
            let toward = z * cos_t - y * sin_t;
            let lat = up.clamp(-1.0, 1.0).asin().to_degrees();
            let lon = x.atan2(toward).to_degrees();
            let row = ((90.0 - lat) / 180.0 * TEX_H as f32) as usize;
            let facing = x * sun[0] + y * sun[1] + z * sun[2];
            let spec = (x * half[0] + y * half[1] + z * half[2]).max(0.0);
            out.push(Sample::Sphere {
                row: row.min(TEX_H - 1) as u16,
                col: lon / 360.0 * TEX_W as f32,
                light: 0.16 + 1.0 * smoothstep(-0.25, 1.0, facing),
                rim: (1.0 - z).powi(3) * 0.75,
                glint: spec.powi(40) * 0.28,
            });
        }
    }
    out
}

/// 대기의 푸른 빛. 햇빛을 받는 쪽이 더 밝다.
fn sky(x: f32, y: f32, r: f32, sun: [f32; 3]) -> Rgb {
    let side = 0.35 + 0.65 * ((x * sun[0] + y * sun[1]) / r * 0.7 + 0.5).clamp(0.0, 1.0);
    let glow = (-(r - 1.0) * 16.0).exp() * side * 0.75;
    let air = [70.0, 140.0, 255.0];
    std::array::from_fn(|i| {
        let b = f32::from(BACKGROUND[i]);
        (b + (air[i] - b) * glow) as u8
    })
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    v.map(|c| c / len)
}

fn smoothstep(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn paint_texture() -> Vec<Rgb> {
    // 사막 타원: 중심 경도, 중심 위도, 경도 반지름, 위도 반지름
    const DESERTS: [[f32; 4]; 8] = [
        [8.0, 23.0, 30.0, 10.0],
        [46.0, 24.0, 14.0, 10.0],
        [62.0, 37.0, 14.0, 8.0],
        [92.0, 41.0, 22.0, 6.0],
        [133.0, -25.0, 15.0, 8.0],
        [20.0, -24.0, 8.0, 7.0],
        [-110.0, 32.0, 9.0, 8.0],
        [-69.0, -24.0, 4.0, 9.0],
    ];
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    };
    let mut out = Vec::with_capacity(TEX_W * TEX_H);
    for y in 0..TEX_H {
        let lat = 90.0 - (y as f32 + 0.5) / TEX_H as f32 * 180.0;
        for x in 0..TEX_W {
            let lon = (x as f32 + 0.5) / TEX_W as f32 * 360.0 - 180.0;
            let a = lat.abs();
            let c = if is_land(y * TEX_W + x) {
                let mut c = mix([44.0, 142.0, 66.0], [104.0, 150.0, 84.0], smoothstep(12.0, 50.0, a));
                c = mix(c, [150.0, 160.0, 140.0], smoothstep(56.0, 72.0, a));
                let dry = DESERTS
                    .iter()
                    .map(|d| {
                        let r = ((lon - d[0]) / d[2]).powi(2) + ((lat - d[1]) / d[3]).powi(2);
                        1.0 - smoothstep(0.5, 1.6, r)
                    })
                    .fold(0.0, f32::max);
                c = mix(c, [214.0, 178.0, 112.0], dry);
                let greenland = lat > 60.0 && (-58.0..-18.0).contains(&lon);
                let ice = if lat < -60.0 || greenland { 1.0 } else { smoothstep(72.0, 80.0, a) };
                mix(c, [236.0, 243.0, 250.0], ice)
            } else {
                let c = mix([18.0, 82.0, 168.0], [14.0, 58.0, 128.0], smoothstep(10.0, 60.0, a));
                // 북극해의 바다 얼음
                mix(c, [205.0, 222.0, 238.0], smoothstep(77.0, 84.0, lat) * 0.85)
            };
            out.push(c.map(|v| v as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn land_at(lat: f32, lon: f32) -> bool {
        let y = ((90.0 - lat) / 180.0 * TEX_H as f32) as usize;
        let x = ((lon + 180.0) / 360.0 * TEX_W as f32) as usize;
        is_land(y * TEX_W + x)
    }

    #[test]
    fn mask_matches_known_places() {
        for (name, lat, lon, land) in [
            ("대전", 36.3, 127.4, true),
            ("동해", 39.5, 134.0, false),
            ("태평양", 0.0, -150.0, false),
            ("브라질", -10.0, -52.0, true),
            ("남극점", -89.5, 0.0, true),
            ("북극점", 89.5, 0.0, false),
            ("시베리아", 66.0, 110.0, true),
            ("노르웨이해", 68.0, 0.0, false),
            ("축치 반도", 67.0, -175.0, true),
        ] {
            assert_eq!(land_at(lat, lon), land, "{name}");
        }
    }

    /// 화면 가운데 표본이 가리키는 텍스처 위치가 요청한 위도·경도와 같아야 한다.
    #[test]
    fn center_faces_requested_coordinates() {
        let samples = project(40, 20, 20.0);
        let Sample::Sphere { row, col, .. } = samples[80 * 160 + 80] else {
            panic!("가운데는 구여야 한다");
        };
        let lat = 90.0 - f32::from(row) / TEX_H as f32 * 180.0;
        assert!((lat - 20.0).abs() < 1.5, "{lat}");
        assert!(col.abs() < 6.0, "{col}");
    }

    #[test]
    fn east_is_on_the_right_and_north_is_up() {
        let samples = project(40, 20, 0.0);
        let Sample::Sphere { col, .. } = samples[80 * 160 + 120] else { panic!() };
        assert!(col > 0.0);
        let Sample::Sphere { row, .. } = samples[40 * 160 + 80] else { panic!() };
        assert!((row as usize) < TEX_H / 2);
    }

    #[test]
    fn quadrants_split_two_colors_exactly() {
        let (a, b) = ([200.0, 10.0, 10.0], [10.0, 10.0, 200.0]);
        assert_eq!(fit_quadrants([a, a, b, b]), ('▀', [200, 10, 10], [10, 10, 200]));
        assert_eq!(fit_quadrants([a, a, a, a]).0, ' ');
    }

    #[test]
    fn rotation_wraps_and_changes_the_picture() {
        let area = Rect::new(0, 0, 40, 20);
        let mut globe = Globe::new();
        let mut draw = |lon: f64, style| {
            let mut buf = Buffer::empty(area);
            globe.render(area, &mut buf, lon, 15.0, style);
            buf
        };
        for style in [Style::Solid, Style::Dots] {
            assert_eq!(draw(127.0, style), draw(127.0 - 360.0, style));
            assert_ne!(draw(127.0, style), draw(100.0, style));
        }
    }
}
