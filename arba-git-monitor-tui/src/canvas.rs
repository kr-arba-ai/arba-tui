//! 셀 하나를 위아래 두 점으로 쓰는 그림판.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

pub type Rgb = [f32; 3];

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    px: Vec<Rgb>,
}

impl Canvas {
    pub fn new(cols: u16, rows: u16) -> Self {
        let (w, h) = (cols as usize, rows as usize * 2);
        Self { w, h, px: vec![[0.0; 3]; w * h] }
    }

    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h || a <= 0.0 {
            return;
        }
        let p = &mut self.px[y as usize * self.w + x as usize];
        let a = a.min(1.0);
        for i in 0..3 {
            p[i] += (c[i] - p[i]) * a;
        }
    }

    pub fn disc(&mut self, x: f32, y: f32, r: f32, c: Rgb, a: f32) {
        self.line((x, y), (x, y), r, c, a);
    }

    /// 끝이 둥근 굵은 선. 가장자리는 덮인 만큼만 칠한다.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), r: f32, c: Rgb, alpha: f32) {
        // 한 점보다 가는 선은 옅게 그린다.
        let (r, alpha) = if r < 0.5 { (0.5, alpha * r * 2.0) } else { (r, alpha) };
        let x0 = (a.0.min(b.0) - r - 1.0).max(0.0) as i32;
        let x1 = (a.0.max(b.0) + r + 1.0).min(self.w as f32) as i32;
        let y0 = (a.1.min(b.1) - r - 1.0).max(0.0) as i32;
        let y1 = (a.1.max(b.1) + r + 1.0).min(self.h as f32) as i32;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (x as f32 + 0.5 - a.0, y as f32 + 0.5 - a.1);
                let t = if len2 > 0.0 { ((px * dx + py * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
                let d = (px - dx * t).hypot(py - dy * t);
                self.blend(x, y, c, (r + 0.5 - d).clamp(0.0, 1.0) * alpha);
            }
        }
    }

    /// 가운데가 밝고 멀어질수록 사라지는 빛.
    pub fn glow(&mut self, x: f32, y: f32, r: f32, c: Rgb, a: f32) {
        for iy in (y - r) as i32..=(y + r) as i32 {
            for ix in (x - r) as i32..=(x + r) as i32 {
                let d = (ix as f32 + 0.5 - x).hypot(iy as f32 + 0.5 - y) / r;
                self.blend(ix, iy, c, (1.0 - d).max(0.0).powi(2) * a);
            }
        }
    }

    pub fn show(&self, area: Rect, buf: &mut Buffer) {
        for row in 0..area.height.min((self.h / 2) as u16) {
            for col in 0..area.width.min(self.w as u16) {
                let at = |dy: usize| {
                    let [r, g, b] = self.px[(row as usize * 2 + dy) * self.w + col as usize]
                        .map(|v| v.round().clamp(0.0, 255.0) as u8);
                    Color::Rgb(r, g, b)
                };
                let (top, bottom) = (at(0), at(1));
                let cell = &mut buf[(area.x + col, area.y + row)];
                if top == bottom {
                    cell.set_char(' ').set_fg(top).set_bg(top);
                } else {
                    cell.set_char('▀').set_fg(top).set_bg(bottom);
                }
            }
        }
    }

    #[cfg(test)]
    pub fn at(&self, x: usize, y: usize) -> Rgb {
        self.px[y * self.w + x]
    }
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
