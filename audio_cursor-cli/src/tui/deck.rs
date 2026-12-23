//! The deck at the bottom of every page: a cassette whose reels turn and whose tape
//! moves over as the text is read, a counter, a level meter, and the keys.

use super::look::{Look, blend, fit};
use super::{App, Hit};
use crate::voices;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};
use unicode_width::UnicodeWidthStr;

const CASSETTE: u16 = 38;
pub const TALL: u16 = 12;
pub const SHORT: u16 = 5;

/// The seven parts of a digit: top, middle, bottom, then left and right of the upper and the lower half.
const DIGITS: [u8; 10] = [0b1011111, 0b0000101, 0b1110110, 0b1110101, 0b0101101, 0b1111001, 0b1111011, 0b1000101, 0b1111111, 0b1111101];

/// Which of a digit's 3 by 5 dots are lit.
fn dot(digit: u8, x: usize, y: usize) -> bool {
    let on = |part: u8| digit >> part & 1 == 1;
    let (top, middle, bottom, ul, ur, ll, lr) = (on(6), on(5), on(4), on(3), on(2), on(1), on(0));
    match (x, y) {
        (1, 0) => top,
        (1, 2) => middle,
        (1, 4) => bottom,
        (0, 0) => top || ul,
        (2, 0) => top || ur,
        (0, 1) => ul,
        (2, 1) => ur,
        (0, 2) => ul || ll || middle,
        (2, 2) => ur || lr || middle,
        (0, 3) => ll,
        (2, 3) => lr,
        (0, 4) => bottom || ll,
        (2, 4) => bottom || lr,
        _ => false,
    }
}

/// `12:34` in three rows of half blocks, with the unlit parts just visible, as on a real one.
fn counter(text: &str, look: &Look) -> Vec<Line<'static>> {
    let unlit = blend(look.back, look.line, 0.45);
    let colour = |on: bool| if on { look.accent } else { unlit };
    (0..3)
        .map(|row| {
            let mut spans = Vec::new();
            for c in text.chars() {
                let Some(digit) = c.to_digit(10) else {
                    spans.push(if c == ':' { ["▄", " ", "▀"][[0, 1, 2][row]] } else { " " }.fg(look.accent));
                    spans.push(" ".into());
                    continue;
                };
                for x in 0..3 {
                    let lit = |y| dot(DIGITS[digit as usize], x, y);
                    let there = |y| dot(DIGITS[8], x, y);
                    let half = |y: usize| if y < 5 && there(y) { colour(lit(y)) } else { look.back };
                    spans.push(Span::styled("▀", Style::new().fg(half(row * 2)).bg(half(row * 2 + 1))));
                }
                spans.push(" ".into());
            }
            Line::from(spans)
        })
        .collect()
}

/// Two reels in braille dots, 34 cells by 4. `done` is how much tape has gone over to the right one.
fn reels(done: f32, turn: f32, look: &Look) -> Vec<Line<'static>> {
    const HUB: f32 = 3.4;
    const FULL: f32 = 8.0;
    let tape = |share: f32| (4.6f32.powi(2) + share * (FULL.powi(2) - 4.6f32.powi(2))).sqrt();
    let reels = [(13.5, tape(1.0 - done)), (53.5, tape(done))];
    // None where there is nothing, or whether it is a hub
    let at = |x: usize, y: usize| -> Option<bool> {
        for (cx, size) in reels {
            let (dx, dy) = (x as f32 - cx, y as f32 - 7.5);
            let far = dx.hypot(dy);
            if far < HUB {
                // Three teeth, which is what shows it turning
                let angle = (dy.atan2(dx) + turn).rem_euclid(std::f32::consts::TAU / 3.0);
                return (far > 1.0 && angle < 1.25).then_some(true);
            }
            if far > HUB + 0.8 && far < size {
                return Some(false);
            }
        }
        // The tape between them
        (y == 15 && (14..54).contains(&x)).then_some(false)
    };
    (0..4)
        .map(|row| {
            Line::from_iter((0..34).map(|column| {
                let (mut dots, mut hub) = (0, false);
                for (i, (dx, dy)) in [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (0, 3), (1, 3)].into_iter().enumerate() {
                    if let Some(is_hub) = at(column * 2 + dx, row * 4 + dy) {
                        dots |= 1 << i;
                        hub |= is_hub;
                    }
                }
                let colour = if hub { look.text } else { look.second };
                Span::from(char::from_u32(0x2800 + dots).unwrap_or(' ').to_string()).fg(colour)
            }))
        })
        .collect()
}

fn clock(seconds: f32) -> String {
    let seconds = seconds.round() as usize;
    if seconds < 6000 { format!("{:>2}:{:02}", seconds / 60, seconds % 60) } else { format!("{:>2}:{:02}", (seconds / 3600).min(99), seconds / 60 % 60) }
}

impl App {
    /// How much of the text has been read, and the seconds that are left.
    fn progress(&self) -> (f32, f32) {
        let at = if self.is_idle() || self.status.length == 0 { 0 } else { self.status.word.1.min(self.text.len()) };
        let done = at as f32 / self.text.len().max(1) as f32;
        (done, self.seconds * (1.0 - done) / self.config.speed)
    }

    /// Three boxes of one height over the tape's fader, and a row of keys with the sound beside it.
    pub fn draw_deck(&mut self, frame: &mut Frame, area: Rect) {
        let block = self.look.panel("", false).padding(Padding::new(1, 1, 0, 0));
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let tall = area.height >= TALL && inside.width >= 72;
        let [top, seek, _, keys] = if tall {
            Layout::vertical([7, 1, 1, 1].map(Constraint::Length)).areas(inside)
        } else {
            Layout::vertical([0, 1, (inside.height > 2) as u16, (inside.height > 1) as u16].map(Constraint::Length)).areas(inside)
        };
        if tall {
            let [cassette, _, time, _, level] = Layout::horizontal([
                Constraint::Length(CASSETTE),
                Constraint::Length(1),
                Constraint::Length(24),
                Constraint::Length(1),
                Constraint::Min(1),
            ])
            .areas(top);
            self.draw_cassette(frame, cassette);
            self.draw_time(frame, time);
            self.draw_level(frame, level);
        }
        let air = |area: Rect| Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
        self.draw_seek(frame, air(seek));
        self.draw_keys(frame, air(keys));
    }

    fn draw_cassette(&self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(look.soft));
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let name = voices::find(&self.config.voice).map_or("", |v| v.name.as_str());
        let mut label = vec![" A ".fg(look.back).bg(look.accent).bold(), format!(" {}", fit(name, 14)).fg(look.back).bg(look.soft).bold()];
        for colour in [look.accent, look.warn, look.second] {
            label.push("▬▬▬▬▬▬".fg(colour).bg(look.soft));
        }
        frame.render_widget(Line::from(label), inside);
        let (done, _) = self.progress();
        let reels = reels(done, self.turn, &look);
        frame.render_widget(Paragraph::new(reels), Rect { x: inside.x + 1, y: inside.y + 1, width: 34, height: 4 });
    }

    fn draw_time(&self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let block = look.panel("Time left", false).padding(Padding::new(2, 2, 0, 0));
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let (_, left) = self.progress();
        let mut lines = counter(&clock(left), &look);
        let (lamp, word, colour) = self.lamp();
        lines.push(Line::default());
        lines.push(format!("{lamp} {word}").fg(colour).bold().into());
        frame.render_widget(Paragraph::new(lines), inside);
    }

    /// One bar for each moment, the latest on the right
    fn draw_level(&self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let block = look.panel("Level", false).padding(Padding::new(1, 1, 0, 0));
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let levels = &self.status.levels;
        let playing = self.status.state == "playing";
        let bars = (inside.width as usize + 1) / 3;
        let lit: Vec<f32> = (0..bars)
            .map(|i| match (i + levels.len()).checked_sub(bars) {
                Some(at) if playing => (levels[at] * 1.8).min(1.0) * 5.0,
                _ => 0.0,
            })
            .collect();
        let colours: [Color; 5] = [look.bad, look.warn, look.warn, look.good, look.good];
        let unlit = blend(look.back, look.line, 0.45);
        let rows: Vec<Line> = (0..5)
            .map(|row| {
                Line::from_iter(lit.iter().flat_map(|&level| {
                    let on = level > 4.3 - row as f32;
                    ["▄▄".fg(if on { colours[row] } else { unlit }), " ".into()]
                }))
                .centered()
            })
            .collect();
        frame.render_widget(Paragraph::new(rows), inside);
    }

    fn draw_seek(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let (done, left) = self.progress();
        let (start, end) = (format!("{:>3.0}% ", done * 100.0), format!(" -{}", clock(left).trim()));
        let width = (area.width as usize).saturating_sub(start.width() + end.width());
        let mut line = Line::from(start.fg(look.dim));
        line.spans.extend(look.fader(done, width, look.accent));
        line.push_span(end.fg(look.dim));
        frame.render_widget(line, area);
        self.hits.push((Rect { x: area.x + 5, width: width as u16, ..area }.intersection(area), Hit::Seek));
    }

    fn draw_keys(&mut self, frame: &mut Frame, area: Rect) {
        if area.height == 0 {
            return;
        }
        let look = self.look;
        let playing = matches!(self.status.state.as_str(), "playing" | "loading");
        let saving = self.status.export.is_some();
        let buttons = [
            ("◀◀", '[', false),
            (if playing { "‖ PAUSE" } else { "▶ PLAY " }, ' ', playing),
            ("▶▶", ']', false),
            ("■ STOP", 's', false),
            (if saving { "● SAVING  " } else { "● SAVE MP3" }, 'e', saving),
        ];
        let mut spans = Vec::new();
        let mut x = area.x;
        for (label, key, down) in buttons {
            let button = look.button(label, down);
            let width = button.width() as u16;
            if x + width > area.right() {
                break;
            }
            self.hits.push((Rect { x, y: area.y, width, height: 1 }, Hit::Key(KeyCode::Char(key))));
            spans.extend([button, " ".into()]);
            x += width + 1;
        }
        frame.render_widget(Line::from(spans), area);

        // The sound, at the right end
        let (volume, speed) = (self.config.volume, self.config.speed);
        let room = area.right().saturating_sub(x) as usize;
        let fader = (room.saturating_sub(28) / 2).min(14);
        if fader < 5 {
            return;
        }
        let (name, level) = if volume == 0.0 { ("MUTED ", "  0%".into()) } else { ("VOL ", format!("{:>3.0}%", volume * 100.0)) };
        let mut sound = vec![name.fg(if volume == 0.0 { look.bad } else { look.dim })];
        sound.extend(look.fader(volume, fader, look.second));
        sound.push(format!(" {level}   ").fg(look.text));
        let before = Line::from(sound.clone()).width() as u16;
        sound.push("SPEED ".fg(look.dim));
        sound.extend(look.fader((speed - 0.5) / 1.5, fader, look.second));
        sound.push(format!(" {speed:.2}×").fg(look.text));
        let line = Line::from(sound);
        let from = area.right() - (line.width() as u16).min(area.width);
        frame.render_widget(line.right_aligned(), area);
        let place = |x: u16, width: usize| Rect { x, y: area.y, width: width as u16, height: 1 }.intersection(area);
        self.hits.push((place(from, name.len()), Hit::Key(KeyCode::Char('m'))));
        self.hits.push((place(from + name.len() as u16, fader), Hit::Volume));
        self.hits.push((place(from + before + 6, fader), Hit::Speed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_look_like_digits() {
        let shape = |d: usize| -> Vec<String> {
            (0..5).map(|y| (0..3).map(|x| if dot(DIGITS[d], x, y) { '#' } else { ' ' }).collect()).collect()
        };
        assert_eq!(shape(2), ["###", "  #", "###", "#  ", "###"]);
        assert_eq!(shape(4), ["# #", "# #", "###", "  #", "  #"]);
        assert_eq!(shape(7), ["###", "  #", "  #", "  #", "  #"]);
        assert_eq!(shape(0), ["###", "# #", "# #", "# #", "###"]);
        assert_eq!([0.0, 61.0, 7300.0].map(clock), [" 0:00", " 1:01", " 2:01"]);
    }
}
