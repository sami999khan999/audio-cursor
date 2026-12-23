//! Colours and small shapes: a cassette deck, or an old monitor in one colour.

use crate::config::Screen;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy)]
pub struct Look {
    pub back: Color,
    pub panel: Color,
    pub line: Color,
    pub dim: Color,
    pub soft: Color,
    pub text: Color,
    /// What is chosen or lit
    pub accent: Color,
    pub second: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const DECK: Look = Look {
    back: rgb(0x17130f),
    panel: rgb(0x2a221a),
    line: rgb(0x55463a),
    dim: rgb(0xa08d74),
    soft: rgb(0xcdb995),
    text: rgb(0xf6e8cc),
    accent: rgb(0xff8b3d),
    second: rgb(0x54bdaa),
    good: rgb(0xa3c94a),
    warn: rgb(0xf5c344),
    bad: rgb(0xf0604a),
};
const GREEN: Look = Look {
    back: rgb(0x07110b),
    panel: rgb(0x10281a),
    line: rgb(0x22553a),
    dim: rgb(0x4c9c6a),
    soft: rgb(0x79d89a),
    text: rgb(0xc2ffd4),
    accent: rgb(0x5dff94),
    second: rgb(0x36c46c),
    good: rgb(0x5dff94),
    warn: rgb(0xc9ff7a),
    bad: rgb(0xffd05a),
};
const AMBER: Look = Look {
    back: rgb(0x140c03),
    panel: rgb(0x2d1c07),
    line: rgb(0x5f4012),
    dim: rgb(0xa87732),
    soft: rgb(0xe0a94f),
    text: rgb(0xffe0a8),
    accent: rgb(0xffb21a),
    second: rgb(0xd98a10),
    good: rgb(0xffc94d),
    warn: rgb(0xffe38a),
    bad: rgb(0xff7d4a),
};

impl Look {
    pub fn of(screen: Screen) -> Self {
        match screen {
            Screen::Deck => DECK,
            Screen::Green => GREEN,
            Screen::Amber => AMBER,
        }
    }

    pub fn panel(&self, title: &str, lit: bool) -> Block<'static> {
        let border = if lit { self.accent } else { self.line };
        let block = Block::bordered()
            .border_type(if lit { BorderType::Double } else { BorderType::Rounded })
            .style(Style::new().bg(self.back))
            .border_style(Style::new().fg(border))
            .padding(Padding::horizontal(2));
        if title.is_empty() { block } else { block.title(Span::from(format!(" {} ", title.to_uppercase())).fg(self.accent).bold()) }
    }

    /// A key of the deck, raised or pushed in
    pub fn button(&self, label: &str, down: bool) -> Span<'static> {
        let label = format!(" {label} ");
        if down { label.fg(self.back).bg(self.accent).bold() } else { label.fg(self.text).bg(self.line).bold() }
    }

    pub fn keys(&self, keys: &str) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        for key in keys.split('+').filter(|key| !key.is_empty()) {
            if !spans.is_empty() {
                spans.push(" ".into());
            }
            let key = if cfg!(windows) && key == "Super" { "Win" } else { key };
            spans.push(format!(" {key} ").fg(self.text).bg(self.line));
        }
        spans
    }

    /// A hotkey in a line of text
    pub fn hotkey(&self, keys: &str) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        for key in keys.split('+').filter(|key| !key.is_empty()) {
            if !spans.is_empty() {
                spans.push(" + ".fg(self.dim));
            }
            spans.push(if cfg!(windows) && key == "Super" { "Win" } else { key }.to_string().fg(self.text).bold());
        }
        spans
    }

    /// A fader: every length and level is one of these.
    pub fn fader(&self, share: f32, width: usize, colour: Color) -> [Span<'static>; 3] {
        let track = width.saturating_sub(1);
        let filled = ((track as f32 * share.clamp(0.0, 1.0)).round() as usize).min(track);
        ["━".repeat(filled).fg(colour), if width > 0 { "█" } else { "" }.fg(self.text), "─".repeat(track - filled).fg(self.line)]
    }
}

pub fn blend(a: Color, b: Color, t: f32) -> Color {
    let (Color::Rgb(ar, ag, ab), Color::Rgb(br, bg, bb)) = (a, b) else { return a };
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    Color::Rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}

/// The middle of `area`, at most `width` wide, with a little air at the sides.
pub fn middle(area: Rect, width: u16) -> Rect {
    let air = if area.width > 60 { 2 } else { 0 };
    let width = width.min(area.width - 2 * air);
    Rect { x: area.x + (area.width - width) / 2, width, ..area }
}

/// A window of this size, or what fits, in the middle of `area`.
pub fn window(area: Rect, width: u16, height: u16) -> Rect {
    let (width, height) = (width.min(area.width), height.min(area.height));
    Rect { x: area.x + (area.width - width) / 2, y: area.y + (area.height - height) / 2, width, height }
}

/// `text` in exactly `width` columns, cut with an ellipsis if it is longer.
pub fn fit(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    let long = text.width() > width.saturating_sub(1);
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width.saturating_sub(if long { 2 } else { 1 }) {
            break;
        }
        out.push(c);
        used += w;
    }
    if long && width > 1 {
        out.push('…');
        used += 1;
    }
    out + &" ".repeat(width.saturating_sub(used))
}

/// `left` and `right` at the two ends of a line, the right one only if there is room.
pub fn ends(left: Vec<Span<'static>>, right: Vec<Span<'static>>, width: usize) -> Line<'static> {
    let (mut line, right) = (Line::from(left), Line::from(right));
    let used = line.width() + right.width();
    if used < width {
        line.push_span(" ".repeat(width - used));
        line.spans.extend(right.spans);
    }
    line
}
