//! 행성계 그리기. 지금 보는 폴더가 가운데 별이고, 안에 든 항목이 궤도를 도는 행성이다.
//! 행성의 원판 넓이가 용량에 비례한다.

use std::{collections::HashMap, f32::consts::TAU};

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

/// 셀 하나를 나누는 표본 수. 셀은 세로가 두 배 길어서 4x8이면 정사각 표본이 된다.
const SX: usize = 4;
const SY: usize = 8;
/// 궤도면을 비스듬히 본 정도(세로 반지름 / 가로 반지름)
const TILT: f32 = 0.6;
/// 궤도를 도는 속도(초당 라디안). 모두 같이 돌아서 배치가 흐트러지지 않는다.
const TURN: f32 = 0.10;
pub const MAX_PLANETS: usize = 12;

pub const BACKGROUND: Rgb = [7, 7, 16];
pub const STAR: Rgb = [255, 196, 92];

pub type Rgb = [u8; 3];
type Color3 = [f32; 3];

pub const PALETTE: [Rgb; MAX_PLANETS] = [
    [255, 138, 92],
    [96, 190, 255],
    [142, 224, 122],
    [214, 142, 255],
    [255, 208, 96],
    [84, 226, 204],
    [255, 122, 160],
    [132, 152, 255],
    [212, 226, 112],
    [240, 164, 224],
    [120, 214, 160],
    [226, 176, 132],
];

pub struct Planet {
    pub id: u32,
    pub color: Rgb,
    /// 큰 파일이면 바위 행성, 폴더면 줄무늬 행성
    pub rocky: bool,
    pub size: u64,
    pub label: String,
}

pub struct Scene<'a> {
    /// 큰 것부터 최대 MAX_PLANETS개
    pub planets: &'a [Planet],
    /// 작은 파일들이 차지하는 비율(0~1). 소행성 띠의 짙기가 된다.
    pub belt: f32,
    pub selected: Option<u32>,
    pub belt_selected: bool,
    /// 누적 시간(초)
    pub time: f32,
}

#[derive(Clone, Copy)]
struct Shown {
    /// 가장 큰 행성을 1로 본 반지름
    radius: f32,
    /// 가장 바깥 궤도를 1로 본 거리
    orbit: f32,
    angle: f32,
}

struct Body {
    x: f32,
    y: f32,
    depth: f32,
    radius: f32,
    /// None이면 가운데 별
    planet: Option<usize>,
}

#[derive(Default)]
pub struct Space {
    pixels: Vec<Color3>,
    /// 스캔 중 크기가 바뀌어도 부드럽게 따라가도록 지난 프레임 값을 기억한다.
    shown: HashMap<u32, Shown>,
    /// 크기가 그대로면 다시 계산하지 않는 배치 결과
    layout: (Vec<f32>, f32, Vec<Shown>),
}

impl Space {
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, scene: &Scene) {
        if area.is_empty() {
            return;
        }
        let (w, h) = (area.width as usize * SX, area.height as usize * SY);
        self.backdrop(w, h);
        let short = w.min(h) as f32;
        let biggest = short * 0.125;
        let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
        // 가장 바깥 행성과 이름표가 화면 안에 남는 궤도 크기
        let reach = (cx - biggest * 1.1).min((cy - biggest * 1.15 - SY as f32) / TILT).max(1.0);

        self.ease(scene.planets, biggest / reach);
        let mut bodies = vec![Body { x: cx, y: cy, depth: 0.0, radius: short * 0.085, planet: None }];
        for (i, p) in scene.planets.iter().enumerate() {
            let s = self.shown[&p.id];
            let (sin, cos) = (s.angle + scene.time * TURN).sin_cos();
            let a = s.orbit * reach;
            bodies.push(Body {
                x: cx + cos * a,
                y: cy + sin * a * TILT,
                depth: sin * a,
                radius: (s.radius * biggest * (1.0 + 0.08 * sin * s.orbit)).max(3.0),
                planet: Some(i),
            });
            let lit = scene.selected == Some(p.id);
            self.orbit(w, h, (cx, cy), a, if lit { p.color } else { [92, 98, 140] }, if lit { 0.6 } else { 0.26 });
        }
        self.belt(w, h, (cx, cy), reach * 1.04, scene);

        bodies.sort_by(|a, b| a.depth.total_cmp(&b.depth));
        for b in &bodies {
            match b.planet {
                None => self.star(w, h, b, scene.time),
                Some(i) => self.planet(w, h, b, &scene.planets[i], (cx, cy), scene),
            }
        }
        self.blit(area, buf, w);
        labels(area, buf, &bodies, scene);
    }

    fn ease(&mut self, planets: &[Planet], scale: f32) {
        let max = planets.iter().map(|p| p.size).max().unwrap_or(1).max(1) as f32;
        let radii: Vec<f32> = planets.iter().map(|p| (p.size as f32 / max).sqrt()).collect();
        if self.layout.0 != radii || self.layout.1 != scale {
            let places = arrange(&radii, scale);
            self.layout = (radii, scale, places);
        }
        let mut next = HashMap::new();
        for (p, &target) in planets.iter().zip(&self.layout.2) {
            let s = self.shown.get(&p.id).map_or(Shown { radius: 0.0, ..target }, |old| Shown {
                radius: old.radius + (target.radius - old.radius) * 0.14,
                orbit: old.orbit + (target.orbit - old.orbit) * 0.14,
                angle: old.angle + turn(old.angle, target.angle) * 0.14,
            });
            next.insert(p.id, s);
        }
        self.shown = next;
    }

    fn backdrop(&mut self, w: usize, h: usize) {
        self.pixels.clear();
        self.pixels.resize(w * h, BACKGROUND.map(f32::from));
        // 사분면 한 칸(2x4 표본)에 별 하나가 딱 맞게 들어간다.
        for y in (0..h).step_by(SY / 2) {
            for x in (0..w).step_by(SX / 2) {
                let n = hash(x as u32, y as u32);
                if n.is_multiple_of(97) {
                    let v = 0.12 + (n >> 8 & 0xff) as f32 / 255.0 * 0.5;
                    let tint = if n >> 16 & 1 == 0 { [200.0, 214.0, 255.0] } else { [255.0, 226.0, 196.0] };
                    self.dot(w, h, x as f32, y as f32, tint, v);
                }
            }
        }
    }

    /// 사분면 한 칸을 색으로 섞는다.
    fn dot(&mut self, w: usize, h: usize, x: f32, y: f32, c: Color3, alpha: f32) {
        if x < 0.0 || y < 0.0 || x >= w as f32 || y >= h as f32 {
            return;
        }
        let (x, y) = (x as usize / 2 * 2, y as usize / 4 * 4);
        for py in y..(y + 4).min(h) {
            for px in x..(x + 2).min(w) {
                blend(&mut self.pixels[py * w + px], c, alpha);
            }
        }
    }

    fn orbit(&mut self, w: usize, h: usize, (cx, cy): (f32, f32), a: f32, c: Rgb, alpha: f32) {
        let steps = (a * TAU / 2.0) as usize;
        let mut last = (usize::MAX, usize::MAX);
        for i in 0..steps {
            let (sin, cos) = (i as f32 / steps as f32 * TAU).sin_cos();
            let (x, y) = (cx + cos * a, cy + sin * a * TILT);
            let cell = (x.max(0.0) as usize / 2, y.max(0.0) as usize / 4);
            if cell != last {
                // 먼 쪽은 흐리게 해서 기울어진 면처럼 보이게 한다.
                self.dot(w, h, x, y, c.map(f32::from), alpha * (0.72 + 0.28 * sin));
                last = cell;
            }
        }
    }

    fn belt(&mut self, w: usize, h: usize, center: (f32, f32), reach: f32, scene: &Scene) {
        if scene.belt <= 0.0 {
            return;
        }
        let count = 24 + (scene.belt.min(1.0).sqrt() * 240.0) as u32;
        let (c, alpha) = if scene.belt_selected { ([255.0; 3], 0.9) } else { ([176.0, 160.0, 140.0], 0.55) };
        for i in 0..count {
            let n = hash(i, 7);
            let unit = |shift: u32| (n >> shift & 0x3ff) as f32 / 1023.0;
            let a = reach * (0.19 + 0.06 * unit(0)) / 0.9;
            let (sin, cos) = (unit(10) * TAU + scene.time * 0.22).sin_cos();
            self.dot(w, h, center.0 + cos * a, center.1 + sin * a * TILT, c, alpha * (0.4 + 0.6 * unit(20)));
        }
    }

    fn star(&mut self, w: usize, h: usize, b: &Body, time: f32) {
        let pulse = 1.0 + 0.04 * (time * 1.7).sin();
        let glow = b.radius * 3.2;
        self.disc(w, h, b.x, b.y, glow, |dx, dy, under| {
            let r = (dx * dx + dy * dy).sqrt() / b.radius;
            if r < 1.0 {
                let grain = (dx * 0.5 + time).sin() * (dy * 0.45 - time * 0.7).sin() * 10.0;
                let core = 1.0 - r * r * 0.45;
                Some([255.0, 176.0 + 70.0 * core + grain, 60.0 + 150.0 * core * core + grain])
            } else {
                let mut c = under;
                let fade = 1.0 - (r - 1.0) / 2.2;
                blend(&mut c, STAR.map(f32::from), (0.55 * pulse * fade.max(0.0).powi(3)).min(1.0));
                Some(c)
            }
        });
    }

    fn planet(&mut self, w: usize, h: usize, b: &Body, p: &Planet, star: (f32, f32), scene: &Scene) {
        let base = p.color.map(f32::from);
        let seed = hash(p.id, 91) % 1000;
        let wave = seed as f32 * 0.37;
        let bands = 3.0 + (seed % 5) as f32;
        // 별빛에 정면 조명을 섞어 앞쪽 행성도 어둡지 않게 한다.
        let to_star = normalize([star.0 - b.x, star.1 - b.y, -b.depth * 0.8]);
        let light = normalize([to_star[0] * 0.9 - 0.25, to_star[1] * 0.9 - 0.35, to_star[2] * 0.5 + 0.9]);
        let spin = scene.time * 0.5;
        let r = b.radius;
        let selected = scene.selected == Some(p.id);
        let halo = if selected { 1.0 + 5.0 / r } else { 1.0 };
        self.disc(w, h, b.x, b.y, r * halo, |dx, dy, under| {
            let (x, y) = (dx / r, dy / r);
            let r2 = x * x + y * y;
            if r2 >= 1.0 {
                let mut c = under;
                blend(&mut c, [255.0; 3], 0.75);
                return Some(c);
            }
            let z = (1.0 - r2).sqrt();
            let lon = x.atan2(z) + spin;
            let tone = if p.rocky {
                0.72 + 0.28 * (lon * 5.0 + wave).sin() * (y * 9.0 + wave).cos()
            } else {
                0.80 + 0.20 * (y * bands * 2.2 + wave + 0.35 * (lon * 2.0 + y * 4.0).sin()).sin()
            };
            let facing = x * light[0] + y * light[1] + z * light[2];
            let lit = 0.24 + 0.86 * facing.max(0.0);
            let rim = (1.0 - z).powi(3) * 0.35;
            Some(base.map(|c| {
                let c = if p.rocky { c * 0.6 + 60.0 } else { c };
                (c * tone * lit + (c * 0.5 + 120.0) * rim).min(255.0)
            }))
        });
    }

    /// 원 안의 표본마다 색을 정한다. 닫힌 함수에는 중심에서의 거리와 밑색이 간다.
    fn disc(
        &mut self,
        w: usize,
        h: usize,
        cx: f32,
        cy: f32,
        r: f32,
        paint: impl Fn(f32, f32, Color3) -> Option<Color3>,
    ) {
        let clamp = |v: f32, max: usize| v.clamp(0.0, max as f32) as usize;
        for y in clamp(cy - r, h)..clamp(cy + r + 1.0, h) {
            for x in clamp(cx - r, w)..clamp(cx + r + 1.0, w) {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if dx * dx + dy * dy < r * r {
                    let px = &mut self.pixels[y * w + x];
                    if let Some(c) = paint(dx, dy, *px) {
                        *px = c;
                    }
                }
            }
        }
    }

    fn blit(&self, area: Rect, buf: &mut Buffer, stride: usize) {
        for cy in 0..area.height as usize {
            for cx in 0..area.width as usize {
                let origin = cy * SY * stride + cx * SX;
                let mut quad = [[0.0f32; 3]; 4];
                for y in 0..SY {
                    for x in 0..SX {
                        let c = self.pixels[origin + y * stride + x];
                        let q = &mut quad[(y / (SY / 2)) * 2 + x / (SX / 2)];
                        for i in 0..3 {
                            q[i] += c[i];
                        }
                    }
                }
                let n = (SX * SY / 4) as f32;
                let (glyph, fg, bg) = fit_quadrants(quad.map(|q| q.map(|v| v / n)));
                let cell = &mut buf[(area.x + cx as u16, area.y + cy as u16)];
                cell.set_char(glyph).set_fg(color(fg)).set_bg(color(bg));
            }
        }
    }
}

/// 두 각도 사이의 가까운 쪽 차이.
fn turn(from: f32, to: f32) -> f32 {
    (to - from + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0
}

/// 큰 것부터 하나씩, 이미 놓인 행성과 별에서 가장 덜 붙는 자리에 둔다.
/// `scale`은 궤도 크기에 견준 가장 큰 행성의 반지름. 자리가 모자라면 모두 같은 비율로 줄인다.
fn arrange(radii: &[f32], scale: f32) -> Vec<Shown> {
    const STAR_ROOM: f32 = 0.30;
    const GAP: f32 = 0.03;
    let mut shrink = 1.0;
    loop {
        let mut out: Vec<Shown> = Vec::with_capacity(radii.len());
        let mut fits = true;
        for (i, &full) in radii.iter().enumerate() {
            let r = full * shrink;
            // 궤도면이 기울어 보이므로 세로로 눌려도 안 겹치는 거리를 요구한다.
            let need = |other: f32| (r + other) * 1.08 * scale / TILT;
            let wish = 1.0 - 0.5 * i as f32 / radii.len() as f32;
            let mut best = (f32::MIN, f32::MIN, Shown { radius: r, orbit: 1.0, angle: 0.0 });
            for ring in 0..14 {
                let orbit = 0.35 + 0.05 * ring as f32;
                for step in 0..72 {
                    let angle = step as f32 / 72.0 * TAU;
                    let clear = out
                        .iter()
                        .map(|o| {
                            let d2 = orbit * orbit + o.orbit * o.orbit
                                - 2.0 * orbit * o.orbit * (angle - o.angle).cos();
                            d2.max(0.0).sqrt() - need(o.radius)
                        })
                        .fold(orbit - STAR_ROOM - r * scale / TILT, f32::min);
                    let score = clear.min(0.25) - (orbit - wish).abs() * 0.3;
                    // 겹치지 않는 자리끼리는 원하는 궤도에 가까운 쪽을, 아니면 덜 겹치는 쪽을 고른다.
                    let rank = if clear >= GAP { (1.0, score) } else { (clear.min(0.0), score) };
                    if rank > (best.0, best.1) {
                        best = (rank.0, rank.1, Shown { radius: r, orbit, angle });
                    }
                }
            }
            fits &= best.0 == 1.0;
            out.push(best.2);
        }
        if fits || shrink < 0.3 {
            return out;
        }
        shrink *= 0.93;
    }
}

/// 행성 아래에 이름을 적는다. 고른 행성, 큰 행성 순으로 자리를 차지하고 겹치면 건너뛴다.
fn labels(area: Rect, buf: &mut Buffer, bodies: &[Body], scene: &Scene) {
    let mut order: Vec<(&Body, usize)> = bodies.iter().filter_map(|b| b.planet.map(|i| (b, i))).collect();
    order.sort_by_key(|&(_, i)| (scene.selected != Some(scene.planets[i].id), i));
    let mut taken: Vec<Rect> = Vec::new();
    // 좁은 화면에서는 이름표가 행성을 가리지 않게 몇 개만 단다.
    order.truncate((area.area() as usize / 280).max(2));
    for (b, i) in order {
        let p = &scene.planets[i];
        let selected = scene.selected == Some(p.id);
        let room = if selected { 30 } else { 16 }.min(area.width as usize);
        let text = crate::ui::clip(&p.label, room);
        let width = crate::ui::width(&text) as u16;
        let x = (b.x / SX as f32) as i32 - i32::from(width) / 2;
        let x = x.clamp(0, i32::from(area.width - width)) as u16 + area.x;
        let y = ((b.y + b.radius) / SY as f32) as i32 + 1;
        let y = y.clamp(0, i32::from(area.height) - 1) as u16 + area.y;
        let rect = Rect { x, y, width, height: 1 };
        let wide = Rect { x: x.saturating_sub(1), width: width + 2, ..rect };
        if width == 0 || taken.iter().any(|t| t.intersects(wide)) {
            continue;
        }
        let style = ratatui::style::Style::new()
            .bg(color(BACKGROUND))
            .fg(if selected { Color::White } else { color(p.color) });
        // 앞 칸에서 시작한 두 칸 글자가 없으므로 그대로 덮어써도 깨지지 않는다.
        buf.set_stringn(x, y, &text, width as usize, style);
        taken.push(rect);
    }
}

fn blend(px: &mut Color3, c: Color3, alpha: f32) {
    for i in 0..3 {
        px[i] += (c[i] - px[i]) * alpha;
    }
}

fn color([r, g, b]: Rgb) -> Color {
    Color::Rgb(r, g, b)
}

fn hash(a: u32, b: u32) -> u32 {
    let mut n = a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca77);
    n = (n ^ n >> 15).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ n >> 12).wrapping_mul(0x297a_2d39);
    n ^ n >> 15
}

fn normalize(v: Color3) -> Color3 {
    let len = v.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-6);
    v.map(|c| c / len)
}

/// 네 칸의 색을 글자색과 배경색 두 개로 나누는 방법 중 오차가 가장 작은 것을 고른다.
fn fit_quadrants(quad: [Color3; 4]) -> (char, Rgb, Rgb) {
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
    let to_rgb = |c: Color3| c.map(|v| v.clamp(0.0, 255.0) as u8);
    (GLYPHS[best.1], to_rgb(best.2), to_rgb(best.3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planets(sizes: &[u64]) -> Vec<Planet> {
        sizes
            .iter()
            .enumerate()
            .map(|(i, &size)| Planet { id: i as u32 + 1, color: PALETTE[i], rocky: i % 2 == 1, size, label: format!("폴더{i}") })
            .collect()
    }

    /// 원판 넓이가 용량에 비례해야 하므로 용량이 4배면 반지름은 2배다.
    #[test]
    fn disc_area_follows_size() {
        let mut space = Space::default();
        let p = planets(&[400, 100, 25]);
        for _ in 0..200 {
            space.ease(&p, 0.35);
        }
        let r = |id| space.shown[&id].radius;
        assert!((r(1) / r(2) - 2.0).abs() < 0.01 && (r(2) / r(3) - 2.0).abs() < 0.01);
    }

    #[test]
    fn planets_never_overlap_while_turning() {
        let scale = 0.35;
        for radii in [vec![1.0; 12], vec![1.0, 0.8, 0.5, 0.42, 0.39, 0.24, 0.21, 0.2, 0.15, 0.14, 0.13, 0.11], vec![1.0, 1.0]] {
            let places = arrange(&radii, scale);
            for t in 0..90 {
                let at: Vec<_> = places
                    .iter()
                    .map(|s| {
                        let (sin, cos) = (s.angle + t as f32 / 90.0 * TAU).sin_cos();
                        (cos * s.orbit, sin * s.orbit * TILT, s.radius * scale)
                    })
                    .collect();
                for (i, a) in at.iter().enumerate() {
                    for b in &at[..i] {
                        assert!((a.0 - b.0).hypot(a.1 - b.1) >= a.2 + b.2, "{radii:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn draws_at_any_size_and_moves() {
        let p = planets(&[900, 500, 300, 100, 5, 1, 0]);
        for (w, h) in [(1, 1), (3, 40), (90, 2), (80, 38), (200, 90)] {
            let area = Rect::new(0, 0, w, h);
            let mut shots = Vec::new();
            for time in [0.0, 3.0] {
                let mut space = Space::default();
                let mut buf = Buffer::empty(area);
                let scene = Scene { planets: &p, belt: 0.2, selected: Some(2), belt_selected: false, time };
                for _ in 0..30 {
                    space.render(area, &mut buf, &scene);
                }
                shots.push(buf);
            }
            if w >= 80 && h >= 38 {
                assert_ne!(shots[0], shots[1]);
            }
        }
    }

    #[test]
    fn quadrants_split_two_colors_exactly() {
        let (a, b) = ([200.0, 10.0, 10.0], [10.0, 10.0, 200.0]);
        assert_eq!(fit_quadrants([a, a, b, b]), ('▀', [200, 10, 10], [10, 10, 200]));
        assert_eq!(fit_quadrants([a, a, a, a]).0, ' ');
    }
}
