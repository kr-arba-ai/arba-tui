//! 화면에 얹는 큰 시계. 한곳에 머물지 않게 1분마다 자리를 옮긴다.

use windows::Win32::System::SystemInformation::GetLocalTime;

use ratatui::layout::Rect;

use crate::canvas::{Canvas, hash, smooth};

/// 가로 3, 세로 5 점의 숫자. 줄마다 왼쪽이 높은 비트다.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 2, 2, 2],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

/// 지금 시와 분(이 PC의 시간대)
pub fn now() -> (u16, u16) {
    let t = unsafe { GetLocalTime() };
    (t.wHour, t.wMinute)
}

/// `room`은 써도 되는 위쪽 높이의 비율이다. 숫자가 놓인 칸을 돌려준다. 창이 작아 그리지 않으면 None
pub fn paint(c: &mut Canvas, (hour, minute): (u16, u16), room: f32) -> Option<Rect> {
    // 숫자 넷과 쌍점, 사이 빈칸까지 가로 17점
    let dot = (c.w / 70.0).floor().clamp(1.0, 4.0);
    let (wide, high) = (17.0 * dot, 5.0 * dot);
    if c.w < wide + 4.0 || c.h < high + 4.0 {
        return None;
    }
    let spot = |salt| f32::from((hash(i32::from(hour * 60 + minute), salt) % 1000) as u16) / 1000.0;
    let left = (2.0 + spot(1) * (c.w - wide - 4.0)).floor();
    let top = (2.0 + spot(2) * (c.h * room - high - 4.0).max(0.0)).floor();
    let mut dots = Vec::new();
    for (digit, at) in [(hour / 10, 0), (hour % 10, 4), (minute / 10, 10), (minute % 10, 14)] {
        for (y, bits) in DIGITS[usize::from(digit)].iter().enumerate() {
            dots.extend((0..3).filter(|x| bits >> (2 - x) & 1 == 1).map(|x| (at + x, y)));
        }
    }
    dots.extend([(8, 1), (8, 3)]);
    // 밝은 그림 위에서도 읽히도록 둘레를 먼저 어둡게 누른다.
    let middle = (left + wide / 2.0, top + high / 2.0);
    let reach = (wide * 0.75, high * 1.3);
    c.around(middle, reach, |p, x, y| {
        let d = ((x - middle.0) / reach.0).hypot((y - middle.1) / reach.1);
        *p = p.map(|v| v * (0.35 + 0.65 * smooth(0.6, 1.0, d)));
    });
    for (x, y) in dots {
        let (x, y) = (left + x as f32 * dot, top + y as f32 * dot);
        for i in 0..(dot * 2.0) as usize {
            for j in 0..dot as usize {
                c.blend(x + i as f32 * 0.5, y + j as f32, [244.0, 246.0, 255.0], 0.88);
            }
        }
    }
    let (from, to) = ((top / 2.0) as u16, ((top + high) / 2.0).ceil() as u16);
    Some(Rect::new(left as u16, from, wide as u16, to - from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_inside_and_moves() {
        assert!(now().0 < 24 && now().1 < 60);
        let mut c = Canvas::new();
        let mut seen = Vec::new();
        for minute in 0..60 {
            c.fit(Rect::new(0, 0, 80, 24));
            c.fill(|_, _| [0.0; 3]);
            let spot = paint(&mut c, (0, minute), 1.0).unwrap();
            assert!(spot.right() <= 80 && spot.bottom() <= 24);
            seen.push(c.px.iter().position(|p| p[0] > 100.0));
            // 0은 12점, 쌍점은 2점. 잘리면 모자란다.
            let lit = c.px.iter().filter(|p| p[0] > 100.0).count();
            let count = |d: u16| DIGITS[usize::from(d)].iter().map(|b| b.count_ones()).sum::<u32>();
            assert_eq!(lit as u32, (12 * 2 + 2 + count(minute / 10) + count(minute % 10)) * 2);
        }
        seen.dedup();
        assert!(seen.len() > 50);
    }
}
