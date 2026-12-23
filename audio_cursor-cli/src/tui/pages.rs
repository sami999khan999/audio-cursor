//! What each page looks like.

use super::look::{blend, ends, fit, middle, window};
use super::settings::{Kind, SETTINGS, SIDE, Setting};
use super::{App, Asking, Field, Hit, NOTICE_TIME, SAVED_TIME, Shelf, TABS, Tab, deck, wrap};
use crate::config::Mode;
use crate::library;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};
use std::time::Duration;
use unicode_width::UnicodeWidthStr;

type Spans = Vec<Span<'static>>;

/// A row of a list: what is on it, and which one it is; none for a heading.
type Row = (Line<'static>, Option<usize>);

/// After scrolling by hand the text stays there this long.
const HAND_TIME: Duration = Duration::from_secs(6);

impl App {
    /// One centred column, so a wide terminal doesn't stretch it apart
    pub fn draw(&mut self, frame: &mut Frame) {
        self.hits.clear();
        let look = self.look;
        frame.render_widget(Block::new().style(Style::new().bg(look.back).fg(look.text)), frame.area());
        let area = middle(frame.area(), 116);
        let deck = match area.height {
            36.. => deck::TALL,
            27.. if self.tab == Tab::Now => deck::TALL,
            16.. => deck::SHORT,
            10.. => 3,
            _ => 0,
        };
        let roomy = (area.height >= 24) as u16;
        let [_, header, stripe, _, body, _, notice, deck, footer] = Layout::vertical([
            Constraint::Length(roomy),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(roomy),
            Constraint::Min(1),
            Constraint::Length(roomy),
            Constraint::Length(1),
            Constraint::Length(deck),
            Constraint::Length(1),
        ])
        .areas(area);
        self.draw_header(frame, header);
        self.draw_stripe(frame, stripe);
        match self.tab {
            Tab::Now => self.draw_now(frame, body),
            Tab::Voices => self.draw_voices(frame, body),
            Tab::Library => self.draw_library(frame, body),
            Tab::Settings => self.draw_settings(frame, body),
        }
        self.draw_notice(frame, notice);
        if deck.height > 0 {
            self.draw_deck(frame, deck);
        }
        self.draw_footer(frame, footer);
        self.draw_question(frame, body);
    }

    fn draw_header(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let mut spans: Spans = Vec::new();
        if area.width >= 76 {
            spans.extend(["▌".fg(look.accent), "▌".fg(look.warn), "▌".fg(look.second), " AUDIO CURSOR".fg(look.text).bold(), "    ".into()]);
        }
        let mut x = area.x + Line::from(spans.clone()).width() as u16;
        for (i, (tab, name)) in TABS.into_iter().enumerate() {
            let label = if area.width >= 48 { format!(" {} {name} ", i + 1) } else { format!(" {} ", i + 1) };
            let width = label.width() as u16;
            self.hits.push((Rect { x, y: area.y, width, height: area.height }.intersection(area), Hit::Tab(tab)));
            spans.push(if tab == self.tab { label.fg(look.back).bg(look.accent).bold() } else { label.fg(look.soft).bg(look.panel) });
            spans.push(" ".into());
            x += width + 1;
        }
        let (mark, word, colour) = self.lamp();
        let right = vec![format!("{mark} {word}").fg(colour).bold()];
        frame.render_widget(ends(spans, right, area.width as usize), area);
    }

    /// The three stripes that every tape recorder once had
    fn draw_stripe(&self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let width = area.width as usize;
        let part = |from: usize, to: usize| "▔".repeat(width * to / 12 - width * from / 12);
        let line = Line::from(vec![part(0, 7).fg(look.accent), part(7, 10).fg(look.warn), part(10, 12).fg(look.second)]);
        frame.render_widget(line, area);
    }

    /// What has just happened, or an MP3 on its way: right above the deck, on a line of its own.
    fn draw_notice(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        if self.notice.as_ref().is_some_and(|(_, _, at)| at.elapsed() > NOTICE_TIME) {
            self.notice = None;
        }
        if self.done.as_ref().is_some_and(|(_, at)| at.elapsed() > SAVED_TIME) {
            self.done = None;
        }
        let width = area.width as usize;
        let on = |line: Line<'static>, colour| Paragraph::new(line).style(Style::new().bg(blend(look.back, colour, 0.22)));
        if let Some((message, bad, _)) = &self.notice {
            let (mark, colour) = if *bad { (" ! ", look.bad) } else { (" ✓ ", look.good) };
            let mut message = message.clone();
            if let Some(first) = message.get(0..1) {
                message = first.to_uppercase() + &message[1..];
            }
            let line = Line::from(vec![mark.fg(look.back).bg(colour).bold(), format!(" {}", fit(&message, width.saturating_sub(4))).fg(look.text)]);
            frame.render_widget(on(line, colour), area);
        } else if let Some((done, total)) = self.status.export {
            let name = self.status.export_name.trim_end_matches(".mp3");
            let share = done as f32 / total.max(1) as f32;
            let mut left: Spans = vec![" ● SAVING ".fg(look.back).bg(look.bad).bold(), " ".into()];
            left.push(fit(if name.is_empty() { "Getting the text" } else { name }, width.saturating_sub(50).min(44)).fg(look.text));
            let bar = 26.min(width.saturating_sub(24));
            if done == 0 {
                // No telling yet, so something that moves
                let at = (self.turned.elapsed().as_millis() as usize + now_ms() / 60) % (2 * bar.max(1));
                let at = if at < bar { at } else { 2 * bar - at }.min(bar.saturating_sub(5));
                left.extend(["─".repeat(at).fg(look.dim), "━━━━━".fg(look.accent), "─".repeat(bar.saturating_sub(at + 5)).fg(look.dim)]);
            } else {
                left.extend(look.fader(share, bar, look.accent));
                left.push(format!(" {:>3.0}%", share * 100.0).fg(look.text).bold());
            }
            frame.render_widget(on(Line::from(left), look.bad), area);
        } else if let Some((name, _)) = &self.done {
            let name = format!(" {}", fit(name, width.saturating_sub(43)));
            let start = area.x + (9 + name.width()) as u16;
            let line = Line::from(vec![
                " ✓ SAVED ".fg(look.back).bg(look.good).bold(),
                name.fg(look.text),
                look.button("p play", false),
                " ".into(),
                look.button("o open the folder", false),
            ]);
            frame.render_widget(on(line, look.good), area);
            for (x, width, key) in [(start, 8, 'p'), (start + 9, 19, 'o')] {
                self.hits.push((Rect { x, y: area.y, width, height: 1 }.intersection(area), Hit::Key(KeyCode::Char(key))));
            }
        }
    }

    /// The keys of this page; the deck shows its own.
    fn draw_footer(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let keys: &[(&str, &str)] = match (&self.asking, &self.typing, self.tab) {
            (Some(Asking::Help), ..) => &[("any key", "close")],
            (Some(_), ..) => &[("y", "yes"), ("n", "no")],
            (_, Some((Field::NewText, _)), _) => &[("enter", "read it"), ("alt+enter", "new line"), ("ctrl+u", "clear"), ("esc", "cancel")],
            (_, Some((Field::Search, _)), _) => &[("enter", "done"), ("esc", "clear")],
            (_, Some(_), _) => &[("enter", "save"), ("ctrl+u", "clear"), ("esc", "cancel")],
            (.., Tab::Now) => &[("space", "play"), ("←→", "sentence"), ("↑↓", "scroll"), ("n", "new text"), ("e", "save MP3"), ("c", "copy"), ("?", "all keys"), ("q", "close")],
            (.., Tab::Voices) if self.in_languages => &[("↑↓", "language"), ("→", "its voices"), ("/", "search"), ("g", "gender"), ("?", "all keys"), ("q", "close")],
            (.., Tab::Voices) => &[("←", "languages"), ("h", "hear"), ("enter", "use"), ("f", "favourite"), ("/", "search"), ("g", "gender"), ("?", "all keys"), ("q", "close")],
            (.., Tab::Library) if self.mp3s => &[("←→", "texts"), ("enter", "play"), ("o", "open folder"), ("?", "all keys"), ("q", "close")],
            (.., Tab::Library) => &[("←→", "MP3s"), ("enter", "read"), ("e", "save MP3"), ("d", "remove"), ("D", "clear all"), ("?", "all keys"), ("q", "close")],
            (.., Tab::Settings) => &[("↑↓", "choose"), ("←→", "change"), ("enter", "edit"), ("w", "app window"), ("?", "all keys"), ("q", "close")],
        };
        let mut line = Line::default();
        for (key, what) in keys {
            let more = [format!(" {key} ").fg(look.accent).bold(), format!("{what}  ").fg(look.dim)];
            if line.width() + Line::from(more.to_vec()).width() > area.width as usize {
                break;
            }
            line.spans.extend(more);
        }
        frame.render_widget(Paragraph::new(line).alignment(Alignment::Center), area);
    }

    // Now

    fn draw_now(&mut self, frame: &mut Frame, area: Rect) {
        if let Some((Field::NewText, typed)) = &self.typing {
            let typed = typed.clone();
            return self.draw_new_text(frame, area, &typed);
        }
        if self.text.is_empty() {
            self.draw_welcome(frame, area);
        } else {
            self.draw_text(frame, middle(area, 84));
        }
    }

    fn draw_new_text(&self, frame: &mut Frame, area: Rect, typed: &str) {
        let look = self.look;
        let words = typed.split_whitespace().count();
        let about = match library::as_path(typed) {
            Some(path) => format!(" file {} ", path.file_name().unwrap_or_default().to_string_lossy()),
            None if words == 0 => String::new(),
            None => format!(" {words} {}, about {} ", if words == 1 { "word" } else { "words" }, length(library::seconds(typed, self.config.speed))),
        };
        let block = look.panel("What should I read?", true).title_bottom(Line::from(about.fg(look.second)).right_aligned()).padding(Padding::new(2, 2, (area.height > 6) as u16, 0));
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let width = (inside.width as usize).saturating_sub(1);
        let mut lines: Vec<Line> = if typed.is_empty() {
            vec![Line::from(vec!["█".fg(look.accent), "Type or paste a text, or drop a file here".fg(look.dim)])]
        } else {
            // Only the end of a long one, where the typing happens
            let from = typed.char_indices().rev().nth(20_000).map_or(0, |(at, _)| at);
            let end = &typed[from..];
            let mut lines: Vec<Line> = wrap(end, width).into_iter().map(|l| Line::from(end[l].to_string().fg(look.text))).collect();
            if end.ends_with('\n') {
                lines.push(Line::default());
            }
            if let Some(last) = lines.last_mut() {
                last.push_span("█".fg(look.accent));
            }
            lines
        };
        let over = lines.len().saturating_sub(inside.height as usize);
        frame.render_widget(Paragraph::new(lines.split_off(over)), inside);
    }

    fn draw_welcome(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let mut lines = vec![
            Line::from("INSERT TEXT".fg(look.accent).bold()),
            Line::default(),
            Line::from(vec!["Press ".fg(look.soft), look.button("n", false), " to type, paste or open one".fg(look.soft)]),
            Line::from(if self.config.mode == Mode::Auto { "or just select text in any app" } else { "or select text in any app and press" }.fg(look.soft)),
            Line::default(),
        ];
        let hotkeys = &self.config.hotkeys;
        let rows = [(&hotkeys.read, "read it, or stop"), (&hotkeys.pause, "pause, or read a new selection"), (&hotkeys.export, "save it as an MP3")];
        let width = |keys: &str| Line::from(look.keys(keys)).width();
        let widest = rows.iter().map(|(keys, _)| width(keys)).max().unwrap_or(0);
        for (keys, what) in rows {
            if !keys.is_empty() {
                let mut spans = vec![Span::from(" ".repeat(widest - width(keys)))];
                spans.extend(look.keys(keys));
                spans.push(format!("  {what:<32}").fg(look.soft));
                lines.extend([Line::from(spans), Line::default()]);
            }
        }
        for problem in [&self.status.hotkeys, &self.status.automatic] {
            if !problem.is_empty() {
                lines.push(problem.clone().fg(look.warn).into());
            }
        }
        let top = area.height.saturating_sub(lines.len() as u16) / 2;
        let area = Rect { y: area.y + top, height: area.height - top, ..area };
        frame.render_widget(Paragraph::new(lines).wrap(Default::default()).alignment(Alignment::Center), area);
    }

    /// The text like the words of a song: the sentence being read is lit, and what
    /// is far from it fades.
    fn draw_text(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        if self.wrapped != (self.status.text_id, area.width) {
            self.lines = wrap(&self.text, area.width as usize);
            self.sentences = crate::chunk::sentence_starts(&self.text);
            self.wrapped = (self.status.text_id, area.width);
        }
        let idle = self.is_idle();
        let word = self.status.word.0..self.status.word.1;
        let next = self.sentences.partition_point(|&s| s <= word.start);
        let sentence = self.sentences[next.saturating_sub(1)]
            ..self.sentences.get(next).copied().unwrap_or(self.text.len());
        let last = self.lines.len().saturating_sub(1);
        let current = self.lines.partition_point(|l| l.end <= word.start).min(last);
        // Keep the word in the upper part, so that more of what comes is in view.
        let height = area.height as usize;
        let last_top = self.lines.len().saturating_sub(height);
        let back = |at: std::time::Instant| !matches!(self.status.state.as_str(), "playing" | "loading") || at.elapsed() < HAND_TIME;
        let top = match self.scrolled {
            Some((top, at)) if back(at) => top.min(last_top),
            _ => {
                self.scrolled = None;
                if idle { 0 } else { current.saturating_sub(height / 3).min(last_top) }
            }
        };
        (self.text_top, self.text_height) = (top, height);
        // A short text sits in the middle.
        let space = height.saturating_sub(self.lines.len()) / 2;
        let area = Rect { y: area.y + space as u16, height: area.height - space as u16, ..area };
        let lines: Vec<Line> = self.lines[top..]
            .iter()
            .enumerate()
            .take(height)
            .map(|(i, line)| {
                if idle {
                    return Line::from(self.text[line.clone()].fg(look.soft));
                }
                let distance = (top + i).abs_diff(current) as f32 / (height as f32 / 2.0).max(4.0);
                let far = blend(look.dim, look.line, (distance * 0.8).min(0.8));
                let at = |x: usize| x.clamp(line.start, line.end);
                let cuts = [line.start, at(sentence.start), at(word.start), at(word.end), at(sentence.end), line.end];
                let styles = [
                    Style::new().fg(far),
                    Style::new().fg(look.text),
                    Style::new().fg(look.back).bg(look.accent).add_modifier(Modifier::BOLD),
                    Style::new().fg(look.text),
                    Style::new().fg(far),
                ];
                Line::from_iter(
                    styles
                        .into_iter()
                        .zip(cuts.windows(2))
                        .map(|(style, cut)| Span::styled(&self.text[cut[0]..cut[1].max(cut[0])], style)),
                )
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), area);
        self.hits.push((area, Hit::Text(top)));
        let edge = Rect { x: area.right() + 2, width: 1, ..area }.intersection(frame.area());
        self.draw_scrollbar(frame, edge, top, self.lines.len());
        let below = current >= top + height;
        if self.scrolled.is_some() && !idle && (below || current < top) {
            let label = if below { " ↓ enter: back to the voice " } else { " ↑ enter: back to the voice " };
            let width = label.width() as u16;
            let y = if below { area.bottom() } else { area.y.saturating_sub(1) };
            let place = Rect { x: area.x + area.width.saturating_sub(width) / 2, y, width, height: 1 }.intersection(frame.area());
            frame.render_widget(Line::from(label.fg(look.back).bg(look.accent).bold()), place);
            self.hits.push((place, Hit::Key(KeyCode::Enter)));
        }
    }

    fn draw_scrollbar(&self, frame: &mut Frame, area: Rect, top: usize, total: usize) {
        let height = area.height as usize;
        if total <= height || area.width == 0 || height == 0 {
            return;
        }
        let size = (height * height / total).max(1);
        let from = (height - size) * top.min(total - height) / (total - height);
        for y in 0..height {
            let (mark, colour) = if (from..from + size).contains(&y) { ("█", self.look.soft) } else { ("│", self.look.line) };
            frame.render_widget(Line::from(mark.fg(colour)), Rect { y: area.y + y as u16, height: 1, ..area });
        }
    }

    // Lists

    /// A list that scrolls no more than it has to, and can be clicked. `lit` if the keys go there.
    fn draw_rows(&mut self, frame: &mut Frame, area: Rect, rows: Vec<Row>, chosen: usize, languages: bool, lit: bool) {
        let look = self.look;
        let height = area.height as usize;
        let at = rows.iter().position(|(_, row)| *row == Some(chosen)).unwrap_or(0);
        let air = 2.min(height.saturating_sub(1) / 2);
        let top = if languages { &mut self.languages_top } else { &mut self.top[self.tab as usize] };
        // A heading comes into view with the first row under it.
        let above = if at <= 3 { 0 } else { at - air };
        *top = (*top).min(above).max((at + air + 1).saturating_sub(height)).min(rows.len().saturating_sub(height));
        let top = *top;
        let total = rows.len();
        let bar = (total > height && area.width > 12) as u16 * 2;
        let width = area.width - bar;
        self.hits.push((area, Hit::Pane(languages)));
        for (i, (mut line, row)) in rows.into_iter().skip(top).take(height).enumerate() {
            let place = Rect { x: area.x, y: area.y + i as u16, width, height: 1 };
            let mut style = Style::new();
            if row == Some(chosen) && self.tab == Tab::Settings {
                // Only the name: the value has colours that say something.
                line.spans[0].style = Style::new().fg(look.back).bg(look.accent).bold();
                style = style.bg(look.panel);
            } else if row == Some(chosen) && lit {
                // Lit all along, like the bar of an old menu
                line.spans.iter_mut().for_each(|span| span.style = Style::new().fg(look.back).bold());
                style = style.bg(look.accent);
            } else if row == Some(chosen) {
                style = style.bg(look.line);
            }
            frame.render_widget(Paragraph::new(line).style(style), place);
            if let Some(row) = row {
                self.hits.push((place, if languages { Hit::Language(row) } else { Hit::Row(row) }));
            }
        }
        self.draw_scrollbar(frame, Rect { x: area.right().saturating_sub(1), width: 1, ..area }, top, total);
    }

    /// Three panes: the languages, the voices of one, and all about the chosen voice.
    fn draw_voices(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let [filters, _, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1)]).areas(area);
        self.draw_filters(frame, filters);

        // On a narrow screen just the pane that is in use
        let (wide, room) = (rest.width >= 92, rest.width >= 62);
        let widths = match (wide, room, self.in_languages) {
            (true, ..) => [24, 1, rest.width - 54, 1, 28],
            (_, true, _) => [24, 1, rest.width - 25, 0, 0],
            (.., true) => [rest.width, 0, 0, 0, 0],
            _ => [0, 0, rest.width, 0, 0],
        };
        let [languages, _, list, _, card] = Layout::horizontal(widths.map(Constraint::Length)).areas(rest);

        if languages.width > 0 {
            let block = look.panel("Language", self.in_languages).padding(Padding::ZERO);
            let inside = block.inner(languages);
            frame.render_widget(block, languages);
            let width = (inside.width as usize).saturating_sub(6);
            let rows = self
                .shelves
                .iter()
                .enumerate()
                .map(|(i, (shelf, count))| {
                    let (name, colour) = match shelf {
                        Shelf::Favourites => ("★ Favourites", look.warn),
                        Shelf::Everything => ("All voices", look.second),
                        Shelf::Language(name) => (*name, look.text),
                    };
                    (Line::from(vec![format!(" {}", fit(name, width.saturating_sub(1))).fg(colour), format!("{count:>3}").fg(look.dim)]), Some(i))
                })
                .collect();
            let at = self.shelves.iter().position(|(shelf, _)| *shelf == self.shelf).unwrap_or(0);
            self.draw_rows(frame, inside, rows, at, true, self.in_languages);
        }

        if list.width > 0 {
            let several = !matches!(self.shelf, Shelf::Language(_));
            let title = match self.shelf {
                Shelf::Favourites => "Favourites",
                Shelf::Everything if self.query.is_empty() => "All voices",
                Shelf::Everything => "Found",
                Shelf::Language(name) => name,
            };
            let block = look.panel(title, !self.in_languages).padding(Padding::ZERO);
            let inside = block.inner(list);
            frame.render_widget(block, list);
            if self.found.is_empty() {
                let (title, about) = if self.shelf == Shelf::Favourites && self.query.is_empty() {
                    ("NO FAVOURITES YET", "Press f on a voice to keep it here")
                } else {
                    ("NO VOICE FOUND", "Esc shows all of them again")
                };
                let lines = vec![title.fg(look.accent).bold().into(), about.fg(look.dim).into()];
                frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), window(inside, inside.width, 2));
            } else {
                let chosen = self.chosen();
                let place = |i: usize| if several { &self.found[i].language } else { &self.found[i].country };
                let width = inside.width as usize;
                let first = (width / 3).clamp(8, 24);
                let rows = (0..self.found.len())
                    .map(|i| {
                        let v = self.found[i];
                        // Loud for the first voice from there, a whisper for the rest
                        let again = i > 0 && i != chosen && place(i - 1) == place(i);
                        let used = v.id == self.config.voice;
                        let starred = self.config.favorites.contains(&v.id);
                        let line = vec![
                            format!(" {}", fit(place(i), first)).fg(if again { look.line } else { look.soft }),
                            if used { "▶ " } else { "  " }.fg(look.accent),
                            fit(&v.name, width.saturating_sub(first + 16).clamp(8, 22)).fg(if used { look.accent } else { look.text }),
                            if starred { "★ " } else { "  " }.fg(look.warn),
                            v.gender.as_str().fg(look.dim),
                        ];
                        (Line::from(line), Some(i))
                    })
                    .collect();
                self.draw_rows(frame, inside, rows, chosen, false, !self.in_languages);
            }
        }
        if card.width > 0 && !self.found.is_empty() {
            self.draw_card(frame, card);
        }
    }

    fn draw_filters(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let typing = matches!(self.typing, Some((Field::Search, _)));
        let query = if self.query.is_empty() && !typing { "Search a name, country or accent".fg(look.dim) } else { self.query.clone().fg(look.text) };
        let mut search = Line::from(vec![" / ".fg(look.accent).bold(), query]);
        if typing {
            search.push_span("█".fg(look.accent));
        }
        let genders = [("ALL", ""), ("WOMEN", "Female"), ("MEN", "Male")];
        let buttons = if area.width >= 50 { 23 } else { 0 };
        let [find, _, gender] = Layout::horizontal([Constraint::Min(1), Constraint::Length(1), Constraint::Length(buttons)]).areas(area);
        frame.render_widget(Paragraph::new(search).style(Style::new().bg(look.panel)), find);
        self.hits.push((find, Hit::Key(KeyCode::Char('/'))));
        let mut line = Line::from("g ".fg(look.accent).bold());
        for (name, value) in genders {
            line.push_span(look.button(name, self.gender == value));
            line.push_span(" ");
        }
        frame.render_widget(line, gender);
        self.hits.push((gender, Hit::Key(KeyCode::Char('g'))));
    }

    fn draw_card(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let voice = self.found[self.chosen().min(self.found.len() - 1)];
        let used = voice.id == self.config.voice;
        let starred = self.config.favorites.contains(&voice.id);
        let block = look.panel("Voice", false).padding(Padding::new(2, 1, 1, 0));
        let inside = block.inner(area);
        let row = |name: &'static str, value: &'static str| Line::from(vec![format!("{name:<9}").fg(look.dim), value.fg(look.soft)]);
        let button = |key: &str, what: &str, down| Line::from(vec![format!("{key:<6}").fg(look.accent).bold(), look.button(&format!("{what:<14}"), down)]);
        let lines: Vec<Line> = vec![
            voice.name.to_uppercase().fg(look.text).bold().into(),
            if used { "▶ reads for you".fg(look.accent) } else { "".into() }.into(),
            Line::default(),
            row("Language", &voice.language),
            row("Country", &voice.country),
            row("Gender", &voice.gender),
            Line::default(),
            button("h", "HEAR IT", false),
            Line::default(),
            button("enter", if used { "IN USE" } else { "USE IT" }, used),
            Line::default(),
            button("f", if starred { "★ FAVOURITE" } else { "☆ FAVOURITE" }, starred),
        ];
        frame.render_widget(Paragraph::new(lines).block(block), area);
        for (y, code) in [(7, KeyCode::Char('h')), (9, KeyCode::Enter), (11, KeyCode::Char('f'))] {
            self.hits.push((Rect { y: inside.y + y, height: 1, ..inside }.intersection(inside), Hit::Key(code)));
        }
    }

    fn draw_library(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let [tabs, _, list, note] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).areas(area);
        let (texts, files) = (self.status.recent.len(), self.saved.len());
        let names = [(format!("TEXTS {texts}"), !self.mp3s), (format!("MP3S {files}"), self.mp3s)];
        let mut x = tabs.x;
        for (name, open) in names {
            let button = look.button(&name, open);
            let width = button.width() as u16;
            let place = Rect { x, width, ..tabs }.intersection(tabs);
            frame.render_widget(Line::from(button), place);
            if !open {
                self.hits.push((place, Hit::Key(KeyCode::Right)));
            }
            x += width + 1;
        }
        let row = &mut self.at[Tab::Library as usize];
        *row = (*row).min(if self.mp3s { files } else { texts }.saturating_sub(1));

        let width = list.width as usize;
        let rows: Vec<Row> = if self.mp3s {
            let date = |file: &library::Saved| file.at.map_or(String::new(), |at| ago(now_ms() as u64, at));
            self.saved
                .iter()
                .enumerate()
                .map(|(i, file)| {
                    let name = fit(file.name.trim_end_matches(".mp3"), width.saturating_sub(32));
                    let time = format!("{:>3}:{:02}", file.seconds() / 60, file.seconds() % 60);
                    (Line::from(vec![" ♪ ".fg(look.second), name.fg(look.text), time.fg(look.soft), format!("  {}", date(file)).fg(look.dim)]), Some(i))
                })
                .collect()
        } else {
            let lengths = &self.status.recent_lengths;
            self.status
                .recent
                .iter()
                .enumerate()
                .map(|(i, text)| {
                    let letters = lengths.get(i).copied().unwrap_or(text.len());
                    let time = length(letters as f32 / 15.0 / self.config.speed);
                    (
                        Line::from(vec![
                            format!("{:>2} ", i + 1).fg(look.second),
                            fit(text, width.saturating_sub(18)).fg(look.text),
                            format!("{time:>10}").fg(look.dim),
                        ]),
                        Some(i),
                    )
                })
                .collect()
        };
        if rows.is_empty() {
            let (title, about) = if self.mp3s {
                ("NO MP3S YET", "Press e, or the save hotkey in any app, and the file is listed here")
            } else {
                ("NOTHING READ YET", "The texts you listen to are listed here, to hear or save again")
            };
            let lines = vec![title.fg(look.accent).bold().into(), about.fg(look.dim).into()];
            return frame.render_widget(Paragraph::new(lines).wrap(Default::default()).alignment(Alignment::Center), window(list, list.width, 3));
        }
        self.draw_rows(frame, list, rows, self.chosen(), false, true);
        let about = match (self.mp3s, self.config.remember_texts) {
            (true, _) => self.config.export_dir.display().to_string(),
            (_, true) => "Kept on this computer until you remove them".into(),
            _ => "Forgotten when Audio Cursor stops, unless you turn on \"Keep the last texts\"".into(),
        };
        frame.render_widget(Line::from(fit(&about, width).fg(look.dim)), note);
    }

    /// The value of a setting, as its kind shows it
    fn setting(&self, setting: &Setting, width: usize) -> Spans {
        let look = self.look;
        let value = (setting.show)(&self.config);
        match &setting.kind {
            Kind::Switch if value == "ON" => vec!["[■] ON".fg(look.good).bold()],
            Kind::Switch => vec!["[ ] OFF".fg(look.dim)],
            Kind::Slider(share) => {
                let mut spans: Spans = look.fader(share(&self.config), width.saturating_sub(8).min(16), look.accent).into();
                spans.push(format!("  {value}").fg(look.text));
                spans
            }
            Kind::Hotkey if !value.is_empty() => look.hotkey(&value),
            Kind::Choice => vec!["◀ ".fg(look.dim), value.fg(look.text), " ▶".fg(look.dim)],
            _ if value.is_empty() => vec!["none".fg(look.dim)],
            _ => vec![fit(&value, width.min(value.width() + 1)).fg(look.soft)],
        }
    }

    /// The groups in frames, in two columns; or one long list where they don't fit.
    fn draw_settings(&mut self, frame: &mut Frame, area: Rect) {
        const LABEL: usize = 26;
        let look = self.look;
        let chosen = self.chosen();
        let [list, _, help] = Layout::vertical([Constraint::Min(1), Constraint::Length((area.height > 20) as u16), Constraint::Length(1)]).areas(area);
        let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
        for (i, setting) in SETTINGS.iter().enumerate() {
            match groups.last_mut() {
                Some((group, members)) if *group == setting.group => members.push(i),
                _ => groups.push((setting.group, vec![i])),
            }
        }
        if list.width >= 96 && list.height >= 18 {
            let [left, _, right] =
                Layout::horizontal([Constraint::Fill(1), Constraint::Length(2), Constraint::Fill(1)]).areas(list);
            let mut places = [left, right];
            for (group, members) in groups {
                // Sound, reading and the hotkeys on the left; the program and other programs on the right
                let place = &mut places[(members[0] >= SIDE) as usize];
                let block = look.panel(group, members.contains(&chosen)).border_type(BorderType::Rounded).padding(Padding::horizontal(1));
                let width = block.inner(*place).width as usize;
                let mut lines: Vec<(Line, usize)> = Vec::new();
                for i in members {
                    let setting = &SETTINGS[i];
                    let mut name = format!(" {}", fit(setting.label, LABEL - 1)).fg(look.text);
                    if i == chosen {
                        name = name.fg(look.back).bg(look.accent).bold();
                    }
                    let mut line = Line::from(vec![name, " ".into()]);
                    if matches!(setting.kind, Kind::Words) {
                        // Long ones get lines of their own.
                        lines.push((line, i));
                        let value = (setting.show)(&self.config);
                        let value = if value.is_empty() { "none".to_string() } else { value };
                        for part in wrap(&value, width.saturating_sub(4)).into_iter().take(3) {
                            lines.push((Line::from(format!("   {}", &value[part]).fg(look.soft)), i));
                        }
                    } else {
                        line.spans.extend(self.setting(setting, width.saturating_sub(LABEL + 1)));
                        lines.push((line, i));
                    }
                }
                let framed = Rect { height: (lines.len() as u16 + 2).min(place.height), ..*place };
                let inside = block.inner(framed);
                frame.render_widget(block, framed);
                for (y, (line, i)) in lines.into_iter().take(inside.height as usize).enumerate() {
                    let place = Rect { y: inside.y + y as u16, height: 1, ..inside };
                    frame.render_widget(line, place);
                    self.hits.push((place, Hit::Row(i)));
                }
                place.y += framed.height;
                place.height -= framed.height;
            }
        } else {
            let mut rows: Vec<Row> = Vec::new();
            for (group, members) in groups {
                if !rows.is_empty() {
                    rows.push((Line::default(), None));
                }
                rows.push((Line::from(group.to_uppercase().fg(look.second).bold()), None));
                for i in members {
                    let mut line = Line::from(vec![format!(" {}", fit(SETTINGS[i].label, LABEL - 1)).fg(look.text), " ".into()]);
                    line.spans.extend(self.setting(&SETTINGS[i], (list.width as usize).saturating_sub(LABEL + 3)));
                    rows.push((line, Some(i)));
                }
            }
            self.draw_rows(frame, list, rows, chosen, false, true);
        }
        frame.render_widget(Line::from(vec!["▸ ".fg(look.accent), SETTINGS[chosen].help.fg(look.soft)]), help);

        if let Some((Field::Setting, typed)) = &self.typing {
            let window = window(area, 72, 5);
            // Show the end, where the typing happens.
            let room = (window.width as usize).saturating_sub(7);
            let mut from = 0;
            while typed[from..].width() > room {
                from += typed[from..].chars().next().map_or(1, char::len_utf8);
            }
            let line = Line::from(vec![typed[from..].to_string().fg(look.text), "█".fg(look.accent)]);
            frame.render_widget(Clear, window);
            let block = look.panel(SETTINGS[chosen].label, true).padding(Padding::uniform(1));
            frame.render_widget(Paragraph::new(line).block(block), window);
        }
    }

    // What comes over the page

    fn draw_question(&mut self, frame: &mut Frame, body: Rect) {
        let look = self.look;
        let question = |title: &str, lines: [&'static str; 2], yes: &str, no: &str| {
            let answers = Line::from(vec![look.button(&format!("y {yes}"), true), "   ".into(), look.button(&format!("n {no}"), false)]);
            (title.to_string(), vec![Line::from(lines[0].fg(look.text)), Line::from(lines[1].fg(look.soft)), Line::default(), answers])
        };
        let (title, lines) = match &self.asking {
            None => return,
            Some(Asking::StartAtLogin) => {
                question("Welcome", ["Start Audio Cursor when you log in?", "Then the hotkeys always work."], "yes", "not now")
            }
            Some(Asking::ClearLibrary) => {
                question("Clear the list", ["Remove all these texts from the list?", "Your MP3s stay."], "remove", "keep")
            }
            Some(Asking::Help) => return self.draw_help(frame),
        };
        let window = window(body, 58, 8);
        frame.render_widget(Clear, window);
        let block = look.panel(&title, true).padding(Padding::uniform(1));
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center).block(block), window);
        let row = Rect { y: window.y + 5, height: 1, ..window }.intersection(window);
        let half = window.width / 2;
        self.hits.push((Rect { width: half, ..row }, Hit::Key(KeyCode::Char('y'))));
        self.hits.push((Rect { x: row.x + half, width: window.width - half, ..row }, Hit::Key(KeyCode::Char('n'))));
    }

    fn draw_help(&self, frame: &mut Frame) {
        const KEYS: [(&str, &str); 23] = [
            ("space", "play or pause"),
            ("s", "stop"),
            ("[ ]", "sentence back, on"),
            ("< >", "a tenth back, on"),
            (", .", "volume"),
            ("m", "mute"),
            ("- +", "speed"),
            ("n", "a new text or file"),
            ("c", "copy the text"),
            ("e", "save as MP3"),
            ("o", "open the MP3 folder"),
            ("1 2 3 4", "the pages"),
            ("tab", "next page"),
            ("↑ ↓", "scroll, or choose"),
            ("/", "search the voices"),
            ("← →", "languages, voices"),
            ("g", "women, men or both"),
            ("f", "favourite voice"),
            ("h", "hear a voice"),
            ("d", "remove a text"),
            ("w", "the app window"),
            ("q", "close this"),
            ("mouse", "click a word to go there"),
        ];
        let look = self.look;
        let area = frame.area();
        let columns = if area.width >= 76 { 2 } else { 1 };
        let rows = KEYS.len().div_ceil(columns);
        let window = window(area, 38 * columns as u16 + 2, rows as u16 + 4);
        let lines: Vec<Line> = (0..rows)
            .map(|row| {
                Line::from_iter((0..columns).filter_map(|column| KEYS.get(column * rows + row)).flat_map(|(key, what)| {
                    [format!("{key:<11}").fg(look.accent).bold(), format!("{what:<26}").fg(look.soft)]
                }))
            })
            .collect();
        frame.render_widget(Clear, window);
        frame.render_widget(Paragraph::new(lines).block(look.panel("Keys", true).padding(Padding::new(1, 0, 1, 1))), window);
    }
}

fn now_ms() -> usize {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as usize)
}

/// How long a text takes, in words
fn length(seconds: f32) -> String {
    if seconds < 60.0 { format!("{} s", seconds.ceil()) } else { format!("{:.0} min", seconds / 60.0) }
}

fn ago(now: u64, then: u64) -> String {
    let minutes = now.saturating_sub(then) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        1440..2880 => "yesterday".into(),
        _ => format!("{} days ago", minutes / 1440),
    }
}
