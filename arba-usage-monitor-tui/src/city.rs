//! 하루를 도시로 그린다. 왼쪽 끝이 0시, 오른쪽 끝이 24시이고 건물 하나가 한 시간이다.
//! 건물 높이는 그 시간에 쓴 분, 층 색은 앱이다. 반 칸 글자(▀)로 셀 하나에 점 두 개를 찍는다.

use std::f32::consts::PI;

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

pub type Rgb = [u8; 3];
type Px = [f32; 3];

/// 인도와 도로에 쓰는 아래쪽 점 수.
const GROUND: usize = 4;

pub struct Scene<'a> {
    /// 시간마다 (앱 색, 쓴 초). 앞에 있는 앱이 아래층이다.
    pub hours: &'a [Vec<(Rgb, u32)>; 24],
    /// 지금 시각(시). 지난 날이면 24.
    pub head: f32,
    pub focus: Option<usize>,
    /// 움직임에 쓰는 흐른 시간(초).
    pub time: f32,
}

/// h시가 시작하는 칸.
pub fn column(h: usize, width: usize) -> usize {
    h * width / 24
}

pub fn render(area: Rect, buf: &mut Buffer, scene: &Scene) {
    let (w, h) = (area.width as usize, area.height as usize * 2);
    if w == 0 || h <= GROUND + 2 {
        return;
    }
    let mut c = Canvas { w, h, px: vec![[0.0; 3]; w * h] };
    sky(&mut c, scene);
    hills(&mut c);
    for hour in 0..24 {
        building(&mut c, scene, hour);
    }
    street(&mut c, scene.time);
    for y in 0..area.height {
        for x in 0..area.width {
            let (px, py) = (x as usize, y as usize * 2);
            buf[(area.x + x, area.y + y)]
                .set_char('▀')
                .set_fg(color(c.px[py * w + px]))
                .set_bg(color(c.px[(py + 1) * w + px]));
        }
    }
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<Px>,
}

impl Canvas {
    fn horizon(&self) -> usize {
        self.h - GROUND
    }

    fn hour(&self, x: usize) -> f32 {
        (x as f32 + 0.5) * 24.0 / self.w as f32
    }

    fn blend(&mut self, x: i32, y: i32, to: Px, amount: f32) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let p = &mut self.px[y as usize * self.w + x as usize];
            *p = mix(*p, to, amount.clamp(0.0, 1.0));
        }
    }
}

fn sky(c: &mut Canvas, scene: &Scene) {
    let horizon = c.horizon();
    for x in 0..c.w {
        let (top, low) = sky_colors(c.hour(x));
        for y in 0..c.h {
            let t = (y as f32 / horizon as f32).min(1.0);
            c.px[y * c.w + x] = mix(top, low, t * t);
        }
    }
    // 별은 밤 구간에만, 저마다 다른 빠르기로 반짝인다.
    for y in 0..horizon * 3 / 4 {
        for x in 0..c.w {
            let r = noise(x, y, 1);
            if r < 0.022 {
                let twinkle = 0.55 + 0.45 * (scene.time * (0.6 + r * 60.0) + r * 9000.0).sin();
                let night = 1.0 - daylight(c.hour(x)) * 2.0;
                c.blend(x as i32, y as i32, [235.0, 240.0, 255.0], twinkle * night);
            }
        }
    }
    // 지난 날은 해와 달을 모두 띄우고, 오늘은 지금 시각에 하나만 띄운다.
    let bodies: &[f32] = if scene.head >= 24.0 { &[12.3, 22.0] } else { &[scene.head] };
    for &at in bodies {
        sun_or_moon(c, at);
    }
    clouds(c, scene.time);
}

fn sun_or_moon(c: &mut Canvas, at: f32) {
    let sun = (6.0..18.6).contains(&at);
    let height = if sun {
        ((at - 6.0) / 12.6 * PI).sin()
    } else {
        ((at - 18.6).rem_euclid(24.0) / 11.4 * PI).sin()
    };
    let r = (c.h as f32 / 15.0).clamp(1.6, 3.6);
    let cx = at * c.w as f32 / 24.0;
    let low = c.horizon() as f32 - r;
    let cy = low - height * (low - r - 1.0);
    let (body, reach): (Px, f32) =
        if sun { ([255.0, 226.0, 120.0], 4.5) } else { ([236.0, 238.0, 222.0], 3.0) };
    let span = (r * reach).ceil() as i32;
    for y in cy as i32 - span..=cy as i32 + span {
        for x in cx as i32 - span..=cx as i32 + span {
            if y >= c.horizon() as i32 {
                continue;
            }
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let d = dx.hypot(dy);
            if d <= r {
                // 달에는 어두운 자국을 몇 개 둔다.
                let crater = !sun
                    && [(-0.35, -0.3, 0.3), (0.35, 0.15, 0.25), (-0.2, 0.5, 0.2)]
                        .iter()
                        .any(|&(a, b, size)| (dx / r - a).hypot(dy / r - b) < size);
                c.blend(x, y, if crater { [186.0, 190.0, 186.0] } else { body }, 1.0);
            } else {
                let glow = 1.0 - (d - r).max(0.0) / (r * (reach - 1.0));
                c.blend(x, y, body, glow.max(0.0).powi(2) * 0.35);
            }
        }
    }
}

fn clouds(c: &mut Canvas, time: f32) {
    let w = c.w as f32;
    for i in 0..6 {
        let half = w * (0.035 + 0.03 * noise(i, 0, 2));
        let cx = (noise(i, 1, 2) * w + time * (0.25 + 0.25 * noise(i, 2, 2))) % (w + half * 2.0) - half;
        let cy = c.h as f32 * (0.08 + 0.3 * noise(i, 3, 2));
        let tall = (half * 0.32).max(1.2);
        for y in (cy - tall) as i32..=(cy + tall) as i32 {
            for x in (cx - half) as i32..=(cx + half) as i32 {
                let (dx, dy) = ((x as f32 - cx) / half, (y as f32 - cy) / tall);
                let dense = 1.0 - dx * dx - dy * dy;
                if dense > 0.0 && x >= 0 {
                    let light = daylight(c.hour(x as usize));
                    let tint = mix([70.0, 80.0, 120.0], [255.0, 250.0, 245.0], light);
                    c.blend(x, y, tint, dense * (0.25 + 0.5 * light));
                }
            }
        }
    }
}

/// 멀리 있는 산. 하늘색에 섞여서 건물과 헷갈리지 않는다.
fn hills(c: &mut Canvas) {
    let horizon = c.horizon();
    for x in 0..c.w {
        let t = x as f32 / c.w as f32 * 2.0 * PI;
        let wave = 0.5 + 0.25 * (t * 3.0 + 1.0).sin() + 0.15 * (t * 7.0).sin() + 0.1 * (t * 13.0 + 2.0).sin();
        let tall = (c.h as f32 * (0.05 + 0.12 * wave)) as usize;
        let light = daylight(c.hour(x));
        let tint = mix([20.0, 26.0, 52.0], [88.0, 128.0, 140.0], light);
        for y in horizon.saturating_sub(tall)..horizon {
            c.blend(x as i32, y as i32, tint, 0.55);
        }
    }
}

/// 60분을 꽉 채웠을 때의 건물 높이(점).
fn full_height(h: usize) -> usize {
    ((h - GROUND) * 4 / 5).max(1)
}

fn building(c: &mut Canvas, scene: &Scene, hour: usize) {
    let left = column(hour, c.w);
    let width = (column(hour + 1, c.w) - left).saturating_sub(1).max(1);
    let horizon = c.horizon();
    let floors = &scene.hours[hour];
    let total: u32 = floors.iter().map(|f| f.1).sum();
    let tall = height(total, full_height(c.h));
    let light = daylight(hour as f32 + 0.5);
    let dimmed = scene.focus.is_some_and(|f| f != hour);
    let live = scene.head < 24.0 && scene.head as usize == hour;

    let (mut done, mut index) = (0, 0);
    for up in 0..tall {
        // 이 높이가 어느 앱의 층인지 찾는다.
        let here = (up as f32 + 0.5) / tall as f32 * total as f32;
        while index + 1 < floors.len() && here > (done + floors[index].1) as f32 {
            done += floors[index].1;
            index += 1;
        }
        let paint = floors[index].0.map(f32::from);
        let y = (horizon - 1 - up) as i32;
        for i in 0..width {
            let x = left + i;
            let shade = if i + 1 == width && width > 2 { 0.78 } else { 1.0 };
            let wall = paint.map(|v| v * (0.42 + 0.38 * light) * shade);
            let window = width > 2 && i % 2 == 1 && i + 1 < width && up % 2 == 1 && up + 1 < tall;
            let mut px = wall;
            if window {
                // 밤에는 불 켜진 창, 낮에는 하늘이 비친 창. 몇 초마다 몇 개가 바뀐다.
                let r = noise(x, up, 3);
                let on = noise(x, up, 4 + (scene.time / 6.0 + r * 40.0) as usize) < 0.8;
                let lit = if on { [255.0, 226.0, 150.0] } else { wall.map(|v| v * 0.55) };
                px = mix(lit, mix(paint, [225.0, 240.0, 255.0], 0.55), light);
            }
            if dimmed {
                px = mix(px, [24.0, 30.0, 52.0], 0.65);
            }
            c.blend(x as i32, y, px, 1.0);
        }
    }
    if live {
        crane(c, left, width, horizon - tall, scene.time);
    }
}

/// 지금 시간의 건물은 아직 짓는 중이라 크레인이 서 있다.
fn crane(c: &mut Canvas, left: usize, width: usize, roof: usize, time: f32) {
    let steel = [250.0, 190.0, 60.0];
    let (mast, roof) = ((left + width / 2) as i32, roof as i32);
    let top = roof - 5;
    for y in top..roof {
        c.blend(mast, y, steel, 1.0);
    }
    // 팔이 좌우로 돌고 끝에 짐이 매달린다.
    let reach = ((time * 0.5).sin() * 5.0).round() as i32;
    for i in 0..=reach.abs() {
        c.blend(mast + i * reach.signum(), top + 1, steel, 1.0);
    }
    if reach != 0 {
        c.blend(mast - reach.signum(), top + 1, steel, 1.0);
        c.blend(mast + reach, top + 2, [200.0; 3], 0.8);
    }
    let blink = if time.fract() < 0.5 { 1.0 } else { 0.25 };
    c.blend(mast, top, [255.0, 60.0, 60.0], blink);
}

fn street(c: &mut Canvas, time: f32) {
    let horizon = c.horizon();
    for x in 0..c.w {
        let light = daylight(c.hour(x));
        let walk = mix([52.0, 56.0, 78.0], [150.0, 152.0, 158.0], light);
        let road = mix([22.0, 24.0, 38.0], [70.0, 74.0, 84.0], light);
        for y in horizon..c.h {
            let dash = y == horizon + 2 && x % 6 < 3;
            let px = match y {
                _ if y == horizon => walk,
                _ if dash => mix(road, [220.0, 210.0, 160.0], 0.5),
                _ => road,
            };
            c.px[y * c.w + x] = px;
        }
    }
    // 두 차선에서 차가 반대로 달린다. 밤에는 전조등이 앞을 비춘다.
    let w = c.w as f32 + 12.0;
    for i in 0..c.w / 12 + 1 {
        let (y, dir) = if i % 2 == 0 { (horizon + 1, 1) } else { (horizon + 3, -1) };
        let speed = (5.0 + 6.0 * noise(i, 0, 5)) * dir as f32;
        let x = (noise(i, 1, 5) * w + time * speed).rem_euclid(w) as i32 - 6;
        let night = 1.0 - daylight(c.hour(x.clamp(0, c.w as i32 - 1) as usize));
        let body = [[220.0, 70.0, 70.0], [80.0, 150.0, 230.0], [235.0, 235.0, 235.0], [240.0, 180.0, 60.0]]
            [(noise(i, 2, 5) * 4.0) as usize % 4];
        let y = y as i32;
        for part in 0..3 {
            c.blend(x - part * dir, y, body, 1.0 - 0.45 * night);
        }
        c.blend(x - 2 * dir, y, [255.0, 40.0, 40.0], night);
        c.blend(x, y, [255.0, 250.0, 210.0], night);
        c.blend(x + dir, y, [255.0, 240.0, 180.0], night * 0.5);
        c.blend(x + 2 * dir, y, [255.0, 240.0, 180.0], night * 0.25);
    }
}

/// 조금이라도 썼으면 한 점은 보인다.
fn height(secs: u32, full: usize) -> usize {
    if secs == 0 {
        return 0;
    }
    ((secs.min(3600) as f32 / 3600.0 * full as f32).round() as usize).max(1)
}

/// 밤 0, 낮 1. 해 뜰 무렵과 질 무렵에 부드럽게 바뀐다.
pub fn daylight(hour: f32) -> f32 {
    let step = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    step((hour - 5.2) / 2.6) * (1.0 - step((hour - 17.0) / 2.8))
}

/// 그 시각의 하늘 위쪽 색과 지평선 색.
fn sky_colors(hour: f32) -> (Px, Px) {
    const KEYS: [(f32, Px, Px); 11] = [
        (0.0, [6.0, 8.0, 26.0], [22.0, 28.0, 64.0]),
        (4.6, [9.0, 12.0, 36.0], [40.0, 38.0, 84.0]),
        (6.2, [44.0, 52.0, 108.0], [246.0, 140.0, 104.0]),
        (7.6, [82.0, 140.0, 208.0], [250.0, 206.0, 160.0]),
        (9.5, [62.0, 142.0, 224.0], [176.0, 218.0, 244.0]),
        (14.5, [58.0, 136.0, 222.0], [182.0, 220.0, 242.0]),
        (16.6, [84.0, 128.0, 200.0], [250.0, 212.0, 150.0]),
        (18.2, [70.0, 54.0, 118.0], [252.0, 122.0, 82.0]),
        (19.6, [24.0, 22.0, 66.0], [120.0, 62.0, 112.0]),
        (21.0, [9.0, 11.0, 36.0], [34.0, 34.0, 80.0]),
        (24.0, [6.0, 8.0, 26.0], [22.0, 28.0, 64.0]),
    ];
    let i = KEYS.iter().rposition(|k| k.0 <= hour).unwrap_or(0).min(KEYS.len() - 2);
    let (a, b) = (KEYS[i], KEYS[i + 1]);
    let t = ((hour - a.0) / (b.0 - a.0)).clamp(0.0, 1.0);
    (mix(a.1, b.1, t), mix(a.2, b.2, t))
}

fn mix(a: Px, b: Px, t: f32) -> Px {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn color(p: Px) -> Color {
    let [r, g, b] = p.map(|v| v as u8);
    Color::Rgb(r, g, b)
}

/// 자리마다 정해진 0~1 값.
pub fn noise(x: usize, y: usize, salt: usize) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ (salt as u32).wrapping_mul(0xC2B2_AE3D);
    n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
    n = (n ^ (n >> 12)).wrapping_mul(0x297A_2D39);
    (n ^ (n >> 15)) as f32 / u32::MAX as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights() {
        assert_eq!(height(0, 40), 0);
        assert_eq!(height(5, 40), 1);
        assert_eq!(height(1800, 40), 20);
        assert_eq!(height(9999, 40), 40);
    }

    #[test]
    fn day_and_night() {
        assert_eq!(daylight(0.0), 0.0);
        assert_eq!(daylight(12.0), 1.0);
        assert_eq!(daylight(23.0), 0.0);
        let bright = |h| sky_colors(h).0.iter().sum::<f32>();
        assert!(bright(12.0) > bright(6.0) && bright(6.0) > bright(1.0));
        assert_eq!(sky_colors(24.0), sky_colors(0.0));
    }

    #[test]
    fn floors_follow_app_share() {
        let mut hours: [Vec<(Rgb, u32)>; 24] = Default::default();
        hours[12] = vec![([255, 0, 0], 2400), ([0, 0, 255], 1200)];
        let scene = Scene { hours: &hours, head: 24.0, focus: None, time: 0.0 };
        let mut c = Canvas { w: 48, h: 64, px: vec![[0.0; 3]; 48 * 64] };
        building(&mut c, &scene, 12);
        let column: Vec<Px> = (0..c.horizon()).map(|y| c.px[y * 48 + 24]).collect();
        let red = column.iter().filter(|p| p[0] > 0.0).count();
        let blue = column.iter().filter(|p| p[2] > 0.0).count();
        assert_eq!((red, blue), (32, 16));
        assert!(column.last().unwrap()[0] > 0.0, "가장 많이 쓴 앱이 아래층");
    }

    #[test]
    fn any_size_and_time() {
        let mut hours: [Vec<(Rgb, u32)>; 24] = Default::default();
        hours[0] = vec![([200, 100, 50], 3600)];
        hours[23] = vec![([200, 100, 50], 9000)];
        for (w, h) in [(0, 0), (1, 1), (10, 3), (23, 4), (72, 10), (300, 60)] {
            for head in [0.0, 6.0, 12.0, 23.99, 24.0] {
                let area = Rect::new(0, 0, w, h);
                let mut buf = Buffer::empty(area);
                render(area, &mut buf, &Scene { hours: &hours, head, focus: Some(3), time: head * 1e4 });
            }
        }
    }
}
