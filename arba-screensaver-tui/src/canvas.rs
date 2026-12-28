//! 점으로 그리는 도화지. 글자 한 칸을 가로세로 둘씩 넷으로 나눠 쓴다(▘▚▌ 같은 사분면 글자).
//! 길이 단위는 글자 폭 하나이고 글자 높이는 그 두 배다. 그래서 점은 폭 0.5, 높이 1이다.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

pub type Rgb = [f32; 3];

pub struct Canvas {
    /// 길이 단위로 잰 크기
    pub w: f32,
    pub h: f32,
    /// 점으로 잰 크기
    pub cols: usize,
    pub rows: usize,
    pub px: Vec<Rgb>,
    grid: Vec<Rgb>,
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

pub fn scale(c: Rgb, k: f32) -> Rgb {
    c.map(|v| v * k)
}

pub fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 색상(0~360), 채도, 밝기로 색을 만든다.
pub fn hsl(hue: f32, s: f32, l: f32) -> Rgb {
    let part = |shift: f32| {
        let k = (shift + hue / 30.0).rem_euclid(12.0);
        (l - s * l.min(1.0 - l) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)) * 255.0
    };
    [part(0.0), part(8.0), part(4.0)]
}

pub fn hash(x: i32, y: i32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x85eb_ca6b) ^ (y as u32).wrapping_mul(0xc2b2_ae35);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// 부드럽게 이어지는 0~1 잡음
pub fn noise(x: f32, y: f32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (u, v) = (x - fx, y - fy);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let at = |dx, dy| {
        (hash(ix.wrapping_add(dx), iy.wrapping_add(dy)) >> 8) as f32 / (1u32 << 24) as f32
    };
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * u;
    let low = at(0, 1) + (at(1, 1) - at(0, 1)) * u;
    top + (low - top) * v
}

/// 크기가 다른 잡음을 겹친 구름 무늬(0~1)
pub fn cloud(x: f32, y: f32, layers: u32) -> f32 {
    let (mut sum, mut total, mut weight, mut zoom) = (0.0, 0.0, 1.0, 1.0);
    for i in 0..layers {
        let shift = i as f32 * 17.3;
        sum += noise(x * zoom + shift, y * zoom - shift) * weight;
        total += weight;
        weight *= 0.5;
        zoom *= 2.03;
    }
    sum / total
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // 씨앗이 비슷해도 첫 값부터 달라지게 섞는다. 0이면 계속 0만 나온다.
        Self((seed ^ 0x9E37_79B9_7F4A_7C15).wrapping_mul(0xbf58_476d_1ce4_e5b9) | 1)
    }

    /// 0 이상 1 미만
    pub fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, from: f32, to: f32) -> f32 {
        from + (to - from) * self.unit()
    }

    pub fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f32) as usize).min(n.saturating_sub(1))
    }

    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
}

impl Canvas {
    pub fn new() -> Self {
        Self { w: 0.0, h: 0.0, cols: 0, rows: 0, px: Vec::new(), grid: Vec::new() }
    }

    pub fn fit(&mut self, area: Rect) {
        self.w = f32::from(area.width);
        self.h = f32::from(area.height) * 2.0;
        self.cols = usize::from(area.width) * 2;
        self.rows = usize::from(area.height) * 2;
        self.px.resize(self.cols * self.rows, [0.0; 3]);
    }

    /// 점마다 색을 정해 전부 칠한다. `f`는 점 가운데의 좌표를 받는다.
    pub fn fill(&mut self, mut f: impl FnMut(f32, f32) -> Rgb) {
        for (i, p) in self.px.iter_mut().enumerate() {
            let (x, y) = (i % self.cols, i / self.cols);
            *p = f((x as f32 + 0.5) / 2.0, y as f32 + 0.5);
        }
    }

    /// `fill`과 같지만 `step` 간격으로만 계산하고 사이를 이어 칠한다. 번지는 배경에 쓴다.
    pub fn wash(&mut self, step: usize, mut f: impl FnMut(f32, f32) -> Rgb) {
        let across = self.cols / (step * 2) + 2;
        let down = self.rows / step + 2;
        self.grid.clear();
        for gy in 0..down {
            for gx in 0..across {
                self.grid.push(f((gx * step) as f32, (gy * step) as f32));
            }
        }
        for (i, p) in self.px.iter_mut().enumerate() {
            let (x, y) = (i % self.cols, i / self.cols);
            let (gx, gy) = (x / (step * 2), y / step);
            let u = (x % (step * 2)) as f32 / (step * 2) as f32;
            let v = (y % step) as f32 / step as f32;
            let at = gy * across + gx;
            let top = mix(self.grid[at], self.grid[at + 1], u);
            let low = mix(self.grid[at + across], self.grid[at + across + 1], u);
            *p = mix(top, low, v);
        }
    }

    /// 좌표에 있는 점의 번호. 밖이면 None
    pub fn index(&self, x: f32, y: f32) -> Option<usize> {
        let inside = x >= 0.0 && y >= 0.0 && x < self.w && y < self.h;
        inside.then(|| y as usize * self.cols + (x * 2.0) as usize)
    }

    pub fn blend(&mut self, x: f32, y: f32, c: Rgb, t: f32) {
        if let Some(i) = self.index(x, y) {
            self.px[i] = mix(self.px[i], c, t);
        }
    }

    /// 빛을 더한다.
    pub fn light(&mut self, x: f32, y: f32, c: Rgb, t: f32) {
        if let Some(i) = self.index(x, y) {
            for k in 0..3 {
                self.px[i][k] += c[k] * t;
            }
        }
    }

    /// `(cx, cy)`에서 가로 `rx`, 세로 `ry` 안의 점을 훑는다.
    pub fn around(
        &mut self,
        (cx, cy): (f32, f32),
        (rx, ry): (f32, f32),
        mut f: impl FnMut(&mut Rgb, f32, f32),
    ) {
        let from = |v: f32| v.floor().max(0.0) as usize;
        let xs = from((cx - rx) * 2.0)..from((cx + rx) * 2.0 + 1.0).min(self.cols);
        for y in from(cy - ry)..from(cy + ry + 1.0).min(self.rows) {
            for x in xs.clone() {
                f(&mut self.px[y * self.cols + x], (x as f32 + 0.5) / 2.0, y as f32 + 0.5);
            }
        }
    }

    pub fn glow(&mut self, x: f32, y: f32, r: f32, c: Rgb, t: f32) {
        self.around((x, y), (r, r), |p, px, py| {
            let d = (px - x).hypot(py - y) / r;
            if d < 1.0 {
                let k = (1.0 - d).powi(2) * t;
                for i in 0..3 {
                    p[i] += c[i] * k;
                }
            }
        });
    }

    /// 선 위의 점을 겹치지 않게 차례로 준다. 뒤의 값은 시작 0, 끝 1인 위치다.
    fn trace(&mut self, a: (f32, f32), b: (f32, f32), mut f: impl FnMut(&mut Rgb, f32)) {
        let steps = ((b.0 - a.0).abs() * 2.0).max((b.1 - a.1).abs()).ceil().clamp(1.0, 2000.0);
        let mut last = usize::MAX;
        for i in 0..=steps as usize {
            let t = i as f32 / steps;
            let at = self.index(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            if let Some(i) = at.filter(|&i| i != last) {
                f(&mut self.px[i], t);
                last = i;
            }
        }
    }

    /// `a`에서 `b`로 갈수록 밝아지는 빛줄기
    pub fn streak(&mut self, a: (f32, f32), b: (f32, f32), c: Rgb, power: f32) {
        self.trace(a, b, |p, t| {
            for k in 0..3 {
                p[k] += c[k] * power * (0.15 + 0.85 * t);
            }
        });
    }

    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), c: Rgb, t: f32) {
        self.trace(a, b, |p, _| *p = mix(*p, c, t));
    }

    pub fn dim(&mut self, k: f32) {
        for p in &mut self.px {
            *p = scale(*p, k);
        }
    }

    pub fn flush(&self, area: Rect, buf: &mut Buffer) {
        self.flush_part(area, Rect::new(0, 0, area.width, area.height), buf);
    }

    /// `part`(도화지 왼쪽 위에서 잰 칸)만 옮긴다.
    pub fn flush_part(&self, area: Rect, part: Rect, buf: &mut Buffer) {
        // 색을 조금 뭉치면 바뀌는 칸이 줄어 터미널이 할 일이 준다.
        let round = |c: Rgb| {
            let q = |v: f32| ((v / 4.0).round() * 4.0).clamp(0.0, 255.0) as u8;
            Color::Rgb(q(c[0]), q(c[1]), q(c[2]))
        };
        let clip = |c: Rgb| c.map(|v| v.min(255.0));
        for row in usize::from(part.y)..usize::from(part.bottom()) {
            for x in usize::from(part.x)..usize::from(part.right()) {
                let at = row * 2 * self.cols + x * 2;
                let (mask, fg, bg) = two_colors([
                    clip(self.px[at]),
                    clip(self.px[at + 1]),
                    clip(self.px[at + self.cols]),
                    clip(self.px[at + self.cols + 1]),
                ]);
                buf[(area.x + x as u16, area.y + row as u16)]
                    .set_symbol([" ", "▘", "▝", "▀", "▖", "▌", "▞", "▛"][mask])
                    .set_fg(round(fg))
                    .set_bg(round(bg));
            }
        }
    }
}

/// 네 점(왼쪽 위, 오른쪽 위, 왼쪽 아래, 오른쪽 아래)을 두 색으로 가장 가깝게 나눈다.
/// 돌려주는 숫자의 비트가 켜진 점이 앞쪽 색이다. 오른쪽 아래는 늘 뒤쪽 색이다.
fn two_colors(p: [Rgb; 4]) -> (usize, Rgb, Rgb) {
    let mut best = (f32::MAX, 0, [0.0; 3], [0.0; 3]);
    for mask in 0..8usize {
        let mut sums = [[0.0f32; 3]; 2];
        let mut counts = [0.0f32; 2];
        for (i, c) in p.iter().enumerate() {
            let side = mask >> i & 1;
            counts[side] += 1.0;
            for k in 0..3 {
                sums[side][k] += c[k];
            }
        }
        let mean = [0, 1].map(|s| scale(sums[s], 1.0 / counts[s].max(1.0)));
        // 거의 한 색이면 나누지 않는 쪽이 이기도록 작은 벌점을 준다.
        let mut error = if mask == 0 { 0.0 } else { 60.0 };
        for (i, c) in p.iter().enumerate() {
            for k in 0..3 {
                error += (c[k] - mean[mask >> i & 1][k]).powi(2);
            }
        }
        if error < best.0 {
            // 나누지 않을 때는 앞쪽 색도 같게 둬서 보이지 않는 변화를 없앤다.
            best = (error, mask, mean[if mask == 0 { 0 } else { 1 }], mean[0]);
        }
    }
    (best.1, best.2, best.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_cell_into_two_colors() {
        let (r, b) = ([200.0, 0.0, 0.0], [0.0, 0.0, 200.0]);
        assert_eq!(two_colors([r, b, r, b]), (5, r, b));
        assert_eq!(two_colors([r; 4]), (0, r, r));
    }

    #[test]
    fn drawing_outside_is_ignored() {
        let mut c = Canvas::new();
        c.fit(Rect::new(0, 0, 4, 3));
        c.line((-50.0, -50.0), (50.0, 50.0), [9.0; 3], 1.0);
        c.glow(-3.0, 40.0, 5.0, [9.0; 3], 1.0);
        c.glow(4.0, 6.0, 90.0, [9.0; 3], 1.0);
        c.wash(4, |x, _| [x, 0.0, 0.0]);
        // 듬성듬성 계산해도 사이가 곧게 이어진다.
        assert!((c.px[3][0] - 1.5).abs() < 0.01);
    }

    #[test]
    fn random_stays_in_range() {
        let mut r = Rng::new(0);
        assert!((0..9000).all(|_| (0.0..1.0).contains(&r.unit()) && r.below(3) < 3));
        assert!((0..500).all(|i| (0.0..=1.0).contains(&cloud(i as f32 * -0.37, 1e6, 3))));
    }
}
