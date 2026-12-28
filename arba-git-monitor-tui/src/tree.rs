//! 저장소를 나무로 바꾼다. 커밋은 잎, 변경한 파일은 열매, 푸시하지 않은 커밋은 반딧불이다.
//!
//! 잎은 커밋 순서대로 하나씩 붙고, 새 잎은 가장 가까운 가지에서 뻗는다.
//! 그래서 커밋이 늘어도 이미 있던 가지는 그대로다.

use std::f32::consts::{PI, TAU};

use crate::{
    canvas::{Canvas, Rgb, mix},
    git::{Change, Kind, MAX_COMMITS, Repo},
};

const TRUNK: f32 = 0.32;
const TRUNK_NODES: usize = 12;
const STEP: f32 = 0.035;

pub const SKY: Rgb = [10.0, 14.0, 26.0];
const GRASS: Rgb = [38.0, 74.0, 48.0];
const SOIL: Rgb = [24.0, 28.0, 30.0];
const BARK: Rgb = [122.0, 88.0, 62.0];
const FIREFLY: Rgb = [255.0, 240.0, 150.0];

pub const NEW: Rgb = [90.0, 200.0, 255.0];
pub const MODIFIED: Rgb = [255.0, 200.0, 70.0];
pub const DELETED: Rgb = [255.0, 92.0, 92.0];
pub const RENAMED: Rgb = [196.0, 150.0, 255.0];
pub const CONFLICT: Rgb = [255.0, 60.0, 200.0];
/// 다른 브랜치의 잎 색. 순서대로 돌려 쓴다.
pub const SIDES: [Rgb; 6] = [
    [250.0, 150.0, 190.0],
    [140.0, 170.0, 255.0],
    [240.0, 130.0, 110.0],
    [120.0, 220.0, 220.0],
    [210.0, 150.0, 240.0],
    [240.0, 210.0, 140.0],
];

pub fn kind_color(kind: Kind) -> Rgb {
    match kind {
        Kind::New => NEW,
        Kind::Modified => MODIFIED,
        Kind::Deleted => DELETED,
        Kind::Renamed => RENAMED,
        Kind::Conflict => CONFLICT,
    }
}

/// 커밋이 오래될수록 연두에서 초록, 단풍, 갈색으로 바뀐다.
pub fn leaf_color(age_secs: i64) -> Rgb {
    const STOPS: [(f32, Rgb); 6] = [
        (0.0, [176.0, 244.0, 110.0]),
        (3.0, [112.0, 210.0, 92.0]),
        (21.0, [58.0, 156.0, 82.0]),
        (75.0, [206.0, 176.0, 70.0]),
        (200.0, [206.0, 104.0, 58.0]),
        (500.0, [126.0, 88.0, 66.0]),
    ];
    let days = age_secs.max(0) as f32 / 86400.0;
    for pair in STOPS.windows(2) {
        let ((d0, c0), (d1, c1)) = (pair[0], pair[1]);
        if days < d1 {
            return mix(c0, c1, (days - d0) / (d1 - d0));
        }
    }
    STOPS[5].1
}

struct Node {
    x: f32,
    y: f32,
    parent: usize,
    /// 몇 번째 잎까지 나왔을 때 이 마디가 다 자라는지.
    born: f32,
    path: f32,
    side: Option<usize>,
}

struct Leaf {
    node: usize,
    side: Option<usize>,
    /// 그 브랜치에서 오래된 순서.
    index: usize,
}

pub struct Tree {
    nodes: Vec<Node>,
    leaves: Vec<Leaf>,
    seed: u32,
    main: usize,
    sides: Vec<usize>,
}

pub fn hash(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// 0 이상 1 미만의 고정된 난수.
fn rnd(seed: u32, i: u32) -> f32 {
    let mut h = seed ^ i.wrapping_mul(0x9e37_79b9);
    h = (h ^ (h >> 16)).wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    (h ^ (h >> 16)) as f32 / 4_294_967_296.0
}

/// 고르게 퍼지는 점의 i번째 좌표.
fn spread(seed: u32, i: usize) -> (f32, f32) {
    let at = |k: u32, step: f64| ((f64::from(rnd(seed, k)) + i as f64 * step) % 1.0) as f32;
    (at(1, 0.754_877_666_246_692_7), at(2, 0.569_840_290_998_053_2))
}

fn crown(seed: u32, i: usize) -> (f32, f32) {
    if i == 0 {
        // 첫 커밋은 줄기 끝의 새순이다. 커밋이 하나뿐이어도 줄기에 묻히지 않는다.
        return (0.03, TRUNK + 0.10);
    }
    let (u, v) = spread(seed, i);
    let vary = rnd(seed, 3);
    if seed.is_multiple_of(4) {
        // 침엽수
        let t = 1.0 - u.sqrt();
        return ((v * 2.0 - 1.0) * (1.0 - t) * (0.32 + 0.06 * vary), 0.26 + t * 0.72);
    }
    let (rx, ry) = match seed % 4 {
        1 => (0.40, 0.33),
        2 => (0.33, 0.35),
        _ => (0.46, 0.29),
    };
    let a = v * TAU;
    // 윤곽을 울퉁불퉁하게 하고, 규칙적인 소용돌이 무늬가 보이지 않게 흩는다.
    let lobes = 0.90 + 0.08 * (a * 3.0 + vary * TAU).sin() + 0.05 * (a * 5.0 + vary * 40.0).sin();
    let r = u.sqrt() * lobes;
    let jitter = |k: u32| (rnd(seed ^ k, i as u32) - 0.5) * 0.07;
    (
        a.cos() * r * (rx + 0.04 * vary) + jitter(0xa5a5),
        0.97 - ry + a.sin() * r * ry + jitter(0x5a5a),
    )
}

fn side_crown(seed: u32, side: usize, i: usize) -> (f32, f32) {
    let sign = if (side + seed as usize).is_multiple_of(2) { 1.0 } else { -1.0 };
    let (u, v) = spread(seed.wrapping_add(77 + side as u32), i);
    let (r, a) = (u.sqrt(), v * TAU);
    (sign * 0.50 + a.cos() * r * 0.13, 0.36 + 0.17 * (side / 2) as f32 + a.sin() * r * 0.08)
}

impl Tree {
    pub fn build(repo: &Repo) -> Self {
        let sides: Vec<usize> = repo.sides.iter().map(|s| s.commits.len()).collect();
        let mut tree = Self {
            nodes: Vec::new(),
            leaves: Vec::new(),
            seed: hash(&repo.name),
            main: repo.commits.len(),
            sides,
        };
        if tree.main == 0 {
            return tree;
        }
        let pre = tree.pre();
        let lean = (rnd(tree.seed, 4) - 0.5) * 0.10;
        for k in 0..=TRUNK_NODES {
            let t = k as f32 / TRUNK_NODES as f32;
            tree.nodes.push(Node {
                x: lean * (t * PI).sin(),
                y: TRUNK * t,
                parent: k.saturating_sub(1),
                born: pre * (t - 1.0),
                path: TRUNK * t,
                side: None,
            });
        }
        for i in 0..tree.main {
            tree.attach(crown(tree.seed, i), None, i);
        }
        for s in 0..tree.sides.len() {
            for i in 0..tree.sides[s] {
                tree.attach(side_crown(tree.seed, s, i), Some(s), i);
            }
        }
        tree
    }

    /// 새 잎이 생기거나 없어져서 다시 만들어야 하는지.
    pub fn fits(&self, repo: &Repo) -> bool {
        self.main == repo.commits.len()
            && self.sides.iter().copied().eq(repo.sides.iter().map(|s| s.commits.len()))
    }

    /// 줄기가 자라는 데 쓰는 구간.
    fn pre(&self) -> f32 {
        (self.main as f32 * 0.25).max(1.5)
    }

    pub fn start(&self) -> f32 {
        -self.pre()
    }

    pub fn end(&self) -> f32 {
        self.leaves.len() as f32
    }

    fn attach(&mut self, p: (f32, f32), side: Option<usize>, index: usize) {
        let base = (0.0, TRUNK * 0.8);
        let reach = (p.0 - base.0).hypot(p.1 - base.1);
        let cost = |n: &Node| {
            let d = (p.0 - n.x).hypot(p.1 - n.y);
            // 바깥에서 안쪽으로 되돌아오는 가지와 빙 돌아가는 가지를 피한다.
            let back = ((n.x - base.0).hypot(n.y - base.1) - reach).max(0.0);
            d + 0.3 * n.path + back
        };
        let parent = (TRUNK_NODES * 6 / 10..self.nodes.len())
            .filter(|&j| j <= TRUNK_NODES || self.nodes[j].side == side)
            .min_by(|&a, &b| cost(&self.nodes[a]).total_cmp(&cost(&self.nodes[b])))
            .unwrap_or(TRUNK_NODES);
        let (ax, ay, apath) = {
            let a = &self.nodes[parent];
            (a.x, a.y, a.path)
        };
        let i = self.leaves.len();
        let (dx, dy) = (p.0 - ax, p.1 - ay);
        let d = dx.hypot(dy);
        let bend = (rnd(self.seed, 100 + i as u32) - 0.5) * 0.35;
        let mid = (ax + dx * 0.6 - dy * bend, ay + dy * 0.35 + dx * bend);
        let steps = (d / STEP).ceil().max(1.0) as usize;
        let mut last = parent;
        for k in 1..=steps {
            let t = k as f32 / steps as f32;
            let (a, b, c) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t);
            self.nodes.push(Node {
                x: a * ax + b * mid.0 + c * p.0,
                y: a * ay + b * mid.1 + c * p.1,
                parent: last,
                born: i as f32 + t,
                path: apath + d * t,
                side,
            });
            last = self.nodes.len() - 1;
        }
        self.leaves.push(Leaf { node: last, side, index });
    }

    /// `shown`번째 잎까지 자란 나무를 (cx, ground) 위에 그린다. `size`는 다 큰 나무의 높이(점).
    pub fn draw(&self, c: &mut Canvas, place: Place, repo: &Repo, shown: f32, clock: Clock) {
        let Place { cx, ground, size } = place;
        let changes = &repo.status.changes;
        if self.nodes.is_empty() {
            seed(c, cx, ground);
            ground_fruits(c, place, changes, 0, clock.t);
            return;
        }
        let grown = shown.clamp(0.0, self.main as f32);
        let full = (1.0 + MAX_COMMITS as f32).ln();
        let scale = size * (0.34 + 0.66 * (1.0 + grown).ln() / full);

        // 바람. 높을수록 크게 흔들린다.
        let phase = rnd(self.seed, 5) * TAU;
        let at = |x: f32, y: f32| {
            let gust = (clock.t * 0.9 + phase).sin() * 0.6 + (clock.t * 2.1 + y * 5.0 + x * 4.0).sin() * 0.3;
            (cx + (x + gust * 0.022 * y * y) * scale, ground - y * scale)
        };
        let points: Vec<(f32, f32)> = self.nodes.iter().map(|n| at(n.x, n.y)).collect();

        // 위에 달린 잎이 많을수록 굵다.
        let mut load = vec![0.0f32; self.nodes.len()];
        let mut total = 0.0;
        for (i, l) in self.leaves.iter().enumerate() {
            let on = (shown - i as f32).clamp(0.0, 1.0);
            load[l.node] += on;
            total += on;
        }
        for i in (1..self.nodes.len()).rev() {
            load[self.nodes[i].parent] += load[i];
        }

        let area = PI * 0.4 * 0.33 * scale * scale;
        let radius = (area * 0.8 / (PI * total.max(1.0))).sqrt().clamp(0.75, (scale * 0.06).max(1.1));
        let leaf = |c: &mut Canvas, i: usize, l: &Leaf| {
            let on = (shown - i as f32 - 0.5).clamp(0.0, 1.0);
            if on == 0.0 {
                return;
            }
            let (x, y) = points[l.node];
            let r = radius * (0.8 + 0.5 * rnd(self.seed, 9000 + i as u32)) * on;
            let (color, age) = self.leaf(repo, l, clock.now);
            // 달빛이 왼쪽 위에서 온다.
            let n = &self.nodes[l.node];
            let light = (0.80 + 0.5 * (n.y - 0.62) - 0.3 * n.x + 0.2 * rnd(self.seed, 7000 + i as u32)).clamp(0.5, 1.15);
            c.disc(x, y, r, color.map(|v| v * light), 0.95);
            if age < 3600 {
                // 한 시간 안의 커밋은 반짝인다.
                let pulse = 0.35 + 0.25 * (clock.t * 3.0 + i as f32).sin();
                c.glow(x, y, r * 2.5 + 1.5, [225.0, 255.0, 170.0], pulse);
            }
        };
        // 잎이 몇 장 없으면 가지에 가려지지 않게 모두 앞에 그린다.
        let behind = |i: usize| self.main > 12 && rnd(self.seed, 5000 + i as u32) < 0.4;
        for (i, l) in self.leaves.iter().enumerate().filter(|(i, _)| behind(*i)) {
            leaf(c, i, l);
        }
        let thick = scale * 0.034 * (total.max(1.0) / 60.0).powf(0.18).min(1.25);
        for (i, n) in self.nodes.iter().enumerate().skip(1) {
            let from = self.nodes[n.parent].born;
            let on = ((shown - from) / (n.born - from).max(1e-3)).clamp(0.0, 1.0);
            if on == 0.0 {
                continue;
            }
            let (a, b) = (points[n.parent], points[i]);
            let b = (a.0 + (b.0 - a.0) * on, a.1 + (b.1 - a.1) * on);
            let mut r = thick * (load[i].max(0.3) / total.max(1.0)).powf(0.45);
            if i <= TRUNK_NODES {
                // 밑동이 퍼진다.
                r *= 1.0 + 0.7 * (1.0 - n.y / TRUNK).powi(3);
            }
            let r = r.max(0.3);
            c.line(a, b, r, BARK.map(|v| v * 0.72), 1.0);
            if r > 1.0 {
                let o = r * 0.4;
                c.line((a.0 - o, a.1), (b.0 - o, b.1), r * 0.45, BARK.map(|v| v * 1.15), 0.8);
            }
        }
        for (i, l) in self.leaves.iter().enumerate().filter(|(i, _)| !behind(*i)) {
            leaf(c, i, l);
        }
        self.fruits(c, &points, place, changes, shown, clock.t);
        if shown >= self.main as f32 {
            let ahead = repo.status.ahead_behind.map_or(0, |(a, _)| a);
            for i in 0..ahead.min(30) {
                let k = |j| rnd(self.seed, 11_000 + i * 7 + j);
                let a = clock.t * (0.15 + 0.25 * k(0)) + k(1) * TAU;
                let x = cx + a.cos() * scale * (0.25 + 0.35 * k(2));
                let y = ground - scale * (0.15 + 0.7 * k(3) + 0.06 * (a * 2.3).sin());
                let blink = 0.55 + 0.45 * (clock.t * (1.5 + k(4)) + k(5) * TAU).sin();
                c.glow(x, y, 2.6, FIREFLY, blink * 0.5);
                c.blend(x as i32, y as i32, FIREFLY, blink);
            }
        }
        // 잎으로 못 그린 더 오래된 커밋은 바닥의 낙엽이 된다. 하나가 커밋 20개쯤이다.
        for i in 0..(repo.total.saturating_sub(repo.commits.len()) / 20).min(120) as u32 {
            let x = cx + (rnd(self.seed, 13_000 + i) - 0.5) * size * 1.1;
            let y = ground + 0.5 + rnd(self.seed, 14_000 + i) * size * 0.05;
            c.blend(x as i32, y as i32, [150.0, 98.0, 58.0], 0.8);
        }
    }

    fn leaf(&self, repo: &Repo, l: &Leaf, now: i64) -> (Rgb, i64) {
        // 커밋 목록은 최신순이라 거꾸로 센다.
        let from_end = |v: &[crate::git::Commit]| {
            v.len().checked_sub(l.index + 1).map_or(i64::MAX, |i| now - v[i].time)
        };
        match l.side {
            None => {
                let age = from_end(&repo.commits);
                (leaf_color(age), age)
            }
            Some(s) => {
                let age = repo.sides.get(s).map_or(i64::MAX, |s| from_end(&s.commits));
                (SIDES[s % SIDES.len()], age)
            }
        }
    }

    fn fruits(&self, c: &mut Canvas, points: &[(f32, f32)], place: Place, changes: &[Change], shown: f32, t: f32) {
        // 나무보다 열매가 너무 많으면 남는 것은 바닥에 떨어져 있다.
        let room = (self.main * 2).min(60);
        if shown < self.main as f32 {
            return;
        }
        for (i, ch) in changes.iter().take(room).enumerate() {
            let h = hash(&ch.path);
            let leaf = &self.leaves[(rnd(h, 1) * self.main as f32) as usize % self.main];
            let (x, y) = points[leaf.node];
            let x = x + (rnd(h, 2) - 0.5) * place.size * 0.05;
            fruit(c, x, y + 1.0 + place.size * 0.012, place.size, ch, t + i as f32);
        }
        ground_fruits(c, place, changes, room, t);
    }
}

fn ground_fruits(c: &mut Canvas, place: Place, changes: &[Change], skip: usize, t: f32) {
    for (i, ch) in changes.iter().skip(skip).take((place.size * 0.35) as usize).enumerate() {
        let h = hash(&ch.path);
        let x = place.cx + (rnd(h, 3) - 0.5) * place.size * 0.8;
        fruit(c, x, place.ground - 0.5, place.size, ch, t + i as f32);
    }
}

fn fruit(c: &mut Canvas, x: f32, y: f32, size: f32, ch: &Change, t: f32) {
    let color = kind_color(ch.kind);
    let speed = if ch.kind == Kind::Conflict { 8.0 } else { 2.0 };
    let r = (size * 0.016).clamp(0.6, 1.8);
    if size > 30.0 {
        c.glow(x, y, r * 2.2 + 0.8, color, 0.32 + 0.18 * (t * speed).sin());
    }
    c.disc(x, y, r, color, 1.0);
    if ch.staged {
        // 커밋할 준비가 된 열매는 하얗게 익는다.
        c.disc(x, y, r * 0.5, [255.0; 3], 0.9);
    }
}

fn seed(c: &mut Canvas, x: f32, ground: f32) {
    c.disc(x, ground, 1.6, [110.0, 78.0, 52.0], 1.0);
    c.line((x, ground - 1.0), (x, ground - 3.5), 0.5, [140.0, 210.0, 110.0], 1.0);
    c.disc(x + 1.0, ground - 4.0, 0.7, [170.0, 236.0, 120.0], 1.0);
}

#[derive(Clone, Copy)]
pub struct Place {
    pub cx: f32,
    pub ground: f32,
    pub size: f32,
}

#[derive(Clone, Copy)]
pub struct Clock {
    /// 바람과 깜빡임에 쓰는 초.
    pub t: f32,
    /// 유닉스 시각(초).
    pub now: i64,
}

pub fn sky_row(c: &mut Canvas, y: usize, horizon: f32) {
    let k = (y as f32 / horizon.max(1.0)).min(1.0);
    let color = mix(SKY, [22.0, 34.0, 58.0], k * k);
    for x in 0..c.w {
        c.blend(x as i32, y as i32, color, 1.0);
    }
}

/// 하늘과 별. `horizon` 아래는 칠하지 않는다.
pub fn sky(c: &mut Canvas, horizon: f32, moon: bool, t: f32) {
    let (w, h) = (c.w, c.h);
    for y in 0..h {
        sky_row(c, y, horizon);
    }
    for i in 0..(w * h / 160) as u32 {
        let (x, y) = (rnd(1, i) * w as f32, rnd(2, i) * horizon * 0.85);
        let twinkle = 0.22 + 0.16 * (t * (0.5 + rnd(3, i)) + i as f32).sin();
        c.blend(x as i32, y as i32, [200.0, 215.0, 255.0], twinkle);
    }
    if moon {
        let r = (h as f32 * 0.05).max(1.5);
        let (x, y) = (w as f32 * 0.10 + r, h as f32 * 0.09 + r);
        c.glow(x, y, r * 3.5, [190.0, 205.0, 240.0], 0.30);
        c.disc(x, y, r, [232.0, 234.0, 220.0], 1.0);
        c.disc(x + r * 0.55, y - r * 0.25, r * 0.85, [16.0, 22.0, 40.0], 1.0);
    }
}

/// 가운데가 솟은 언덕.
pub fn hill(c: &mut Canvas, place: Place, x0: usize, x1: usize, bottom: usize, bright: f32) {
    let half = (x1 - x0) as f32 / 2.0;
    for x in x0..x1.min(c.w) {
        let k = (x as f32 + 0.5 - place.cx) / half.max(1.0);
        let top = place.ground + k * k * place.size * 0.05;
        for y in top.max(0.0) as usize..bottom.min(c.h) {
            let deep = ((y as f32 - top) / (place.size * 0.10).max(1.0)).clamp(0.0, 1.0);
            let noise = 0.88 + 0.24 * rnd(x as u32, y as u32 + 500);
            let color = mix(GRASS, SOIL, deep).map(|v| v * noise * bright);
            c.blend(x as i32, y as i32, color, (y as f32 + 1.0 - top).min(1.0));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::git::{Commit, Side};

    pub fn commits(n: usize, now: i64, every: i64) -> Vec<Commit> {
        (0..n)
            .map(|i| Commit {
                time: now - i as i64 * every - 60,
                date: "2026-12-25".into(),
                author: "me".into(),
                subject: format!("커밋 {i}"),
            })
            .collect()
    }

    pub fn sample(name: &str, n: usize, sides: &[usize], changes: usize) -> Repo {
        let now = 1_800_000_000;
        let mut r = Repo { name: name.into(), path: name.into(), total: n, ..Repo::default() };
        r.commits = commits(n.min(MAX_COMMITS), now, 40_000);
        r.sides = sides
            .iter()
            .map(|&k| Side { name: format!("feature/{k}"), commits: commits(k, now, 9000) })
            .collect();
        r.branches = 1 + sides.len();
        r.status.oid = (n > 0).then(|| "abc".into());
        r.status.branch = Some("main".into());
        r.status.upstream = Some("origin/main".into());
        r.status.ahead_behind = Some((4, 0));
        let kinds = [Kind::Modified, Kind::New, Kind::Deleted, Kind::Renamed, Kind::Conflict];
        r.status.changes = (0..changes)
            .map(|i| Change {
                path: format!("src/파일{i}.rs"),
                kind: kinds[i % 5],
                staged: i % 3 == 0,
                lines: Some((i as u32, 2)),
            })
            .collect();
        r
    }

    #[test]
    fn old_branches_stay_when_commits_are_added() {
        let (a, b) = (Tree::build(&sample("x", 40, &[], 0)), Tree::build(&sample("x", 41, &[], 0)));
        assert!(b.nodes.len() > a.nodes.len());
        for (p, q) in a.nodes.iter().zip(&b.nodes) {
            assert_eq!((p.x, p.y, p.parent), (q.x, q.y, q.parent));
        }
    }

    #[test]
    fn one_leaf_per_commit_inside_the_frame() {
        for name in ["a", "b", "c", "d", "e", "f"] {
            let t = Tree::build(&sample(name, 300, &[40, 7, 1], 0));
            assert_eq!(t.leaves.len(), 348);
            assert!(t.nodes.iter().enumerate().skip(1).all(|(i, n)| n.parent < i));
            for n in &t.nodes {
                assert!(n.x.abs() < 0.75 && (0.0..1.1).contains(&n.y), "{name} {} {}", n.x, n.y);
            }
        }
    }

    #[test]
    fn leaves_turn_from_green_to_brown() {
        assert!(leaf_color(0)[1] > 230.0);
        let old = leaf_color(900 * 86400);
        assert!(old[0] > old[1]);
        assert_eq!(leaf_color(-5), leaf_color(0));
    }

    #[test]
    fn growth_adds_pixels() {
        let repo = sample("grow", 120, &[], 5);
        let tree = Tree::build(&repo);
        let count = |shown: f32| {
            let mut c = Canvas::new(80, 40);
            let place = Place { cx: 40.0, ground: 72.0, size: 66.0 };
            tree.draw(&mut c, place, &repo, shown, Clock { t: 0.0, now: 1_800_000_000 });
            (0..80 * 80).filter(|i| c.at(i % 80, i / 80) != [0.0; 3]).count()
        };
        let sizes = [tree.start(), 0.0, 30.0, tree.end()].map(count);
        assert!(sizes.is_sorted_by(|a, b| a < b), "{sizes:?}");
    }
}
