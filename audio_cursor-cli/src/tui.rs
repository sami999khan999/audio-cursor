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
    group: &'static str,
    key: &'static str,
    label: &'static str,
    help: &'static str,
    show: fn(&Config) -> String,
    change: Change,
    /// How far along it is, for one drawn as a slider.
    share: Option<fn(&Config) -> f32>,
}

fn on_off(on: bool) -> String {
    if on { "on" } else { "off" }.into()
}

const SETTINGS: &[Setting] = &[
    Setting {
        group: "Voice",
        key: "speed",
        label: "Speed",
        help: "0.5 to 2",
        show: |c| format!("{:.2}×", c.speed),
        change: Change::Step(|c, by| (c.speed + 0.05 * by as f32).to_string()),
        share: Some(|c| (c.speed - 0.5) / 1.5),
    },
    Setting {
        group: "Voice",
        key: "pitch",
        label: "Pitch",
        help: "0 to 2, 1 is the voice's own",
        show: |c| format!("{:.2}", c.pitch),
        change: Change::Step(|c, by| (c.pitch + 0.1 * by as f32).to_string()),
        share: Some(|c| c.pitch / 2.0),
    },
    Setting {
        group: "Reading",
        key: "mode",
        label: "Start reading",
        help: "On a hotkey, or by itself as soon as you select something",
        show: |c| if c.mode == Mode::Auto { "automatic" } else { "on hotkey" }.into(),
        change: Change::Step(|c, _| if c.mode == Mode::Auto { "hotkey" } else { "auto" }.into()),
        share: None,
    },
    Setting {
        group: "Reading",
        key: "markdown",
        label: "Markdown as prose",
        help: "Skip the #, * and ` instead of reading them out",
        show: |c| on_off(c.markdown),
        change: Change::Step(|c, _| (!c.markdown).to_string()),
        share: None,
    },
    Setting {
        group: "Reading",
        key: "speak_code",
        label: "Code as words",
        help: "Say === as \"strictly equals\"",
        show: |c| on_off(c.speak_code),
        change: Change::Step(|c, _| (!c.speak_code).to_string()),
        share: None,
    },
    Setting {
        group: "Automatic mode",
        key: "auto_delay_ms",
        label: "Wait",
        help: "How long a selection has to stay the same before it is read",
        show: |c| format!("{} ms", c.auto_delay_ms),
        change: Change::Step(|c, by| (c.auto_delay_ms as i64 + 100 * by as i64).max(100).to_string()),
        share: None,
    },
    Setting {
        group: "Automatic mode",
        key: "auto_min_chars",
        label: "At least",
        help: "Shorter selections are left alone",
        show: |c| format!("{} characters", c.auto_min_chars),
        change: Change::Step(|c, by| (c.auto_min_chars as i64 + by as i64).max(1).to_string()),
        share: None,
    },
    Setting {
        group: "Automatic mode",
        key: "ignored_apps",
        label: "Never in",
        help: "Apps, separated by commas",
        show: |c| c.ignored_apps.join(", "),
        change: Change::Type,
        share: None,
    },
    Setting {
        group: "Hotkeys",
        key: "hotkeys.read",
        label: "Read or stop",
        help: HOTKEY_HELP,
        show: |c| c.hotkeys.read.clone(),
        change: Change::Type,
        share: None,
    },
    Setting {
        group: "Hotkeys",
        key: "hotkeys.pause",
        label: "Pause",
        help: HOTKEY_HELP,
        show: |c| c.hotkeys.pause.clone(),
        change: Change::Type,
        share: None,
    },
    Setting {
        group: "Hotkeys",
        key: "hotkeys.export",
        label: "Save as MP3",
        help: HOTKEY_HELP,
        show: |c| c.hotkeys.export.clone(),
        change: Change::Type,
        share: None,
    },
    #[cfg(target_os = "linux")]
    Setting {
        group: "Hotkeys",
        key: "start_at_login",
        label: "Start at login",
        help: "So the hotkeys work without opening this first",
        show: |c| on_off(c.start_at_login),
        change: Change::Step(|c, _| (!c.start_at_login).to_string()),
        share: None,
    },
    #[cfg(windows)]
    Setting {
        group: "Hotkeys",
        key: "games",
        label: "Games",
        help: "Programs no key is ever sent to, separated by commas; fullscreen ones never are",
        show: |c| c.games.join(", "),
        change: Change::Type,
        share: None,
    },
    Setting {
        group: "Files",
        key: "export_dir",
        label: "MP3 folder",
        help: "Where exports are saved",
        show: |c| c.export_dir.display().to_string(),
        change: Change::Type,
        share: None,
    },
];

const HOTKEY_HELP: &str = "Super, Ctrl, Alt or Shift and one more key, like Super+Shift+R";

struct App {
    client: Option<Client>,
    config: Config,
    status: Status,
    text: String,
    lines: Vec<Range<usize>>,
    sentences: Vec<usize>,
    /// What `lines` was made for: the text and the width.
    wrapped: (u64, u16),
    tab: Tab,
    query: String,
    found: Vec<&'static VoiceInfo>,
    voices: ListState,
    settings: ListState,
    recent: ListState,
    /// Asking whether to start at login, the first time.
    asking: bool,
    typing: Option<String>,
    notice: Option<(String, bool, Instant)>,
    quit: bool,
}

pub fn run() -> Result<()> {
    // Also asks those whose settings are from before there was a choice.
    let first_time =
        !std::fs::read_to_string(crate::config::path()).is_ok_and(|text| text.contains("start_at_login"));
    let config = Config::load()?;
    let client = Client::connect_or_start()?;
    let mut app = App::new(config);
    app.client = Some(client);
    app.asking = first_time && cfg!(target_os = "linux");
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
            sentences: vec![0],
            wrapped: (0, 0),
            tab: Tab::Now,
            query: String::new(),
            found,
            voices: at(current),
            settings: at(0),
            recent: at(0),
            asking: false,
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
        if self.asking {
            let answer = match key.code {
                KeyCode::Char('y') | KeyCode::Enter => "true",
                KeyCode::Char('n') | KeyCode::Esc => "false",
                _ => return,
            };
            self.asking = false;
            return self.set("start_at_login", answer);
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

    // Drawing: one centred column, so a wide terminal doesn't stretch it apart

    fn draw(&mut self, frame: &mut Frame) {
        let area = middle(frame.area(), 104);
        let roomy = area.height >= 24;
        let [_, header, _, tabs, _, body, _, footer, _] = Layout::vertical([
            Constraint::Length(roomy as u16),
            Constraint::Length(1),
            Constraint::Length(roomy as u16),
            Constraint::Length(2),
            Constraint::Length(roomy as u16),
            Constraint::Min(3),
            Constraint::Length(roomy as u16),
            Constraint::Length(1),
            Constraint::Length(roomy as u16),
        ])
        .areas(area);
        self.draw_header(frame, header);
        self.draw_tabs(frame, tabs);
        match self.tab {
            _ if self.asking => draw_question(frame, body),
            Tab::Now => self.draw_now(frame, body),
            Tab::Voices => self.draw_voices(frame, body),
            Tab::Settings => self.draw_settings(frame, body),
            Tab::Recent => self.draw_recent(frame, body),
        }
        self.draw_footer(frame, footer);
    }

    fn draw_header(&self, frame: &mut Frame, area: Rect) {
        let left = Line::from(vec![
            "▂".fg(BLUE),
            "▅".fg(blend(BLUE, PURPLE, 0.3)),
            "█".fg(blend(BLUE, PURPLE, 0.6)),
            "▄".fg(PURPLE),
            "  Audio Cursor".fg(TEXT).bold(),
        ]);
        let (mark, word, colour) = match self.status.state.as_str() {
            "playing" => ("●", "reading", GREEN),
            "loading" => ("◌", "fetching", YELLOW),
            "paused" => ("●", "paused", YELLOW),
            "stopped" => ("●", "not running", RED),
            _ if self.config.mode == Mode::Auto => ("●", "automatic", CYAN),
            _ => ("●", "ready", DIM),
        };
        let right = Line::from(vec![format!("{mark} ").fg(colour), word.fg(SOFT)]);
        if left.width() + right.width() < area.width as usize {
            frame.render_widget(Paragraph::new(right).alignment(Alignment::Right), area);
        }
        frame.render_widget(left, area);
    }

    /// The pages, over a line that is lit under the open one.
    fn draw_tabs(&self, frame: &mut Frame, area: Rect) {
        let (mut names, mut rule) = (Vec::new(), Vec::new());
        let mut used = 0;
        for (tab, name) in TABS {
            let open = tab == self.tab;
            let label = format!("  {name}  ");
            used += label.width();
            rule.push(if open { "━".repeat(label.width()).fg(BLUE) } else { "─".repeat(label.width()).fg(LINE) });
            names.push(if open { label.fg(TEXT).bold() } else { label.fg(DIM) });
        }
        rule.push("─".repeat((area.width as usize).saturating_sub(used)).fg(LINE));
        frame.render_widget(Paragraph::new(vec![Line::from(names), Line::from(rule)]), area);
    }

    fn draw_footer(&mut self, frame: &mut Frame, area: Rect) {
        if self.notice.as_ref().is_some_and(|(_, _, at)| at.elapsed() > NOTICE_TIME) {
            self.notice = None;
        }
        if let Some((message, bad, _)) = &self.notice {
            let (mark, colour) = if *bad { ("✗ ", RED) } else { ("✓ ", GREEN) };
            let line = Line::from(vec![mark.fg(colour), message.as_str().fg(TEXT)]);
            frame.render_widget(Paragraph::new(line).alignment(Alignment::Center), area);
            return;
        }
        if let Some((done, total)) = self.status.export {
            let mut spans = vec!["Saving MP3  ".fg(SOFT)];
            spans.extend(meter(done as f32 / total.max(1) as f32, 30, PURPLE));
            spans.push(format!("  {done}/{total}").fg(DIM));
            frame.render_widget(Paragraph::new(Line::from(spans)).alignment(Alignment::Center), area);
            return;
        }
        let keys: &[(&str, &str)] = match self.tab {
            _ if self.asking => &[("y", "yes"), ("n", "not now")],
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
        let mut spans = Vec::new();
        for (i, (key, what)) in keys.iter().enumerate() {
            if i > 0 {
                spans.push("   ".into());
            }
            spans.push(key.fg(BLUE));
            spans.push(format!(" {what}").fg(DIM));
        }
        frame.render_widget(Paragraph::new(Line::from(spans)).alignment(Alignment::Center), area);
    }

    fn draw_now(&mut self, frame: &mut Frame, area: Rect) {
        let player = if area.height >= 15 { 8 } else { 3 };
        let [page, _, player] = Layout::vertical([
            Constraint::Min(1),
            Constraint::Length((area.height >= 15) as u16),
            Constraint::Length(player.min(area.height.saturating_sub(1))),
        ])
        .areas(area);
        if self.text.is_empty() {
            self.draw_welcome(frame, page);
        } else {
            self.draw_text(frame, middle(page, 80));
        }
        self.draw_player(frame, player);
    }

    fn draw_welcome(&self, frame: &mut Frame, area: Rect) {
        const LOGO: [u8; 15] = [1, 2, 4, 3, 6, 8, 5, 9, 5, 8, 6, 3, 4, 2, 1];
        let mut lines = Vec::new();
        if area.height >= 13 {
            for row in 0..3 {
                lines.push(Line::from_iter(LOGO.iter().enumerate().flat_map(|(i, &size)| {
                    // Three rows of four dots, grown from the middle
                    let dots: u32 = (0..4)
                        .filter(|dot| ((row * 4 + dot) as f32 - 5.5).abs() < size as f32 * 0.68)
                        .map(|dot| [0x1 | 0x8, 0x2 | 0x10, 0x4 | 0x20, 0x40 | 0x80][dot])
                        .sum();
                    let colour = blend(BLUE, PURPLE, i as f32 / 14.0);
                    [char::from_u32(0x2800 + dots).unwrap_or(' ').to_string().fg(colour), " ".into()]
                })));
            }
            lines.push(Line::default());
        }
        lines.push(Line::from("Select text in any app".fg(TEXT).bold()));
        lines.push(if self.config.mode == Mode::Auto {
            Line::from("and it is read to you, by itself".fg(SOFT))
        } else {
            Line::from("then press a key to hear it".fg(SOFT))
        });
        lines.push(Line::default());
        let hotkeys = &self.config.hotkeys;
        let widest = [&hotkeys.read, &hotkeys.pause, &hotkeys.export].map(|k| k.width() + 2).into_iter().max().unwrap_or(0);
        for (keys, what) in
            [(&hotkeys.read, "read, or stop"), (&hotkeys.pause, "pause"), (&hotkeys.export, "save as MP3")]
        {
            if keys.is_empty() {
                continue;
            }
            let cap = format!(" {keys} ");
            lines.push(Line::from(vec![
                " ".repeat(widest - cap.width()).into(),
                cap.fg(TEXT).bg(PANEL).bold(),
                format!("  {what:<13}").fg(SOFT),
            ]));
        }
        if !self.status.hotkeys.is_empty() {
            lines.push(Line::default());
            lines.push(self.status.hotkeys.as_str().fg(YELLOW).into());
        }
        let top = area.height.saturating_sub(lines.len() as u16) / 2;
        let area = Rect { y: area.y + top, height: area.height - top, ..area };
        frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
    }

    /// The text like the words of a song: the sentence being read is lit, and what
    /// is far from it fades.
    fn draw_text(&mut self, frame: &mut Frame, area: Rect) {
        if self.wrapped != (self.status.text_id, area.width) {
            self.lines = wrap(&self.text, area.width as usize);
            self.sentences = crate::chunk::sentence_starts(&self.text);
            self.wrapped = (self.status.text_id, area.width);
        }
        let idle = matches!(self.status.state.as_str(), "idle" | "stopped");
        let word = self.status.word.0..self.status.word.1;
        let next = self.sentences.partition_point(|&s| s <= word.start);
        let sentence = self.sentences[next.saturating_sub(1)]
            ..self.sentences.get(next).copied().unwrap_or(self.text.len());
        let last = self.lines.len().saturating_sub(1);
        let current = self.lines.partition_point(|l| l.end <= word.start).min(last);
        // Keep the word in the middle, once there is something above to scroll away.
        let height = area.height as usize;
        let top = if idle { 0 } else { current.saturating_sub(height / 2).min(self.lines.len().saturating_sub(height)) };
        // A short text sits in the middle.
        let space = height.saturating_sub(self.lines.len()) / 2;
        let area = Rect { y: area.y + space as u16, height: area.height - space as u16, ..area };
        let lines: Vec<Line> = self.lines[top..]
            .iter()
            .enumerate()
            .take(height)
            .map(|(i, line)| {
                if idle {
                    return Line::from(self.text[line.clone()].fg(SOFT));
                }
                let distance = (top + i).abs_diff(current) as f32 / (height as f32 / 2.0).max(4.0);
                let far = blend(SOFT, LINE, (0.25 + distance * 0.75).min(1.0));
                let at = |x: usize| x.clamp(line.start, line.end);
                let cuts = [line.start, at(sentence.start), at(word.start), at(word.end), at(sentence.end), line.end];
                let styles = [
                    Style::new().fg(far),
                    Style::new().fg(TEXT),
                    Style::new().fg(INK).bg(CYAN).add_modifier(Modifier::BOLD),
                    Style::new().fg(TEXT),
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
    }

    fn draw_player(&self, frame: &mut Frame, area: Rect) {
        let block = panel("");
        let inside = block.inner(area);
        frame.render_widget(block, area);
        let [wave, _, progress, _, about] = if inside.height >= 6 {
            Layout::vertical([3, 0, 1, 1, 1].map(Constraint::Length)).areas(inside)
        } else {
            Layout::vertical([0, 0, 1, 0, 0].map(Constraint::Length)).areas(inside)
        };
        self.draw_wave(frame, wave);

        let idle = matches!(self.status.state.as_str(), "idle" | "stopped");
        let length = self.status.length;
        let done = if idle || length == 0 { 0.0 } else { self.status.word.1 as f32 / length as f32 };
        // Some fifteen characters are said in a second.
        let left = (length as f32 * (1.0 - done) / (15.0 * self.config.speed)).round() as usize;
        let right = match (idle, left) {
            (true, _) => String::new(),
            (_, 0..60) => format!("  about {left} s left"),
            _ => format!("  about {} min left", left.div_ceil(60)),
        };
        let mark = match self.status.state.as_str() {
            "playing" | "loading" => "▶  ".fg(GREEN),
            "paused" => "‖  ".fg(YELLOW),
            _ => "■  ".fg(DIM),
        };
        let mut spans = vec![mark];
        let width = (progress.width as usize).saturating_sub(3 + right.width());
        spans.extend(meter(done, width, BLUE));
        spans.push(right.fg(DIM));
        frame.render_widget(Line::from(spans), progress);

        let mut voice = match voices::find(&self.config.voice) {
            Some(v) => vec![v.name.as_str().fg(TEXT).bold(), format!("  {}, {}", v.language, v.country).fg(DIM)],
            None => vec![self.config.voice.as_str().fg(TEXT)],
        };
        let speed = Line::from(vec!["speed ".fg(DIM), format!("{:.2}×", self.config.speed).fg(TEXT).bold()]);
        voice.insert(0, "♪  ".fg(PURPLE));
        frame.render_widget(Line::from(voice), about);
        frame.render_widget(Paragraph::new(speed).alignment(Alignment::Right), about);
    }

    /// The voice as it moves, the latest on the right, mirrored about the middle.
    fn draw_wave(&self, frame: &mut Frame, area: Rect) {
        if area.height < 3 {
            return;
        }
        let playing = self.status.state == "playing";
        let levels = &self.status.levels;
        let count = area.width as usize;
        let sizes: Vec<f32> = (0..count)
            .map(|i| match (i + levels.len()).checked_sub(count) {
                Some(at) if playing => 0.6 + (levels[at] * 1.7).min(1.0) * 5.4,
                _ => 0.6,
            })
            .collect();
        let rows: Vec<Line> = (0..3)
            .map(|row| {
                Line::from_iter(sizes.iter().enumerate().map(|(i, size)| {
                    let dots: u32 = (0..4)
                        .filter(|dot| ((row * 4 + dot) as f32 - 5.5).abs() < *size)
                        .map(|dot| [0x1, 0x2, 0x4, 0x40][dot])
                        .sum();
                    let colour = if playing { blend(BLUE, PURPLE, i as f32 / count as f32) } else { LINE };
                    Span::styled(char::from_u32(0x2800 + dots).unwrap_or(' ').to_string(), Style::new().fg(colour))
                }))
            })
            .collect();
        frame.render_widget(Paragraph::new(rows), area);
    }

    fn draw_voices(&mut self, frame: &mut Frame, area: Rect) {
        let [search, _, rest] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1)]).areas(area);
        let mut typed = vec!["  ⌕  ".fg(BLUE)];
        if self.query.is_empty() {
            typed.extend(["▏".fg(BLUE), "Search a name, language, country, male or female".fg(DIM)]);
        } else {
            typed.extend([self.query.as_str().fg(TEXT), "▏".fg(BLUE)]);
        }
        frame.render_widget(Paragraph::new(Line::from(typed)).style(Style::new().bg(PANEL)), search);
        let count = format!("{} voices  ", self.found.len());
        if search.width > 80 {
            frame.render_widget(Paragraph::new(count.fg(DIM)).alignment(Alignment::Right), search);
        }

        if self.found.is_empty() {
            let nothing = vec![Line::default(), "No voice like that".fg(TEXT).into(), "Esc clears the search".fg(DIM).into()];
            return frame.render_widget(Paragraph::new(nothing).alignment(Alignment::Center), rest);
        }
        let details = if rest.width >= 84 { 34 } else { 0 };
        let [list, _, card] = Layout::horizontal([
            Constraint::Min(1),
            Constraint::Length(if details > 0 { 2 } else { 0 }),
            Constraint::Length(details),
        ])
        .areas(rest);
        let items: Vec<ListItem> = self
            .found
            .iter()
            .map(|v| {
                let used = v.id == self.config.voice;
                ListItem::new(Line::from(vec![
                    if used { "● ".fg(GREEN) } else { "  ".into() },
                    fit(&v.name, 20).fg(if used { GREEN } else { TEXT }),
                    fit(&v.language, 16).fg(SOFT),
                    v.country.as_str().fg(DIM),
                ]))
            })
            .collect();
        frame.render_stateful_widget(chooser(items), list, &mut self.voices);

        let chosen = self.voices.selected().and_then(|i| self.found.get(i));
        if let (Some(v), true) = (chosen, details > 0) {
            let used = v.id == self.config.voice;
            let row = |name: &'static str, value: &'static str| Line::from(vec![fit(name, 10).fg(DIM), value.fg(SOFT)]);
            let key = |key: &'static str, what: &'static str| Line::from(vec![fit(key, 10).fg(BLUE), what.fg(SOFT)]);
            let lines = vec![
                v.name.as_str().fg(TEXT).bold().into(),
                if used { "● reading for you".fg(GREEN).into() } else { Line::default() },
                Line::default(),
                row("Language", &v.language),
                row("Country", &v.country),
                row("Gender", &v.gender),
                Line::default(),
                key("→", "listen"),
                key("enter", if used { "in use" } else { "use this voice" }),
            ];
            let card = Rect { height: card.height.min(13), ..card };
            frame.render_widget(Paragraph::new(lines).block(panel("").padding(Padding::uniform(1))), card);
        }
    }

    fn draw_settings(&mut self, frame: &mut Frame, area: Rect) {
        let selected = self.settings.selected().unwrap_or(0);
        let [list, help] = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(area);
        let list = middle(list, 84);
        let spaced = list.height as usize >= SETTINGS.len() + 9;
        let mut rows: Vec<Line> = Vec::new();
        let mut at = 0;
        for (i, setting) in SETTINGS.iter().enumerate() {
            if i == 0 || SETTINGS[i - 1].group != setting.group {
                if i > 0 && spaced {
                    rows.push(Line::default());
                }
                rows.push(Line::from(setting.group.fg(PURPLE).bold()));
            }
            let chosen = i == selected;
            if chosen {
                at = rows.len();
            }
            let mut spans = vec![if chosen { "▌ ".fg(BLUE) } else { "  ".into() }];
            spans.push(fit(setting.label, 26).fg(if chosen { TEXT } else { SOFT }));
            let value = (setting.show)(&self.config);
            match value.as_str() {
                "on" => spans.extend(["━━".fg(GREEN), "●".fg(GREEN), " on".fg(TEXT)]),
                "off" => spans.extend(["●".fg(DIM), "━━".fg(LINE), " off".fg(DIM)]),
                "" => spans.push("none".fg(DIM)),
                _ => {
                    if let Some(share) = setting.share {
                        spans.extend(meter(share(&self.config), 20, BLUE));
                        spans.push("  ".into());
                    }
                    let room = (list.width as usize).saturating_sub(29);
                    spans.push(fit(&value, room.min(value.width() + 1)).fg(if chosen { CYAN } else { TEXT }));
                }
            }
            let mut line = Line::from(spans);
            if chosen {
                line.push_span(" ".repeat((list.width as usize).saturating_sub(line.width())));
                line = line.style(Style::new().bg(PANEL));
            }
            rows.push(line);
        }
        let height = list.height as usize;
        let top = at.saturating_sub(height / 2).min(rows.len().saturating_sub(height));
        frame.render_widget(Paragraph::new(rows.split_off(top)), list);
        let about = SETTINGS[selected].help.fg(DIM).italic();
        frame.render_widget(Paragraph::new(about).alignment(Alignment::Center), help);

        if let Some(typed) = &self.typing {
            let window = window(area, 70, 5);
            // Show the end, where the typing happens.
            let room = (window.width as usize).saturating_sub(6);
            let mut from = 0;
            while typed[from..].width() > room {
                from += typed[from..].chars().next().map_or(1, char::len_utf8);
            }
            let line = Line::from(vec![typed[from..].fg(TEXT), "▏".fg(BLUE)]);
            frame.render_widget(Clear, window);
            let block =
                panel(SETTINGS[selected].label).border_style(Style::new().fg(BLUE)).padding(Padding::uniform(1));
            frame.render_widget(Paragraph::new(line).block(block), window);
        }
    }

    fn draw_recent(&mut self, frame: &mut Frame, area: Rect) {
        if self.status.recent.is_empty() {
            let lines = vec![
                "Nothing yet".fg(TEXT).bold().into(),
                "What you listen to is listed here, until Audio Cursor quits.".fg(DIM).into(),
            ];
            let area = window(area, area.width, 2);
            return frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
        }
        let width = (area.width as usize).saturating_sub(8);
        let items: Vec<ListItem> = self
            .status
            .recent
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let line = Line::from(vec![format!("{:>2}  ", i + 1).fg(DIM), fit(text, width).fg(TEXT)]);
                ListItem::new(vec![line, Line::default()])
            })
            .collect();
        let last = items.len() - 1;
        if self.recent.selected().is_none_or(|i| i > last) {
            self.recent.select(Some(last));
        }
        frame.render_stateful_widget(chooser(items), area, &mut self.recent);
    }
}

/// The middle of `area`, at most `width` wide, with a little air at the sides.
fn middle(area: Rect, width: u16) -> Rect {
    let air = if area.width > 60 { 2 } else { 0 };
    let width = width.min(area.width - 2 * air);
    Rect { x: area.x + (area.width - width) / 2, width, ..area }
}

/// A window of this size, or what fits, in the middle of `area`.
fn window(area: Rect, width: u16, height: u16) -> Rect {
    let (width, height) = (width.min(area.width), height.min(area.height));
    Rect { x: area.x + (area.width - width) / 2, y: area.y + (area.height - height) / 2, width, height }
}

/// A line filled up to a knob.
fn meter(share: f32, width: usize, colour: Color) -> [Span<'static>; 3] {
    let track = width.saturating_sub(1);
    let filled = ((track as f32 * share.clamp(0.0, 1.0)).round() as usize).min(track);
    ["━".repeat(filled).fg(colour), if width > 0 { "●".fg(colour) } else { "".into() }, "─".repeat(track - filled).fg(LINE)]
}

fn draw_question(frame: &mut Frame, area: Rect) {
    let window = window(area, 58, 8);
    let lines = vec![
        Line::from("Start Audio Cursor when you log in?".fg(TEXT).bold()),
        Line::from("Then the hotkeys always work.".fg(SOFT)),
        Line::default(),
        Line::from(vec![
            " y ".fg(INK).bg(GREEN).bold(),
            " yes      ".fg(SOFT),
            " n ".fg(TEXT).bg(PANEL).bold(),
            " not now".fg(SOFT),
        ]),
    ];
    let block = panel("Welcome").border_style(Style::new().fg(BLUE)).padding(Padding::uniform(1));
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center).block(block), window);
}

fn panel(title: &str) -> Block<'static> {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(LINE))
        .padding(Padding::horizontal(2));
    if title.is_empty() { block } else { block.title(format!(" {title} ").fg(SOFT)) }
}

fn chooser(items: Vec<ListItem>) -> List {
    List::new(items)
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
        app.asking = true;
        for (width, height) in [(100, 30), (12, 6), (2, 2)] {
            screen(&mut app, width, height);
        }
        app.asking = false;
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
