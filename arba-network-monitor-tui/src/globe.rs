//! 회전하는 지구본과 그 위를 지나는 연결선. 구의 기하는 크기나 기울기가 바뀔 때만
//! 계산하고, 매 프레임에는 경도만 밀어서 색을 읽는다.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
};

const TEX_W: usize = 1440;
const TEX_H: usize = 720;
/// 1비트 육지 마스크(정거원통도법, 왼쪽 위가 경도 -180, 위도 90).
static LAND: &[u8; TEX_W * TEX_H / 8] = include_bytes!("../assets/land-1440x720.bin");

/// 셀 하나를 나누는 표본 수. 셀은 세로가 두 배 길어서 4x8이면 정사각 표본이 된다.
const SX: usize = 4;
const SY: usize = 8;
/// 연결선이 떠오를 자리를 남긴다.
const FILL: f32 = 0.88;

type Rgb = [u8; 3];
type V3 = [f32; 3];

// 리소스 TUI(파란 바다, 초록 땅)와 구분되도록 보랏빛 바다와 주황빛 땅을 쓴다.
pub const BACKGROUND: Rgb = [15, 9, 20];
const SEA_WARM: V3 = [74.0, 34.0, 122.0];
const SEA_COLD: V3 = [48.0, 24.0, 92.0];
const LAND_WARM: V3 = [240.0, 128.0, 44.0];
const LAND_COLD: V3 = [214.0, 96.0, 74.0];
const COAST: V3 = [255.0, 196.0, 104.0];
const ICE: V3 = [255.0, 226.0, 196.0];
const AIR: V3 = [214.0, 96.0, 255.0];
const ARC: V3 = [48.0, 178.0, 196.0];
const PULSE: V3 = [214.0, 255.0, 255.0];
const PEER: Color = Color::Rgb(120, 250, 240);
const HOME: Color = Color::Rgb(255, 255, 255);

/// 지구본에 표시할 곳.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub label: String,
    pub lat: f32,
    pub lon: f32,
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

/// 화면 가운데의 경도와 위도(도).
#[derive(Clone, Copy)]
pub struct Camera {
    pub lon: f64,
    pub tilt: f32,
}

pub struct Globe {
    texture: Vec<Rgb>,
    samples: Vec<Sample>,
    /// 셀마다 연결선이 지나는 점자 점과 밝기(0~1)
    lines: Vec<(u8, f32)>,
    key: (u16, u16, f32),
}

impl Globe {
    pub fn new() -> Self {
        Self { texture: paint_texture(), samples: Vec::new(), lines: Vec::new(), key: (0, 0, 0.0) }
    }

    /// `phase`는 연결선을 따라 흐르는 빛의 위치로, 1마다 한 번 지나간다.
    pub fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        cam: Camera,
        home: &Spot,
        peers: &[Spot],
        phase: f32,
    ) {
        if area.is_empty() {
            return;
        }
        let key = (area.width, area.height, cam.tilt);
        if self.key != key {
            self.samples = project(area.width as usize, area.height as usize, cam.tilt);
            self.key = key;
        }
        let view = View::new(area, cam);
        self.lines.clear();
        self.lines.resize(area.width as usize * area.height as usize, (0, 0.0));
        for (i, p) in peers.iter().enumerate() {
            // 빛이 한꺼번에 움직이지 않도록 선마다 어긋나게 한다.
            self.trace(&view, home, p, phase + i as f32 * 0.618);
        }

        let shift = ((cam.lon + 180.0).rem_euclid(360.0) / 360.0 * TEX_W as f64) as f32;
        let stride = area.width as usize * SX;
        for cy in 0..area.height as usize {
            for cx in 0..area.width as usize {
                let quad = self.quad(cy * SY * stride + cx * SX, stride, shift);
                let (mask, glow) = self.lines[cy * area.width as usize + cx];
                let (glyph, fg, bg) = if mask == 0 {
                    fit_quadrants(quad)
                } else {
                    let mean = std::array::from_fn(|k| quad.iter().map(|q| q[k]).sum::<f32>() / 4.0);
                    let glyph = char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' ');
                    (glyph, to_rgb(mix(ARC, PULSE, glow)), to_rgb(mean))
                };
                buf[(area.x + cx as u16, area.y + cy as u16)]
                    .set_char(glyph)
                    .set_fg(color(fg))
                    .set_bg(color(bg));
            }
        }
        self.mark(area, buf, &view, home, peers);
    }

    /// 두 곳을 잇는 대권을 살짝 띄워 점자 점으로 찍는다.
    fn trace(&mut self, view: &View, from: &Spot, to: &Spot, phase: f32) {
        const TAIL: f32 = 0.22;
        let (a, b) = (unit(from.lat, from.lon), unit(to.lat, to.lon));
        let angle = dot(a, b).clamp(-1.0, 1.0).acos();
        if angle < 0.01 {
            return;
        }
        // 가장 먼 곳으로 가는 선도 FILL 이 남긴 여백 안에 들어온다.
        let height = 0.03 + 0.1 * angle / std::f32::consts::PI;
        // 점 간격이 점자 점 하나보다 촘촘하게 한다.
        let steps = (angle * view.radius * 1.2).ceil() as usize + 8;
        // 꼬리까지 다 지나간 뒤 다시 출발한다.
        let head = phase.rem_euclid(1.0) * (1.0 + TAIL);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            let lift = 1.0 + height * (t * std::f32::consts::PI).sin();
            // 정반대편이면 길이 정해지지 않는다. 아주 작은 값으로 나누지 않게만 막는다.
            let s = angle.sin().max(1e-3);
            let (wa, wb) = (((1.0 - t) * angle).sin() / s, (t * angle).sin() / s);
            let p = normalize(std::array::from_fn(|k| a[k] * wa + b[k] * wb)).map(|v| v * lift);
            let Some((x, y)) = view.place(p) else { continue };
            let (cx, cy) = (x as usize / SX, y as usize / SY);
            let bit = BRAILLE[y as usize % SY / 2 * 2 + x as usize % SX / 2];
            let behind = head - t;
            let glow = if (0.0..TAIL).contains(&behind) { 1.0 - behind / TAIL } else { 0.0 };
            let cell = &mut self.lines[cy * view.width + cx];
            cell.0 |= bit;
            cell.1 = cell.1.max(glow);
        }
    }

    /// 끝점과 이름. 앞에 온 곳부터 이름을 붙이고, 겹치면 점만 남긴다.
    fn mark(&self, area: Rect, buf: &mut Buffer, view: &View, home: &Spot, peers: &[Spot]) {
        let mut taken: Vec<(u16, u16, u16)> = Vec::new();
        let spots = std::iter::once((home, '◆', HOME)).chain(peers.iter().map(|p| (p, '●', PEER)));
        for (spot, glyph, fg) in spots {
            let Some((x, y)) = view.place(unit(spot.lat, spot.lon)) else { continue };
            let (x, y) = (area.x + x as u16 / SX as u16, area.y + y as u16 / SY as u16);
            if taken.iter().any(|&(ty, from, to)| ty == y && (from..to).contains(&x)) {
                continue;
            }
            buf[(x, y)].set_char(glyph).set_fg(fg);
            let width = Span::raw(&spot.label).width() as u16;
            let (from, to) = (x + 2, x + 2 + width);
            let free = |t: &(u16, u16, u16)| t.0 != y || t.2 <= x || t.1 > to;
            if width > 0 && to <= area.right() && taken.iter().all(free) {
                let style = Style::new().fg(fg).add_modifier(Modifier::BOLD);
                buf.set_string(from, y, &spot.label, style);
                taken.push((y, x, to + 1));
            } else {
                taken.push((y, x, x + 1));
            }
        }
    }

    fn quad(&self, origin: usize, stride: usize, shift: f32) -> [V3; 4] {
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
        quad.map(|q| q.map(|v| v / (SX * SY / 4) as f32))
    }

    fn shade(&self, sample: Sample, shift: f32) -> V3 {
        match sample {
            Sample::Sky(c) => c.map(f32::from),
            Sample::Sphere { row, col, light, rim, glint } => {
                let col = (col + shift).rem_euclid(TEX_W as f32) as usize % TEX_W;
                let index = row as usize * TEX_W + col;
                let glint = if is_land(index) { 0.0 } else { glint };
                let base = self.texture[index];
                std::array::from_fn(|i| {
                    let lit = f32::from(base[i]) * light + 255.0 * glint;
                    lit + (AIR[i] * light.max(0.25) - lit) * rim
                })
            }
        }
    }
}

/// 점자 점의 비트 순서: 왼쪽 열 1,2,3,7번, 오른쪽 열 4,5,6,8번
const BRAILLE: [u8; 8] = [0x01, 0x08, 0x02, 0x10, 0x04, 0x20, 0x40, 0x80];

/// 지구 좌표를 화면 표본 좌표로 옮긴다.
struct View {
    width: usize,
    size: (f32, f32),
    radius: f32,
    lon: (f32, f32),
    tilt: (f32, f32),
}

impl View {
    fn new(area: Rect, cam: Camera) -> Self {
        let size = (area.width as f32 * SX as f32, area.height as f32 * SY as f32);
        Self {
            width: area.width as usize,
            size,
            radius: size.0.min(size.1) / 2.0 * FILL,
            lon: (cam.lon.to_radians() as f32).sin_cos(),
            tilt: cam.tilt.to_radians().sin_cos(),
        }
    }

    /// 지구에 가려지거나 화면 밖이면 None.
    fn place(&self, [px, up, pz]: V3) -> Option<(f32, f32)> {
        let (x, toward) = (px * self.lon.1 - pz * self.lon.0, px * self.lon.0 + pz * self.lon.1);
        let y = up * self.tilt.1 - toward * self.tilt.0;
        let z = up * self.tilt.0 + toward * self.tilt.1;
        if z < 0.0 && x * x + y * y < 1.0 {
            return None;
        }
        let sx = self.size.0 / 2.0 + x * self.radius;
        let sy = self.size.1 / 2.0 - y * self.radius;
        ((0.0..self.size.0).contains(&sx) && (0.0..self.size.1).contains(&sy)).then_some((sx, sy))
    }
}

/// 위도·경도 → 단위 벡터. y는 북극, z는 경도 0도, x는 동경 90도 쪽이다.
fn unit(lat: f32, lon: f32) -> V3 {
    let ((sin_a, cos_a), (sin_o, cos_o)) = (lat.to_radians().sin_cos(), lon.to_radians().sin_cos());
    [cos_a * sin_o, sin_a, cos_a * cos_o]
}

fn color([r, g, b]: Rgb) -> Color {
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

fn project(w: usize, h: usize, tilt: f32) -> Vec<Sample> {
    let (pw, ph) = (w * SX, h * SY);
    let radius = pw.min(ph) as f32 / 2.0 * FILL;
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
            let normal = [x, y, z];
            out.push(Sample::Sphere {
                row: row.min(TEX_H - 1) as u16,
                col: lon / 360.0 * TEX_W as f32,
                light: 0.2 + smoothstep(-0.25, 1.0, dot(normal, sun)),
                rim: (1.0 - z).powi(3) * 0.75,
                glint: dot(normal, half).max(0.0).powi(40) * 0.2,
            });
        }
    }
    out
}

/// 대기의 보랏빛. 햇빛을 받는 쪽이 더 밝다.
fn sky(x: f32, y: f32, r: f32, sun: V3) -> Rgb {
    let side = 0.35 + 0.65 * ((x * sun[0] + y * sun[1]) / r * 0.7 + 0.5).clamp(0.0, 1.0);
    let glow = (-(r - 1.0) * 16.0).exp() * side * 0.75;
    to_rgb(mix(BACKGROUND.map(f32::from), AIR, glow))
}

fn mix(a: V3, b: V3, t: f32) -> V3 {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn dot(a: V3, b: V3) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn normalize(v: V3) -> V3 {
    let len = dot(v, v).sqrt().max(1e-6);
    v.map(|c| c / len)
}

fn smoothstep(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn paint_texture() -> Vec<Rgb> {
    /// 해안선으로 밝힐 폭(텍셀, 1도가 4텍셀)
    const SHORE: usize = 3;
    let mut out = Vec::with_capacity(TEX_W * TEX_H);
    for y in 0..TEX_H {
        let lat = 90.0 - (y as f32 + 0.5) / TEX_H as f32 * 180.0;
        let a = lat.abs();
        for x in 0..TEX_W {
            let c = if is_land(y * TEX_W + x) {
                let near_sea = [
                    (y, (x + SHORE) % TEX_W),
                    (y, (x + TEX_W - SHORE) % TEX_W),
                    ((y + SHORE).min(TEX_H - 1), x),
                    (y.saturating_sub(SHORE), x),
                ]
                .iter()
                .any(|&(y, x)| !is_land(y * TEX_W + x));
                let mut c = mix(LAND_WARM, LAND_COLD, smoothstep(15.0, 65.0, a));
                if near_sea {
                    c = mix(c, COAST, 0.6);
                }
                let lon = (x as f32 + 0.5) / TEX_W as f32 * 360.0 - 180.0;
                let greenland = lat > 60.0 && (-58.0..-18.0).contains(&lon);
                let ice = if lat < -60.0 || greenland { 1.0 } else { smoothstep(72.0, 80.0, a) };
                mix(c, ICE, ice)
            } else {
                let c = mix(SEA_WARM, SEA_COLD, smoothstep(10.0, 60.0, a));
                // 북극해의 바다 얼음
                mix(c, ICE, smoothstep(77.0, 84.0, lat) * 0.7)
            };
            out.push(to_rgb(c));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 40, 20);

    fn spot(label: &str, lat: f32, lon: f32) -> Spot {
        Spot { label: label.into(), lat, lon }
    }

    fn draw(lon: f64, tilt: f32, peers: &[Spot]) -> Buffer {
        let mut buf = Buffer::empty(AREA);
        let home = spot("서울", 37.57, 126.98);
        Globe::new().render(AREA, &mut buf, Camera { lon, tilt }, &home, peers, 0.5);
        buf
    }

    #[test]
    fn mask_matches_known_places() {
        for (name, lat, lon, land) in [
            ("대전", 36.3f32, 127.4f32, true),
            ("동해", 39.5, 134.0, false),
            ("브라질", -10.0, -52.0, true),
            ("태평양", 0.0, -150.0, false),
        ] {
            let y = ((90.0 - lat) / 180.0 * TEX_H as f32) as usize;
            let x = ((lon + 180.0) / 360.0 * TEX_W as f32) as usize;
            assert_eq!(is_land(y * TEX_W + x), land, "{name}");
        }
    }

    /// 표시점의 투영과 땅 그림의 투영이 서로 맞아야 점이 제자리에 찍힌다.
    #[test]
    fn spots_land_on_the_texture_they_name() {
        let cam = Camera { lon: 100.0, tilt: 25.0 };
        let view = View::new(AREA, cam);
        let samples = project(AREA.width as usize, AREA.height as usize, cam.tilt);
        for (lat, lon) in [(37.5f32, 127.0f32), (-20.0, 80.0), (25.0, 100.0), (55.0, 60.0)] {
            let (x, y) = view.place(unit(lat, lon)).unwrap();
            let index = y as usize * AREA.width as usize * SX + x as usize;
            let Sample::Sphere { row, col, .. } = samples[index] else { panic!("구 밖") };
            let got_lat = 90.0 - f32::from(row) / TEX_H as f32 * 180.0;
            let got_lon = col / TEX_W as f32 * 360.0 + cam.lon as f32;
            assert!((got_lat - lat).abs() < 3.0 && (got_lon - lon).abs() < 3.0, "{got_lat} {got_lon}");
        }
    }

    #[test]
    fn far_side_is_hidden() {
        let view = View::new(AREA, Camera { lon: 127.0, tilt: 0.0 });
        assert!(view.place(unit(0.0, 127.0)).is_some());
        assert!(view.place(unit(0.0, -53.0)).is_none());
    }

    #[test]
    fn rotation_wraps_and_changes_the_picture() {
        assert_eq!(draw(127.0, 15.0, &[]), draw(127.0 - 360.0, 15.0, &[]));
        assert_ne!(draw(127.0, 15.0, &[]), draw(100.0, 15.0, &[]));
    }

    #[test]
    fn peers_get_a_line_and_a_name() {
        let text = |b: &Buffer| b.content.iter().map(|c| c.symbol()).collect::<String>();
        let braille = |s: &str| s.chars().filter(|c| ('\u{2801}'..='\u{28ff}').contains(c)).count();
        let plain = text(&draw(110.0, 20.0, &[]));
        assert!(plain.contains('◆') && braille(&plain) == 0);
        let with = text(&draw(110.0, 20.0, &[spot("Singapore", 1.35, 103.8)]));
        assert!(with.contains('●') && with.contains("Singapore"));
        assert!(braille(&with) > 3);
    }

    /// 정반대편과 같은 자리처럼 선을 정하기 어려운 곳에서도 멈추지 않는다.
    #[test]
    fn odd_peers_and_sizes_do_not_panic() {
        let peers = [spot("반대편", -37.57, -53.02), spot("같은 곳", 37.57, 126.98), spot("극", 90.0, 0.0)];
        for (w, h) in [(1, 1), (3, 20), (60, 2), (90, 45)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            let cam = Camera { lon: 0.0, tilt: 80.0 };
            Globe::new().render(area, &mut buf, cam, &peers[1], &peers, 0.9);
        }
    }
}
