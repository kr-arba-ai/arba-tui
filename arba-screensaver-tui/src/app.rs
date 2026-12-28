//! 고르는 메뉴와 트는 화면의 상태, 그리기, 입력.

use std::time::Duration;

use ratatui::{
    Frame,
    buffer::Buffer,
    crossterm::event::KeyCode,
    layout::{Position, Rect},
    style::{Color, Modifier, Style},
    text::Span,
};

use crate::{
    canvas::Canvas,
    clock,
    scenes::{LIST, Scene},
};

/// 이어 틀기에서 한 화면을 보여주는 시간(초)
const TURN: f32 = 180.0;
const FADE: f32 = 0.9;
/// 안내 글이 떠 있는 시간(초)
const HINT: f32 = 4.0;
const DIM: Color = Color::Rgb(132, 138, 158);
const BACK: Color = Color::Rgb(10, 11, 18);

struct Player {
    scene: Box<dyn Scene>,
    canvas: Canvas,
}

impl Player {
    fn new(index: usize, seed: u64) -> Self {
        Self { scene: (LIST[index].open)(seed), canvas: Canvas::new() }
    }
}

pub struct App {
    pub selected: usize,
    /// 비어 있으면 메뉴다.
    playing: Option<Player>,
    previews: Vec<Player>,
    /// 메뉴 없이 바로 틀었으면 Esc로 끝난다.
    direct: bool,
    pub clock: bool,
    pub cycle: bool,
    paused: bool,
    hint: f32,
    shown: f32,
    seed: u64,
    /// 마우스로 고를 수 있게 마지막으로 그린 카드 자리를 기억한다.
    cards: Vec<Rect>,
}

impl App {
    pub fn new(seed: u64) -> Self {
        Self {
            selected: 0,
            playing: None,
            previews: (0..LIST.len()).map(|i| Player::new(i, seed + i as u64)).collect(),
            direct: false,
            clock: false,
            cycle: false,
            paused: false,
            hint: 0.0,
            shown: 0.0,
            seed,
            cards: Vec::new(),
        }
    }

    pub fn play_direct(&mut self, index: usize) {
        self.direct = true;
        self.play(index);
    }

    fn play(&mut self, index: usize) {
        self.selected = index;
        // 틀 때마다 다른 풍경이 나온다.
        self.seed = self.seed.wrapping_add(101);
        self.playing = Some(Player::new(index, self.seed));
        self.shown = 0.0;
        self.hint = HINT;
        self.paused = false;
    }

    fn turn(&mut self, by: usize) {
        self.play((self.selected + by) % LIST.len());
    }

    /// 새로 그릴 것이 있으면 true
    pub fn tick(&mut self, dt: Duration) -> bool {
        let dt = dt.as_secs_f32();
        if self.playing.is_none() {
            return true;
        }
        let hinted = self.hint > 0.0;
        self.hint -= dt;
        if self.paused {
            // 안내가 사라지는 순간에만 다시 그린다.
            return hinted && self.hint <= 0.0;
        }
        self.shown += dt;
        if self.cycle && self.shown > TURN {
            self.turn(1);
            self.hint = 0.0;
        }
        true
    }

    pub fn draw(&mut self, f: &mut Frame, dt: Duration) {
        let area = f.area();
        let buf = f.buffer_mut();
        let dt = dt.as_secs_f32();
        if area.is_empty() {
            return;
        }
        let Some(p) = &mut self.playing else {
            self.draw_menu(area, buf, dt);
            return;
        };
        p.canvas.fit(area);
        p.scene.frame(&mut p.canvas, if self.paused { 0.0 } else { dt });
        let mut light = (self.shown / FADE).min(1.0);
        if self.cycle {
            light = light.min(((TURN - self.shown) / FADE).clamp(0.0, 1.0));
        }
        if light < 1.0 {
            p.canvas.dim(light);
        }
        let room = p.scene.clock_room();
        let clock =
            if self.clock { clock::paint(&mut p.canvas, clock::now(), room) } else { None };
        p.canvas.flush(area, buf);
        p.scene.text(area, buf, light);
        if let Some(spot) = clock {
            // 글자를 얹는 화면에서도 시계가 가려지지 않게 그 자리만 다시 그린다.
            if spot.x > 0 {
                for y in spot.y..spot.bottom() {
                    // 두 칸짜리 글자가 시계에 반쯤 잘리면 줄이 어긋나므로 지운다.
                    let cell = &mut buf[(area.x + spot.x - 1, area.y + y)];
                    if width(cell.symbol()) > 1 {
                        cell.set_symbol(" ");
                    }
                }
            }
            p.canvas.flush_part(area, spot, buf);
        }
        if self.hint > 0.0 {
            self.draw_hint(area, buf);
        }
    }

    fn draw_hint(&self, area: Rect, buf: &mut Buffer) {
        let info = &LIST[self.selected];
        let state = |on: bool| if on { "켬" } else { "끔" };
        let parts = [
            (if self.paused { "멈춤" } else { info.name }).to_string(),
            "←→ 다른 화면".into(),
            if self.paused { "space 계속" } else { "space 멈춤" }.into(),
            format!("c 시계 {}", state(self.clock)),
            format!("a 이어 틀기 {}", state(self.cycle)),
            if self.direct { "Esc 끝내기" } else { "Esc 메뉴" }.into(),
        ];
        // 좁으면 뒤쪽 안내부터 뺀다.
        let mut text = format!(" {} ", parts.join(" · "));
        for n in (1..parts.len()).rev() {
            if width(&text) <= area.width {
                break;
            }
            text = format!(" {} ", parts[..n].join(" · "));
        }
        let [r, g, b] = info.accent;
        let style = Style::new().fg(Color::Rgb(r, g, b)).bg(BACK);
        centered(buf, area, area.bottom() - 1, &text, style);
    }

    fn draw_menu(&mut self, area: Rect, buf: &mut Buffer, dt: f32) {
        buf.set_style(area, Style::new().bg(BACK));
        self.cards = cards(area);
        if self.cards.is_empty() {
            let y = area.y + area.height / 2;
            centered(buf, area, y, "창을 조금 더 키워 주세요", Style::new().fg(DIM));
            return;
        }
        let bold = Style::new().fg(Color::Rgb(236, 238, 248)).add_modifier(Modifier::BOLD);
        centered(buf, area, area.y, "ARBA 화면 보호기", bold);
        for (i, card) in self.cards.iter().enumerate() {
            let info = &LIST[i];
            let on = i == self.selected;
            let [r, g, b] = info.accent;
            let accent = Color::Rgb(r, g, b);
            let line = Style::new().fg(if on { accent } else { Color::Rgb(48, 51, 68) });
            frame(buf, *card, line);
            let view = Rect::new(card.x + 1, card.y + 1, card.width - 2, card.height - 3);
            let p = &mut self.previews[i];
            p.canvas.fit(view);
            p.scene.frame(&mut p.canvas, dt);
            let light = if on { 1.0 } else { 0.75 };
            p.canvas.dim(light);
            p.canvas.flush(view, buf);
            p.scene.text(view, buf, light);
            let y = card.bottom() - 2;
            let name = format!(" {} {}", i + 1, info.name);
            let room = usize::from(view.width);
            let style = Style::new().fg(accent).add_modifier(Modifier::BOLD);
            buf.set_stringn(view.x, y, &name, room, style);
            let used = width(&name) + 2;
            if used + width(info.about) <= view.width {
                buf.set_string(view.x + used, y, info.about, Style::new().fg(DIM));
            }
        }
        let long = "방향키로 고르고 Enter로 틀기 · r 아무거나 · Esc 끝내기";
        let text = if width(long) <= area.width { long } else { "Enter 틀기 · Esc 끝내기" };
        centered(buf, area, area.bottom() - 1, text, Style::new().fg(DIM));
    }

    pub fn click(&mut self, column: u16, row: u16) {
        if self.playing.is_some() {
            self.hint = HINT;
        } else if let Some(i) = self.cards.iter().position(|c| c.contains(Position::new(column, row))) {
            self.play(i);
        }
    }

    /// 끝내야 하면 false. 한글 입력 상태에서도 되도록 같은 자리의 자모를 함께 받는다.
    pub fn key(&mut self, key: KeyCode) -> bool {
        let last = LIST.len() - 1;
        if self.playing.is_some() {
            match key {
                KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ' | 'ㅃ') => {
                    if self.direct {
                        return false;
                    }
                    self.playing = None;
                    return true;
                }
                KeyCode::Right | KeyCode::Down => self.turn(1),
                KeyCode::Left | KeyCode::Up => self.turn(last),
                KeyCode::Char(' ') => self.paused = !self.paused,
                KeyCode::Char('c' | 'C' | 'ㅊ') => self.clock = !self.clock,
                KeyCode::Char('a' | 'A' | 'ㅁ') => {
                    self.cycle = !self.cycle;
                    // 오래 보던 화면이 켜자마자 넘어가지 않게 처음부터 잰다. 밝아지는 구간은 건너뛴다.
                    self.shown = self.shown.min(FADE);
                }
                KeyCode::Char(c) if number(c).is_some() => self.play(number(c).unwrap_or(0)),
                _ => {}
            }
            self.hint = HINT;
            return true;
        }
        // 위아래는 한 줄에 놓인 카드 수만큼 뛴다.
        let row = self.cards.iter().filter(|c| c.y == self.cards[0].y).count().max(1);
        match key {
            KeyCode::Esc | KeyCode::Char('q' | 'Q' | 'ㅂ' | 'ㅃ') => return false,
            KeyCode::Right | KeyCode::Tab => self.selected = (self.selected + 1) % LIST.len(),
            KeyCode::Left | KeyCode::BackTab => self.selected = (self.selected + last) % LIST.len(),
            KeyCode::Down => self.selected = (self.selected + row) % LIST.len(),
            KeyCode::Up => self.selected = (self.selected + LIST.len() - row) % LIST.len(),
            KeyCode::Enter | KeyCode::Char(' ') => self.play(self.selected),
            KeyCode::Char('r' | 'R' | 'ㄱ' | 'ㄲ') => self.play(self.seed as usize % LIST.len()),
            KeyCode::Char(c) if number(c).is_some() => self.play(number(c).unwrap_or(0)),
            _ => {}
        }
        true
    }
}

/// 숫자 키가 가리키는 화면
fn number(c: char) -> Option<usize> {
    let i = (c as usize).checked_sub('1' as usize)?;
    (i < LIST.len()).then_some(i)
}

/// 카드의 자리. 가장 크게 보이는 열 수를 고르고, 창이 너무 작으면 비어 있다.
fn cards(area: Rect) -> Vec<Rect> {
    let count = LIST.len() as u16;
    let room = area.height.saturating_sub(3);
    let size = |cols: u16| {
        let (w, h) = ((area.width.saturating_sub(cols + 1)) / cols, room / count.div_ceil(cols));
        // 큰 창에서도 그림 비율이 늘어지지 않게 한다.
        (w.min(h * 4), h)
    };
    let cols = (1..=count).max_by_key(|&n| u32::from(size(n).0) * u32::from(size(n).1.min(size(n).0 / 2)));
    let cols = cols.unwrap_or(1);
    let (w, h) = size(cols);
    if w < 16 || h < 5 {
        return Vec::new();
    }
    let left = area.x + (area.width - w * cols - (cols - 1)) / 2;
    (0..count)
        .map(|i| Rect::new(left + (i % cols) * (w + 1), area.y + 2 + (i / cols) * h, w, h))
        .collect()
}

fn frame(buf: &mut Buffer, r: Rect, style: Style) {
    let bar = "─".repeat(usize::from(r.width) - 2);
    buf.set_string(r.x, r.y, format!("╭{bar}╮"), style);
    buf.set_string(r.x, r.bottom() - 1, format!("╰{bar}╯"), style);
    for y in r.y + 1..r.bottom() - 1 {
        buf.set_string(r.x, y, "│", style);
        buf.set_string(r.right() - 1, y, "│", style);
    }
}

fn width(text: &str) -> u16 {
    Span::raw(text).width() as u16
}

fn centered(buf: &mut Buffer, area: Rect, y: u16, text: &str, style: Style) {
    let x = area.x + area.width.saturating_sub(width(text)) / 2;
    buf.set_stringn(x, y, text, usize::from(area.width), style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    const STEP: Duration = Duration::from_millis(40);

    fn text(app: &mut App, w: u16, h: u16) -> String {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| app.draw(f, STEP)).unwrap();
        t.backend().buffer().content.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn draws_at_any_size() {
        for (w, h) in [(1, 1), (20, 5), (36, 14), (80, 24), (120, 30), (240, 67)] {
            let mut app = App::new(1);
            text(&mut app, w, h);
            app.key(KeyCode::Enter);
            app.key(KeyCode::Char('c'));
            app.tick(STEP);
            text(&mut app, w, h);
        }
    }

    #[test]
    fn menu_keys_and_mouse() {
        let mut app = App::new(1);
        // 한글은 두 칸이라 뒤 칸이 비어 나온다.
        assert!(text(&mut app, 100, 30).contains("수 족 관"));
        app.key(KeyCode::Down);
        assert_eq!(app.cards[app.selected].x, app.cards[0].x, "바로 아래 칸이다");
        assert!(app.cards[app.selected].y > app.cards[0].y);
        app.key(KeyCode::Up);
        app.key(KeyCode::Left);
        assert_eq!(app.selected, LIST.len() - 1);
        app.key(KeyCode::Right);
        assert_eq!(app.selected, 0);
        let card = app.cards[2];
        app.click(card.x + 3, card.y + 3);
        assert!(app.playing.is_some() && app.selected == 2);
        assert!(app.key(KeyCode::Esc), "메뉴로 돌아온다");
        assert!(app.playing.is_none());
        assert!(!app.key(KeyCode::Esc));
    }

    #[test]
    fn direct_play_quits_with_esc() {
        let mut app = App::new(1);
        app.play_direct(1);
        assert!(app.key(KeyCode::Left));
        assert_eq!(app.selected, 0);
        assert!(!app.key(KeyCode::Char('ㅂ')));
    }

    #[test]
    fn cycle_moves_on_and_pause_holds() {
        let mut app = App::new(1);
        app.key(KeyCode::Char('4'));
        app.tick(Duration::from_secs(1000));
        assert_eq!(app.selected, 3, "꺼져 있으면 그대로다");
        app.key(KeyCode::Char('a'));
        app.tick(STEP);
        assert_eq!(app.selected, 3, "켠 때부터 잰다");
        app.key(KeyCode::Char(' '));
        app.tick(Duration::from_secs(1000));
        assert_eq!(app.selected, 3);
        assert!(!app.tick(STEP), "멈추면 다시 그리지 않는다");
        app.key(KeyCode::Char(' '));
        app.tick(Duration::from_secs(1000));
        assert_eq!(app.selected, 4);
        app.key(KeyCode::Char('9'));
        assert_eq!(app.selected, 4, "없는 번호는 무시한다");
    }

    /// 그림을 눈으로 확인할 때만 쓴다: SHOT=폴더 cargo test shots -- --ignored
    #[test]
    #[ignore]
    fn shots() {
        let dir = std::env::var("SHOT").expect("SHOT에 저장할 폴더를 적는다");
        let size = |k: &str, d| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let area = Rect::new(0, 0, size("COLS", 150), size("ROWS", 42));
        for (i, info) in LIST.iter().enumerate() {
            let mut p = Player::new(i, 11);
            p.canvas.fit(area);
            let mut spent = Duration::ZERO;
            // 번개나 폭죽처럼 잠깐인 장면도 보이게 가장 밝은 장을 따로 남긴다.
            let mut best = (0.0f32, Vec::new());
            for n in 1..=1100u32 {
                let start = std::time::Instant::now();
                p.scene.frame(&mut p.canvas, 0.1);
                spent += start.elapsed();
                let c = &p.canvas;
                let sky = &c.px[..c.px.len() / 3];
                let light = sky.iter().map(|p| p[0].max(p[1]).max(p[2]).powi(2)).sum::<f32>();
                let bright = light > best.0;
                if n % 275 == 0 || bright {
                    let mut out = format!("P6\n{} {}\n255\n", c.cols, c.rows).into_bytes();
                    out.extend(c.px.iter().flatten().map(|v| v.clamp(0.0, 255.0) as u8));
                    if n % 275 == 0 {
                        std::fs::write(format!("{dir}/{}-{}.ppm", info.id, n / 275), &out).unwrap();
                    }
                    if bright {
                        best = (light, out);
                    }
                }
            }
            std::fs::write(format!("{dir}/{}-0.ppm", info.id), best.1).unwrap();
            println!("{} 한 장 {:?}", info.id, spent / 1100);
        }
    }
}
