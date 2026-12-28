//! 미리보기 그림. 그림마다 점 하나의 색을 돌려주는 함수이고, 글자 한 칸에 위아래 두 점을 그린다.
//! 새 그림은 함수를 만들어 SCENES 에 한 줄 더하면 된다.

use std::f32::consts::{PI, TAU};

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

type Rgb = [f32; 3];
/// x 는 가운데가 0 이고 화면 비율만큼 넓다. y 는 위가 -1, 아래가 1.
/// w 는 x 의 최댓값, t 는 초.
#[derive(Clone, Copy)]
pub struct P {
    x: f32,
    y: f32,
    w: f32,
    t: f32,
}
pub type Scene = fn(P) -> Rgb;

const SCENES: [(&str, Scene); 16] = [
    ("globe", globe),
    ("network", network),
    ("earth", earth),
    ("fish", fish),
    ("furnace", furnace),
    ("planets", planets),
    ("matrix", matrix),
    ("radar", radar),
    ("ecg", ecg),
    ("worker", worker),
    ("metro", metro),
    ("tree", tree),
    ("city", city),
    ("spectrum", spectrum),
    ("fireworks", fireworks),
    ("cockpit", cockpit),
];

pub fn find(name: &str) -> Option<Scene> {
    SCENES.iter().find(|s| s.0 == name).map(|s| s.1)
}

/// 열 수 없는 프로그램은 gray 로 흐리게 그린다.
pub fn draw(name: &str, t: f32, gray: bool, area: Rect, buf: &mut Buffer) {
    let scene = find(name).unwrap_or(plasma);
    let (cols, rows) = (area.width as f32, area.height as f32 * 2.0);
    let w = cols / rows;
    let pixel = |cx: u16, py: u16| {
        let x = ((cx as f32 + 0.5) / cols * 2.0 - 1.0) * w;
        let y = (py as f32 + 0.5) / rows * 2.0 - 1.0;
        let mut c = scene(P { x, y, w, t });
        if gray {
            let l = (c[0] * 0.3 + c[1] * 0.6 + c[2] * 0.1) * 0.4 + 0.03;
            c = [l, l * 1.05, l * 1.2];
        }
        let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
        Color::Rgb(r, g, b)
    };
    for row in 0..area.height {
        for col in 0..area.width {
            if let Some(cell) = buf.cell_mut((area.x + col, area.y + row)) {
                cell.set_symbol("▀").set_fg(pixel(col, row * 2)).set_bg(pixel(col, row * 2 + 1));
            }
        }
    }
}

fn mix(a: Rgb, b: Rgb, k: f32) -> Rgb {
    let k = k.clamp(0.0, 1.0);
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
}
fn add(a: Rgb, b: Rgb, k: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + b[i] * k)
}
fn scale(a: Rgb, k: f32) -> Rgb {
    a.map(|v| v * k)
}
/// 0..1 의 고정된 난수
fn hash(x: f32, y: f32) -> f32 {
    ((x * 127.1 + y * 311.7).sin() * 43758.547).rem_euclid(1.0)
}
fn noise(x: f32, y: f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let s = |v: f32| v * v * (3.0 - 2.0 * v);
    let (fx, fy) = (s(x - ix), s(y - iy));
    let row = |j: f32| hash(ix, iy + j) * (1.0 - fx) + hash(ix + 1.0, iy + j) * fx;
    row(0.0) * (1.0 - fy) + row(1.0) * fy
}
fn cloud(x: f32, y: f32) -> f32 {
    noise(x, y) * 0.55 + noise(x * 2.1, y * 2.1) * 0.3 + noise(x * 4.3, y * 4.3) * 0.15
}
/// 가까울수록 1 에 가까운 빛
fn glow(distance: f32, size: f32) -> f32 {
    let k = distance / size;
    1.0 / (1.0 + k * k * k * k)
}
fn segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let k = (((px - a.0) * dx + (py - a.1) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (px - a.0 - dx * k).hypot(py - a.1 - dy * k)
}
fn stars(p: P) -> Rgb {
    let (gx, gy) = ((p.x * 22.0).floor(), (p.y * 22.0).floor());
    let h = hash(gx, gy);
    let v = if h > 0.965 { 0.35 + 0.3 * (p.t * 2.0 + h * 900.0).sin() } else { 0.0 };
    [0.02 + v, 0.03 + v, 0.08 + v]
}
/// 지구본 위의 점이면 (경도, 위도, 밝기)
fn sphere(p: P, speed: f32) -> Option<(f32, f32, f32)> {
    let (x, y) = (p.x / 0.86, p.y / 0.86);
    let z = 1.0 - x * x - y * y;
    (z > 0.0).then(|| {
        let z = z.sqrt();
        let light = (x * -0.5 + y * -0.45 + z * 0.75).max(0.0) * 0.85 + 0.15;
        (x.atan2(z) + p.t * speed, y.asin(), light)
    })
}
fn planet(p: P, sea: Rgb, land: Rgb, halo: Rgb, speed: f32) -> Rgb {
    match sphere(p, speed) {
        Some((lon, lat, light)) => {
            // 경도가 한 바퀴 돌아도 이어지게 원 위에서 무늬를 뽑는다.
            let (a, b) = (lon.sin() * lat.cos() * 1.9, lon.cos() * lat.cos() * 1.9);
            let v = cloud(a + 7.0 + lat * 1.3, b + 3.0 - lat * 1.7);
            scale(if v > 0.52 { land } else { sea }, light)
        }
        None => add(stars(p), halo, glow(p.x.hypot(p.y) - 0.80, 0.13)),
    }
}

fn globe(p: P) -> Rgb {
    planet(p, [0.05, 0.25, 0.6], [0.2, 0.85, 0.6], [0.1, 0.4, 0.8], 0.5)
}

fn network(p: P) -> Rgb {
    let mut c = planet(p, [0.24, 0.1, 0.45], [0.7, 0.4, 0.95], [0.6, 0.25, 0.7], 0.3);
    let spots: [(f32, f32); 5] = [(-0.5, -0.2), (0.45, -0.45), (0.3, 0.45), (-0.3, 0.5), (0.65, 0.1)];
    for i in 0..spots.len() {
        let (a, b) = (spots[i], spots[(i + 2) % spots.len()]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let long = dx.hypot(dy);
        let (px, py) = (p.x - a.0, p.y - a.1);
        let along = (px * dx + py * dy) / long;
        let k = (along / long).clamp(0.0, 1.0);
        // 가운데가 위로 솟은 선. 선에 수직인 방향으로 휜다.
        let side = (px * dy - py * dx) / long * dx.signum();
        let d = (side - 0.22 * (k * PI).sin()).hypot(along - k * long);
        let head = (p.t * 0.45 + i as f32 * 0.23).rem_euclid(1.3);
        let pulse = glow(k - head, 0.09);
        c = add(c, [1.0, 0.55, 0.15], glow(d, 0.045) * (0.45 + pulse));
        c = add(c, [1.0, 0.8, 0.4], glow((p.x - a.0).hypot(p.y - a.1), 0.045));
    }
    c
}

fn earth(p: P) -> Rgb {
    let mut c = planet(p, [0.06, 0.32, 0.65], [0.3, 0.6, 0.25], [0.2, 0.5, 0.9], 0.25);
    if let Some((lon, lat, light)) = sphere(p, 0.4) {
        let v = cloud(lon.sin() * 2.5 + 20.0, lon.cos() * 2.5 + lat * 3.0 + 9.0);
        c = mix(c, scale([1.0; 3], light), (v - 0.5) * 4.0);
        for (i, (x, y)) in [(0.35, -0.2), (-0.4, 0.3), (0.1, 0.55)].into_iter().enumerate() {
            let age = (p.t * 0.6 + i as f32 * 0.37).rem_euclid(1.0);
            let d = (p.x - x).hypot(p.y - y);
            c = add(c, [1.0, 0.25, 0.1], glow(d - age * 0.35, 0.03) * (1.0 - age));
            c = add(c, [1.0, 0.3, 0.1], glow(d, 0.035));
        }
    }
    c
}

fn fish(p: P) -> Rgb {
    let ray = noise(p.x * 3.0 + p.y + p.t * 0.3, 1.0) * (0.6 - p.y) * 0.18;
    let mut c = add(mix([0.03, 0.3, 0.48], [0.01, 0.04, 0.14], p.y * 0.5 + 0.5), [0.3, 0.7, 0.8], ray);
    let floor = 0.86 + 0.05 * (p.x * 4.0).sin();
    if p.y > floor {
        c = [0.28, 0.24, 0.2];
    }
    let colors: [Rgb; 6] = [
        [1.0, 0.5, 0.2], [0.3, 0.9, 0.9], [1.0, 0.8, 0.25],
        [0.95, 0.4, 0.6], [0.5, 0.95, 0.5], [0.7, 0.6, 1.0],
    ];
    for (i, color) in colors.into_iter().enumerate() {
        let f = i as f32;
        let size = 0.13 + 0.09 * hash(f, 2.0);
        let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
        let span = p.w + 0.6;
        let at = (p.t * (0.18 + 0.15 * hash(f, 5.0)) + hash(f, 1.0) * span * 2.0).rem_euclid(span * 2.0) - span;
        let x = (p.x - at * dir) * dir / size;
        let y = (p.y - (-0.72 + f * 0.27) - 0.03 * (p.t * 2.0 + f).sin()) / size;
        let tail = x < -0.9 && x > -1.7 && y.abs() < (-0.9 - x) * 0.8 + 0.08 + 0.1 * (p.t * 9.0 + f).sin();
        if x * x + y * y * 3.2 < 1.0 || tail {
            c = scale(color, 0.95 - y * 0.5);
            if (x - 0.55).hypot(y + 0.12) < 0.17 {
                c = [0.02; 3];
            }
        }
    }
    let col = (p.x * 5.0).floor();
    let rise = (hash(col, 8.0) - p.t * 0.12 * (1.0 + hash(col, 3.0))).rem_euclid(1.0) * 2.0 - 1.0;
    let bubble = ((p.x * 5.0).rem_euclid(1.0) / 5.0 - 0.1).hypot(p.y - rise);
    add(c, [0.6, 0.85, 0.9], glow(bubble, 0.025) * 0.6)
}

fn heat(v: f32) -> Rgb {
    [v * 2.4, v * 2.4 - 0.75, v * 2.6 - 1.75]
}
fn furnace(p: P) -> Rgb {
    let d = p.x.abs() / 0.95;
    let up = (1.0 - p.y) * 0.5;
    let n = cloud(p.x * 3.5, p.y * 2.6 + p.t * 2.4);
    let v = (n * 1.5 - up * 0.95 + 0.25) * (1.15 - d * d);
    let arch = p.x.abs().max((p.x * p.x + (p.y + 0.1).min(0.0).powi(2) * 1.4).sqrt());
    if arch > 1.02 {
        // 화덕 벽돌
        let row = (p.y * 6.0).floor();
        let shift = if row as i32 % 2 == 0 { 0.0 } else { 0.5 };
        let edge = (p.y * 6.0).rem_euclid(1.0) < 0.18 || (p.x * 3.0 + shift).rem_euclid(1.0) < 0.08;
        let warm = glow(arch - 1.02, 0.35) * (0.6 + 0.2 * (p.t * 7.0).sin());
        let base = if edge { [0.05, 0.04, 0.05] } else { [0.2, 0.11, 0.1] };
        return add(base, [0.4, 0.13, 0.03], warm);
    }
    add([0.05, 0.02, 0.03], heat(v.max(0.0)), 1.0)
}

fn planets(p: P) -> Rgb {
    let r = p.x.hypot(p.y * 2.1);
    let mut c = stars(p);
    let sun = p.x.hypot(p.y);
    c = add(c, [1.0, 0.7, 0.25], glow(sun, 0.2) + 0.25 * glow(sun, 0.4));
    let list: [(f32, f32, Rgb); 5] = [
        (0.45, 0.055, [0.8, 0.7, 0.6]),
        (0.75, 0.09, [0.35, 0.7, 1.0]),
        (1.1, 0.07, [1.0, 0.45, 0.3]),
        (1.5, 0.17, [0.95, 0.75, 0.5]),
        (1.95, 0.12, [0.55, 0.9, 0.85]),
    ];
    for (i, (orbit, size, color)) in list.into_iter().enumerate() {
        c = add(c, [0.25, 0.32, 0.5], glow(r - orbit, 0.018) * 0.5);
        let a = p.t * 0.9 / orbit + i as f32 * 2.2;
        let (dx, dy) = (p.x - orbit * a.cos(), p.y - orbit * a.sin() / 2.1);
        // 해 뒤로 지나갈 때는 가려진다.
        if dx.hypot(dy) < size && !(a.sin() < 0.0 && sun < 0.2) {
            c = scale(color, 0.75 - (dx * a.cos() + dy * a.sin()) / size * 0.45);
        }
    }
    c
}

fn matrix(p: P) -> Rgb {
    let (gx, gy) = ((p.x * 16.0).floor(), (p.y * 14.0).floor());
    let speed = 5.0 + 9.0 * hash(gx, 1.0);
    let head = (p.t * speed + hash(gx, 2.0) * 50.0).rem_euclid(44.0) - 14.0;
    let behind = head - gy;
    let on = hash(gx * 3.1 + (p.t * 3.0).floor() * 0.01, gy) > 0.25;
    if behind < 0.0 || !on {
        return [0.0, 0.03, 0.02];
    }
    let v = (1.0 - behind / 16.0).max(0.0);
    let red = hash(gx, 7.0) > 0.9;
    let color = if red { [1.0, 0.2, 0.15] } else { [0.1, 0.95, 0.35] };
    if behind < 1.0 { [0.85, 1.0, 0.9] } else { scale(color, v * v) }
}

fn radar(p: P) -> Rgb {
    let r = p.x.hypot(p.y);
    if r > 0.95 {
        return add([0.01, 0.04, 0.03], [0.1, 0.7, 0.4], glow(r - 0.95, 0.03));
    }
    let a = p.y.atan2(p.x);
    let sweep = p.t * 1.6;
    let behind = (sweep - a).rem_euclid(TAU) / TAU;
    let mut c = add([0.01, 0.09, 0.06], [0.1, 0.8, 0.4], (1.0 - behind * 3.0).max(0.0).powi(2) * 0.7);
    let ring = ((r * 3.2).rem_euclid(1.0) - 0.5).abs();
    let cross = p.x.abs().min(p.y.abs());
    c = add(c, [0.1, 0.5, 0.3], glow(ring - 0.5, 0.06) * 0.45 + glow(cross, 0.012) * 0.45);
    for i in 0..6 {
        let f = i as f32;
        let (ba, br) = (hash(f, 1.0) * TAU, 0.25 + 0.6 * hash(f, 2.0));
        let age = (sweep - ba).rem_euclid(TAU) / TAU;
        let d = (p.x - br * ba.cos()).hypot(p.y - br * ba.sin());
        let color = if i == 0 { [1.0, 0.25, 0.15] } else { [0.6, 1.0, 0.6] };
        c = add(c, color, glow(d, 0.05) * (1.0 - age));
    }
    c
}

fn beat(x: f32) -> f32 {
    let k = x.rem_euclid(1.0);
    let bump = |at: f32, wide: f32, high: f32| high * (-((k - at) / wide).powi(2)).exp();
    bump(0.2, 0.035, 0.1) - bump(0.33, 0.012, 0.16) + bump(0.37, 0.014, 0.85)
        - bump(0.41, 0.014, 0.28) + bump(0.62, 0.05, 0.17)
}
fn ecg(p: P) -> Rgb {
    let near = |v: f32| glow(((v * 5.0).rem_euclid(1.0) - 0.5).abs() - 0.5, 0.05);
    let mut c = add([0.01, 0.03, 0.05], [0.08, 0.25, 0.3], near(p.x).max(near(p.y)) * 0.6);
    let lanes: [(f32, Rgb, f32); 2] = [(-0.25, [0.2, 1.0, 0.55], 0.9), (0.68, [1.0, 0.45, 0.4], 0.45)];
    for (i, (base, color, size)) in lanes.into_iter().enumerate() {
        let f = |x: f32| base - size * 0.75 * beat(x * 0.75 + i as f32 * 0.4);
        // 빠르게 오르내리는 곳도 끊기지 않게 좌우를 함께 본다.
        let e = 0.02;
        let (a, b) = (f(p.x - e), f(p.x + e));
        let d = if p.y < a.min(b) { a.min(b) - p.y } else { (p.y - a.max(b)).max(0.0) };
        let head = (p.t * 0.7 + i as f32 * 0.3).rem_euclid(1.0) * p.w * 2.0 - p.w;
        let age = (head - p.x).rem_euclid(p.w * 2.0) / (p.w * 2.0);
        c = add(c, color, glow(d, 0.03) * (1.0 - age * 0.9));
    }
    c
}

/// 책상에서 타자를 치는 캐릭터
fn worker(p: P) -> Rgb {
    const BODY: [&str; 14] = [
        "....................",
        "..####........%%%%%%",
        "..####........%cccc%",
        "########......%cccc%",
        "#o##o###......%cccc%",
        "########......%cccc%",
        "########......%%%%%%",
        "##########......%%..",
        "########..==========",
        "wwwwwwwwwwwwwwwwwwww",
        "wwwwwwwwwwwwwwwwwwww",
        ".##..##.ww........ww",
        ".##..##.ww........ww",
        "........ww........ww",
    ];
    let bob = if (p.t * 3.0).sin() > 0.0 { 1 } else { 0 };
    let gx = (p.x * 9.0 + 10.0).floor();
    let gy = (p.y * 8.0 + 7.0).floor();
    let night = add([0.07, 0.07, 0.14], [0.2, 0.35, 0.6], glow((p.x - 0.7).hypot(p.y + 0.35), 0.6) * 0.5);
    let window = p.x < -1.25 && p.x > -2.2 && p.y.abs() < 0.8;
    let back = if window { stars(p) } else { night };
    if gy > 13.0 {
        return [0.12, 0.1, 0.13];
    }
    if gx < 0.0 || gy < 0.0 || gx > 19.0 {
        return back;
    }
    let (x, y) = (gx as usize, gy as usize);
    // 머리만 위아래로 끄덕인다.
    let at = |y: usize| BODY[y].as_bytes()[x];
    let cell = if x < 8 && y < 8 && bob == 1 { at(y.saturating_sub(1)) } else { at(y) };
    match cell {
        b'#' if y == 7 && x > 7 && (p.t * 9.0).sin() > 0.0 => back,
        b'#' => [0.85, 0.47, 0.34],
        b'o' if p.t.rem_euclid(3.0) < 0.15 => [0.85, 0.47, 0.34],
        b'o' => [0.05; 3],
        b'%' => [0.45, 0.48, 0.55],
        b'=' => [0.3, 0.32, 0.38],
        b'w' => [0.45, 0.3, 0.2],
        b'c' => {
            let line = (p.y * 16.0 + p.t * 2.0).floor();
            let long = hash(line, 4.0) * 4.0 + 0.6;
            let lit = (p.y * 16.0 + p.t * 2.0).rem_euclid(1.0) < 0.6 && p.x * 9.0 - 5.0 < long;
            if lit { [0.4, 0.95, 0.7] } else { [0.04, 0.09, 0.14] }
        }
        _ => back,
    }
}

/// 노선도 위를 오가는 열차
fn metro(p: P) -> Rgb {
    let mut c = [0.05, 0.06, 0.1];
    let k = p.w / 2.4;
    let lines: [(Rgb, [(f32, f32); 4]); 4] = [
        ([0.2, 0.8, 0.45], [(-2.2, -0.6), (-0.9, -0.6), (-0.3, 0.0), (2.2, 0.0)]),
        ([0.95, 0.5, 0.2], [(-2.2, 0.55), (-1.2, 0.55), (0.3, -0.7), (2.2, -0.7)]),
        ([0.3, 0.6, 1.0], [(-2.2, 0.0), (-0.3, 0.0), (0.5, 0.65), (2.2, 0.65)]),
        ([0.8, 0.45, 0.95], [(1.2, -0.95), (1.2, -0.2), (1.2, 0.3), (1.2, 0.95)]),
    ];
    let mut trains = [0.0; 3];
    for (i, (color, stops)) in lines.into_iter().enumerate() {
        let stops = stops.map(|(x, y)| (x * k, y));
        let long: [f32; 3] =
            std::array::from_fn(|j| (stops[j + 1].0 - stops[j].0).hypot(stops[j + 1].1 - stops[j].1));
        // 끝에 닿으면 되돌아온다.
        let total: f32 = long.iter().sum();
        let mut at = total - ((p.t * 0.55 + i as f32 * 1.3).rem_euclid(total * 2.0) - total).abs();
        for j in 0..3 {
            let (a, b) = (stops[j], stops[j + 1]);
            c = mix(c, color, glow(segment(p.x, p.y, a, b), 0.045));
            if (0.0..=long[j]).contains(&at) {
                let f = at / long[j];
                let d = (p.x - a.0 - (b.0 - a.0) * f).hypot(p.y - a.1 - (b.1 - a.1) * f);
                trains = add(trains, [1.0, 0.95, 0.7], glow(d, 0.1));
            }
            at -= long[j];
        }
        for (x, y) in stops {
            let d = (p.x - x).hypot(p.y - y);
            c = mix(c, [0.95; 3], glow(d, 0.085));
            c = mix(c, [0.05, 0.06, 0.1], glow(d, 0.045));
        }
    }
    add(c, trains, 1.0)
}

fn tree(p: P) -> Rgb {
    let mut c = mix([0.05, 0.09, 0.2], [0.14, 0.2, 0.28], p.y * 0.5 + 0.5);
    if p.y > 0.86 {
        c = [0.13, 0.26, 0.13];
    }
    // 12초 동안 자라고 다시 시작한다.
    let grow = (p.t.rem_euclid(12.0) / 6.0).min(1.0) * 6.0;
    fn branch(p: P, from: (f32, f32), angle: f32, long: f32, depth: u32, grow: f32, c: &mut Rgb) {
        let part = (grow - depth as f32).clamp(0.0, 1.0);
        if part <= 0.0 {
            return;
        }
        // 가지가 닿을 수 없는 먼 점은 건너뛴다.
        if (p.x - from.0).hypot(p.y - from.1) > long * 4.5 + 0.1 {
            return;
        }
        let to = (from.0 + angle.sin() * long * part, from.1 - angle.cos() * long * part);
        let d = segment(p.x, p.y, from, to);
        *c = mix(*c, [0.55, 0.38, 0.25], glow(d, 0.05 * 0.72f32.powi(depth as i32)));
        if depth >= 4 {
            let color = if hash(from.0, from.1) > 0.8 { [1.0, 0.65, 0.3] } else { [0.35, 0.9, 0.45] };
            *c = mix(*c, color, glow((p.x - to.0).hypot(p.y - to.1), 0.055 * part));
        }
        if depth < 5 && part >= 1.0 {
            let sway = 0.05 * (p.t * 1.3 + depth as f32).sin();
            branch(p, to, angle - 0.5 + sway, long * 0.76, depth + 1, grow, c);
            branch(p, to, angle + 0.42 + sway, long * 0.76, depth + 1, grow, c);
        }
    }
    branch(p, (0.0, 0.88), 0.0, 0.48, 0, grow, &mut c);
    c
}

fn city(p: P) -> Rgb {
    let a = p.t * 0.35;
    let day = (a.sin() * 1.6 * 0.5 + 0.5).clamp(0.0, 1.0);
    let sky = mix([0.02, 0.03, 0.12], [0.35, 0.65, 0.95], day);
    let dusk = (1.0 - (day - 0.5).abs() * 2.0) * (p.y * 0.5 + 0.5);
    let mut c = add(sky, [0.9, 0.4, 0.15], dusk * 0.8);
    if day < 0.4 {
        c = add(c, stars(p), 1.0 - day * 2.5);
    }
    let orb = |k: f32| (p.x + (a + k).cos() * p.w * 0.8).hypot(p.y - 0.3 + (a + k).sin() * 1.0);
    c = mix(c, [1.0, 0.85, 0.4], glow(orb(0.0), 0.16));
    c = mix(c, [0.9, 0.92, 1.0], glow(orb(PI), 0.12));
    for (layer, wide, base) in [(1.0, 0.3, 0.15), (2.0, 0.38, 0.45)] {
        let col = (p.x / wide + layer * 0.4).floor();
        let top = base - 0.6 * hash(col, layer);
        if p.y > top {
            let shade = 0.55 / layer + 0.05;
            c = mix(scale([0.12, 0.13, 0.22], shade + 0.4), scale([0.5, 0.55, 0.65], shade + 0.3), day);
            let (wx, wy) = ((p.x * 14.0).floor(), (p.y * 10.0).floor());
            let gap = (p.x * 14.0).rem_euclid(1.0) > 0.35 && (p.y * 10.0).rem_euclid(1.0) > 0.4;
            if gap && hash(wx, wy + layer * 50.0) > 0.35 + day * 0.6 && p.y > top + 0.08 {
                c = [1.0, 0.85, 0.45];
            }
        }
    }
    c
}

fn spectrum(p: P) -> Rgb {
    let col = (p.x * 9.0).floor();
    let bass = (p.t * 5.0).sin().max(0.0).powi(3) * 0.25;
    let level = 0.12 + 0.95 * noise(col * 0.45, p.t * 2.6) * (1.0 - (col / 9.0 / p.w).abs() * 0.5) + bass;
    let gap = (p.x * 9.0).rem_euclid(1.0) < 0.22 || (p.y * 11.0).rem_euclid(1.0) < 0.25;
    let base = [0.03, 0.02, 0.08];
    let (up, dim) = if p.y < 0.55 { ((0.55 - p.y) / 1.4, 1.0) } else { ((p.y - 0.55) / 0.5, 0.25) };
    if gap || up > level {
        return base;
    }
    let color = mix(mix([0.2, 0.9, 0.95], [0.6, 0.35, 1.0], up * 2.0), [1.0, 0.3, 0.6], up * 2.0 - 1.0);
    scale(color, dim)
}

fn fireworks(p: P) -> Rgb {
    let mut c = scale(stars(p), 0.8);
    for i in 0..5 {
        let f = i as f32;
        let clock = p.t * 0.45 + f * 0.37;
        let (round, age) = (clock.floor(), clock.rem_euclid(1.0));
        let x = (hash(round, f) * 1.6 - 0.8) * p.w;
        let y = -0.65 + 0.7 * hash(round, f + 9.0);
        if age < 0.25 {
            let rise = 1.0 + (y - 1.0) * age / 0.25;
            c = add(c, [1.0, 0.8, 0.5], glow((p.x - x).hypot(p.y - rise), 0.03));
            continue;
        }
        let k = (age - 0.25) / 0.75;
        let (dx, dy) = (p.x - x, p.y - y - k * k * 0.25);
        let r = dx.hypot(dy);
        let ray = (dy.atan2(dx) * 7.0).cos().abs().powi(3);
        let reach = 0.7 * (1.0 - (1.0 - k).powi(3));
        let hue = hash(round, f + 4.0) * TAU;
        let color = [0.6 + 0.4 * hue.sin(), 0.6 + 0.4 * (hue + 2.1).sin(), 0.6 + 0.4 * (hue + 4.2).sin()];
        c = add(c, color, (glow(r - reach, 0.05) + glow(r - reach * 0.6, 0.04) * 0.6) * ray * (1.0 - k) * 1.5);
    }
    c
}

fn cockpit(p: P) -> Rgb {
    if p.y < 0.25 + 0.12 * (p.x / p.w).powi(2) {
        // 앞으로 날아가는 별
        let (x, y) = (p.x, p.y + 0.3);
        let (a, r) = (y.atan2(x), x.hypot(y).max(0.02));
        let lane = (a * 14.0).floor();
        let z = (0.35 / r + p.t * (0.5 + hash(lane, 1.0)) + hash(lane, 2.0) * 7.0).rem_euclid(1.6);
        let v = glow(z, 0.13) * r.min(1.0) * 1.3;
        let frame = glow((p.x.abs() - p.w * 0.62 + p.y * 0.35).abs(), 0.04);
        return add([0.02 + v, 0.03 + v, 0.09 + v], [0.3, 0.36, 0.45], frame);
    }
    let mut c = [0.08, 0.1, 0.15];
    let step = p.w * 2.0 / 5.0;
    let slot = ((p.x + p.w) / step).floor();
    let (x, y) = (p.x + p.w - (slot + 0.5) * step, p.y - 0.7);
    let r = x.hypot(y);
    let color: Rgb = [[0.3, 0.9, 1.0], [0.4, 1.0, 0.5], [1.0, 0.7, 0.25], [1.0, 0.4, 0.4], [0.7, 0.5, 1.0]]
        [slot.rem_euclid(5.0) as usize];
    // 아래에서 시작해 시계 방향으로 차는 계기
    let turn = (-x).atan2(y).rem_euclid(TAU) / TAU;
    let level = 0.25 + 0.65 * noise(slot * 5.0, p.t * 0.8);
    c = add(c, color, glow(r - 0.2, 0.035) * if turn < level { 1.0 } else { 0.15 });
    add(c, color, glow(r, 0.05) * 0.6)
}

fn plasma(p: P) -> Rgb {
    let v = (p.x * 3.0 + p.t).sin() + (p.y * 4.0 - p.t * 0.7).sin() + (p.x.hypot(p.y) * 5.0 - p.t * 1.5).sin();
    [0.3 + 0.2 * v.sin(), 0.25 + 0.15 * (v + 2.0).sin(), 0.5 + 0.25 * (v + 4.0).sin()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_draws_and_moves() {
        let area = Rect::new(0, 0, 70, 22);
        for name in SCENES.iter().map(|s| s.0).chain(["없는 그림"]) {
            let shot = |t| {
                let mut b = Buffer::empty(area);
                draw(name, t, false, area, &mut b);
                b
            };
            let (a, b) = (shot(1.0), shot(2.3));
            assert_ne!(a, b, "{name} 이 움직이지 않는다");
            let colors: std::collections::HashSet<_> = a.content.iter().map(|c| c.fg).collect();
            assert!(colors.len() > 3, "{name} 이 비어 있다");
            for p in [-9.0, 0.0, 9.0].map(|x| P { x, y: 0.0, w: 9.0, t: 1e5 }) {
                assert!(find(name).unwrap_or(plasma)(p).iter().all(|v| v.is_finite()), "{name}");
            }
        }
    }
}
