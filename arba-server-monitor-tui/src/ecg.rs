//! 심전도 파형. 응답 한 번이 박동 하나고, 느릴수록 높이 뛴다. 실패하면 뛰지 않는다.

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::monitor::{Lane, State};

/// 박동 하나의 모양(P, QRS, T). 점 한 칸씩이고 1이 가장 높은 곳이다.
const BEAT: [f32; 20] = [
    0.0, 0.08, 0.14, 0.08, 0.0, 0.0, -0.12, 0.45, 1.0, 0.35, -0.3, 0.0, 0.0, 0.05, 0.14, 0.2, 0.18, 0.1, 0.03, 0.0,
];
/// 훑기 방식에서 펜 앞에 비워 두는 점 수
const GAP: i64 = 10;
/// 점자 한 칸(2x4)에서 (열, 행)에 해당하는 비트
const BRAILLE: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 병상 모니터처럼 펜이 왼쪽에서 오른쪽으로 덮어 그린다.
    Sweep,
    /// 새 값이 오른쪽 끝에서 들어온다.
    Scroll,
}

#[derive(Clone, Copy)]
pub struct Trace {
    pub now: f64,
    pub dots_per_sec: f64,
    pub mode: Mode,
}

pub type Rgb = [u8; 3];

pub fn rgb(state: State) -> Rgb {
    match state {
        State::Waiting => [110, 126, 156],
        State::Ok => [72, 236, 130],
        State::Slow => [255, 196, 72],
        State::Unstable => [255, 140, 70],
        State::Down => [255, 78, 88],
    }
}

/// 느림 기준에서 0.8쯤, 그 두 배부터 1이 된다.
fn amplitude(ms: f64, slow: f64) -> f32 {
    (0.3 + 0.5 * (ms / slow).sqrt()).min(1.0) as f32
}

impl Trace {
    fn column(&self, at: f64) -> i64 {
        (at * self.dots_per_sec).round() as i64
    }

    /// 화면의 점 열 x가 보여주는 시간 열. 비워 둘 자리면 None.
    fn source(&self, x: i64, width: i64) -> Option<i64> {
        let head = (self.now * self.dots_per_sec) as i64;
        let n = match self.mode {
            Mode::Scroll => head - (width - 1 - x),
            Mode::Sweep => {
                let age = (head - x).rem_euclid(width);
                if age >= width - GAP {
                    return None;
                }
                head - age
            }
        };
        (n >= 0).then_some(n)
    }

    /// 시간 열 n의 높이와 그때 상태
    fn sample(&self, lane: &Lane, n: i64) -> (f32, State) {
        let i = lane.history.partition_point(|c| self.column(c.at) <= n);
        let Some(check) = i.checked_sub(1).and_then(|i| lane.history.get(i)) else {
            return (0.0, State::Waiting);
        };
        let phase = (n - self.column(check.at)) as usize;
        let y = match BEAT.get(phase) {
            Some(y) if check.alive() => y * amplitude(check.outcome.ms, lane.target.slow_ms),
            _ => 0.0,
        };
        (y, check.state)
    }

    pub fn render(&self, area: Rect, buf: &mut Buffer, lane: &Lane, background: Rgb) {
        if area.is_empty() {
            return;
        }
        let (w, h) = (i64::from(area.width) * 2, i32::from(area.height) * 4);
        let base = (h as f32 * 0.74).min((h - 1) as f32);
        let row = |y: f32| ((base - y * base).round() as i32).clamp(0, h - 1);
        let head = (self.now * self.dots_per_sec) as i64;

        for cy in 0..area.height {
            for cx in 0..area.width {
                if cx % 8 == 4 && cy % 2 == 1 {
                    let paper = mix(background, [90, 120, 130], 0.45);
                    buf[(area.x + cx, area.y + cy)].set_char('·').set_fg(color(paper));
                }
            }
        }
        let mut bits = vec![0u8; usize::from(area.height)];
        for cx in 0..area.width {
            bits.fill(0);
            let mut newest = None;
            for side in 0..2 {
                let Some(n) = self.source(i64::from(cx) * 2 + side, w) else { continue };
                let (y, state) = self.sample(lane, n);
                let to = row(y);
                // 바로 앞 점과 끊기지 않게 세로로 잇는다.
                let from = if n > 0 { row(self.sample(lane, n - 1).0) } else { to };
                for dot in from.min(to)..=from.max(to) {
                    bits[dot as usize / 4] |= BRAILLE[side as usize][dot as usize % 4];
                }
                if newest.is_none_or(|(m, _)| n > m) {
                    newest = Some((n, state));
                }
            }
            let Some((n, state)) = newest else { continue };
            let age = head - n;
            let ink = if age < 3 {
                mix(rgb(state), [255, 255, 255], 0.6)
            } else {
                mix(rgb(state), background, age as f32 / w as f32 * 0.65)
            };
            for (cy, &mask) in (0..area.height).zip(&bits) {
                if mask != 0 {
                    let glyph = char::from_u32(0x2800 + u32::from(mask)).unwrap_or(' ');
                    buf[(area.x + cx, area.y + cy)].set_char(glyph).set_fg(color(ink));
                }
            }
        }
    }
}

pub fn color([r, g, b]: Rgb) -> Color {
    Color::Rgb(r, g, b)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::tests::{feed, offline};

    fn trace(mode: Mode) -> Trace {
        Trace { now: 20.0, dots_per_sec: 8.0, mode }
    }

    #[test]
    fn beats_follow_responses() {
        let mut m = offline(&["a"]);
        feed(&mut m, 0, 5.0, 100.0, None);
        feed(&mut m, 0, 10.0, 4000.0, None);
        feed(&mut m, 0, 15.0, 100.0, Some("x"));
        let peak = |from: i64| {
            (from..from + 40).map(|n| trace(Mode::Scroll).sample(&m.lanes[0], n).0).fold(0.0, f32::max)
        };
        assert_eq!(peak(0), 0.0);
        assert!(peak(40) > 0.3 && peak(40) < 0.6);
        assert_eq!(peak(80), 1.0);
        assert_eq!(peak(120), 0.0, "실패하면 평평하다");
        assert_eq!(trace(Mode::Scroll).sample(&m.lanes[0], 125).1, State::Unstable);
    }

    #[test]
    fn columns_map_to_time() {
        let scroll = trace(Mode::Scroll);
        assert_eq!(scroll.source(99, 100), Some(160));
        assert_eq!(scroll.source(0, 100), Some(61));
        assert_eq!(scroll.source(0, 400), None);
        // 펜은 160 % 100 = 60에 있고, 바로 앞은 비어 있다.
        let sweep = trace(Mode::Sweep);
        assert_eq!(sweep.source(60, 100), Some(160));
        assert_eq!(sweep.source(61, 100), None);
        assert_eq!(sweep.source(71, 100), Some(71));
    }
}
