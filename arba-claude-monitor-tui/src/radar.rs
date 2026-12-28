//! 가운데 레이더. 한 칸을 위아래 두 화소로 써서 정사각형 화소로 그린다.
//!
//! 중심은 관제탑이고, 점이 안쪽에 있을수록 최근에 바뀐 프로젝트다.

use std::{collections::HashMap, f32::consts::TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

pub const BACKGROUND: [u8; 3] = [4, 12, 14];
const GLOW: [f32; 3] = [40.0, 230.0, 130.0];
/// 황금각. 이어지는 번호의 점들이 서로 멀리 떨어진다.
const GOLDEN: f32 = 2.399_963;
/// 바깥 고리 바로 안쪽이 30일이다.
const RINGS: [(f32, &str); 4] =
    [(600.0, "10분"), (3600.0, "1시간"), (86_400.0, "1일"), (604_800.0, "7일")];
const TOWER_ORBIT: f32 = 0.15;

pub struct Blip<'a> {
    pub name: &'a str,
    /// 마지막 변경 뒤 지난 초. 모르면 가장자리에 둔다.
    pub age: Option<f32>,
    pub color: Color,
    pub selected: bool,
    /// 여기서 일하는 세션 색
    pub planes: Vec<Color>,
}

/// 이름마다 방향을 정해 두어 순위가 바뀌어도 점이 튀지 않게 한다.
#[derive(Default)]
pub struct Bearings(HashMap<String, f32>);

impl Bearings {
    pub fn assign<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let mut new: Vec<&str> = names.filter(|n| !self.0.contains_key(*n)).collect();
        new.sort_unstable();
        for name in new {
            let n = self.0.len() as f32;
            self.0.insert(name.to_owned(), (n * GOLDEN) % TAU);
        }
    }

    fn get(&self, name: &str) -> f32 {
        self.0.get(name).copied().unwrap_or(0.0)
    }
}

/// 지난 시간을 반지름(0~1)으로 바꾼다. 최근일수록 간격이 넓은 로그 눈금.
fn distance(age: Option<f32>) -> f32 {
    const MONTH: f32 = 43_200.0;
    let minutes = age.map_or(MONTH, |a| (a.max(0.0) / 60.0).min(MONTH));
    0.3 + 0.66 * minutes.ln_1p() / MONTH.ln_1p()
}

struct Scope {
    area: Rect,
    cx: f32,
    cy: f32,
    r: f32,
}

impl Scope {
    fn new(area: Rect) -> Self {
        let (w, h) = (f32::from(area.width), f32::from(area.height) * 2.0);
        Self { area, cx: w / 2.0, cy: h / 2.0, r: w.min(h) / 2.0 - 0.5 }
    }

    /// 방위각은 위쪽이 0이고 시계 방향으로 커진다.
    fn cell(&self, bearing: f32, dist: f32) -> (u16, u16) {
        let x = self.cx + bearing.sin() * dist * self.r;
        let y = (self.cy - bearing.cos() * dist * self.r) / 2.0;
        (
            self.area.x + (x.max(0.0) as u16).min(self.area.width.saturating_sub(1)),
            self.area.y + (y.max(0.0) as u16).min(self.area.height.saturating_sub(1)),
        )
    }

    fn pixel(&self, px: u16, py: u16, sweep: f32) -> Color {
        let (dx, dy) = (f32::from(px) + 0.5 - self.cx, f32::from(py) + 0.5 - self.cy);
        let d = dx.hypot(dy);
        if d > self.r + 0.5 {
            return Color::Rgb(BACKGROUND[0], BACKGROUND[1], BACKGROUND[2]);
        }
        let mut light = 0.035;
        if dx.abs() < 0.6 || dy.abs() < 0.6 {
            light += 0.05;
        }
        for (age, _) in RINGS {
            light += 0.13 * line(d, distance(Some(age)) * self.r);
        }
        light += 0.45 * line(d, self.r);
        // 바늘이 지나간 자리는 90도에 걸쳐 어두워진다.
        let behind = behind(sweep, dx.atan2(-dy));
        let trail = (1.0 - behind / (TAU / 4.0)).max(0.0);
        light += 0.30 * trail * trail;
        if behind * d < 1.0 {
            light += 0.35;
        }
        let mix = |i: usize| {
            let base = f32::from(BACKGROUND[i]);
            (base + (GLOW[i] - base) * light.min(1.0)) as u8
        };
        Color::Rgb(mix(0), mix(1), mix(2))
    }
}

fn line(d: f32, at: f32) -> f32 {
    (1.0 - (d - at).abs()).max(0.0)
}

/// 바늘이 그 방향을 지난 뒤 돈 각도(0~2π).
fn behind(sweep: f32, bearing: f32) -> f32 {
    (sweep - bearing).rem_euclid(TAU)
}

pub fn render(
    area: Rect,
    buf: &mut Buffer,
    blips: &[Blip],
    tower: &[Color],
    bearings: &Bearings,
    sweep: f32,
    clock: f32,
) {
    if area.width < 8 || area.height < 4 {
        return;
    }
    let scope = Scope::new(area);
    for y in 0..area.height {
        for x in 0..area.width {
            let style = Style::new()
                .fg(scope.pixel(x, y * 2, sweep))
                .bg(scope.pixel(x, y * 2 + 1, sweep));
            buf[(area.x + x, area.y + y)].set_symbol("▀").set_style(style);
        }
    }

    // 먼저 놓은 글자가 자리를 갖는다. 선택한 것, 세션이 있는 것, 최근 것 순서.
    let mut taken = Taken { area, cells: vec![false; area.area() as usize] };
    let mut order: Vec<&Blip> = blips.iter().collect();
    order.sort_by_key(|b| (!b.selected, b.planes.is_empty()));

    let center = scope.cell(0.0, 0.0);
    put(buf, center, "╋", Color::Rgb(220, 255, 235), true);
    taken.mark(center.0, center.1, 1);
    for (i, &color) in tower.iter().enumerate() {
        let at = clock * 0.8 + TAU * i as f32 / tower.len() as f32;
        let p = scope.cell(at, TOWER_ORBIT);
        put(buf, p, "◆", color, true);
        taken.mark(p.0, p.1, 1);
    }
    for b in &order {
        let bearing = bearings.get(b.name);
        let dist = distance(b.age);
        // 관제탑과 프로젝트를 오가는 비행기
        for (i, &color) in b.planes.iter().enumerate() {
            let steps = (dist * scope.r) as usize;
            for s in (2..steps).step_by(2) {
                let p = scope.cell(bearing, s as f32 / scope.r);
                put(buf, p, "·", color, false);
            }
            let phase = clock * 0.25 + i as f32 / b.planes.len() as f32;
            let along = 1.0 - (phase.rem_euclid(1.0) * 2.0 - 1.0).abs();
            let p = scope.cell(bearing, dist * (0.2 + 0.7 * along));
            put(buf, p, "◆", color, true);
            taken.mark(p.0, p.1, 1);
        }
        let (x, y) = scope.cell(bearing, dist);
        taken.mark(x, y, 1);
    }
    for b in &order {
        let bearing = bearings.get(b.name);
        let (x, y) = scope.cell(bearing, distance(b.age));
        let bright = 1.0 - 0.55 * behind(sweep, bearing) / TAU;
        let color = if b.selected { b.color } else { dim(b.color, bright) };
        put(buf, (x, y), if b.selected { "◉" } else { "●" }, color, true);
        let width = crate::ui::width(b.name) as u16;
        // 오른쪽, 왼쪽, 아래, 위 순서로 빈자리를 찾고 없으면 점만 남긴다.
        let half = width / 2;
        let spots = [
            (x.checked_add(2), Some(y)),
            (x.checked_sub(width + 1), Some(y)),
            (x.checked_sub(half), y.checked_add(1)),
            (x.checked_sub(half), y.checked_sub(1)),
        ];
        for (lx, ly) in spots {
            let (Some(lx), Some(ly)) = (lx, ly) else { continue };
            if taken.free(lx, ly, width) {
                let mut style = Style::new().fg(color);
                if b.selected {
                    style = style.add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
                }
                write(buf, lx, ly, b.name, style);
                taken.mark(lx, ly, width);
                break;
            }
        }
    }
    for (age, name) in RINGS {
        let (x, y) = scope.cell(0.0, distance(Some(age)));
        let width = crate::ui::width(name) as u16;
        if taken.free(x + 1, y, width) {
            write(buf, x + 1, y, name, Style::new().fg(Color::Rgb(70, 140, 105)));
            taken.mark(x + 1, y, width);
        }
    }
}

struct Taken {
    area: Rect,
    cells: Vec<bool>,
}

impl Taken {
    fn index(&self, x: u16, y: u16) -> Option<usize> {
        self.area.contains((x, y).into()).then(|| {
            usize::from(y - self.area.y) * usize::from(self.area.width) + usize::from(x - self.area.x)
        })
    }

    fn free(&self, x: u16, y: u16, width: u16) -> bool {
        (x..x.saturating_add(width)).all(|x| self.index(x, y).is_some_and(|i| !self.cells[i]))
    }

    /// 글자끼리 붙지 않도록 양옆 한 칸도 함께 막는다.
    fn mark(&mut self, x: u16, y: u16, width: u16) {
        for x in x.saturating_sub(1)..=x.saturating_add(width) {
            if let Some(i) = self.index(x, y) {
                self.cells[i] = true;
            }
        }
    }
}

/// 반 칸짜리 바탕 위에 글자를 올릴 때는 아래쪽 화소 색을 바탕으로 남긴다.
fn put(buf: &mut Buffer, (x, y): (u16, u16), symbol: &str, color: Color, bold: bool) {
    let mut style = Style::new().fg(color);
    if bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    buf[(x, y)].set_symbol(symbol).set_style(style);
}

fn write(buf: &mut Buffer, x: u16, y: u16, text: &str, style: Style) {
    buf.set_string(x, y, text, style);
}

fn dim(color: Color, by: f32) -> Color {
    match color {
        Color::Rgb(r, g, b) => {
            let f = |v: u8| (f32::from(v) * by) as u8;
            Color::Rgb(f(r), f(g), f(b))
        }
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_is_closer_to_the_tower() {
        assert!((distance(Some(0.0)) - 0.3).abs() < 1e-6);
        assert!(distance(Some(60.0)) < distance(Some(3600.0)));
        assert!((distance(None) - 0.96).abs() < 1e-3);
        assert!(distance(Some(1e12)) <= 0.961);
    }

    #[test]
    fn bearings_stay_when_projects_are_added() {
        let mut b = Bearings::default();
        b.assign(["b", "c"].into_iter());
        let (old_b, old_c) = (b.get("b"), b.get("c"));
        b.assign(["a", "b", "c"].into_iter());
        assert_eq!((b.get("b"), b.get("c")), (old_b, old_c));
        assert_ne!(b.get("a"), old_b);
    }

    #[test]
    fn trail_is_behind_the_needle() {
        assert!(behind(1.0, 0.9) < 0.2);
        assert!(behind(1.0, 1.1) > 6.0);
    }
}
