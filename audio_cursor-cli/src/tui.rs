//! The terminal UI: what is being read, the voices, the settings, recent texts.
//! It only shows and asks; the background process does the work and stays when
//! this closes.

use crate::config::{Config, Mode};
use crate::ipc::{Client, Reply, Request, Status};
use crate::voices::{self, VoiceInfo};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, ListState, Padding, Paragraph};
use ratatui::{DefaultTerminal, Frame};
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Tokyo Night, as in the extensions' README. The background is the terminal's own.
const TEXT: Color = Color::Rgb(0xc0, 0xca, 0xf5);
const SOFT: Color = Color::Rgb(0x9a, 0xa5, 0xce);
const DIM: Color = Color::Rgb(0x56, 0x5f, 0x89);
const LINE: Color = Color::Rgb(0x3b, 0x42, 0x61);
const PANEL: Color = Color::Rgb(0x29, 0x2e, 0x42);
const INK: Color = Color::Rgb(0x1a, 0x1b, 0x26);
const BLUE: Color = Color::Rgb(0x7a, 0xa2, 0xf7);
const CYAN: Color = Color::Rgb(0x7d, 0xcf, 0xff);
const PURPLE: Color = Color::Rgb(0xbb, 0x9a, 0xf7);
const GREEN: Color = Color::Rgb(0x9e, 0xce, 0x6a);
const YELLOW: Color = Color::Rgb(0xe0, 0xaf, 0x68);
const RED: Color = Color::Rgb(0xf7, 0x76, 0x8e);

const NOTICE_TIME: Duration = Duration::from_secs(5);
const PREVIEW: &str = "Hello! This is how I sound when I read to you.";

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Now,
    Voices,
    Settings,
    Recent,
}

const TABS: [(Tab, &str); 4] =
    [(Tab::Now, "Now"), (Tab::Voices, "Voices"), (Tab::Settings, "Settings"), (Tab::Recent, "Recent")];

enum Change {
    /// ← and → step through it; so does Enter.
    Step(fn(&Config, i32) -> String),
    /// Enter opens it for typing.
    Type,
}

struct Setting {
    key: &'static str,
    label: &'static str,
    help: &'static str,
    show: fn(&Config) -> String,
    change: Change,
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

const SETTINGS: &[Setting] = &[
    Setting {
        key: "mode",
        label: "Reading",
        help: "On a hotkey, or by itself as soon as you select something",
        show: |c| if c.mode == Mode::Auto { "automatic" } else { "on hotkey" }.into(),
        change: Change::Step(|c, _| if c.mode == Mode::Auto { "hotkey" } else { "auto" }.into()),
    },
    Setting {
        key: "speed",
        label: "Speed",
        help: "0.5 to 2",
        show: |c| format!("{:.2}×", c.speed),
        change: Change::Step(|c, by| (c.speed + 0.05 * by as f32).to_string()),
    },
    Setting {
        key: "pitch",
        label: "Pitch",
        help: "0 to 2, 1 is the voice's own",
        show: |c| format!("{:.2}", c.pitch),
        change: Change::Step(|c, by| (c.pitch + 0.1 * by as f32).to_string()),
    },
    Setting {
        key: "markdown",
        label: "Markdown as prose",
        help: "Skip the #, * and ` instead of reading them out",
        show: |c| on_off(c.markdown),
        change: Change::Step(|c, _| (!c.markdown).to_string()),
    },
    Setting {
        key: "speak_code",
        label: "Code as words",
        help: "Say === as \"strictly equals\"",
        show: |c| on_off(c.speak_code),
        change: Change::Step(|c, _| (!c.speak_code).to_string()),
    },
    Setting {
        key: "auto_delay_ms",
        label: "Automatic: wait",
        help: "How long a selection has to stay the same before it is read",
        show: |c| format!("{} ms", c.auto_delay_ms),
        change: Change::Step(|c, by| (c.auto_delay_ms as i64 + 100 * by as i64).max(100).to_string()),
    },
    Setting {
        key: "auto_min_chars",
        label: "Automatic: at least",
        help: "Shorter selections are left alone",
        show: |c| format!("{} characters", c.auto_min_chars),
        change: Change::Step(|c, by| (c.auto_min_chars as i64 + by as i64).max(1).to_string()),
    },
    Setting {
        key: "ignored_apps",
        label: "Automatic: never in",
        help: "Apps, separated by commas",
        show: |c| c.ignored_apps.join(", "),
        change: Change::Type,
    },
    #[cfg(windows)]
    Setting {
        key: "games",
        label: "Games",
        help: "Programs no key is ever sent to, separated by commas; fullscreen ones never are",
        show: |c| c.games.join(", "),
        change: Change::Type,
    },
    Setting {
        key: "export_dir",
        label: "MP3 folder",
        help: "Where exports are saved",
        show: |c| c.export_dir.display().to_string(),
        change: Change::Type,
    },
    Setting {
        key: "hotkeys.read",
        label: "Hotkey: read or stop",
        help: HOTKEY_HELP,
        show: |c| c.hotkeys.read.clone(),
        change: Change::Type,
    },
    Setting {
        key: "hotkeys.pause",
        label: "Hotkey: pause",
        help: HOTKEY_HELP,
        show: |c| c.hotkeys.pause.clone(),
        change: Change::Type,
    },
    Setting {
        key: "hotkeys.export",
        label: "Hotkey: save MP3",
        help: HOTKEY_HELP,
        show: |c| c.hotkeys.export.clone(),
        change: Change::Type,
    },
];

const HOTKEY_HELP: &str = if cfg!(windows) {
    "Works while the background process runs"
} else {
    "Your desktop runs it: `audio-cursor keys` prints the lines to add"
};

struct App {
    client: Option<Client>,
    config: Config,
    status: Status,
    text: String,
    lines: Vec<Range<usize>>,
    /// What `lines` was made for: the text and the width.
    wrapped: (u64, u16),
    tab: Tab,
    query: String,
    found: Vec<&'static VoiceInfo>,
    voices: ListState,
    settings: ListState,
    recent: ListState,
    typing: Option<String>,
    notice: Option<(String, bool, Instant)>,
    quit: bool,
}

pub fn run() -> Result<()> {
    let config = Config::load()?;
    let client = Client::connect_or_start()?;
    let mut app = App::new(config);
    app.client = Some(client);
    app.refresh();
    app.notice = None; // from before
    let mut terminal = ratatui::init();
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}

impl App {
    fn new(config: Config) -> Self {
        let found = voices::search("");
        let current = found.iter().position(|v| v.id == config.voice).unwrap_or(0);
        let at = |n| ListState::default().with_selected(Some(n));
        Self {
            client: None,
            config,
            status: Status::default(),
            text: String::new(),
            lines: Vec::new(),
            wrapped: (0, 0),
            tab: Tab::Now,
            query: String::new(),
            found,
            voices: at(current),
            settings: at(0),
            recent: at(0),
            typing: None,
            notice: None,
            quit: false,
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            terminal.draw(|frame| self.draw(frame))?;
            let wait = if self.status.state == "idle" { 200 } else { 50 };
            if event::poll(Duration::from_millis(wait))? {
                // Take all that is waiting, so held keys don't fall behind.
                loop {
                    if let Event::Key(key) = event::read()?
                        && key.kind != KeyEventKind::Release
                    {
                        self.key(key);
                    }
                    if self.quit || !event::poll(Duration::ZERO)? {
                        break;
                    }
                }
            }
            self.refresh();
        }
        Ok(())
    }

    fn say(&mut self, message: impl Into<String>, bad: bool) {
        self.notice = Some((message.into(), bad, Instant::now()));
    }

    fn ask(&mut self, request: Request) -> Option<Reply> {
        let connected = match self.client.take() {
            Some(client) => Ok(client),
            None => Client::connect(),
        };
        let mut client = match connected {
            Ok(client) => client,
            Err(_) => {
                self.status.state = "stopped".into();
                return None;
            }
        };
        match client.ask(request) {
            Ok(reply) => {
                self.client = Some(client);
                Some(reply)
            }
            Err(e) => {
                // A connection that is really gone fails again at the next status.
                if e.is::<std::io::Error>() || e.to_string().contains("has gone") {
                    self.status.state = "stopped".into();
                } else {
                    self.client = Some(client);
                    self.say(format!("{e:#}"), true);
                }
                None
            }
        }
    }

    fn refresh(&mut self) {
        // Never 0, which would pass for a caller that is not watching.
        let known = if self.text.is_empty() { u64::MAX } else { self.status.text_id };
        let Some(Reply { status: Some(mut status), .. }) = self.ask(Request::Status { text_id: known }) else { return };
        if let Some(text) = status.text.take() {
            self.text = text;
            self.wrapped = (0, 0);
        }
        if status.notice_id != self.status.notice_id {
            let good = status.notice.starts_with("Saved") && !status.notice.contains("missing");
            self.say(status.notice.clone(), !good);
        }
        self.status = status;
    }

    fn set(&mut self, key: &str, value: &str) {
        // From the file, which may have been changed elsewhere since.
        let changed = Config::load().and_then(|c| c.set(key, value)).and_then(|c| c.save().map(|()| c));
        match changed {
            Ok(config) => {
                self.config = config;
                self.ask(Request::Reload);
            }
            Err(e) => self.say(format!("{e:#}"), true),
        }
    }

    fn speed(&mut self, by: f32) {
        let speed = self.config.speed + by;
        self.set("speed", &speed.to_string());
    }

    fn key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.typing.is_some() {
            return self.key_typing(key);
        }
        let at = TABS.iter().position(|(tab, _)| *tab == self.tab).unwrap();
        match key.code {
            KeyCode::Tab => return self.tab = TABS[(at + 1) % TABS.len()].0,
            KeyCode::BackTab => return self.tab = TABS[(at + TABS.len() - 1) % TABS.len()].0,
            KeyCode::Char(c @ '1'..='4') => return self.tab = TABS[c as usize - '1' as usize].0,
            _ => {}
        }
        match self.tab {
            Tab::Voices => return self.key_voices(key),
            Tab::Settings => {
                if self.key_settings(key) {
                    return;
                }
            }
            Tab::Recent => {
                if self.key_recent(key) {
                    return;
                }
            }
            Tab::Now => match key.code {
                KeyCode::Right | KeyCode::Char('l') => return drop(self.ask(Request::Next)),
                KeyCode::Left | KeyCode::Char('h') => return drop(self.ask(Request::Previous)),
                KeyCode::Up => return self.speed(0.05),
                KeyCode::Down => return self.speed(-0.05),
                KeyCode::Char('e') if !self.status.recent.is_empty() => return self.export(0),
                _ => {}
            },
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char(' ') => drop(self.ask(Request::Toggle)),
            KeyCode::Char('s') => drop(self.ask(Request::Stop)),
            KeyCode::Char('+' | '=') => self.speed(0.05),
            KeyCode::Char('-') => self.speed(-0.05),
            _ => {}
        }
    }

    fn key_typing(&mut self, key: KeyEvent) {
        let Some(typed) = &mut self.typing else { return };
        match key.code {
            KeyCode::Esc => self.typing = None,
            KeyCode::Backspace => drop(typed.pop()),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => typed.clear(),
            KeyCode::Char(c) => typed.push(c),
            KeyCode::Enter => {
                let value = self.typing.take().unwrap();
                let setting = &SETTINGS[self.settings.selected().unwrap_or(0)];
                self.set(setting.key, value.trim());
            }
            _ => {}
        }
    }

    fn key_voices(&mut self, key: KeyEvent) {
        let chosen = self.voices.selected().and_then(|i| self.found.get(i)).copied();
        match key.code {
            KeyCode::Enter => {
                if let Some(voice) = chosen {
                    self.set("voice", &voice.id);
                    self.say(format!("{} reads from now on", voice.name), false);
                }
            }
            KeyCode::Right => {
                if let Some(voice) = chosen {
                    self.ask(Request::Read { text: PREVIEW.into(), voice: Some(voice.id.clone()) });
                }
            }
            KeyCode::Left => drop(self.ask(Request::Stop)),
            KeyCode::Esc if self.query.is_empty() => self.quit = true,
            KeyCode::Esc => {
                self.query.clear();
                self.search();
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.search();
            }
            KeyCode::Char(c) => {
                self.query.push(c);
                self.search();
            }
            code => move_in(&mut self.voices, self.found.len(), code),
        }
    }

    fn search(&mut self) {
        self.found = voices::search(&self.query);
        let current = self.found.iter().position(|v| self.query.is_empty() && v.id == self.config.voice);
        self.voices = ListState::default().with_selected(Some(current.unwrap_or(0)));
    }

    fn key_settings(&mut self, key: KeyEvent) -> bool {
        let setting = &SETTINGS[self.settings.selected().unwrap_or(0)];
        match (&setting.change, key.code) {
            (Change::Step(step), KeyCode::Left | KeyCode::Right | KeyCode::Enter) => {
                let value = step(&self.config, if key.code == KeyCode::Left { -1 } else { 1 });
                self.set(setting.key, &value);
            }
            (Change::Type, KeyCode::Enter) => self.typing = Some((setting.show)(&self.config)),
            (_, code @ (KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End)) => {
                move_in(&mut self.settings, SETTINGS.len(), code);
            }
            _ => return false,
        }
        true
    }

    fn key_recent(&mut self, key: KeyEvent) -> bool {
        let count = self.status.recent.len();
        let index = self.recent.selected().unwrap_or(0);
        match key.code {
            KeyCode::Enter if index < count => {
                self.ask(Request::ReadRecent { index });
                self.recent.select(Some(0)); // where it has just gone
            }
            KeyCode::Char('e') if index < count => self.export(index),
            code @ (KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End) => {
                move_in(&mut self.recent, count, code);
            }
            _ => return false,
        }
        true
    }

    fn export(&mut self, index: usize) {
        if let Some(message) = self.ask(Request::ExportRecent { index }).and_then(|r| r.message) {
            self.say(message, false);
        }
    }

    // Drawing

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let margin = if area.width > 60 { 2 } else { 0 };
        let area = Rect { x: area.x + margin, width: area.width - 2 * margin, ..area };
        let [_, header, _, body, _, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        self.draw_header(frame, header);
        match self.tab {
            Tab::Now => self.draw_now(frame, body),
            Tab::Voices => self.draw_voices(frame, body),
            Tab::Settings => self.draw_settings(frame, body),
            Tab::Recent => self.draw_recent(frame, body),
        }
        self.draw_footer(frame, footer);
    }

    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let mut left = vec![" ▌▍▎ ".fg(PURPLE).bold(), "Audio Cursor".fg(TEXT).bold(), "   ".into()];
        for (i, (tab, name)) in TABS.iter().enumerate() {
            let label = format!(" {} {name} ", i + 1);
            left.push(if *tab == self.tab { label.fg(INK).bg(BLUE).bold() } else { label.fg(DIM) });
            left.push(" ".into());
        }
        let (mark, word, colour) = match self.status.state.as_str() {
            "playing" => ("●", "reading", GREEN),
            "loading" => ("◌", "fetching", YELLOW),
            "paused" => ("‖", "paused", YELLOW),
            "stopped" => ("×", "not running", RED),
            _ if self.config.mode == Mode::Auto => ("○", "automatic", CYAN),
            _ => ("○", "ready", DIM),
        };
        let right = Line::from(vec![format!("{mark} ").fg(colour), word.fg(colour), " ".into()]);
        let left = Line::from(left);
        if left.width() + right.width() < area.width as usize {
            frame.render_widget(Paragraph::new(right).alignment(Alignment::Right), area);
        }
        frame.render_widget(left, area);
    }

    fn draw_footer(&mut self, frame: &mut Frame, area: Rect) {
        if self.notice.as_ref().is_some_and(|(_, _, at)| at.elapsed() > NOTICE_TIME) {
            self.notice = None;
        }
        if let Some((message, bad, _)) = &self.notice {
            let colour = if *bad { RED } else { GREEN };
            frame.render_widget(Line::from(vec![" ".into(), message.as_str().fg(colour)]), area);
            return;
        }
        if let Some((done, total)) = self.status.export {
            let width = 24;
            let filled = (done * width).checked_div(total).unwrap_or(0);
            let bar = vec![
                " Saving MP3 ".fg(SOFT),
                "━".repeat(filled).fg(PURPLE),
                "─".repeat(width - filled).fg(LINE),
                format!(" {done}/{total}").fg(DIM),
            ];
            frame.render_widget(Line::from(bar), area);
            return;
        }
        let keys: &[(&str, &str)] = match self.tab {
            _ if self.typing.is_some() => &[("enter", "save"), ("ctrl+u", "clear"), ("esc", "cancel")],
            Tab::Now => &[
                ("space", "pause"),
                ("←→", "sentence"),
                ("↑↓", "speed"),
                ("s", "stop"),
                ("e", "save MP3"),
                ("tab", "next page"),
                ("q", "close"),
            ],
            Tab::Voices => &[("type", "search"), ("→", "listen"), ("enter", "use"), ("esc", "clear"), ("tab", "next page")],
            Tab::Settings => &[("↑↓", "choose"), ("←→", "change"), ("enter", "edit"), ("tab", "next page"), ("q", "close")],
            Tab::Recent => &[("enter", "read"), ("e", "save MP3"), ("space", "pause"), ("tab", "next page"), ("q", "close")],
        };
        let mut spans = vec![Span::raw(" ")];
        for (key, what) in keys {
            spans.push(key.fg(BLUE));
            spans.push(format!(" {what}   ").fg(DIM));
        }
        frame.render_widget(Line::from(spans), area);
    }

    fn draw_now(&mut self, frame: &mut Frame, area: Rect) {
        let [page, bars, _, progress] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length(if area.height > 12 { 2 } else { 0 }),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(area);
        let block = panel("");
        let inside = block.inner(page);
        frame.render_widget(block, page);

        if self.text.is_empty() {
            self.draw_welcome(frame, inside);
        } else {
            self.draw_text(frame, inside);
        }
        if bars.height > 0 {
            self.draw_bars(frame, bars);
        }

        let voice = voices::find(&self.config.voice).map_or(self.config.voice.as_str(), |v| &v.name);
        let left = format!(" {voice}  {:.2}×  ", self.config.speed);
        let done = if self.status.length == 0 { 0.0 } else { self.status.word.1 as f64 / self.status.length as f64 };
        let right = format!("  {:>3.0}% ", done * 100.0);
        let width = (progress.width as usize).saturating_sub(left.width() + right.width());
        let filled = (width as f64 * done).round() as usize;
        let line = vec![
            left.fg(SOFT),
            "━".repeat(filled).fg(BLUE),
            "─".repeat(width - filled.min(width)).fg(LINE),
            right.fg(SOFT),
        ];
        frame.render_widget(Line::from(line), progress);
    }

    fn draw_welcome(&self, frame: &mut Frame, area: Rect) {
        let mut lines = vec![Line::from("Select some text in any app".fg(TEXT).bold()), Line::default()];
        if self.config.mode == Mode::Auto {
            lines.push("and it is read to you.".fg(SOFT).into());
        } else {
            lines.push(Line::from(vec![
                "then press ".fg(SOFT),
                format!(" {} ", self.config.hotkeys.read).fg(INK).bg(PURPLE).bold(),
                " to hear it.".fg(SOFT),
            ]));
            if !cfg!(windows) {
                lines.push(Line::default());
                lines.push("First time? `audio-cursor keys` shows how to set the hotkey.".fg(DIM).into());
            }
        }
        let top = area.height.saturating_sub(lines.len() as u16) / 2;
        let area = Rect { y: area.y + top, height: area.height - top, ..area };
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
    }

    fn draw_text(&mut self, frame: &mut Frame, area: Rect) {
        if self.wrapped != (self.status.text_id, area.width) {
            self.lines = wrap(&self.text, area.width as usize);
            self.wrapped = (self.status.text_id, area.width);
        }
        let idle = matches!(self.status.state.as_str(), "idle" | "stopped");
        let word = self.status.word.0..self.status.word.1;
        let current = self.lines.partition_point(|l| l.end <= word.start).min(self.lines.len().saturating_sub(1));
        // Keep the word a third of the way down, without scrolling past the end.
        let height = area.height as usize;
        let top = current.saturating_sub(height / 3).min(self.lines.len().saturating_sub(height));
        let lines: Vec<Line> = self.lines[top..]
            .iter()
            .take(height)
            .map(|line| {
                if idle {
                    return Line::from(self.text[line.clone()].fg(SOFT));
                }
                let from = word.start.clamp(line.start, line.end);
                let to = word.end.clamp(from, line.end);
                Line::from(vec![
                    self.text[line.start..from].fg(DIM),
                    self.text[from..to].fg(INK).bg(CYAN).bold(),
                    self.text[to..line.end].fg(TEXT),
                ])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), area);
    }

    /// The voice as it moves, the latest on the right.
    fn draw_bars(&self, frame: &mut Frame, area: Rect) {
        const STEPS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let playing = self.status.state == "playing";
        let levels = &self.status.levels;
        let count = (area.width as usize / 2).min(crate::engine::LEVELS);
        let heights: Vec<f32> = (0..count)
            .map(|i| match (i + levels.len()).checked_sub(count) {
                Some(at) if playing => (levels[at] * 1.6).min(1.0) * 16.0,
                _ => 0.0,
            })
            .collect();
        let rows = [8.0, 0.0].map(|base| {
            Line::from_iter(heights.iter().enumerate().map(|(i, height)| {
                let step = (height - base).clamp(0.0, 8.0).round() as usize;
                let step = if base == 0.0 { step.max(1) } else { step };
                let colour = if playing { blend(BLUE, PURPLE, i as f32 / count as f32) } else { LINE };
                Span::styled(format!("{} ", STEPS[step]), Style::new().fg(colour))
            }))
        });
        frame.render_widget(Paragraph::new(rows.to_vec()).alignment(Alignment::Center), area);
    }

    fn draw_voices(&mut self, frame: &mut Frame, area: Rect) {
        let [search, list] = Layout::vertical([Constraint::Length(3), Constraint::Min(1)]).areas(area);
        let block = panel("Search");
        let typed = if self.query.is_empty() {
            vec!["▏".fg(BLUE), "a name, language, country, male or female".fg(DIM)]
        } else {
            vec![self.query.as_str().fg(TEXT), "▏".fg(BLUE)]
        };
        frame.render_widget(Paragraph::new(Line::from(typed)).block(block), search);

        let items: Vec<ListItem> = self
            .found
            .iter()
            .map(|v| {
                let used = v.id == self.config.voice;
                ListItem::new(Line::from(vec![
                    if used { "● ".fg(GREEN) } else { "  ".into() },
                    fit(&v.name, 20).fg(if used { GREEN } else { TEXT }),
                    fit(&v.language, 16).fg(SOFT),
                    fit(&v.country, 22).fg(DIM),
                    v.gender.as_str().fg(DIM),
                ]))
            })
            .collect();
        let title = format!("{} voices", self.found.len());
        if items.is_empty() {
            let nothing = Paragraph::new("No voice like that. Esc clears the search.".fg(DIM)).block(panel(&title));
            return frame.render_widget(nothing, list);
        }
        frame.render_stateful_widget(chooser(items, &title), list, &mut self.voices);
    }

    fn draw_settings(&mut self, frame: &mut Frame, area: Rect) {
        let selected = self.settings.selected().unwrap_or(0);
        let items: Vec<ListItem> = SETTINGS
            .iter()
            .enumerate()
            .map(|(i, setting)| {
                let value = (setting.show)(&self.config);
                let value = if value.is_empty() { "none".to_string() } else { value };
                let arrows = i == selected && matches!(setting.change, Change::Step(_));
                let value = if arrows { format!("‹ {value} ›") } else { format!("  {value}") };
                ListItem::new(Line::from(vec![
                    fit(setting.label, 24).fg(TEXT),
                    value.fg(if i == selected { CYAN } else { SOFT }),
                ]))
            })
            .collect();
        let [list, help] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
        frame.render_stateful_widget(chooser(items, "Settings"), list, &mut self.settings);
        frame.render_widget(Line::from(vec!["  ".into(), SETTINGS[selected].help.fg(DIM).italic()]), help);

        if let Some(typed) = &self.typing {
            let width = area.width.min(70);
            let window = Rect {
                x: area.x + (area.width - width) / 2,
                y: area.y + area.height.saturating_sub(3) / 2,
                width,
                height: 3.min(area.height),
            };
            // Show the end, where the typing happens.
            let room = (width as usize).saturating_sub(6);
            let mut from = 0;
            while typed[from..].width() > room {
                from += typed[from..].chars().next().map_or(1, char::len_utf8);
            }
            let line = Line::from(vec![typed[from..].fg(TEXT), "▏".fg(BLUE)]);
            frame.render_widget(Clear, window);
            let block = panel(SETTINGS[selected].label).border_style(Style::new().fg(BLUE));
            frame.render_widget(Paragraph::new(line).block(block), window);
        }
    }

    fn draw_recent(&mut self, frame: &mut Frame, area: Rect) {
        if self.status.recent.is_empty() {
            let nothing = "Nothing yet. What you listen to shows up here until the background process stops.";
            let nothing = Paragraph::new(nothing.fg(DIM)).wrap(Default::default()).block(panel("Recent"));
            return frame.render_widget(nothing, area);
        }
        let width = (area.width as usize).saturating_sub(8);
        let items: Vec<ListItem> =
            self.status.recent.iter().map(|text| ListItem::new(fit(text, width).fg(TEXT))).collect();
        let last = items.len() - 1;
        if self.recent.selected().is_none_or(|i| i > last) {
            self.recent.select(Some(last));
        }
        frame.render_stateful_widget(chooser(items, "Recent"), area, &mut self.recent);
    }
}

fn panel(title: &str) -> Block<'static> {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(LINE))
        .padding(Padding::horizontal(1));
    if title.is_empty() { block } else { block.title(format!(" {title} ").fg(SOFT)) }
}

fn chooser<'a>(items: Vec<ListItem<'a>>, title: &str) -> List<'a> {
    List::new(items)
        .block(panel(title))
        .highlight_style(Style::new().bg(PANEL).add_modifier(Modifier::BOLD))
        .highlight_symbol(Line::from("▌ ".fg(BLUE)))
        .scroll_padding(2)
}

fn move_in(state: &mut ListState, count: usize, key: KeyCode) {
    if count == 0 {
        return;
    }
    let (at, last) = (state.selected().unwrap_or(0), count - 1);
    state.select(Some(match key {
        KeyCode::Up => at.checked_sub(1).unwrap_or(last),
        KeyCode::Down => if at == last { 0 } else { at + 1 },
        KeyCode::PageUp => at.saturating_sub(10),
        KeyCode::PageDown => (at + 10).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => at,
    }));
}

/// `text` in exactly `width` columns, cut with an ellipsis if it is longer.
fn fit(text: &str, width: usize) -> String {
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

fn blend(a: Color, b: Color, t: f32) -> Color {
    let (Color::Rgb(ar, ag, ab), Color::Rgb(br, bg, bb)) = (a, b) else { return a };
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    Color::Rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}

/// Break `text` into lines at most `width` columns wide, at spaces if it can.
fn wrap(text: &str, width: usize) -> Vec<Range<usize>> {
    let width = width.max(2);
    let mut lines = Vec::new();
    let mut start = 0;
    for paragraph in text.split_inclusive('\n') {
        let end = start + paragraph.trim_end_matches('\n').len();
        let next = start + paragraph.len();
        let (mut used, mut space) = (0, None);
        let first = start;
        for (at, c) in text[first..end].char_indices().map(|(i, c)| (first + i, c)) {
            let w = c.width().unwrap_or(0);
            if used + w > width && c != ' ' {
                let cut = space.unwrap_or(at);
                lines.push(start..cut);
                start = cut;
                used = text[cut..at].width();
                space = None;
            }
            used += w;
            if c == ' ' {
                space = Some(at + 1);
            }
        }
        lines.push(start..end);
        start = next;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn screen(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn wraps_at_spaces() {
        let text = "one two three\n\nabcdefghijkl 日本語";
        let lines: Vec<&str> = wrap(text, 8).into_iter().map(|l| &text[l]).collect();
        assert_eq!(lines, ["one two ", "three", "", "abcdefgh", "ijkl ", "日本語"]);
        assert_eq!(wrap("", 8), Vec::<Range<usize>>::new());
    }

    #[test]
    fn every_page_draws_at_any_size() {
        let mut app = App::new(Config::default());
        app.text = "Some *text* to read, 日本語 and more. ".repeat(40);
        app.status = Status {
            state: "playing".into(),
            text_id: 3,
            word: (5, 11),
            length: app.text.len(),
            levels: vec![0.5; 48],
            recent: vec!["One".into(), "日本語 ".repeat(60)],
            ..Status::default()
        };
        for (tab, _) in TABS {
            app.tab = tab;
            for (width, height) in [(100, 30), (40, 12), (12, 6), (2, 2)] {
                screen(&mut app, width, height);
            }
        }
        app.tab = Tab::Settings;
        app.typing = Some("a long value ".repeat(20));
        for (width, height) in [(100, 30), (12, 6), (2, 2)] {
            screen(&mut app, width, height);
        }
    }

    #[test]
    fn typing_searches_the_voices() {
        let mut app = App::new(Config::default());
        app.tab = Tab::Voices;
        "sonia".chars().for_each(|c| app.key(KeyCode::Char(c).into()));
        assert_eq!(app.found.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["en-GB-SoniaNeural"]);
        assert!(screen(&mut app, 90, 20).contains("Sonia"));
        app.key(KeyCode::Esc.into());
        assert!(!app.quit && app.found.len() > 300);
    }

    #[test]
    fn every_setting_exists() {
        let config = Config::default();
        for setting in SETTINGS {
            let value = match setting.change {
                Change::Step(step) => step(&config, 1),
                Change::Type => (setting.show)(&config),
            };
            config.set(setting.key, &value).unwrap_or_else(|e| panic!("{}: {e:#}", setting.key));
        }
    }
}
