//! 매트릭스 비. 이따금 빗줄기 사이로 글자가 떠오른다.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use super::Scene;
use crate::canvas::{Canvas, Rgb, Rng, hash, mix, scale, smooth};

/// 5x7 점 글자. 줄마다 왼쪽이 높은 비트다.
fn letter(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        _ => [0; 7],
    }
}

const WORDS: [&str; 2] = ["ARBA", "MATRIX"];
/// 글자가 떠 있는 시간(초)
const STAY: f32 = 11.0;

struct Stream {
    col: usize,
    head: f32,
    speed: f32,
    /// 지나간 자리가 어두워지는 빠르기
    fade: f32,
}

pub struct Matrix {
    t: f32,
    rng: Rng,
    cols: usize,
    rows: usize,
    streams: Vec<Stream>,
    /// 칸마다 남은 밝기와 어두워지는 빠르기
    cells: Vec<(f32, f32)>,
    word: usize,
    word_in: f32,
    mask: Vec<bool>,
}

impl Matrix {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        Self {
            t: rng.range(0.0, 100.0),
            cols: 0,
            rows: 0,
            streams: Vec::new(),
            cells: Vec::new(),
            word: rng.below(WORDS.len()),
            word_in: rng.range(7.0, 12.0),
            mask: Vec::new(),
            rng,
        }
    }

    fn stream(&mut self, head: f32) -> Stream {
        Stream {
            col: self.rng.below(self.cols),
            head,
            speed: self.rng.range(7.0, 24.0),
            fade: self.rng.range(0.35, 1.1),
        }
    }

    /// 창에 맞는 가장 큰 크기로 낱말 자리를 표시한다. 들어가지 않으면 비운다.
    fn stamp(&mut self) {
        self.mask.fill(false);
        let word = WORDS[self.word];
        let wide = word.len() * 6 - 1;
        // 글자 칸은 높이가 폭의 두 배라 점 하나를 가로 두 칸으로 잡는다.
        let dot = (self.cols * 3 / 4 / (wide * 2)).min(self.rows * 2 / 3 / 7).min(3);
        if dot == 0 {
            return;
        }
        let left = (self.cols - wide * 2 * dot) / 2;
        let top = (self.rows - 7 * dot) / 2;
        for (i, c) in word.chars().enumerate() {
            for (y, bits) in letter(c).iter().enumerate() {
                for x in (0..5).filter(|x| bits >> (4 - x) & 1 == 1) {
                    for dy in 0..dot {
                        let row = top + y * dot + dy;
                        let at = row * self.cols + left + (i * 6 + x) * 2 * dot;
                        self.mask[at..at + 2 * dot].fill(true);
                    }
                }
            }
        }
    }

    fn color(&self, at: usize) -> Rgb {
        let v = self.cells[at].0;
        // 막 지나간 머리는 하얗고 곧 초록으로 식는다.
        let body = mix([0.0, 34.0, 14.0], [58.0, 236.0, 108.0], (v * 1.15).min(1.0));
        mix(body, [226.0, 255.0, 232.0], smooth(0.88, 1.0, v))
    }
}

impl Scene for Matrix {
    fn frame(&mut self, c: &mut Canvas, dt: f32) {
        let (cols, rows) = (c.cols / 2, c.rows / 2);
        if (cols, rows) != (self.cols, self.rows) {
            (self.cols, self.rows) = (cols, rows);
            self.cells = vec![(0.0, 1.0); cols * rows];
            self.mask = vec![false; cols * rows];
            self.streams.clear();
            for _ in 0..(cols * 5 / 8).max(1) {
                let head = self.rng.range(-1.0, 1.0) * rows as f32;
                let s = self.stream(head);
                self.streams.push(s);
            }
            if self.word_in < 0.0 {
                self.stamp();
            }
        }
        self.t += dt;
        let before = self.word_in;
        self.word_in -= dt;
        if before >= 0.0 && self.word_in < 0.0 {
            self.stamp();
        }
        if self.word_in < -STAY {
            self.mask.fill(false);
            self.word = (self.word + 1) % WORDS.len();
            self.word_in = self.rng.range(16.0, 30.0);
        }

        for (cell, held) in self.cells.iter_mut().zip(&self.mask) {
            let floor = if *held { cell.0.min(0.86) } else { 0.0 };
            cell.0 = (cell.0 - cell.1 * dt).max(floor);
        }
        for i in 0..self.streams.len() {
            let s = &mut self.streams[i];
            let from = s.head;
            s.head += s.speed * dt;
            let (to, col, fade) = (s.head, s.col, s.fade);
            // 한 장 사이에 여러 줄을 지나도 빠뜨리지 않는다.
            for row in from.floor() as i32 + 1..=to.floor() as i32 {
                if (0..rows as i32).contains(&row) {
                    self.cells[row as usize * cols + col] = (1.0, fade);
                }
            }
            if to > rows as f32 {
                let head = -self.rng.range(0.0, rows as f32 * 0.6);
                self.streams[i] = self.stream(head);
            }
        }

        for (i, p) in c.px.iter_mut().enumerate() {
            let (x, y) = (i % c.cols / 2, i / c.cols / 2);
            let at = y * cols + x;
            let light = self.cells[at].0;
            let held = if self.mask[at] { 0.10 } else { 0.0 };
            *p = mix([1.0, 7.0, 4.0], [20.0, 120.0, 52.0], light * light * 0.28 + held * light);
        }
    }

    fn text(&self, area: Rect, buf: &mut Buffer, light: f32) {
        for at in 0..self.cells.len() {
            // 거의 꺼진 칸은 비워서 터미널이 할 일을 줄인다.
            if self.cells[at].0 < 0.04 {
                continue;
            }
            let (x, y) = (at % self.cols, at / self.cols);
            let place = hash(x as i32, y as i32);
            // 칸마다 다른 때에 글자가 바뀐다.
            let turn = (self.t * 0.7 + (place % 100) as f32 / 100.0) as i32;
            let glyph = match hash(place as i32, turn) % 66 {
                n @ 0..56 => char::from_u32(0xff66 + n).unwrap_or('0'),
                n => char::from(b'0' + (n - 56) as u8),
            };
            // 탁점은 앞 글자에 붙어 칸이 어긋날 수 있어 숫자로 바꾼다.
            let glyph = if matches!(glyph, '\u{ff9e}' | '\u{ff9f}') { '7' } else { glyph };
            let color = scale(self.color(at), light);
            let step = |v: f32| (v / 8.0).round() * 8.0;
            let [r, g, b] = color.map(|v| step(v).min(255.0) as u8);
            buf[(area.x + x as u16, area.y + y as u16)]
                .set_char(glyph)
                .set_fg(Color::Rgb(r, g, b));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_shows_only_when_it_fits() {
        for (w, h, fits) in [(120, 30, true), (30, 8, false), (2, 2, false)] {
            let mut m = Matrix::new(1);
            let mut c = Canvas::new();
            c.fit(Rect::new(0, 0, w, h));
            for _ in 0..90 {
                m.frame(&mut c, 0.2);
            }
            assert_eq!(m.word_in < 0.0 && m.mask.contains(&true), fits, "{w}x{h}");
        }
    }
}
