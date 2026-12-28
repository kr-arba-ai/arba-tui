//! 가운데 용광로. 불꽃은 전력, 쇳물의 양은 비디오 메모리, 쇳물의 빛은 온도, 불티는 사용률이다.
//! 한 칸을 위아래 두 점으로 나눠 그린다.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
};

type Rgb = [f32; 3];

pub const BACKGROUND: [u8; 3] = [14, 11, 13];

/// 용광로에 비칠 값. 비율은 모두 0~1.
#[derive(Clone, Default)]
pub struct Charge {
    /// 전력 한도 대비 전력
    pub fire: f32,
    pub usage: f32,
    /// 쉴 때 온도를 0, 성능을 낮추는 온도를 1로 본 값
    pub heat: f32,
    pub fill: f32,
    /// 앱 이름, 쇳물 전체에서 차지하는 비율. 아래에서 위로 쌓는다.
    pub layers: Vec<(String, f32)>,
}

struct Spark {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
}

pub struct Furnace {
    target: Charge,
    /// 화면에 보이는 값. 목표로 천천히 다가간다.
    fire: f32,
    usage: f32,
    heat: f32,
    fill: f32,
    flames: Vec<f32>,
    size: (usize, usize),
    sparks: Vec<Spark>,
    tick: u32,
    seed: u32,
}

/// 점 단위로 잰 용광로의 모양.
struct Shape {
    w: f32,
    h: f32,
    cx: f32,
    /// 벽 두께
    wall: f32,
    /// 굴뚝 폭의 절반
    flue: f32,
    /// 아치 꼭대기와 아치가 끝나고 벽이 곧아지는 높이
    crown: f32,
    spring: f32,
    /// 도가니의 위와 아래
    pot_top: f32,
    pot_bottom: f32,
}

#[derive(PartialEq)]
enum Part {
    Outside,
    Brick,
    Inside,
}

impl Shape {
    fn new(w: usize, h: usize) -> Self {
        let (w, h) = (w as f32, h as f32);
        let crown = h * 0.09;
        let arch = (w * 0.24).min(h * 0.24);
        let spring = crown + arch;
        let room = h - 2.0 - spring;
        Self {
            w,
            h,
            cx: w / 2.0,
            wall: (w / 13.0).clamp(2.0, 6.0),
            flue: (w * 0.11).max(3.0),
            crown,
            spring,
            pot_top: spring + room * 0.02,
            pot_bottom: spring + room * 0.74,
        }
    }

    fn arch(&self, y: f32, half: f32, rise: f32) -> f32 {
        let up = ((self.spring - y) / rise).max(0.0);
        if up >= 1.0 { 0.0 } else { half * (1.0 - up * up).sqrt() }
    }

    fn part(&self, x: f32, y: f32) -> Part {
        let dx = (x - self.cx).abs();
        let rise = self.spring - self.crown;
        let inner_rise = (rise - self.wall * 0.7).max(1.0);
        let in_flue = y < self.spring && dx < self.flue - 1.5;
        let inner = self.arch(y, self.w / 2.0 - self.wall, inner_rise);
        if in_flue || (dx < inner && y < self.h - 2.0) {
            Part::Inside
        } else if dx < self.arch(y, self.w / 2.0, rise) || (y < self.spring && dx < self.flue) {
            Part::Brick
        } else {
            Part::Outside
        }
    }

    /// 그 높이에서 도가니 바깥 폭의 절반. 아래로 갈수록 좁아지고 바닥 모서리는 둥글다.
    fn pot(&self, y: f32) -> f32 {
        if y < self.pot_top || y >= self.pot_bottom {
            return 0.0;
        }
        let half = self.w / 2.0 - self.wall;
        let down = (y - self.pot_top) / (self.pot_bottom - self.pot_top);
        let mut out = half * (0.84 - 0.10 * down);
        let corner = (half * 0.25).min((self.pot_bottom - self.pot_top) * 0.3);
        let into = y + 0.5 - (self.pot_bottom - corner);
        if into > 0.0 {
            out -= corner * (1.0 - (1.0 - (into / corner).min(1.0).powi(2)).sqrt());
        }
        out
    }

    /// 쇳물이 담기는 바닥 높이.
    fn melt_floor(&self) -> f32 {
        self.pot_bottom - 1.5
    }
}

impl Furnace {
    pub fn new() -> Self {
        Self {
            target: Charge::default(),
            fire: 0.0,
            usage: 0.0,
            heat: 0.0,
            fill: 0.0,
            flames: Vec::new(),
            size: (0, 0),
            sparks: Vec::new(),
            tick: 0,
            seed: 0x9E37_79B9,
        }
    }

    pub fn charge(&mut self, c: Charge) {
        self.target = c;
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        (self.seed >> 8) as f32 / (1 << 24) as f32
    }

    /// 한 프레임만큼 불을 움직인다. 크기는 직전에 그린 화면을 따른다.
    pub fn step(&mut self) {
        let ease = |now: &mut f32, to: f32| *now += (to.clamp(0.0, 1.0) - *now) * 0.08;
        ease(&mut self.fire, self.target.fire);
        ease(&mut self.usage, self.target.usage);
        ease(&mut self.heat, self.target.heat);
        ease(&mut self.fill, self.target.fill);
        self.tick = self.tick.wrapping_add(1);
        let (w, h) = self.size;
        if w == 0 || h < 8 {
            return;
        }
        self.burn(w, h);
        self.fly(&Shape::new(w, h));
    }

    /// 바닥에서 뿌린 불씨가 한 점씩 올라가며 식는다. 전력이 클수록 천천히 식어 불꽃이 높다.
    fn burn(&mut self, w: usize, h: usize) {
        let height = h as f32 * (0.10 + 0.75 * self.fire);
        let cooling = 1.0 / height;
        let bed = h - 3;
        for x in 0..w {
            let flicker = self.random() - 0.5;
            self.flames[bed * w + x] =
                0.68 + 0.27 * self.fire + 0.22 * self.tongue(x) + 0.16 * flicker;
        }
        for y in 0..bed {
            for x in 0..w {
                let roll = self.random();
                let drift = (roll * 3.0) as isize - 1;
                let from = (x as isize + drift).clamp(0, w as isize - 1) as usize;
                let cool = self.random() * 2.0 * cooling * (1.0 - 0.45 * self.tongue(x));
                self.flames[y * w + x] = (self.flames[(y + 1) * w + from] - cool).max(0.0);
            }
        }
    }

    /// 천천히 움직이는 불길의 갈래(-1~1). 이웃한 점과 프레임이 이어져야 불꽃이 혀처럼 솟는다.
    fn tongue(&self, x: usize) -> f32 {
        let (x, t) = (x as f32, self.tick as f32);
        ((x * 0.43 + t * 0.06).sin() + (x * 0.19 - t * 0.045).sin()) / 2.0
    }

    fn fly(&mut self, shape: &Shape) {
        for s in &mut self.sparks {
            s.x += s.vx;
            s.y += s.vy;
            s.life -= 0.012;
            // 아치에 가까워지면 굴뚝 쪽으로 빨려 간다.
            if s.y < shape.spring {
                s.vx += (shape.cx - s.x) * 0.02;
                s.vx *= 0.8;
            }
        }
        self.sparks.retain(|s| s.life > 0.0 && s.y >= 0.0 && shape.part(s.x, s.y) == Part::Inside);
        // 큰 화면일수록 불티도 많아야 비슷하게 보인다.
        let mut births = self.usage * shape.w / 22.0;
        while births > 0.0 {
            if self.random() < births {
                let surface = self.surface(shape);
                let half = shape.pot(surface.max(shape.pot_top)) - 2.0;
                let x = shape.cx + (self.random() * 2.0 - 1.0) * half;
                let (vx, vy) = (self.random() * 0.8 - 0.4, -0.5 - self.random() * 0.9);
                let life = 0.5 + self.random() * 0.5;
                self.sparks.push(Spark { x, y: surface - 1.0, vx, vy, life });
            }
            births -= 1.0;
        }
    }

    fn surface(&self, shape: &Shape) -> f32 {
        let floor = shape.melt_floor();
        floor - self.fill * (floor - shape.pot_top - 1.0)
    }

    pub fn render(&mut self, area: Rect, buf: &mut Buffer) {
        let (w, h) = (area.width as usize, area.height as usize * 2);
        if w < 8 || h < 16 {
            return;
        }
        if self.size != (w, h) {
            self.size = (w, h);
            self.flames = vec![0.0; w * h];
            self.sparks.clear();
        }
        let shape = Shape::new(w, h);
        let mut px: Vec<Rgb> = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                px.push(self.pixel(&shape, x, y));
            }
        }
        for s in &self.sparks {
            let (x, y) = (s.x as usize, s.y as usize);
            if x < w && y < h {
                let hot = ramp(&FIRE, 0.55 + 0.45 * s.life);
                px[y * w + x] = mix(px[y * w + x], hot, (s.life * 1.6).min(1.0));
            }
        }
        for row in 0..area.height {
            for col in 0..area.width {
                let i = row as usize * 2 * w + col as usize;
                buf[(area.x + col, area.y + row)]
                    .set_symbol("▀")
                    .set_fg(color(px[i]))
                    .set_bg(color(px[i + w]));
            }
        }
        self.labels(&shape, area, buf);
    }

    fn pixel(&self, shape: &Shape, x: usize, y: usize) -> Rgb {
        let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
        let glow = (0.25 + 0.45 * self.fire + 0.45 * self.heat).min(1.0);
        match shape.part(fx, fy) {
            Part::Outside => BACKGROUND.map(f32::from),
            Part::Brick => brick(shape, x, y, glow),
            Part::Inside => {
                let dx = (fx - shape.cx).abs();
                let pot = shape.pot(fy);
                if dx < pot {
                    if dx < pot - 1.6 && fy < shape.melt_floor() {
                        let wave = (fx * 0.35 + self.tick as f32 * 0.16).sin()
                            * (fx * 0.13 - self.tick as f32 * 0.09).cos()
                            * (0.4 + 1.2 * self.usage);
                        let top = self.surface(shape) + wave;
                        if fy >= top {
                            return self.melt(shape, fx, fy, top);
                        }
                    } else {
                        // 흑연 도가니. 아래쪽이 불에 달궈진다.
                        let down = (fy - shape.pot_top) / (shape.pot_bottom - shape.pot_top);
                        let red = glow * down * down;
                        return mix([70.0, 66.0, 72.0], [205.0, 74.0, 30.0], red * 0.75);
                    }
                }
                // 숯과 그 위의 불꽃
                let back = mix([24.0, 13.0, 13.0], [92.0, 30.0, 14.0], glow * fy / shape.h);
                if y + 4 >= self.size.1 {
                    let pulse = (self.tick as f32 * 0.08 + hash(x / 2, y) * 6.3).sin() * 0.12;
                    return ramp(&FIRE, 0.35 + 0.3 * self.fire + 0.2 * hash(x / 2, y) + pulse);
                }
                let flame = self.flames[y * self.size.0 + x];
                if flame > 0.05 { mix(back, ramp(&FIRE, flame), (flame * 2.5).min(1.0)) } else { back }
            }
        }
    }

    fn melt(&self, shape: &Shape, x: f32, y: f32, top: f32) -> Rgb {
        let floor = shape.melt_floor();
        let depth = ((floor - y) / (floor - top).max(1.0)).clamp(0.0, 1.0);
        let t = self.tick as f32 * 0.05;
        let shimmer = (x * 0.21 + t).sin() * (y * 0.37 - t * 0.7).sin()
            + 0.6 * (x * 0.11 - t * 0.6 + y * 0.23).sin();
        // 백열에 가까워도 얼룩이 보이도록 밝기가 아니라 온도를 흔든다.
        let mut base = ramp(&METAL, self.heat * 0.92 + 0.06 * shimmer);
        // 층이 번갈아 밝아져 앱 사이의 경계가 보인다.
        if self.layer(depth).is_some_and(|i| i % 2 == 1) {
            base = base.map(|c| c * 0.72);
        }
        let skin = if y - top < 1.0 { 0.4 } else { 0.0 };
        mix(base, [255.0, 244.0, 200.0], skin)
    }

    /// 바닥을 0, 수면을 1로 봤을 때 그 높이에 있는 층.
    fn layer(&self, depth: f32) -> Option<usize> {
        let mut end = 0.0;
        self.target.layers.iter().position(|(_, share)| {
            end += share;
            depth < end
        })
    }

    /// 글자 한 줄이 들어갈 만큼 두꺼운 층에 앱 이름을 쓴다.
    fn labels(&self, shape: &Shape, area: Rect, buf: &mut Buffer) {
        let floor = shape.melt_floor();
        // 수면의 물결에 글자가 잠기지 않게 조금 낮춰 잡는다.
        let height = floor - self.surface(shape) - 1.0;
        let mut below = 0.0;
        for (i, (name, share)) in self.target.layers.iter().enumerate() {
            let (bottom, top) = (floor - below * height, floor - (below + share) * height);
            below += share;
            let first = (top / 2.0).ceil() as u16;
            let end = (bottom / 2.0).floor() as u16;
            if first >= end || end > area.height {
                continue;
            }
            let row = first + (end - first - 1) / 2;
            let room = (shape.pot(row as f32 * 2.0 + 1.0) * 2.0 - 6.0).max(0.0) as usize;
            let text = crate::ui::clip(name, room);
            let width = Span::raw(&text).width() as u16;
            if width < 3 {
                continue;
            }
            let mut base = ramp(&METAL, self.heat * 0.92);
            if i % 2 == 1 {
                base = base.map(|c| c * 0.72);
            }
            let bright = base[0] * 0.3 + base[1] * 0.6 + base[2] * 0.1 > 120.0;
            let ink = if bright { Color::Rgb(40, 12, 6) } else { Color::Rgb(255, 236, 210) };
            let style = Style::new().fg(ink).bg(color(base)).add_modifier(Modifier::BOLD);
            let x = area.x + (area.width - width) / 2;
            buf.set_string(x, area.y + row, text, style);
        }
    }
}

fn brick(shape: &Shape, x: usize, y: usize, glow: f32) -> Rgb {
    let course = y / 4;
    let shifted = x + (course % 2) * 5;
    let mortar = y.is_multiple_of(4) || shifted.is_multiple_of(10);
    let shade = 0.8 + 0.35 * hash(shifted / 10, course);
    let base = if mortar { [44.0, 33.0, 34.0] } else { [112.0, 50.0, 38.0].map(|c| c * shade) };
    // 안쪽 벽일수록 불빛을 많이 받는다.
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let edge = shape.w / 2.0 - (fx - shape.cx).abs();
    let near = (edge / shape.wall).clamp(0.0, 1.0) * (0.35 + 0.65 * fy / shape.h);
    mix(base.map(|c| c * 0.75), [255.0, 122.0, 40.0], near * glow * 0.45)
}

/// 자리마다 늘 같은 0~1 값.
fn hash(x: usize, y: usize) -> f32 {
    let mut n = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
}

const FIRE: [Rgb; 6] = [
    [24.0, 10.0, 12.0],
    [110.0, 20.0, 12.0],
    [205.0, 58.0, 14.0],
    [248.0, 128.0, 24.0],
    [255.0, 204.0, 80.0],
    [255.0, 250.0, 214.0],
];

/// 식은 쇳물의 검붉은색부터 백열까지.
const METAL: [Rgb; 6] = [
    [104.0, 26.0, 22.0],
    [160.0, 38.0, 20.0],
    [214.0, 70.0, 18.0],
    [246.0, 126.0, 26.0],
    [255.0, 192.0, 70.0],
    [255.0, 244.0, 196.0],
];

fn ramp(stops: &[Rgb; 6], v: f32) -> Rgb {
    let at = v.clamp(0.0, 1.0) * 5.0;
    let i = (at as usize).min(4);
    mix(stops[i], stops[i + 1], at - i as f32)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn color(c: Rgb) -> Color {
    let [r, g, b] = c.map(|v| v.clamp(0.0, 255.0) as u8);
    Color::Rgb(r, g, b)
}

/// 온도를 쇳물 색으로 바꾼다. 옆 패널의 온도 색을 용광로와 맞출 때 쓴다.
pub fn metal(heat: f32) -> Color {
    // 어두운 배경 위의 글자가 읽히도록 가장 어두운 구간은 건너뛴다.
    color(ramp(&METAL, 0.4 + 0.5 * heat.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled(charge: Charge, w: u16, h: u16) -> (Furnace, Buffer) {
        let area = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(area);
        let mut f = Furnace::new();
        f.charge(charge);
        for _ in 0..150 {
            f.render(area, &mut buf);
            f.step();
        }
        f.render(area, &mut buf);
        (f, buf)
    }

    #[test]
    fn more_power_means_taller_flames() {
        let total = |fire| {
            let (f, _) = settled(Charge { fire, ..Charge::default() }, 60, 30);
            f.flames.iter().sum::<f32>()
        };
        assert!(total(0.9) > total(0.1) * 2.0);
    }

    #[test]
    fn sparks_follow_usage() {
        let count = |usage| settled(Charge { usage, ..Charge::default() }, 60, 30).0.sparks.len();
        assert_eq!(count(0.0), 0);
        assert!(count(1.0) > 10);
    }

    #[test]
    fn melt_rises_with_memory() {
        let level = |fill| {
            let (f, _) = settled(Charge { fill, ..Charge::default() }, 60, 30);
            f.surface(&Shape::new(60, 60))
        };
        assert!(level(0.9) < level(0.2) - 10.0);
    }

    #[test]
    fn thick_layers_are_labeled_and_thin_ones_are_not() {
        let layers = vec![("python".to_owned(), 0.6), ("dwm".to_owned(), 0.39), ("tiny".to_owned(), 0.01)];
        let (_, buf) = settled(Charge { fill: 0.8, layers, ..Charge::default() }, 60, 30);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("python") && text.contains("dwm") && !text.contains("tiny"));
    }
}
