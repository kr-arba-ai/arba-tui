//! 매트릭스 비. 초록 줄기는 장식이고 색이 다른 줄기는 실제 이벤트 이름이다.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Span,
};

use crate::event::Kind;

pub const BACKGROUND: [u8; 3] = [2, 8, 5];
const GREEN: [u8; 3] = [40, 215, 95];
/// 한 열의 폭. 한글이 두 칸이라 두 칸씩 쓴다.
const PITCH: u16 = 2;
const LONGEST: usize = 26;

/// 빗줄기가 될 이벤트 이름
#[derive(Clone, PartialEq, Debug)]
pub struct Word {
    pub text: String,
    pub kind: Kind,
}

struct Stream {
    col: u16,
    /// 글자가 시작하는 줄
    top: i32,
    text: Vec<char>,
    kind: Option<Kind>,
    head: f32,
    speed: f32,
    tail: f32,
}

pub struct Rain {
    cols: u16,
    rows: u16,
    streams: Vec<Stream>,
    seed: u64,
    clock: f32,
}

pub fn color(kind: Kind) -> [u8; 3] {
    match kind {
        Kind::Critical => [255, 80, 215],
        Kind::Crash => [255, 72, 72],
        Kind::Error => [255, 150, 50],
        Kind::Warning => [226, 214, 92],
    }
}

/// `t`가 0이면 배경색, 1이면 제 색
pub fn fade([r, g, b]: [u8; 3], t: f32) -> Color {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t.clamp(0.0, 1.0)) as u8;
    let [x, y, z] = BACKGROUND;
    Color::Rgb(mix(x, r), mix(y, g), mix(z, b))
}

/// 반각 가타카나와 숫자
pub fn glyph(n: u64) -> char {
    match n % 66 {
        n @ 0..56 => char::from_u32(0xff66 + n as u32).unwrap_or('0'),
        n => (b'0' + (n - 56) as u8) as char,
    }
}

pub fn hash(a: u64, b: u64) -> u64 {
    let mut x = a.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ b.wrapping_add(0x1234_5678_9abc_def1);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

impl Rain {
    pub fn new(seed: u64) -> Self {
        Self { cols: 0, rows: 0, streams: Vec::new(), seed, clock: 0.0 }
    }

    fn random(&mut self) -> f32 {
        self.seed = self.seed.wrapping_add(1);
        (hash(self.seed, 7) >> 40) as f32 / (1u64 << 24) as f32
    }

    fn pick(&mut self, n: usize) -> usize {
        ((self.random() * n as f32) as usize).min(n.saturating_sub(1))
    }

    fn green(&mut self, col: u16) -> Stream {
        let rows = f32::from(self.rows);
        Stream {
            col,
            top: 0,
            text: Vec::new(),
            kind: None,
            head: -self.random() * rows,
            speed: 7.0 + self.random() * 13.0,
            tail: 5.0 + self.random() * rows * 0.7,
        }
    }

    fn word(&mut self, col: u16, w: &Word, head: f32, speed: f32) -> Stream {
        let text: Vec<char> = w.text.chars().take(LONGEST).collect();
        let room = usize::from(self.rows).saturating_sub(text.len());
        let top = self.pick(room + 1) as i32;
        let tail = text.len() as f32 + 6.0;
        Stream { col, top, text, kind: Some(w.kind), head, speed, tail }
    }

    /// `words`는 심한 것일수록 앞에 여러 번 들어 있어도 된다. 많을수록 초록이 아닌 줄기가 는다.
    pub fn step(&mut self, dt: f32, area: Rect, words: &[Word]) {
        let (cols, rows) = (area.width / PITCH, area.height);
        if (cols, rows) != (self.cols, self.rows) {
            (self.cols, self.rows) = (cols, rows);
            self.streams.clear();
            for col in 0..cols {
                let mut s = self.green(col);
                // 처음부터 화면이 차 있게 한다.
                s.head += f32::from(rows) * 1.2;
                self.streams.push(s);
            }
        }
        self.clock += dt;
        for s in &mut self.streams {
            s.head += s.speed * dt;
        }
        let bottom = f32::from(rows);
        self.streams.retain(|s| s.kind.is_none() || s.head - s.tail < bottom);
        for i in 0..self.streams.len() {
            if self.streams[i].kind.is_none() && self.streams[i].head - self.streams[i].tail > bottom {
                self.streams[i] = self.green(self.streams[i].col);
            }
        }
        let want = if words.is_empty() { 0 } else { (usize::from(cols) * (words.len() + 2) / 40).min(cols as usize / 3) };
        let have = self.streams.iter().filter(|s| s.kind.is_some()).count();
        // 한꺼번에 쏟아지지 않게 조금씩 채운다.
        if have < want && self.random() < dt * want as f32 * 0.8 {
            let word = words[self.pick(words.len())].clone();
            let speed = 6.0 + self.random() * 5.0;
            self.fall(&word, 0.0, speed);
        }
    }

    /// 새 이벤트가 생겼을 때 같은 이름을 여러 줄기로 쏟는다.
    pub fn burst(&mut self, word: &Word) {
        for _ in 0..self.cols / 5 {
            let (delay, speed) = (self.random() * 8.0, 16.0 + self.random() * 10.0);
            self.fall(word, -delay, speed);
        }
    }

    fn fall(&mut self, word: &Word, head: f32, speed: f32) {
        // 다른 이벤트 줄기가 내려가는 열은 피한다. 몇 번 찾아도 없으면 이번에는 건너뛴다.
        for _ in 0..6 {
            let col = self.pick(self.cols.into()) as u16;
            if self.cols > 0 && !self.streams.iter().any(|s| s.kind.is_some() && s.col == col) {
                let s = self.word(col, word, head, speed);
                self.streams.push(s);
                return;
            }
        }
    }

    pub fn draw(&self, area: Rect, buf: &mut Buffer) {
        // 이벤트 줄기가 목록 뒤쪽에 있어 초록 위에 덮인다.
        for s in &self.streams {
            let x = area.x + s.col * PITCH;
            let from = (s.head - s.tail).floor().max(-1.0) as i32 + 1;
            let to = (s.head.floor() as i32).min(i32::from(area.height) - 1);
            for row in from..=to {
                let distance = (s.head - row as f32) / s.tail;
                let letter = usize::try_from(row - s.top).ok().and_then(|i| s.text.get(i)).copied();
                let base = s.kind.map_or(GREEN, color);
                // 단계를 나눠서 바뀌는 칸을 줄인다.
                let light = ((1.0 - distance) * 8.0).ceil() / 8.0;
                let paint = if s.head - (row as f32) < 1.0 {
                    fade(base.map(|c| c.saturating_add(150)), 1.0)
                } else if letter.is_some() {
                    fade(base, 0.45 + light * 0.75)
                } else {
                    fade(base, light * if s.kind.is_some() { 0.35 } else { 0.75 })
                };
                // 칸마다 다른 때에 글자가 바뀐다.
                let place = u64::from(s.col) << 16 | row as u64;
                let turn = (self.clock * 0.6 + (hash(place, 1) % 100) as f32 / 100.0) as u64;
                let c = letter.unwrap_or_else(|| glyph(hash(place, turn)));
                let y = area.y + row as u16;
                buf.set_string(x, y, "  ", Style::new());
                let c = if Span::raw(c.to_string()).width() == 0 { ' ' } else { c };
                buf.set_string(x, y, c.encode_utf8(&mut [0; 4]), Style::new().fg(paint));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(area: Rect, words: &[Word]) -> (Rain, Buffer) {
        let mut rain = Rain::new(1);
        let mut buf = Buffer::empty(Rect::new(0, 0, area.right() + 2, area.bottom() + 2));
        for _ in 0..200 {
            rain.step(0.05, area, words);
            buf.reset();
            rain.draw(area, &mut buf);
        }
        (rain, buf)
    }

    #[test]
    fn stays_inside() {
        let words = [Word { text: "아주 긴 한글 이름의 앱 demo.exe".into(), kind: Kind::Crash }];
        for (w, h) in [(0, 0), (1, 5), (7, 1), (61, 20)] {
            let area = Rect::new(3, 2, w, h);
            let (_, buf) = run(area, &words);
            for (i, cell) in buf.content.iter().enumerate() {
                let (x, y) = buf.pos_of(i);
                assert!(area.contains((x, y).into()) || cell.symbol() == " ", "{x},{y}");
            }
        }
    }

    #[test]
    fn green_when_calm() {
        let area = Rect::new(0, 0, 80, 20);
        assert!(run(area, &[]).0.streams.iter().all(|s| s.kind.is_none()));
        let word = Word { text: "demo.exe".into(), kind: Kind::Crash };
        let (mut rain, _) = run(area, &[]);
        rain.burst(&word);
        assert!(rain.streams.iter().any(|s| s.kind == Some(Kind::Crash)));
        assert!(run(area, &[word]).0.streams.len() > 40);
    }
}
