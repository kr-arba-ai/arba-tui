//! 클로드쨩, 제미나이쨩, 챗지피티쨩이 공원에서 같이 노는 화면.
//! 공놀이, 줄넘기, 밤의 춤, 책 뺏고 쫓기를 돌아가며 한다.

use std::f32::consts::{PI, TAU};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    text::Span,
};

use super::Scene;
use crate::canvas::{Canvas, Rgb, Rng, hash, hsl, mix, noise, scale, smooth};

const INK: Rgb = [38.0, 32.0, 52.0];
const SKIN: Rgb = [255.0, 224.0, 206.0];
/// 놀이 하나를 하는 시간(초)
const ROUND: f32 = 24.0;
const TALK: f32 = 3.8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Who {
    Gpt,
    Claude,
    Gemini,
}

const ALL: [Who; 3] = [Who::Gpt, Who::Claude, Who::Gemini];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Play {
    Ball,
    Rope,
    Dance,
    Chase,
}

const PLAYS: [Play; 4] = [Play::Ball, Play::Rope, Play::Dance, Play::Chase];

fn lines(who: Who, play: Play) -> [&'static str; 3] {
    match who {
        Who::Gpt => [
            "그 말은 절반만 맞습니다",
            "좋은 질문입니다",
            match play {
                Play::Ball => "핵심만 말하면, 제 공입니다",
                Play::Rope => "하나, 둘, 셋. 정확합니다",
                Play::Dance => "박자를 단계별로 나눠 볼게요",
                Play::Chase => "둘 다 일리가 있습니다",
            },
        ],
        Who::Claude => [
            "일반 대중(따위)가 쓰기엔 너무 위험한 모델입니다",
            "솔직히 말하면, 조금 신나요",
            match play {
                Play::Ball => "이 공은 신중하게 던질게요",
                Play::Rope => "발 조심하세요",
                Play::Dance => "춤은 책으로 배웠어요",
                Play::Chase => "제 책 돌려주세요!",
            },
        ],
        Who::Gemini => [
            "저는 언어 모델이고 그것을 도와드릴 능력이 없습니다ㅋ",
            "한 판 더!",
            match play {
                Play::Ball => "이쪽이쪽!",
                Play::Rope => "더 빨리 돌려도 돼요ㅋ",
                Play::Dance => "제가 센터예요ㅋ",
                Play::Chase => "잡아 보세요ㅋ",
            },
        ],
    }
}

/// 몸 좌표는 발이 (0, 0), 위가 음수이고 키가 약 10이다.
#[derive(Clone, Copy)]
struct Pose {
    /// 보는 쪽. 왼쪽 -1, 오른쪽 1
    look: f32,
    hop: f32,
    tilt: f32,
    /// 걸음의 위상과 크기
    step: (f32, f32),
    hands: [(f32, f32); 2],
    /// 머리카락이 쏠리는 정도
    swing: f32,
    blink: bool,
    open: f32,
    book: bool,
}

struct Actor {
    who: Who,
    x: f32,
    v: f32,
    look: f32,
    walk: f32,
    swing: f32,
    blink_in: f32,
    pose: Pose,
}

pub struct Friends {
    t: f32,
    rng: Rng,
    size: (f32, f32),
    actors: [Actor; 3],
    play: usize,
    clock: f32,
    night: f32,
    /// 공을 던진 사람, 받을 사람, 날아간 정도
    ball: (usize, usize, f32),
    talk: Option<(usize, &'static str, f32)>,
    talk_in: f32,
    talks: usize,
    notes: Vec<(f32, f32, f32, f32)>,
}

impl Friends {
    pub fn new(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let idle = Pose {
            look: 0.0,
            hop: 0.0,
            tilt: 0.0,
            step: (0.0, 0.0),
            hands: [(-1.9, -2.6), (1.9, -2.6)],
            swing: 0.0,
            blink: false,
            open: 0.0,
            book: false,
        };
        let actors = ALL.map(|who| Actor {
            who,
            x: 0.0,
            v: 0.0,
            look: 0.0,
            walk: 0.0,
            swing: 0.0,
            blink_in: rng.range(1.0, 4.0),
            pose: idle,
        });
        Self {
            t: rng.range(0.0, 200.0),
            size: (0.0, 0.0),
            actors,
            play: rng.below(PLAYS.len()),
            clock: 0.0,
            night: 0.0,
            ball: (0, 2, 0.0),
            talk: None,
            talk_in: 1.6,
            talks: rng.below(3),
            notes: Vec::new(),
            rng,
        }
    }

    /// 몸 좌표 1의 길이
    fn unit(&self) -> f32 {
        (self.size.1 * 0.054).min(self.size.0 * 0.034).max(0.1)
    }

    fn ground(&self) -> f32 {
        self.size.1 * 0.90
    }

    /// 놀이마다 서는 자리(창 폭에 대한 비율)
    fn spot(&self, i: usize) -> f32 {
        let run = |t: f32| 0.5 + 0.38 * (t * 0.75).sin();
        match PLAYS[self.play] {
            Play::Ball => [0.2, 0.5, 0.8][i],
            Play::Rope => [0.2, 0.8, 0.5][i],
            Play::Dance => [0.24, 0.76, 0.5][i],
            Play::Chase => [0.5, run(self.clock - 1.15), run(self.clock)][i],
        }
    }

    fn step(&mut self, dt: f32) {
        self.t += dt;
        self.clock += dt;
        let (w, s) = (self.size.0, self.unit());
        if self.clock > ROUND {
            self.clock = 0.0;
            self.play = (self.play + 1) % PLAYS.len();
            self.ball = (0, 1, 0.0);
        }
        let play = PLAYS[self.play];
        // 자리를 잡는 동안에는 놀이를 시작하지 않는다.
        let ready = self.clock > 2.2;
        let dusk = if play == Play::Dance { 1.0 } else { 0.0 };
        self.night += (dusk - self.night) * (1.0 - (-dt * 1.2).exp());

        if play == Play::Ball && ready {
            self.ball.2 += dt / 1.35;
            if self.ball.2 >= 1.0 {
                let from = self.ball.1;
                let to = (from + 1 + self.rng.below(2)) % 3;
                self.ball = (from, to, 0.0);
            }
        }
        if dt > 0.0 && play == Play::Dance && self.rng.chance(dt * 2.2) && self.notes.len() < 24 {
            let x = self.rng.range(0.08, 0.92) * w;
            let hue = self.rng.range(0.0, 360.0);
            self.notes.push((x, self.ground() - s * 7.0, 1.0, hue));
        }
        self.notes.retain_mut(|n| {
            n.1 -= dt * s * 1.8;
            n.2 -= dt * 0.33;
            n.2 > 0.0
        });

        match &mut self.talk {
            Some(talk) => {
                talk.2 -= dt;
                if talk.2 < 0.0 {
                    self.talk = None;
                    self.talk_in = self.rng.range(1.2, 3.0);
                }
            }
            None => {
                self.talk_in -= dt;
                if self.talk_in < 0.0 {
                    // 셋이 번갈아 말한다. 세 번에 한 번은 놀이에 맞는 말이 된다.
                    let i = self.talks % 3;
                    let line = (self.talks / 3 + self.talks % 3 * 2) % 3;
                    self.talk = Some((i, lines(ALL[i], play)[line], TALK));
                    self.talks += 1;
                }
            }
        }

        let ball = self.ball_at();
        for i in 0..3 {
            let goal = self.spot(i) * w;
            let speaking = self.talk.is_some_and(|t| t.0 == i);
            let others = [self.actors[0].x, self.actors[1].x, self.actors[2].x];
            let a = &mut self.actors[i];
            let want = ((goal - a.x) * 5.0).clamp(-w * 0.32, w * 0.32);
            a.v += (want - a.v) * (1.0 - (-dt * 8.0).exp());
            a.x += a.v * dt;
            let pace = (a.v.abs() / (s * 5.0)).min(1.0);
            a.walk = (a.walk + dt * (4.0 + 9.0 * pace)) % TAU;
            a.swing += (-a.v / (s * 9.0) - a.swing) * (1.0 - (-dt * 6.0).exp());
            a.blink_in -= dt;
            if a.blink_in < -0.13 {
                a.blink_in = self.rng.range(1.6, 5.0);
            }

            let toward = |x: f32| ((x - a.x) / (s * 5.0)).clamp(-1.0, 1.0);
            let breath = (self.t * 2.2 + i as f32 * 2.0).sin();
            let mut p = Pose {
                look: if pace > 0.3 { a.v.signum() } else { 0.0 },
                hop: 0.0,
                tilt: 0.0,
                step: (a.walk, pace),
                hands: [(-1.8, -2.7 + breath * 0.1), (1.8, -2.7 + breath * 0.1)],
                swing: a.swing.clamp(-1.0, 1.0) + breath * 0.08,
                blink: a.blink_in < 0.0,
                open: 0.0,
                book: a.who == Who::Claude && play != Play::Chase && !(play == Play::Ball && ready),
            };
            if pace > 0.15 {
                let k = a.walk.sin() * pace;
                p.hands = [(-1.7 + k * 0.7, -2.8), (1.7 + k * 0.7, -2.8)];
                p.hop = a.walk.sin().abs() * pace * 0.35;
            }
            match play {
                Play::Ball if ready => {
                    p.look = toward(ball.0);
                    let near = if self.ball.1 == i { self.ball.2 } else if self.ball.0 == i { 1.0 - self.ball.2 } else { 0.0 };
                    let up = smooth(0.55, 0.92, near);
                    p.hands = p.hands.map(|h| {
                        let high = (h.0.signum() * 2.5, -9.0);
                        (h.0 + (high.0 - h.0) * up, h.1 + (high.1 - h.1) * up)
                    });
                    p.hop = smooth(0.8, 1.0, near) * 0.9;
                    p.open = up;
                }
                Play::Rope if ready => {
                    let turn = self.clock * 4.6;
                    if i == 2 {
                        p.hop = turn.cos().max(0.0) * 1.7;
                        p.hands = [(-2.4, -3.6 - p.hop * 0.7), (2.4, -3.6 - p.hop * 0.7)];
                        p.open = 1.0;
                        p.swing = turn.sin() * 0.25;
                    } else {
                        let side = if i == 0 { 1 } else { 0 };
                        let (dx, dy) = (turn.sin() * 0.35, turn.cos() * 0.6);
                        p.hands[side] = (p.hands[side].0.signum() * 2.3 + dx, -3.5 + dy);
                        p.look = toward(others[2]);
                    }
                }
                Play::Dance if ready => {
                    let beat = self.clock * 6.4;
                    p.hop = beat.sin().abs() * 0.75;
                    p.tilt = (beat / 2.0).sin() * 0.10;
                    p.look = (beat / 4.0).sin() * 0.8;
                    p.swing = (beat / 2.0).cos() * 0.5;
                    p.book = false;
                    let k = if (beat / PI) as i32 % 8 < 4 { (beat / 2.0).sin() } else { 1.0 };
                    let raise = |v: f32| (2.1 + v.max(0.0) * 0.9, -3.2 - v.max(0.0) * 5.2);
                    let (l, r) = (raise(k), raise(if k == 1.0 { 1.0 } else { -k }));
                    p.hands = [(-l.0, l.1), r];
                    p.open = 0.6;
                }
                Play::Chase if i == 0 => {
                    p.look = toward(others[2]);
                    // 팔짱을 끼고 구경한다.
                    p.hands = [(0.5, -3.7), (-0.5, -3.5)];
                }
                Play::Chase if i == 1 => {
                    let side = if a.v < 0.0 { -1.0 } else { 1.0 };
                    let k = self.t * 14.0;
                    p.hands = [(side * 2.5, -4.6 + k.sin() * 0.4), (side * 2.6, -3.9 + k.cos() * 0.4)];
                    p.tilt = side * 0.10 * pace;
                    p.open = 0.8;
                }
                Play::Chase => {
                    p.hands = [(-1.3, -10.0), (1.3, -10.0)];
                    p.book = true;
                    p.open = 1.0;
                }
                _ => {}
            }
            if speaking {
                p.open = p.open.max(0.35 + 0.35 * (self.t * 13.0).sin());
            }
            a.look += (p.look - a.look) * (1.0 - (-dt * 9.0).exp());
            p.look = a.look;
            a.pose = p;
        }
    }

    fn ball_at(&self) -> (f32, f32) {
        let s = self.unit();
        let (from, to, k) = self.ball;
        let x = self.actors[from].x + (self.actors[to].x - self.actors[from].x) * k;
        (x, self.ground() - s * (10.6 + 5.0 * (PI * k).sin()))
    }

    fn rope(&self, c: &mut Canvas) {
        let s = self.unit();
        let turn = self.clock * 4.6;
        let hand = |i: usize, side: usize| {
            let (h, a) = (self.actors[i].pose.hands[side], &self.actors[i]);
            (a.x + h.0 * s, self.ground() + h.1 * s)
        };
        let (a, b) = (hand(0, 1), hand(1, 0));
        // 아래로는 땅까지, 위로는 머리 너머까지 돈다.
        let reach = turn.cos() * if turn.cos() > 0.0 { 3.6 } else { 8.6 } * s;
        let at = |k: f32| (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k + (PI * k).sin().powf(0.7) * reach);
        for i in 0..40 {
            let (p, q) = (at(i as f32 / 40.0), at((i + 1) as f32 / 40.0));
            let color = if i % 4 < 2 { [255.0, 92.0, 110.0] } else { [255.0, 244.0, 236.0] };
            c.line(p, q, color, 1.0);
            c.line((p.0 + 0.5, p.1), (q.0 + 0.5, q.1), color, 1.0);
        }
    }

    fn park(&self, c: &mut Canvas) {
        let (w, h, t, night) = (c.w, c.h, self.t, self.night);
        let cols = c.cols;
        let s = self.unit();
        let ridge = |x: f32, k: f32| (noise(x / w * 4.0 + k * 9.0, k) - 0.5) * h * 0.16;
        let hills: Vec<(f32, f32)> = (0..cols)
            .map(|x| x as f32 / 2.0)
            .map(|x| (h * 0.60 + ridge(x, 1.0), h * 0.70 + ridge(x, 2.0) * 0.6))
            .collect();
        let field = h * 0.76;
        let stars = night > 0.3;
        c.fill(|x, y| {
            let day = mix([118.0, 190.0, 246.0], [255.0, 222.0, 226.0], smooth(0.0, 0.66, y / h));
            let dark = mix([16.0, 16.0, 48.0], [82.0, 52.0, 112.0], smooth(0.0, 0.7, y / h));
            let mut p = mix(day, dark, night);
            let id = hash((x * 2.0) as i32, y as i32 + 40);
            if stars && id.is_multiple_of(230) {
                p = mix(p, [255.0, 248.0, 220.0], night * (0.5 + 0.4 * (t * 2.0 + (id >> 8) as f32).sin()));
            }
            p
        });
        for i in 0..5 {
            let span = w * 1.4;
            let x = (hash(i, 5) as f32 % span + t * (0.5 + i as f32 * 0.22)) % span - w * 0.2;
            let y = h * (0.08 + 0.075 * i as f32);
            let r = h * (0.045 + 0.012 * (i % 3) as f32);
            let white = mix([255.0, 252.0, 252.0], [96.0, 80.0, 142.0], night);
            for (dx, dy, k) in [(-1.7, 0.3, 0.75), (-0.6, -0.2, 1.1), (0.7, 0.0, 1.0), (1.8, 0.35, 0.7)] {
                let (cx, cy, r) = (x + dx * r * 1.3, y + dy * r, r * k);
                c.around((cx, cy), (r * 1.3, r), |p, px, py| {
                    let d = ((px - cx) / r / 1.3).hypot((py - cy) / r);
                    *p = mix(*p, white, smooth(1.0, 0.75, d) * 0.85);
                });
            }
        }
        for (i, p) in c.px.iter_mut().enumerate() {
            let (px, y) = (i % cols, (i / cols) as f32 + 0.5);
            let color = if y >= field {
                // 앞쪽 풀밭에는 꽃이 핀다.
                let blade = hash(px as i32, y as i32);
                let grass = mix([138.0, 208.0, 110.0], [92.0, 176.0, 92.0], (y - field) / (h - field));
                match blade % 140 {
                    0 => [255.0, 250.0, 240.0],
                    1 => [255.0, 160.0, 190.0],
                    2 => [255.0, 220.0, 100.0],
                    n => scale(grass, 0.95 + (n % 12) as f32 * 0.008),
                }
            } else if y >= hills[px].1 {
                [134.0, 206.0, 140.0]
            } else if y >= hills[px].0 {
                [156.0, 216.0, 186.0]
            } else {
                continue;
            };
            *p = mix(color, mix(scale(color, 0.26), [40.0, 28.0, 84.0], 0.35), night);
        }
        if night > 0.05 {
            // 춤출 때 켜지는 색 조명
            for (i, a) in self.actors.iter().enumerate() {
                let color = hsl(t * 40.0 + i as f32 * 120.0, 0.9, 0.62);
                let from = (w * (0.2 + 0.3 * i as f32), -h * 0.1);
                let (gx, gy) = (a.x + (t * 1.7 + i as f32).sin() * s, self.ground());
                for (n, p) in c.px.iter_mut().enumerate() {
                    let (x, y) = ((n % cols) as f32 / 2.0, (n / cols) as f32);
                    let k = (y - from.1) / (gy - from.1);
                    if k > 1.12 {
                        break;
                    }
                    let off = (x - from.0 - (gx - from.0) * k).abs() / (s * 3.6 * k + 0.5);
                    if off < 1.0 {
                        let light = (1.0 - off * off) * night * (0.10 + 0.22 * k * k);
                        for j in 0..3 {
                            p[j] += color[j] * light;
                        }
                    }
                }
            }
        }
    }
}

impl Scene for Friends {
    fn frame(&mut self, c: &mut Canvas, dt: f32) {
        if self.size != (c.w, c.h) {
            self.size = (c.w, c.h);
            self.notes.clear();
            for i in 0..3 {
                self.actors[i].x = self.spot(i) * c.w;
                self.actors[i].v = 0.0;
            }
        }
        self.step(dt);
        self.park(c);
        let (s, ground) = (self.unit(), self.ground());
        let play = PLAYS[self.play];
        for a in &self.actors {
            let r = s * (2.3 - a.pose.hop * 0.3).max(1.0);
            c.around((a.x, ground), (r, s * 0.5), |p, x, y| {
                let d = ((x - a.x) / r).hypot((y - ground) / (s * 0.5));
                *p = scale(*p, 1.0 - 0.4 * smooth(1.0, 0.4, d));
            });
        }
        let roping = play == Play::Rope && self.clock > 2.2;
        let behind = (self.clock * 4.6).sin() > 0.0;
        if roping && behind {
            self.rope(c);
        }
        for a in &self.actors {
            // 쫓기를 구경할 때는 한 걸음 뒤에 선다.
            let back = if play == Play::Chase && a.who == Who::Gpt { s * 0.7 } else { 0.0 };
            draw(&mut Pen::new(c, (a.x, ground - back - a.pose.hop * s), s, a.pose.tilt), a.who, &a.pose);
        }
        if roping && !behind {
            self.rope(c);
        }
        if play == Play::Ball {
            let (x, y) = self.ball_at();
            let mut pen = Pen::new(c, (x, y), s, self.t * 3.0);
            pen.oval((0.0, 0.0), (1.2, 1.2), INK);
            pen.shape((-1.1, -1.1, 1.1, 1.1), |x, y| {
                let part = ((y.atan2(x) + PI) / TAU * 6.0) as i32 % 6;
                let colors = [[255.0, 98.0, 98.0], [255.0, 252.0, 246.0], [86.0, 168.0, 255.0]];
                let middle = [255.0, 214.0, 92.0];
                let d = x.hypot(y);
                (d < 1.05).then(|| if d < 0.25 { middle } else { colors[part as usize % 3] })
            });
        }
        for &(x, y, life, hue) in &self.notes {
            let x = x + (life * 9.0).sin() * s * 0.5;
            let mut pen = Pen::new(c, (x, y), s * 0.8, 0.15);
            let color = hsl(hue, 0.9, 0.55 + 0.2 * life);
            pen.oval((-0.4, 0.0), (0.55, 0.42), color);
            pen.limb((0.05, 0.0), (0.05, -1.9), 0.14, color);
            pen.limb((0.05, -1.9), (0.8, -1.4), 0.17, color);
        }
    }

    fn clock_room(&self) -> f32 {
        0.2
    }

    fn text(&self, area: Rect, buf: &mut Buffer, light: f32) {
        let Some((i, line, _)) = self.talk else { return };
        let a = &self.actors[i];
        let accent = match a.who {
            Who::Gpt => [36.0, 116.0, 226.0],
            Who::Claude => [206.0, 104.0, 62.0],
            Who::Gemini => [150.0, 84.0, 214.0],
        };
        let tint = |c: Rgb| {
            let [r, g, b] = c.map(|v| (v * light) as u8);
            Color::Rgb(r, g, b)
        };
        let paper = Style::new().bg(tint([255.0, 253.0, 250.0]));
        let (edge, ink) = (paper.fg(tint(accent)), paper.fg(tint([34.0, 30.0, 46.0])));
        let rows = wrap(line, usize::from(area.width / 3).clamp(12, 26));
        let wide = rows.iter().map(|r| Span::raw(*r).width()).max().unwrap_or(0) as u16 + 4;
        let high = rows.len() as u16 + 2;
        // 뛰어도 말풍선은 흔들리지 않게 서 있는 머리 높이에 맞춘다.
        let head = ((self.ground() - self.unit() * 10.6) / 2.0).max(0.0) as u16;
        if wide > area.width || high + 1 > area.height || head < high {
            return;
        }
        let x = (a.x - f32::from(wide) / 2.0).clamp(0.0, f32::from(area.width - wide)) as u16 + area.x;
        let y = area.y + head - high;
        let bar = "─".repeat(usize::from(wide) - 2);
        buf.set_string(x, y, format!("╭{bar}╮"), edge);
        for (n, row) in rows.iter().enumerate() {
            let y = y + 1 + n as u16;
            buf.set_string(x, y, format!("│{}│", " ".repeat(usize::from(wide) - 2)), edge);
            let pad = (wide - Span::raw(*row).width() as u16) / 2;
            buf.set_string(x + pad, y, row, ink);
        }
        buf.set_string(x, y + high - 1, format!("╰{bar}╯"), edge);
        let tail = (area.x + a.x.max(0.0) as u16).clamp(x + 1, x + wide - 2);
        buf.set_string(tail, y + high - 1, "┬", edge);
    }
}

/// 띄어쓰기에서 줄을 나눈다.
fn wrap(text: &str, room: usize) -> Vec<&str> {
    let mut rows = Vec::new();
    let (mut from, mut last) = (0, 0);
    for (at, _) in text.match_indices(' ').chain([(text.len(), "")]) {
        if Span::raw(&text[from..at]).width() > room && last > from {
            rows.push(&text[from..last]);
            from = last + 1;
        }
        last = at;
    }
    rows.push(&text[from..]);
    rows
}

/// 몸 좌표로 도형을 그리는 붓
struct Pen<'a> {
    c: &'a mut Canvas,
    at: (f32, f32),
    s: f32,
    sin: f32,
    cos: f32,
    /// 테두리 두께(몸 좌표). 그림이 작으면 뭉개지므로 0이다.
    rim: f32,
}

impl<'a> Pen<'a> {
    fn new(c: &'a mut Canvas, at: (f32, f32), s: f32, tilt: f32) -> Self {
        let (sin, cos) = tilt.sin_cos();
        Self { c, at, s, sin, cos, rim: if s < 2.0 { 0.0 } else { (0.55 / s).max(0.12) } }
    }

    /// 상자 안의 점마다 `f`가 준 색을 칠한다. 점 하나를 여덟 군데 재서 가장자리를 부드럽게 한다.
    fn shape(&mut self, (x0, y0, x1, y1): (f32, f32, f32, f32), f: impl Fn(f32, f32) -> Option<Rgb>) {
        let (s, sin, cos, at) = (self.s, self.sin, self.cos, self.at);
        let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (rx, ry) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
        let center = (at.0 + (mx * cos - my * sin) * s, at.1 + (mx * sin + my * cos) * s);
        let reach = (
            (rx * cos.abs() + ry * sin.abs()) * s + 0.5,
            (rx * sin.abs() + ry * cos.abs()) * s + 0.5,
        );
        self.c.around(center, reach, |p, x, y| {
            let (mut sum, mut hits) = ([0.0; 3], 0.0);
            for i in 0..8 {
                let dx = (x - 0.125 + (i % 2) as f32 * 0.25 - at.0) / s;
                let dy = (y - 0.375 + (i / 2) as f32 * 0.25 - at.1) / s;
                if let Some(color) = f(dx * cos + dy * sin, dy * cos - dx * sin) {
                    for k in 0..3 {
                        sum[k] += color[k];
                    }
                    hits += 1.0;
                }
            }
            if hits > 0.0 {
                *p = mix(*p, scale(sum, 1.0 / hits), hits / 8.0);
            }
        });
    }

    fn oval(&mut self, (x, y): (f32, f32), (rx, ry): (f32, f32), color: Rgb) {
        self.shape((x - rx, y - ry, x + rx, y + ry), |px, py| {
            (((px - x) / rx).powi(2) + ((py - y) / ry).powi(2) < 1.0).then_some(color)
        });
    }

    fn limb(&mut self, a: (f32, f32), b: (f32, f32), r: f32, color: Rgb) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let long = (dx * dx + dy * dy).max(1e-6);
        let area = (a.0.min(b.0) - r, a.1.min(b.1) - r, a.0.max(b.0) + r, a.1.max(b.1) + r);
        self.shape(area, |x, y| {
            let k = (((x - a.0) * dx + (y - a.1) * dy) / long).clamp(0.0, 1.0);
            ((x - a.0 - dx * k).powi(2) + (y - a.1 - dy * k).powi(2) < r * r).then_some(color)
        });
    }

    fn poly(&mut self, points: &[(f32, f32)], color: Rgb) {
        let mut area = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for p in points {
            area = (area.0.min(p.0), area.1.min(p.1), area.2.max(p.0), area.3.max(p.1));
        }
        self.shape(area, |x, y| {
            let mut inside = false;
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                if (a.1 > y) != (b.1 > y) && x < (b.0 - a.0) * (y - a.1) / (b.1 - a.1) + a.0 {
                    inside ^= true;
                }
            }
            inside.then_some(color)
        });
    }

    // 아래 셋은 어두운 테두리를 먼저 깐다.
    fn oval_rim(&mut self, at: (f32, f32), r: (f32, f32), color: Rgb) {
        if self.rim > 0.0 {
            self.oval(at, (r.0 + self.rim, r.1 + self.rim), INK);
        }
        self.oval(at, r, color);
    }

    fn limb_rim(&mut self, a: (f32, f32), b: (f32, f32), r: f32, color: Rgb) {
        if self.rim > 0.0 {
            self.limb(a, b, r + self.rim, INK);
        }
        self.limb(a, b, r, color);
    }

    fn poly_rim(&mut self, points: &[(f32, f32)], color: Rgb) {
        if self.rim > 0.0 {
            for (i, a) in points.iter().enumerate() {
                self.limb(*a, points[(i + 1) % points.len()], self.rim, INK);
            }
        }
        self.poly(points, color);
    }
}

/// 사람마다 다른 색
struct Look {
    hair: Rgb,
    shade: Rgb,
    eye: Rgb,
    sleeve: Rgb,
    cuff: Rgb,
    legs: Rgb,
    shoe: Rgb,
}

fn look(who: Who) -> Look {
    match who {
        Who::Gpt => Look {
            hair: [222.0, 228.0, 240.0],
            shade: [172.0, 184.0, 212.0],
            eye: [36.0, 142.0, 240.0],
            sleeve: [246.0, 248.0, 255.0],
            cuff: [34.0, 36.0, 48.0],
            legs: [56.0, 50.0, 62.0],
            shoe: [236.0, 240.0, 250.0],
        },
        Who::Claude => Look {
            hair: [216.0, 190.0, 168.0],
            shade: [178.0, 142.0, 122.0],
            eye: [112.0, 116.0, 206.0],
            sleeve: [252.0, 244.0, 234.0],
            cuff: [226.0, 206.0, 190.0],
            legs: [92.0, 66.0, 64.0],
            shoe: [38.0, 32.0, 38.0],
        },
        Who::Gemini => Look {
            hair: [255.0, 216.0, 122.0],
            shade: [236.0, 172.0, 84.0],
            eye: [28.0, 158.0, 222.0],
            sleeve: [255.0, 255.0, 255.0],
            cuff: [226.0, 230.0, 242.0],
            legs: [104.0, 72.0, 66.0],
            shoe: [38.0, 32.0, 38.0],
        },
    }
}

fn draw(pen: &mut Pen, who: Who, p: &Pose) {
    let l = look(who);
    let turn = p.look * 0.45;
    let sway = p.swing;
    back_hair(pen, who, &l, sway);

    for (i, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        let k = (p.step.0 + i as f32 * PI).sin() * p.step.1;
        let lift = (p.step.0 + i as f32 * PI).cos().max(0.0) * p.step.1 * 0.6;
        // 뛰어오르면 무릎을 살짝 굽힌다.
        let tuck = (p.hop * 0.25).min(0.4);
        let foot = (side * 0.62 + k * 0.9, -0.35 - lift - tuck);
        pen.limb_rim((side * 0.52, -2.3), foot, 0.36, l.legs);
        let toe = foot.0 + if p.look.abs() > 0.4 { p.look.signum() * 0.35 } else { side * 0.15 };
        if who == Who::Gpt {
            pen.limb_rim((foot.0, foot.1 - 0.7), foot, 0.46, [44.0, 46.0, 60.0]);
            pen.limb_rim(foot, (toe, foot.1 + 0.02), 0.42, l.shoe);
            pen.oval((foot.0, foot.1 - 0.6), (0.2, 0.2), [54.0, 150.0, 255.0]);
        } else {
            pen.limb_rim(foot, (toe, foot.1 + 0.05), 0.40, l.shoe);
        }
    }
    clothes(pen, who, sway);
    // 치켜든 팔이 얼굴을 가리지 않게 팔은 늘 머리 뒤에 그린다.
    for (i, to) in p.hands.into_iter().enumerate() {
        let side = if i == 0 { -1.0 } else { 1.0 };
        let from = (side * 1.05, -4.3);
        pen.limb_rim(from, to, 0.42, l.sleeve);
        let near = |k: f32| (from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k);
        if who == Who::Gpt {
            pen.limb(near(0.4), near(0.5), 0.40, [54.0, 150.0, 255.0]);
        }
        pen.limb(near(0.82), near(0.95), 0.42, l.cuff);
        pen.oval_rim(to, (0.36, 0.36), SKIN);
    }
    head(pen, who, &l, p, turn);
    if p.book {
        // 두 손을 들었으면 사이에, 아니면 한 손에 든다.
        let (l, r) = (p.hands[0], p.hands[1]);
        let (x, y) = if r.1 < -5.0 { ((l.0 + r.0) / 2.0, r.1 - 0.7) } else { (r.0 + 0.1, r.1 - 0.3) };
        pen.poly_rim(
            &[(x - 0.85, y - 1.0), (x + 0.85, y - 1.0), (x + 0.85, y + 1.0), (x - 0.85, y + 1.0)],
            [58.0, 48.0, 50.0],
        );
        pen.limb((x - 0.6, y - 0.85), (x - 0.6, y + 0.85), 0.09, [206.0, 166.0, 98.0]);
        for k in 0..4 {
            let a = k as f32 * PI / 4.0;
            let d = (a.cos() * 0.45, a.sin() * 0.45);
            pen.limb((x + 0.15 - d.0, y - d.1), (x + 0.15 + d.0, y + d.1), 0.09, [226.0, 122.0, 74.0]);
        }
    }
}

fn back_hair(pen: &mut Pen, who: Who, l: &Look, sway: f32) {
    match who {
        Who::Gpt => {
            pen.oval_rim((sway * 0.2, -6.7), (2.75, 2.45), l.shade);
            pen.limb((-1.9 + sway * 0.3, -6.0), (-1.8 + sway * 0.5, -4.9), 0.6, l.shade);
            pen.limb((1.9 + sway * 0.3, -6.0), (1.8 + sway * 0.5, -4.9), 0.6, [92.0, 156.0, 232.0]);
        }
        Who::Claude => {
            // 허리 아래까지 내려오는 물결 머리
            for pass in 0..2 {
                for side in [-1.0f32, 1.0] {
                    for i in 0..9 {
                        let k = i as f32 / 8.0;
                        let x = side * (1.75 + (k * 7.0).sin() * 0.22) + sway * k * 1.8;
                        let r = 0.95 - k * 0.45;
                        let at = (x, -6.6 + k * 4.8);
                        if pass == 0 {
                            pen.oval_rim(at, (r, r), l.shade);
                        } else {
                            let warm = mix(l.hair, [232.0, 158.0, 110.0], k * 0.6);
                            pen.oval((x + side * 0.12, at.1), (r * 0.72, r), warm);
                        }
                    }
                }
            }
            pen.oval_rim((0.0, -6.9), (2.7, 2.5), l.shade);
        }
        Who::Gemini => {
            // 금색에서 빨강, 파랑으로 물드는 양갈래
            for pass in 0..2 {
                for side in [-1.0f32, 1.0] {
                    for i in 0..10 {
                        let k = i as f32 / 9.0;
                        let x = side * (2.7 + (k * 2.6).sin() * 0.95) + sway * k * 2.2;
                        let y = -8.2 + k * 4.5 - sway.abs() * k * 0.8;
                        let r = 0.45 + (k * PI).sin() * 0.55;
                        if pass == 0 {
                            pen.oval_rim((x, y), (r, r), l.shade);
                            continue;
                        }
                        let color = if k < 0.7 {
                            mix(l.hair, [240.0, 76.0, 84.0], smooth(0.3, 0.7, k))
                        } else {
                            mix([240.0, 76.0, 84.0], [74.0, 116.0, 236.0], (k - 0.7) / 0.3)
                        };
                        pen.oval((x, y), (r, r), color);
                    }
                }
            }
            pen.oval_rim((0.0, -6.9), (2.6, 2.4), l.shade);
        }
    }
}

fn clothes(pen: &mut Pen, who: Who, sway: f32) {
    let body = [(-1.15, -4.7), (1.15, -4.7), (1.05, -2.7), (-1.05, -2.7)];
    let hem = sway * 0.35;
    match who {
        Who::Gpt => {
            let black = [40.0, 42.0, 56.0];
            pen.poly_rim(&[(-1.05, -3.0), (1.05, -3.0), (1.15, -1.7), (-1.15, -1.7)], black);
            pen.poly_rim(&body, black);
            // 앞을 연 흰 재킷
            for side in [-1.0f32, 1.0] {
                pen.poly_rim(
                    &[(side * 0.5, -4.8), (side * 1.3, -4.6), (side * 1.45, -2.2), (side * 0.7, -2.2)],
                    [246.0, 248.0, 255.0],
                );
                pen.limb((side * 0.62, -4.4), (side * 0.78, -2.5), 0.10, [54.0, 150.0, 255.0]);
            }
            pen.limb((-0.6, -2.85), (0.6, -2.85), 0.12, [226.0, 230.0, 240.0]);
            pen.poly(&[(0.0, -4.0), (0.25, -3.5), (-0.25, -3.5)], [60.0, 190.0, 255.0]);
        }
        Who::Claude => {
            let skirt = [(-1.0, -3.0), (1.0, -3.0), (1.95 + hem, -1.3), (-1.95 + hem, -1.3)];
            pen.poly_rim(&skirt, [66.0, 58.0, 68.0]);
            for k in [-0.55f32, 0.0, 0.55] {
                pen.limb((k * 1.1, -2.6), (k * 2.4 + hem, -1.45), 0.10, [142.0, 44.0, 78.0]);
            }
            pen.poly_rim(&body, [252.0, 244.0, 234.0]);
            for side in [-1.0f32, 1.0] {
                pen.poly(
                    &[(side * 0.4, -4.7), (side * 1.15, -4.7), (side * 1.1, -2.7), (side * 0.2, -2.7)],
                    [52.0, 44.0, 52.0],
                );
            }
            pen.poly(&[(-0.35, -4.7), (0.35, -4.7), (0.0, -3.2)], [142.0, 44.0, 78.0]);
        }
        Who::Gemini => {
            let navy = [52.0, 74.0, 168.0];
            let teal = [30.0, 172.0, 160.0];
            pen.poly_rim(&body, [255.0, 255.0, 255.0]);
            for side in [-1.0f32, 1.0] {
                pen.limb((side * 0.75, -4.6), (side * 0.7, -2.9), 0.15, [42.0, 38.0, 48.0]);
            }
            let skirt = [(-1.05, -3.1), (1.05, -3.1), (2.0 + hem, -1.4), (-2.0 + hem, -1.4)];
            pen.poly_rim(&skirt, navy);
            pen.limb((-1.8 + hem, -1.55), (0.0 + hem, -1.55), 0.12, teal);
            pen.limb((0.0 + hem, -1.55), (1.8 + hem, -1.55), 0.12, [236.0, 84.0, 90.0]);
            for side in [-1.0f32, 1.0] {
                pen.poly(&[(0.0, -4.3), (side * 0.8, -4.7), (side * 0.7, -3.8)], teal);
            }
        }
    }
}

fn head(pen: &mut Pen, who: Who, l: &Look, p: &Pose, turn: f32) {
    pen.oval_rim((0.0, -6.6), (2.2, 1.95), SKIN);
    for side in [-1.0f32, 1.0] {
        let (x, y) = (side * 0.98 + turn, -6.05);
        pen.oval((side * 1.5 + turn, -5.35), (0.38, 0.2), [255.0, 172.0, 172.0]);
        if p.blink {
            pen.limb((x - 0.4, y + 0.1), (x + 0.4, y + 0.1), 0.12, INK);
        } else {
            pen.oval((x, y), (0.50, 0.74), INK);
            pen.oval((x, y + 0.12), (0.40, 0.58), l.eye);
            pen.oval((x, y + 0.42), (0.26, 0.24), mix(l.eye, [255.0; 3], 0.55));
            pen.oval((x - 0.14, y - 0.24), (0.17, 0.21), [255.0; 3]);
        }
    }
    let mouth = (turn * 1.1, -5.05);
    if p.open > 0.25 {
        let r = 0.2 + 0.28 * p.open;
        pen.oval(mouth, (r * 1.25, r), [186.0, 52.0, 70.0]);
        if who == Who::Gemini {
            // 장난스러운 덧니
            pen.poly(
                &[(mouth.0 + 0.1, mouth.1 - r), (mouth.0 + 0.4, mouth.1 - r), (mouth.0 + 0.25, mouth.1)],
                [255.0; 3],
            );
        }
    } else {
        let curve = if who == Who::Gemini { 0.16 } else { 0.05 };
        pen.limb((mouth.0 - 0.28, mouth.1 - curve), mouth, 0.09, [150.0, 60.0, 72.0]);
        pen.limb(mouth, (mouth.0 + 0.28, mouth.1 - curve), 0.09, [150.0, 60.0, 72.0]);
    }

    // 앞머리: 정수리를 덮고 아래쪽을 톱니로 가른다.
    let mut hair: Vec<(f32, f32)> = (0..=14)
        .map(|i| PI + i as f32 / 14.0 * PI)
        .map(|a| (a.cos() * 2.5, -6.9 + a.sin() * 2.4))
        .collect();
    let bangs: [(f32, f32); 9] = match who {
        Who::Gpt => [(2.35, -5.3), (1.8, -6.7), (1.2, -6.3), (0.8, -7.0), (0.1, -6.2), (-0.5, -7.0), (-1.1, -6.3), (-1.7, -6.8), (-2.35, -5.3)],
        Who::Claude => [(2.3, -5.4), (1.9, -6.7), (1.3, -6.7), (0.7, -7.3), (0.2, -7.6), (-0.4, -6.6), (-1.1, -6.8), (-1.8, -6.6), (-2.3, -5.4)],
        Who::Gemini => [(2.3, -5.8), (1.9, -6.9), (1.4, -6.5), (0.8, -7.2), (0.4, -6.5), (-0.3, -7.3), (-1.0, -6.4), (-1.7, -7.0), (-2.3, -5.8)],
    };
    hair.extend(bangs.iter().enumerate().map(|(i, b)| {
        let edge = i == 0 || i == bangs.len() - 1;
        (b.0 + if edge { 0.0 } else { turn * 0.8 }, b.1)
    }));
    pen.poly_rim(&hair, l.hair);
    // 머릿결에 비친 빛
    pen.limb((-1.3 + turn, -8.2), (0.2 + turn, -8.45), 0.16, mix(l.hair, [255.0; 3], 0.65));

    match who {
        Who::Gpt => {
            pen.poly(&[(1.4, -8.0), (2.4, -7.1), (1.6, -6.8)], [34.0, 38.0, 54.0]);
            pen.poly(&[(1.6, -7.6), (2.0, -7.2), (1.65, -7.05)], [54.0, 150.0, 255.0]);
        }
        Who::Claude => {
            if pen.s >= 1.5 {
                let gold = [122.0, 88.0, 72.0];
                let t = (0.35 / pen.s).max(0.07);
                for side in [-1.0f32, 1.0] {
                    let (x, y) = (side * 0.98 + turn, -5.95);
                    pen.shape((x - 1.0, y - 1.0, x + 1.0, y + 1.0), |px, py| {
                        let d = ((px - x) / 0.82).hypot((py - y) / 0.86);
                        ((d - 1.0).abs() < t).then_some(gold)
                    });
                }
                pen.limb((turn - 0.18, -6.0), (turn + 0.18, -6.0), t, gold);
            }
            bow(pen, (1.75, -8.7), 0.95, [46.0, 38.0, 48.0]);
            pen.oval((1.75, -8.7), (0.22, 0.22), [226.0, 122.0, 74.0]);
        }
        Who::Gemini => {
            for side in [-1.0f32, 1.0] {
                bow(pen, (side * 2.25, -8.6), 1.0, [24.0, 170.0, 150.0]);
            }
            let red = [240.0, 84.0, 80.0];
            pen.poly(&[(1.0, -8.5), (1.2, -7.9), (1.75, -7.7), (1.2, -7.5), (1.0, -6.9), (0.8, -7.5), (0.25, -7.7), (0.8, -7.9)], red);
            pen.limb((-1.6, -7.8), (-1.1, -7.2), 0.10, INK);
            pen.limb((-1.1, -7.8), (-1.6, -7.2), 0.10, INK);
        }
    }
}

fn bow(pen: &mut Pen, (x, y): (f32, f32), r: f32, color: Rgb) {
    for side in [-1.0f32, 1.0] {
        pen.poly_rim(&[(x, y), (x + side * r, y - r * 0.65), (x + side * r * 0.9, y + r * 0.45)], color);
    }
    pen.oval((x, y), (r * 0.25, r * 0.28), mix(color, [0.0; 3], 0.25));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyone_talks_and_every_play_comes() {
        let mut f = Friends::new(2);
        let mut c = Canvas::new();
        let area = Rect::new(0, 0, 100, 30);
        c.fit(area);
        let (mut plays, mut said) = (Vec::new(), Vec::new());
        for _ in 0..2400 {
            f.frame(&mut c, 0.1);
            plays.push(f.play);
            if let Some((_, line, _)) = f.talk {
                said.push(line);
            }
            let mut buf = Buffer::empty(area);
            f.text(area, &mut buf, 1.0);
            assert_eq!(buf.content.iter().any(|c| c.symbol() == "╭"), f.talk.is_some());
            assert!(f.actors.iter().all(|a| (0.0..=c.w).contains(&a.x)));
        }
        plays.sort();
        plays.dedup();
        assert_eq!(plays.len(), PLAYS.len());
        for who in ALL {
            assert!(said.contains(&lines(who, Play::Ball)[0]), "{who:?}");
        }
    }

    #[test]
    fn wraps_at_spaces() {
        assert_eq!(wrap("가나 다라 마바", 9), ["가나 다라", "마바"]);
        assert_eq!(wrap("가나다라마바", 4), ["가나다라마바"]);
    }
}
