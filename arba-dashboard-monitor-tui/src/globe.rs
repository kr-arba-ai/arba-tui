//! 창밖의 지구. 각 점이 어느 위도·경도인지와 밝기는 크기나 기울기가 바뀔 때만 계산하고,
//! 매 프레임에는 경도만 밀어서 색을 읽는다. arba-resource-monitor-tui의 지구본을 옮겨 고쳤다.

use crate::cockpit::Canvas;

const TEX_W: usize = 1440;
const TEX_H: usize = 720;
/// 1비트 육지 마스크(정거원통도법, 왼쪽 위가 경도 -180, 위도 90).
static LAND: &[u8; TEX_W * TEX_H / 8] = include_bytes!("../assets/land-1440x720.bin");

/// 점 하나를 나누는 표본 수
const SUB: usize = 2;
const SUN: [f32; 3] = [-0.55, 0.45, 0.72];

type Rgb = [u8; 3];

/// 화면에서의 자리. 단위는 점의 세로 크기이고, 점의 가로는 그 절반이다.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    /// 가운데의 위도(도)
    pub tilt: f32,
}

#[derive(Clone, Copy)]
struct Sample {
    row: u16,
    /// 가운데 경도를 뺀 텍스처 열
    col: f32,
    light: f32,
    rim: f32,
}

/// 지구와 대기가 닿는 점 하나
struct Dot {
    x: usize,
    y: usize,
    samples: Vec<Sample>,
    /// 대기의 빛
    glow: f32,
}

pub struct Globe {
    texture: Vec<Rgb>,
    dots: Vec<Dot>,
    key: Option<(usize, usize, Place)>,
}

impl Globe {
    pub fn new() -> Self {
        Self { texture: paint_texture(), dots: Vec::new(), key: None }
    }

    /// `lon`은 가운데의 경도(도).
    pub fn draw(&mut self, canvas: &mut Canvas, place: Place, lon: f32) {
        let key = Some((canvas.width, canvas.height, place));
        if self.key != key {
            self.dots = project(canvas.width, canvas.height, place);
            self.key = key;
        }
        let shift = (lon + 180.0).rem_euclid(360.0) / 360.0 * TEX_W as f32;
        const AIR: [f32; 3] = [96.0, 168.0, 255.0];
        for dot in &self.dots {
            let mut sum = [0.0f32; 3];
            for s in &dot.samples {
                let col = (s.col + shift).rem_euclid(TEX_W as f32) as usize % TEX_W;
                let base = self.texture[s.row as usize * TEX_W + col];
                for i in 0..3 {
                    let lit = f32::from(base[i]) * s.light;
                    sum[i] += lit + (AIR[i] * s.light.max(0.25) - lit) * s.rim;
                }
            }
            let empty = 1.0 - dot.samples.len() as f32 / (SUB * SUB) as f32;
            canvas.change(dot.x, dot.y, |old| {
                std::array::from_fn(|i| {
                    let sky = old[i] + (AIR[i] - old[i]) * dot.glow;
                    sum[i] / (SUB * SUB) as f32 + sky * empty
                })
            });
        }
    }
}

/// 위도·경도가 보이는 쪽에 있으면 점의 좌표.
pub fn locate(place: Place, center_lon: f32, lat: f32, lon: f32) -> Option<(f32, f32)> {
    let (lat, lon) = (lat.to_radians(), (lon - center_lon).to_radians());
    let (sin_t, cos_t) = place.tilt.to_radians().sin_cos();
    let (up, toward) = (lat.sin(), lat.cos() * lon.cos());
    let y = up * cos_t - toward * sin_t;
    let z = up * sin_t + toward * cos_t;
    (z > 0.05).then(|| {
        (place.x + lat.cos() * lon.sin() * place.radius * 2.0, place.y - y * place.radius)
    })
}

fn is_land(index: usize) -> bool {
    LAND[index / 8] & (0x80 >> (index % 8)) != 0
}

/// 네 칸의 색을 글자색과 배경색 두 개로 나누는 방법 중 오차가 가장 작은 것을 고른다.
pub fn fit_quadrants(quad: [[f32; 3]; 4]) -> (char, Rgb, Rgb) {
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

fn project(w: usize, h: usize, place: Place) -> Vec<Dot> {
    let (sin_t, cos_t) = place.tilt.to_radians().sin_cos();
    let sun = normalize(SUN);
    let mut out = Vec::new();
    for py in 0..h {
        for px in 0..w {
            let at = |sx: f32, sy: f32| {
                let x = (px as f32 + sx - place.x) * 0.5 / place.radius;
                let y = -(py as f32 + sy - place.y) / place.radius;
                (x, y)
            };
            let (x, y) = at(0.5, 0.5);
            let r = x.hypot(y);
            if r > 1.45 {
                continue;
            }
            let side = 0.35 + 0.65 * ((x * sun[0] + y * sun[1]) / r.max(0.01) * 0.7 + 0.5).clamp(0.0, 1.0);
            let glow = (-(r - 1.0).max(0.0) * 13.0).exp() * side * 0.7;
            let mut samples = Vec::new();
            for i in 0..SUB * SUB {
                let step = |n: usize| (n as f32 + 0.5) / SUB as f32;
                let (x, y) = at(step(i % SUB), step(i / SUB));
                let r2 = x * x + y * y;
                if r2 >= 1.0 {
                    continue;
                }
                let z = (1.0 - r2).sqrt();
                // 시점에서 지구 좌표로: x축을 중심으로 기울기만큼 되돌린다.
                let up = y * cos_t + z * sin_t;
                let toward = z * cos_t - y * sin_t;
                let lat = up.clamp(-1.0, 1.0).asin().to_degrees();
                let row = ((90.0 - lat) / 180.0 * TEX_H as f32) as usize;
                let facing = x * sun[0] + y * sun[1] + z * sun[2];
                samples.push(Sample {
                    row: row.min(TEX_H - 1) as u16,
                    col: x.atan2(toward).to_degrees() / 360.0 * TEX_W as f32,
                    light: 0.14 + smoothstep(-0.25, 1.0, facing),
                    rim: (1.0 - z).powi(3) * 0.75,
                });
            }
            out.push(Dot { x: px, y: py, samples, glow });
        }
    }
    out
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

    const PLACE: Place = Place { x: 80.0, y: 20.0, radius: 18.0, tilt: 20.0 };

    /// 좌표로 찾은 자리의 표본이 같은 위도·경도를 가리켜야 한다.
    #[test]
    fn locate_matches_the_picture() {
        let dots = project(160, 40, PLACE);
        for (lat, lon) in [(37.57f32, 126.98f32), (-20.0, 150.0), (20.0, 120.0)] {
            let (x, y) = locate(PLACE, 120.0, lat, lon).unwrap();
            let dot = dots.iter().find(|d| (d.x, d.y) == (x as usize, y as usize)).unwrap();
            let s = dot.samples[0];
            let got = 90.0 - f32::from(s.row) / TEX_H as f32 * 180.0;
            assert!((got - lat).abs() < 6.0, "위도 {lat}: {got}");
            assert!((s.col / TEX_W as f32 * 360.0 + 120.0 - lon).abs() < 6.0, "경도 {lon}");
        }
        assert_eq!(locate(PLACE, 120.0, 0.0, -60.0), None);
    }

    #[test]
    fn quadrants_split_two_colors_exactly() {
        let (a, b) = ([200.0, 10.0, 10.0], [10.0, 10.0, 200.0]);
        assert_eq!(fit_quadrants([a, a, b, b]), ('▀', [200, 10, 10], [10, 10, 200]));
        assert_eq!(fit_quadrants([a, a, a, a]).0, ' ');
    }
}
