//! 레이더 화면. 세 칸(연결, 시작 프로그램, 포트)으로 나뉘고, 가운데가 이 PC 다.
//! 새것일수록 가운데 가까이에 찍힌다.

use crate::{collect::Level, store::Kind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
};
use std::{f32::consts::TAU, hash::Hasher};

type Rgb = [f32; 3];

pub const BACKGROUND: (u8, u8, u8) = (4, 12, 9);
const DISC: Rgb = [5.0, 24.0, 17.0];
const SWEEP: Rgb = [24.0, 150.0, 84.0];
const GRID: Rgb = [22.0, 84.0, 58.0];
const EDGE: Rgb = [52.0, 170.0, 112.0];
const KNOWN: Rgb = [96.0, 214.0, 150.0];
const NEW: Rgb = [255.0, 206.0, 84.0];
const ALERT: Rgb = [255.0, 92.0, 84.0];
/// 바깥 원의 크기. 칸 이름이 들어갈 자리를 남긴다.
const FILL: f32 = 0.94;
/// 빛줄기가 남기는 꼬리(한 바퀴에 대한 비율)
const TAIL: f32 = 0.3;
/// 경고, 새것, 아는 것을 나누는 원
const RINGS: [f32; 3] = [0.36, 0.64, 1.0];
/// 셀 하나에 들어가는 점자 점
const DOTS: (usize, usize) = (2, 4);
/// 점자 점의 비트 순서: 왼쪽 열 1,2,3,7번, 오른쪽 열 4,5,6,8번
const BRAILLE: [u8; 8] = [0x01, 0x08, 0x02, 0x10, 0x04, 0x20, 0x40, 0x80];

pub struct Blip {
    /// 12시부터 시계 방향으로 잰 각도(0~1)
    angle: f32,
    /// 가운데 0, 바깥 원 1
    radius: f32,
    level: Level,
    live: bool,
    label: String,
    selected: bool,
}

impl Blip {
    /// 같은 것은 늘 같은 방향에 찍힌다.
    pub fn new(kind: Kind, key: &str, level: Level, live: bool, label: &str, selected: bool) -> Self {
        let mut hash = std::hash::DefaultHasher::new();
        hash.write(key.as_bytes());
        let hash = hash.finish();
        let unit = |bits: u64| (bits & 0xffff) as f32 / 65535.0;
        let (near, far) = match level {
            Level::Alert => (0.16, 0.30),
            Level::New => (0.43, 0.58),
            Level::Known => (0.71, 0.95),
        };
        Self {
            angle: (sector(kind) + 0.06 + 0.88 * unit(hash)) / 3.0,
            radius: near + (far - near) * unit(hash >> 16),
            level,
            live,
            label: label.to_owned(),
            selected,
        }
    }
}

fn sector(kind: Kind) -> f32 {
    match kind {
        Kind::Conn => 0.0,
        Kind::Start => 1.0,
        Kind::Port => 2.0,
    }
}

#[derive(Default)]
pub struct Radar {
    size: (u16, u16),
    /// 셀마다 원과 칸막이가 지나는 점자 점, 바깥 원인지
    grid: Vec<(u8, bool)>,
}

/// 화면 좌표와 원 안 좌표를 오간다.
struct Map {
    center: (f32, f32),
    radius: f32,
}

impl Map {
    fn new(w: u16, h: u16) -> Self {
        // 셀은 세로가 두 배 길어서 가로를 반으로 센다.
        let (w, h) = (f32::from(w) / 2.0, f32::from(h));
        Self { center: (w / 2.0, h / 2.0), radius: w.min(h) / 2.0 * FILL }
    }

    /// 셀 좌표 → (각도, 거리)
    fn polar(&self, x: f32, y: f32) -> (f32, f32) {
        let (dx, dy) = ((x / 2.0 - self.center.0) / self.radius, (y - self.center.1) / self.radius);
        ((dx.atan2(-dy) / TAU).rem_euclid(1.0), dx.hypot(dy))
    }

    fn cell(&self, angle: f32, radius: f32) -> (f32, f32) {
        let (sin, cos) = (angle * TAU).sin_cos();
        let r = radius * self.radius;
        ((self.center.0 + sin * r) * 2.0, self.center.1 - cos * r)
    }
}

impl Radar {
    /// `sweep`은 빛줄기의 각도(0~1), `count`는 종류마다 지금 있는 개수를 돌려준다.
    pub fn render(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        sweep: f32,
        blips: &[Blip],
        count: impl Fn(Kind) -> usize,
    ) {
        if area.is_empty() {
            return;
        }
        let map = Map::new(area.width, area.height);
        if self.size != (area.width, area.height) {
            self.size = (area.width, area.height);
            self.grid = grid(&map, area.width as usize, area.height as usize);
        }
        for cy in 0..area.height {
            for cx in 0..area.width {
                let part = |i: u16| {
                    let (dx, dy) = (f32::from(i % 2), f32::from(i / 2));
                    disc(&map, f32::from(cx) + 0.25 + 0.5 * dx, f32::from(cy) + 0.25 + 0.5 * dy, sweep)
                };
                let quad = [part(0), part(1), part(2), part(3)];
                let (mask, edge) = self.grid[cy as usize * area.width as usize + cx as usize];
                let cell = &mut buf[(area.x + cx, area.y + cy)];
                if mask == 0 {
                    let (glyph, fg, bg) = fit_quadrants(quad);
                    cell.set_char(glyph).set_fg(color(fg)).set_bg(color(bg));
                    continue;
                }
                let (angle, _) = map.polar(f32::from(cx) + 0.5, f32::from(cy) + 0.5);
                let line = mix(if edge { EDGE } else { GRID }, KNOWN, glow(angle, sweep) * 0.6);
                cell.set_char(char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' '))
                    .set_fg(color(line))
                    .set_bg(color(average(&quad)));
            }
        }
        let mut taken: Vec<Rect> = Vec::new();
        self.sectors(area, buf, &map, &mut taken, count);
        self.blips(area, buf, &map, sweep, blips, &mut taken);
        let (x, y) = (area.x + area.width / 2, area.y + area.height / 2);
        buf[(x, y)].set_char('◆').set_fg(Color::White);
    }

    fn sectors(
        &self,
        area: Rect,
        buf: &mut Buffer,
        map: &Map,
        taken: &mut Vec<Rect>,
        count: impl Fn(Kind) -> usize,
    ) {
        for kind in Kind::ALL {
            let text = format!(" {} {} ", kind.label(), count(kind));
            let width = Span::raw(&text).width() as u16;
            let (x, y) = map.cell((sector(kind) + 0.5) / 3.0, 1.0);
            // 위쪽 두 이름은 원 바깥 모서리로, 아래쪽 이름은 원 위에 걸친다.
            let x = match kind {
                Kind::Port => 0.0,
                Kind::Conn => f32::from(area.width.saturating_sub(width)),
                Kind::Start => x - f32::from(width) / 2.0,
            };
            let y = if kind == Kind::Start { y } else { 0.0 };
            let place = Rect {
                x: area.x + (x.max(0.0) as u16).min(area.width.saturating_sub(width)),
                y: area.y + (y as u16).min(area.height - 1),
                width: width.min(area.width),
                height: 1,
            };
            let style = Style::new().fg(color(KNOWN)).add_modifier(Modifier::BOLD);
            buf.set_stringn(place.x, place.y, &text, place.width as usize, style);
            taken.push(place);
        }
    }

    /// 앞에 온 것부터 이름을 붙이고, 겹치면 점만 남긴다.
    fn blips(
        &self,
        area: Rect,
        buf: &mut Buffer,
        map: &Map,
        sweep: f32,
        blips: &[Blip],
        taken: &mut Vec<Rect>,
    ) {
        let place = |b: &Blip| {
            let (x, y) = map.cell(b.angle, b.radius);
            (area.x + (x as u16).min(area.width - 1), area.y + (y as u16).min(area.height - 1))
        };
        // 중요한 점이 위에 오도록 뒤에서부터 그린다.
        for b in blips.iter().rev() {
            let (x, y) = place(b);
            let light = 0.45 + 0.55 * glow(b.angle, sweep);
            let (glyph, base) = match (b.level, b.live) {
                (Level::Known, _) => ('•', KNOWN),
                (Level::New, true) => ('◆', NEW),
                (Level::New, false) => ('◇', NEW),
                (Level::Alert, true) => ('◆', ALERT),
                (Level::Alert, false) => ('◇', ALERT),
            };
            // 새것은 빛줄기가 멀어져도 또렷하게 둔다.
            let light = if b.level == Level::Known { light } else { light.max(0.8) };
            let cell = &mut buf[(x, y)];
            cell.set_char(glyph).set_fg(color(base.map(|v| v * light)));
        }
        let (chosen, rest): (Vec<&Blip>, Vec<&Blip>) = blips.iter().partition(|b| b.selected);
        for b in chosen.into_iter().chain(rest) {
            if b.level == Level::Known && !b.selected {
                continue;
            }
            let (x, y) = place(b);
            // 새것은 골라도 경고인지 알 수 있게 점의 색을 그대로 둔다.
            if b.selected && b.level == Level::Known {
                buf[(x, y)].set_fg(Color::White).modifier.insert(Modifier::BOLD);
            }
            let width = Span::raw(&b.label).width() as u16;
            let right = Rect { x: x + 2, y, width, height: 1 };
            let left = Rect { x: x.saturating_sub(width + 1), ..right };
            let fits = |r: &Rect| {
                r.x >= area.x && r.right() <= area.right() && !taken.iter().any(|t| t.intersects(*r))
            };
            let spot = [(right, true), (left, x > area.x + width)]
                .into_iter()
                .find_map(|(r, ok)| (ok && fits(&r)).then_some(r));
            if let Some(r) = spot {
                let fg = match b.level {
                    _ if b.selected => Color::White,
                    Level::Alert => color(ALERT),
                    Level::New => color(NEW),
                    Level::Known => color(KNOWN),
                };
                buf.set_string(r.x, r.y, &b.label, Style::new().fg(fg).add_modifier(Modifier::BOLD));
                taken.push(r);
            }
        }
    }
}

/// 빛줄기가 막 지나간 곳이 1, 꼬리 끝이 0이다.
fn glow(angle: f32, sweep: f32) -> f32 {
    let behind = (sweep - angle).rem_euclid(1.0);
    if behind < TAIL { (1.0 - behind / TAIL).powi(2) } else { 0.0 }
}

fn disc(map: &Map, x: f32, y: f32, sweep: f32) -> Rgb {
    let (angle, r) = map.polar(x, y);
    if r > 1.0 {
        let (r, g, b) = BACKGROUND;
        return [r.into(), g.into(), b.into()];
    }
    let base = DISC.map(|v| v * (1.0 - 0.35 * r));
    // 빛줄기 앞쪽 가장자리가 계단처럼 보이지 않도록 반 칸쯤 흐린다.
    let ahead = (angle - sweep).rem_euclid(1.0) * TAU * r * map.radius;
    let light = glow(angle, sweep).max(1.0 - ahead / 0.5);
    mix(base, SWEEP, light * 0.8)
}

fn grid(map: &Map, w: usize, h: usize) -> Vec<(u8, bool)> {
    let mut out = vec![(0u8, false); w * h];
    let mut dot = |angle: f32, radius: f32, edge: bool| {
        let (x, y) = map.cell(angle, radius);
        let (px, py) = (x * DOTS.0 as f32, y * DOTS.1 as f32);
        if px < 0.0 || py < 0.0 {
            return;
        }
        let (px, py) = (px as usize, py as usize);
        let (cx, cy) = (px / DOTS.0, py / DOTS.1);
        if cx < w && cy < h {
            let cell = &mut out[cy * w + cx];
            cell.0 |= BRAILLE[py % DOTS.1 * 2 + px % DOTS.0];
            cell.1 |= edge;
        }
    };
    // 점자 점 하나는 셀 높이의 1/4 이라 이만큼이면 빈틈없이 이어진다.
    let steps = (map.radius * DOTS.1 as f32 * TAU).ceil() as usize;
    for r in RINGS {
        for i in 0..steps {
            dot(i as f32 / steps as f32, r, r == 1.0);
        }
    }
    for s in 0..3 {
        // 칸막이는 점선으로 그어 원과 구분한다.
        for i in (0..steps / 6).filter(|i| i % 4 < 2) {
            dot(s as f32 / 3.0, i as f32 * 6.0 / steps as f32, false);
        }
    }
    out
}

fn average(all: &[Rgb]) -> Rgb {
    std::array::from_fn(|k| all.iter().map(|c| c[k]).sum::<f32>() / all.len().max(1) as f32)
}

/// 네 칸의 색을 글자색과 배경색 두 개로 나누는 방법 중 오차가 가장 작은 것을 고른다.
fn fit_quadrants(quad: [Rgb; 4]) -> (char, Rgb, Rgb) {
    // 비트: 1 왼쪽 위, 2 오른쪽 위, 4 왼쪽 아래, 8 오른쪽 아래
    const GLYPHS: [char; 8] = [' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛'];
    let mut best = (f32::MAX, ' ', quad[0], quad[0]);
    for (mask, glyph) in GLYPHS.into_iter().enumerate() {
        let mut sums = [([0.0f32; 3], 0.0f32); 2];
        for (i, q) in quad.iter().enumerate() {
            let side = &mut sums[mask >> i & 1];
            side.0 = std::array::from_fn(|k| side.0[k] + q[k]);
            side.1 += 1.0;
        }
        let [bg, fg] = sums.map(|(sum, n)| sum.map(|v| v / n.max(1.0)));
        let miss = |(i, q): (usize, &Rgb)| {
            let c = if mask >> i & 1 == 1 { fg } else { bg };
            (0..3).map(|k| (q[k] - c[k]).powi(2)).sum::<f32>()
        };
        let error: f32 = quad.iter().enumerate().map(miss).sum();
        if error + 0.5 < best.0 {
            best = (error, glyph, fg, bg);
        }
    }
    (best.1, best.2, best.3)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn color(c: Rgb) -> Color {
    let [r, g, b] = c.map(|v| v.clamp(0.0, 255.0) as u8);
    Color::Rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_run_clockwise_from_the_top() {
        let m = Map::new(80, 40);
        let (x, y) = m.cell(0.25, 1.0);
        assert!(x > 60.0 && (y - 20.0).abs() < 0.01);
        for (a, r) in [(0.0, 0.5), (0.1, 0.9), (0.6, 0.3), (0.99, 1.0)] {
            let (x, y) = m.cell(a, r);
            let (a2, r2) = m.polar(x, y);
            assert!((a - a2).abs() < 1e-3 && (r - r2).abs() < 1e-3, "{a} {a2}");
        }
    }

    #[test]
    fn blips_stay_in_their_sector_and_ring() {
        for i in 0..200 {
            let key = format!("열쇠{i}");
            for (kind, from) in [(Kind::Conn, 0.0), (Kind::Start, 1.0 / 3.0), (Kind::Port, 2.0 / 3.0)] {
                let b = Blip::new(kind, &key, Level::Alert, true, "", false);
                assert!(b.angle > from && b.angle < from + 1.0 / 3.0);
                assert!(b.radius < RINGS[0]);
                let r = Blip::new(kind, &key, Level::New, true, "", false).radius;
                assert!(r > RINGS[0] && r < RINGS[1]);
                assert!(Blip::new(kind, &key, Level::Known, true, "", false).radius > RINGS[1]);
            }
        }
    }

    #[test]
    fn glow_trails_behind_the_sweep() {
        assert_eq!(glow(0.5, 0.5), 1.0);
        assert!(glow(0.45, 0.5) > glow(0.3, 0.5));
        assert_eq!(glow(0.55, 0.5), 0.0);
        // 12시를 넘어가도 꼬리가 이어진다.
        assert!(glow(0.98, 0.02) > 0.5);
    }
}
