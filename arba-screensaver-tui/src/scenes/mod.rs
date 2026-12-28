//! 화면 목록. 새 화면은 `Scene`을 구현하고 `LIST`에 한 줄을 더하면 메뉴와 실행 옵션에 나온다.

mod aquarium;
mod fire;
mod friends;
mod matrix;
mod rain;
mod space;

use ratatui::{buffer::Buffer, layout::Rect};

use crate::canvas::Canvas;

pub trait Scene {
    /// `dt`초만큼 움직이고 도화지 전체를 그린다. 도화지 크기는 언제든 바뀔 수 있다.
    fn frame(&mut self, c: &mut Canvas, dt: f32);

    /// 그림 위에 진짜 글자를 얹는다. `light`는 화면 밝기(0~1)다.
    fn text(&self, _area: Rect, _buf: &mut Buffer, _light: f32) {}

    /// 시계를 놓아도 되는 위쪽 높이의 비율. 얼굴처럼 가리면 안 되는 그림이 있으면 줄인다.
    fn clock_room(&self) -> f32 {
        1.0
    }
}

pub struct Info {
    pub name: &'static str,
    /// 실행 옵션에 쓰는 영어 이름
    pub id: &'static str,
    pub about: &'static str,
    pub accent: [u8; 3],
    pub open: fn(u64) -> Box<dyn Scene>,
}

pub const LIST: [Info; 6] = [
    Info {
        name: "우주",
        id: "space",
        about: "별 사이를 날며 행성을 스쳐 지나갑니다",
        accent: [170, 140, 255],
        open: |seed| Box::new(space::Space::new(seed)),
    },
    Info {
        name: "비",
        id: "rain",
        about: "비 오는 밤 도시와 물에 비친 네온",
        accent: [90, 190, 255],
        open: |seed| Box::new(rain::Rain::new(seed)),
    },
    Info {
        name: "불꽃",
        id: "fire",
        about: "숲속 모닥불, 멀리서 터지는 불꽃놀이",
        accent: [255, 150, 60],
        open: |seed| Box::new(fire::Fire::new(seed)),
    },
    Info {
        name: "수족관",
        id: "aquarium",
        about: "산호초를 오가는 물고기 떼와 고래",
        accent: [70, 220, 190],
        open: |seed| Box::new(aquarium::Aquarium::new(seed)),
    },
    Info {
        name: "매트릭스",
        id: "matrix",
        about: "쏟아지는 초록 글자 비",
        accent: [80, 235, 120],
        open: |seed| Box::new(matrix::Matrix::new(seed)),
    },
    Info {
        name: "AI 친구들",
        id: "friends",
        about: "클로드쨩, 제미나이쨩, 챗지피티쨩의 놀이 시간",
        accent: [255, 150, 190],
        open: |seed| Box::new(friends::Friends::new(seed)),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_survives_any_size() {
        for info in &LIST {
            let mut scene = (info.open)(3);
            let mut c = Canvas::new();
            for (w, h) in [(80, 24), (1, 1), (3, 40), (200, 2), (30, 9), (240, 67)] {
                c.fit(Rect::new(0, 0, w, h));
                for i in 0..60 {
                    // 멈춤(0초)과 버벅임도 섞는다.
                    scene.frame(&mut c, [0.04, 0.0, 0.2][i % 3]);
                    let area = Rect::new(0, 0, w, h);
                    scene.text(area, &mut Buffer::empty(area), 0.5);
                }
                let sane = c.px.iter().flatten().all(|v| v.is_finite() && *v >= 0.0);
                assert!(sane, "{} {w}x{h}", info.name);
            }
        }
    }

    #[test]
    fn long_run_keeps_moving() {
        for info in &LIST {
            let mut scene = (info.open)(5);
            let mut c = Canvas::new();
            c.fit(Rect::new(0, 0, 40, 14));
            // 0.2초씩 약 한 시간
            for _ in 0..18_000 {
                scene.frame(&mut c, 0.2);
            }
            let before = c.px.clone();
            scene.frame(&mut c, 0.2);
            assert_ne!(before, c.px, "{}", info.name);
        }
    }
}
