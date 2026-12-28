//! 작업실 화면. 세션마다 캐릭터 하나가 지금 하는 일에 맞는 동작을 한다.

use ratatui::{buffer::Buffer, layout::Rect, style::{Color, Style}};

use crate::brief::Pose;

/// 그림 한 장의 크기(칸). 화소로는 24x12.
pub const WIDTH: u16 = 24;
pub const HEIGHT: u16 = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scene {
    Work(Pose),
    /// 사용자의 답을 기다림
    Wait,
    /// 방금 끝남
    Done,
    Sleep,
}

const BODY: [&[u8; 12]; 10] = [
    b"..B......B..",
    b".BPB....BPB.",
    b".BBBBBBBBBB.",
    b"BBBBBBBBBBBB",
    b"BBKWBBBBKWBB",
    b"BBKKBBBBKKBB",
    b"BPPBBKKBBPPB",
    b"BBBBBBBBBBBB",
    b".BBBBBBBBBB.",
    b"..DD....DD..",
];

const COATS: [[u8; 3]; 8] = [
    [240, 150, 90],
    [130, 190, 250],
    [250, 205, 100],
    [190, 160, 250],
    [120, 215, 160],
    [250, 150, 180],
    [205, 215, 225],
    [230, 125, 110],
];

const INK: [u8; 3] = [24, 28, 36];
const WHITE: [u8; 3] = [240, 248, 244];
const PINK: [u8; 3] = [255, 150, 160];
const FRAME: [u8; 3] = [110, 130, 140];
const GREEN: [u8; 3] = [96, 240, 160];
const AMBER: [u8; 3] = [255, 190, 80];
const RED: [u8; 3] = [255, 104, 96];
const BLUE: [u8; 3] = [90, 160, 240];

type Pixel = Option<[u8; 3]>;

/// 같은 세션은 늘 같은 색 옷을 입는다.
pub fn coat(pid: u32) -> Color {
    // Windows pid는 4의 배수라 그대로 나누면 색이 두 가지뿐이다.
    let [r, g, b] = COATS[(pid / 4) as usize % COATS.len()];
    Color::Rgb(r, g, b)
}

pub fn render(area: Rect, buf: &mut Buffer, scene: Scene, pid: u32, clock: f32) {
    let Color::Rgb(r, g, b) = coat(pid) else { return };
    // 여럿이 똑같이 움직이지 않도록 시작 시점을 어긋나게 한다.
    let t = clock + (pid / 4 % 17) as f32 * 0.37;
    for y in 0..HEIGHT.min(area.height) {
        for x in 0..WIDTH.min(area.width) {
            let top = pixel(scene, [r, g, b], t, i32::from(x), i32::from(y) * 2);
            let bottom = pixel(scene, [r, g, b], t, i32::from(x), i32::from(y) * 2 + 1);
            let color = |[r, g, b]: [u8; 3]| Color::Rgb(r, g, b);
            let cell = &mut buf[(area.x + x, area.y + y)];
            match (top, bottom) {
                (Some(a), Some(b)) => cell.set_symbol("▀").set_style(Style::new().fg(color(a)).bg(color(b))),
                (Some(a), None) => cell.set_symbol("▀").set_style(Style::new().fg(color(a))),
                (None, Some(b)) => cell.set_symbol("▄").set_style(Style::new().fg(color(b))),
                (None, None) => cell,
            };
        }
    }
}

/// 초당 `rate`번 바뀌는 0..n 번호.
fn tick(t: f32, rate: f32, n: i32) -> i32 {
    ((t * rate) as i32).rem_euclid(n)
}

fn pixel(scene: Scene, coat: [u8; 3], t: f32, x: i32, y: i32) -> Pixel {
    let busy = matches!(scene, Scene::Work(Pose::Type | Pose::Run));
    let lift = match scene {
        Scene::Done => tick(t, 4.0, 2) * 2,
        Scene::Work(_) => tick(t, 2.0, 2),
        Scene::Wait => tick(t, 3.0, 2),
        Scene::Sleep => 0,
    };
    // 바닥에 발을 붙이고 위로만 뛴다.
    if let Some(p) = body(scene, coat, t, x, y - 2 + lift) {
        return Some(p);
    }
    // 번갈아 두드리는 앞발. 부를 때는 한 손을 든다.
    let paw = match scene {
        _ if busy => (12..14).contains(&x) && y == 8 + tick(t, 8.0, 2),
        Scene::Wait => x == 12 && (3..7).contains(&(y + lift)),
        Scene::Work(Pose::Read) => x == 12 && y == 9,
        _ => false,
    };
    if paw {
        return Some(coat);
    }
    prop(scene, t, x - 14, y - 1)
}

fn body(scene: Scene, coat: [u8; 3], t: f32, x: i32, y: i32) -> Pixel {
    let row = BODY.get(usize::try_from(y).ok()?)?;
    let shut = scene == Scene::Sleep || (t % 3.7) < 0.15;
    match row.get(usize::try_from(x).ok()?)? {
        b'B' => Some(coat),
        b'D' => Some(coat.map(|v| (f32::from(v) * 0.6) as u8)),
        b'P' => Some(PINK),
        b'K' | b'W' if y == 4 && shut => Some(coat),
        b'W' => Some(WHITE),
        b'K' => Some(INK),
        _ => None,
    }
}

/// 캐릭터 오른쪽 10x11 화소에 놓는 물건.
fn prop(scene: Scene, t: f32, x: i32, y: i32) -> Pixel {
    if !(0..10).contains(&x) || !(0..11).contains(&y) {
        return None;
    }
    match scene {
        Scene::Work(pose @ (Pose::Type | Pose::Run)) => {
            if y >= 9 {
                // 책상
                return (y == 9 || x == 1 || x == 8).then_some([150, 105, 70]);
            }
            if y == 8 {
                return (3..7).contains(&x).then_some(FRAME);
            }
            if y == 0 || y == 7 || x == 0 || x == 9 {
                return Some(FRAME);
            }
            if pose == Pose::Type {
                // 위로 흘러가는 코드 줄
                let line = y + tick(t, 3.0, 1000);
                let start = 2 + line % 3;
                let end = start + 2 + line * 7 % 5;
                let color = [GREEN, BLUE, AMBER][(line % 3) as usize];
                return Some(if line % 2 == 0 && (start..end.min(8)).contains(&x) { color } else { INK });
            }
            // 채워지는 진행 막대와 깜박이는 커서
            let filled = tick(t, 4.0, 8);
            Some(match (x, y) {
                (2, 2) => GREEN,
                (4, 2) if tick(t, 2.0, 2) == 0 => WHITE,
                (1..=8, 5) if x <= filled => AMBER,
                (1..=8, 5) => [60, 62, 60],
                _ => INK,
            })
        }
        Scene::Work(Pose::Read) => {
            // 펼친 책. 넘어가는 쪽이 왼쪽으로 움직인다.
            if !(3..10).contains(&y) {
                return None;
            }
            let flip = 9 - tick(t, 5.0, 14);
            Some(match (x, y) {
                (_, 9) => [150, 80, 70],
                (4 | 5, _) => [180, 190, 185],
                _ if x == flip => [200, 210, 205],
                (1..=3 | 6..=8, 4 | 6 | 8) => FRAME,
                _ => WHITE,
            })
        }
        Scene::Work(Pose::Web) => {
            // 도는 지구
            let (dx, dy) = (x as f32 - 4.5, y as f32 - 5.0);
            if dx.hypot(dy) > 4.9 {
                return None;
            }
            let wave = ((dx * 0.9 + t * 3.0).sin() + (dy * 1.1 + 1.0).cos()) > 0.5;
            Some(if wave { [90, 200, 120] } else { BLUE })
        }
        Scene::Work(Pose::Think) => {
            // 하나씩 떠오르는 생각 방울
            let n = tick(t, 2.0, 4);
            let bubble = |cx: i32, cy: i32, r: i32| (x - cx).pow(2) + (y - cy).pow(2) <= r;
            (n > 0 && bubble(0, 7, 0) || n > 1 && bubble(3, 5, 1) || n > 2 && bubble(7, 2, 5))
                .then_some([190, 215, 225])
        }
        Scene::Work(Pose::Talk) => {
            let tail = x == 0 && y == 8 || x == 1 && y == 7;
            let inside = (1..7).contains(&y) && !((x == 0 || x == 9) && (y == 1 || y == 6));
            if !(tail || inside) {
                return None;
            }
            let dot = (3..5).contains(&y) && matches!(x, 2 | 4 | 7) && x / 3 < tick(t, 3.0, 4);
            Some(if dot { INK } else { WHITE })
        }
        Scene::Wait => {
            let on = tick(t, 3.0, 3) < 2;
            (on && (4..6).contains(&x) && ((1..7).contains(&y) || (8..10).contains(&y))).then_some(RED)
        }
        Scene::Done => {
            let check = (1..4).contains(&x) && (0..2).contains(&(y - x - 4))
                || (4..9).contains(&x) && (0..2).contains(&(y + x - 11));
            let spark = (x * 7 + y * 3 + tick(t, 5.0, 11)) % 11 == 0 && y < 3;
            if check { Some(GREEN) } else { spark.then_some(AMBER) }
        }
        Scene::Sleep => {
            // 위로 떠오르는 z 두 개
            let up = tick(t, 1.0, 3);
            let z = |ox: i32, oy: i32, s: i32| {
                let (x, y) = (x - ox, y - oy);
                (0..s).contains(&x) && (0..s).contains(&y) && (y == 0 || y == s - 1 || x + y == s - 1)
            };
            (z(0, 6 - up, 3) || z(5, 2 - up, 4)).then_some([120, 150, 190])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Scene; 9] = [
        Scene::Work(Pose::Think),
        Scene::Work(Pose::Type),
        Scene::Work(Pose::Read),
        Scene::Work(Pose::Run),
        Scene::Work(Pose::Web),
        Scene::Work(Pose::Talk),
        Scene::Wait,
        Scene::Done,
        Scene::Sleep,
    ];

    fn picture(scene: Scene, t: f32) -> Vec<Pixel> {
        (0..12).flat_map(|y| (0..24).map(move |x| pixel(scene, COATS[0], t, x, y))).collect()
    }

    #[test]
    fn scenes_move_and_differ() {
        for (i, &a) in ALL.iter().enumerate() {
            let frames: Vec<_> = (0..40).map(|n| picture(a, n as f32 * 0.1)).collect();
            assert!(frames.iter().any(|f| *f != frames[0]), "{a:?}가 움직이지 않음");
            for &b in &ALL[i + 1..] {
                assert_ne!(picture(a, 1.7), picture(b, 1.7), "{a:?} {b:?}");
            }
        }
    }
}
