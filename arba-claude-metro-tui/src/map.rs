//! 노선도: 역의 자리, 노선, 길 찾기와 반 칸 단위 그림판.

use std::collections::VecDeque;

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

pub type Rgb = [u8; 3];
pub type Point = (f32, f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hub {
    Think,
    Search,
    Read,
    Edit,
    Run,
    Test,
    Git,
    Web,
    Talk,
    Helper,
    Plan,
    Depot,
}

use Hub::*;

/// 역 이름과 지도 안의 자리(0~1).
pub const HUBS: [(Hub, &str, f32, f32); 12] = [
    (Think, "생각", 0.37, 0.47),
    (Search, "검색", 0.41, 0.10),
    (Read, "읽기", 0.65, 0.10),
    (Edit, "수정", 0.65, 0.47),
    (Run, "실행", 0.70, 0.82),
    (Test, "시험", 0.91, 0.58),
    (Git, "Git", 0.91, 0.24),
    (Web, "웹", 0.17, 0.10),
    (Talk, "대화", 0.09, 0.47),
    (Helper, "위임", 0.28, 0.82),
    (Plan, "정리", 0.49, 0.82),
    (Depot, "차량기지", 0.09, 0.82),
];

/// 노선 색과 잇는 역. 두 노선이 같은 구간을 쓰면 겹쳐 그려지므로 구간마다 노선은 하나다.
pub const LINES: [(Rgb, &[Hub]); 5] = [
    ([0x26, 0x3c, 0x96], &[Depot, Talk, Think, Edit, Test]),
    ([0x2f, 0xa8, 0x4f], &[Think, Search, Read, Edit, Run, Plan, Think]),
    ([0xef, 0x7c, 0x1c], &[Web, Think, Helper, Depot]),
    ([0x2b, 0xa3, 0xdb], &[Read, Git, Test, Run]),
    ([0x8e, 0x4f, 0xb5], &[Talk, Web, Search]),
];

/// 강이 흐르는 자리.
const RIVER: [Point; 6] =
    [(-0.05, 0.60), (0.20, 0.68), (0.45, 0.64), (0.62, 0.68), (0.80, 0.42), (1.05, 0.40)];

impl Hub {
    pub fn name(self) -> &'static str {
        HUBS[self as usize].1
    }
}

/// 지나갈 역을 양 끝까지 넣어 돌려준다.
pub fn route(from: Hub, to: Hub) -> Vec<Hub> {
    let mut prev: [Option<Hub>; HUBS.len()] = [None; HUBS.len()];
    let mut queue = VecDeque::from([from]);
    while let Some(at) = queue.pop_front() {
        if at == to {
            break;
        }
        for (_, stops) in LINES {
            for w in stops.windows(2) {
                for (a, b) in [(w[0], w[1]), (w[1], w[0])] {
                    if a == at && b != from && prev[b as usize].is_none() {
                        prev[b as usize] = Some(a);
                        queue.push_back(b);
                    }
                }
            }
        }
    }
    let mut out = vec![to];
    while let Some(p) = prev[out[out.len() - 1] as usize] {
        out.push(p);
    }
    out.reverse();
    out
}

/// 화면 크기에 맞춘 역의 자리.
#[derive(Clone, Copy, PartialEq)]
pub struct Size {
    pub w: u16,
    pub h: u16,
}

impl Size {
    /// 역이 놓이는 칸.
    pub fn cell(self, hub: Hub) -> (u16, u16) {
        let (_, _, x, y) = HUBS[hub as usize];
        // 첫 줄은 역 이름, 아래 두 줄은 열차 번호 자리로 남긴다.
        let y = 1.0 + y * f32::from(self.h.saturating_sub(2));
        ((x * f32::from(self.w)) as u16, y as u16)
    }

    fn point(self, hub: Hub) -> Point {
        let (x, y) = self.cell(hub);
        (f32::from(x) + 0.5, f32::from(y) * 2.0 + 1.0)
    }

    /// 두 역 사이의 선. 노선도답게 가로, 세로, 45도로만 꺾는다.
    pub fn track(self, a: Hub, b: Hub) -> [Point; 4] {
        let (p, q) = (self.point(a), self.point(b));
        let (dx, dy) = (q.0 - p.0, q.1 - p.1);
        let diagonal = dx.abs().min(dy.abs());
        let (sx, sy) = (dx.signum() * diagonal, dy.signum() * diagonal);
        let rest = ((dx - sx) / 2.0, (dy - sy) / 2.0);
        let m = (p.0 + rest.0, p.1 + rest.1);
        [p, m, (m.0 + sx, m.1 + sy), q]
    }
}

pub fn length(line: &[Point]) -> f32 {
    line.windows(2).map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1)).sum()
}

/// 선을 따라 `at`만큼 간 자리.
pub fn along(line: &[Point], mut at: f32) -> Point {
    for w in line.windows(2) {
        let len = (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        if at <= len && len > 0.0 {
            let t = at.max(0.0) / len;
            return (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t);
        }
        at -= len;
    }
    line.last().copied().unwrap_or_default()
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| {
        (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8
    })
}

pub fn color(c: Rgb) -> Color {
    Color::Rgb(c[0], c[1], c[2])
}

/// 점에서 선분까지의 거리.
fn distance(p: Point, a: Point, b: Point) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (px, py) = (p.0 - a.0, p.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    (px - dx * t).hypot(py - dy * t)
}

/// 글자 한 칸을 위아래 두 점으로 쓰는 그림판.
#[derive(Clone)]
pub struct Canvas {
    w: usize,
    px: Vec<Rgb>,
}

impl Canvas {
    pub fn new(size: Size, fill: Rgb) -> Self {
        let w = usize::from(size.w);
        Self { w, px: vec![fill; w * usize::from(size.h) * 2] }
    }

    /// 가장자리를 부드럽게 한 굵은 선. 점 하나만 주면 동그라미가 된다.
    pub fn path(&mut self, line: &[Point], radius: f32, c: Rgb) {
        let h = self.px.len() / self.w.max(1);
        let range = |of: fn(&Point) -> f32, max: usize| {
            let low = line.iter().map(of).fold(f32::MAX, f32::min) - radius - 1.0;
            let high = line.iter().map(of).fold(f32::MIN, f32::max) + radius + 2.0;
            low.max(0.0) as usize..(high.max(0.0) as usize).min(max)
        };
        for y in range(|p| p.1, h) {
            for x in range(|p| p.0, self.w) {
                let at = (x as f32 + 0.5, y as f32 + 0.5);
                // 마디마다 따로 칠하면 이음매가 진해지므로 가장 가까운 거리로 한 번만 칠한다.
                let far = line
                    .windows(2)
                    .map(|w| distance(at, w[0], w[1]))
                    .fold(line.first().map_or(f32::MAX, |p| distance(at, *p, *p)), f32::min);
                let cover = (radius + 0.5 - far).clamp(0.0, 1.0);
                if cover > 0.0 {
                    let p = &mut self.px[y * self.w + x];
                    *p = mix(*p, c, cover);
                }
            }
        }
    }

    pub fn blit(&self, area: Rect, buf: &mut Buffer) {
        for (i, rows) in self.px.chunks(self.w * 2).enumerate() {
            for x in 0..self.w {
                let at = (area.x + x as u16, area.y + i as u16);
                if let Some(cell) = buf.cell_mut(at) {
                    let (top, low) = (rows[x], rows[x + self.w]);
                    // 두 점이 같으면 빈칸으로 보내 글꼴에 따라 생기는 줄무늬를 막는다.
                    cell.set_symbol(if top == low { " " } else { "▀" });
                    cell.set_fg(color(top)).set_bg(color(low));
                }
            }
        }
    }
}

/// 움직이지 않는 부분: 강, 노선, 역.
pub fn draw_base(size: Size, paper: Rgb, water: Rgb, (ring, core): (Rgb, Rgb)) -> Canvas {
    let mut c = Canvas::new(size, paper);
    let (w, h) = (f32::from(size.w), f32::from(size.h) * 2.0);
    let river = RIVER.map(|(x, y)| (x * w, y * h));
    c.path(&river, h * 0.055, water);
    for (rgb, stops) in LINES {
        let line: Vec<Point> = stops.windows(2).flat_map(|s| size.track(s[0], s[1])).collect();
        c.path(&line, 0.9, rgb);
    }
    for (hub, ..) in HUBS {
        let p = size.point(hub);
        c.path(&[p], 2.6, ring);
        c.path(&[p], 1.5, core);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hubs_are_in_order_and_all_connected() {
        for (i, (hub, ..)) in HUBS.iter().enumerate() {
            assert_eq!(*hub as usize, i);
            for (to, ..) in HUBS {
                let r = route(*hub, to);
                assert_eq!((r[0], r[r.len() - 1]), (*hub, to));
            }
        }
        assert_eq!(route(Think, Edit), [Think, Edit]);
        assert_eq!(route(Edit, Edit), [Edit]);
    }

    #[test]
    fn tracks_turn_only_by_45_degrees() {
        for (w, h) in [(60, 16), (100, 30), (180, 50)] {
            let size = Size { w, h };
            for (_, stops) in LINES {
                for s in stops.windows(2) {
                    let t = size.track(s[0], s[1]);
                    for p in t.windows(2) {
                        let (dx, dy) = ((p[1].0 - p[0].0).abs(), (p[1].1 - p[0].1).abs());
                        assert!(dx < 0.01 || dy < 0.01 || (dx - dy).abs() < 0.01, "{s:?} {t:?}");
                    }
                    assert_eq!(along(&t, length(&t) + 1.0), t[3]);
                }
            }
        }
    }
}
