//! The terminal UI: what is being read, the voices, the library, the settings, and
//! a cassette deck under all of them. It only shows and asks; the background process
//! does the work and stays when this closes.

mod deck;
mod look;
mod pages;
mod settings;

use crate::config::{Config, Mode};
use crate::ipc::{Client, Reply, Request, Status};
use crate::library::{self, Saved};
use crate::voices::{self, VoiceInfo};
use anyhow::Result;
use look::Look;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEvent,
    KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;
use ratatui::DefaultTerminal;
use settings::{Change, SETTINGS};
use std::ops::Range;
use std::time::{Duration, Instant};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const NOTICE_TIME: Duration = Duration::from_secs(5);
/// A saved MP3 stays in view longer.
const SAVED_TIME: Duration = Duration::from_secs(12);
const PREVIEW: &str = "Hello! This is how I sound when I read to you.";
const LONGEST: usize = 2_000_000;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Now,
    Voices,
    Library,
    Settings,
}

const TABS: [(Tab, &str); 4] =
    [(Tab::Now, "NOW"), (Tab::Voices, "VOICES"), (Tab::Library, "LIBRARY"), (Tab::Settings, "SETTINGS")];

/// What a click on some part of the screen does.
#[derive(Clone, Copy)]
enum Hit {
    Tab(Tab),
    Key(KeyCode),
    Row(usize),
    Language(usize),
    /// The languages or the voices, whichever this is
    Pane(bool),
    Seek,
    Volume,
    Speed,
    /// The text, whose first line shown is this one
    Text(usize),
}

/// Where typed letters go.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Setting,
    Search,
    NewText,
}

/// A row of the list of languages
#[derive(Clone, Copy, PartialEq)]
enum Shelf {
    Favourites,
    Everything,
    Language(&'static str),
}

enum Asking {
    StartAtLogin,
    ClearLibrary,
    Help,
}

struct App {
    client: Option<Client>,
    config: Config,
    look: Look,
    status: Status,
    text: String,
    /// How long the text takes at the voice's own speed
    seconds: f32,
    lines: Vec<Range<usize>>,
    sentences: Vec<usize>,
    /// What `lines` was made for: the text and the width.
    wrapped: (u64, u16),
    tab: Tab,
    query: String,
    gender: &'static str,
    found: Vec<&'static VoiceInfo>,
    /// What the voices can be narrowed to, and how many each has
    shelves: Vec<(Shelf, usize)>,
    shelf: Shelf,
    /// The arrows move in the languages, not in the voices.
    in_languages: bool,
    languages_top: usize,
    /// What is chosen on each page, and the first line in view
    at: [usize; 4],
    top: [usize; 4],
    /// The text was scrolled by hand to this line, and when.
    scrolled: Option<(usize, Instant)>,
    /// The first line of the text shown, and how many fit
    text_top: usize,
    text_height: usize,
    /// The library shows the MP3s, not the texts.
    mp3s: bool,
    saved: Vec<Saved>,
    asking: Option<Asking>,
    typing: Option<(Field, String)>,
    notice: Option<(String, bool, Instant)>,
    /// When the last MP3 was saved, and its name
    done: Option<(String, Instant)>,
    /// The volume to go back to
    loud: f32,
    /// How far the reels have turned, and when that was
    turn: f32,
    turned: Instant,
    hits: Vec<(Rect, Hit)>,
    #[cfg(target_os = "linux")]
    clipboard: Option<arboard::Clipboard>,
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
    app.asking = first_time.then_some(Asking::StartAtLogin);
    app.refresh();
    (app.notice, app.done) = (None, None); // from before
    let mut terminal = ratatui::init();
    let _ = execute!(std::io::stdout(), EnableMouseCapture, EnableBracketedPaste);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let _ = execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
        hook(panic);
    }));
    let result = app.run(&mut terminal);
    let _ = execute!(std::io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    result
}

impl App {
    fn new(config: Config) -> Self {
        let mut app = Self {
            client: None,
            look: Look::of(config.screen),
            loud: if config.volume > 0.0 { config.volume } else { 1.0 },
            config,
            status: Status::default(),
            text: String::new(),
            seconds: 0.0,
            lines: Vec::new(),
            sentences: vec![0],
            wrapped: (0, 0),
            tab: Tab::Now,
            query: String::new(),
            gender: "",
            found: Vec::new(),
            shelves: Vec::new(),
            shelf: Shelf::Everything,
            in_languages: false,
            languages_top: 0,
            at: [0; 4],
            top: [0; 4],
            scrolled: None,
            text_top: 0,
            text_height: 0,
            mp3s: false,
            saved: Vec::new(),
            asking: None,
            typing: None,
            notice: None,
            done: None,
            turn: 0.0,
            turned: Instant::now(),
            hits: Vec::new(),
            #[cfg(target_os = "linux")]
            clipboard: None,
            quit: false,
        };
        app.shelf = app.own_language();
        app.list_voices();
        app
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.quit {
            terminal.draw(|frame| self.draw(frame))?;
            let still = self.is_idle() && self.status.export.is_none();
            if event::poll(Duration::from_millis(if still { 200 } else { 50 }))? {
                // Take all that is waiting, so held keys don't fall behind.
                loop {
                    match event::read()? {
                        Event::Key(key) if key.kind != KeyEventKind::Release => self.key(key),
                        Event::Mouse(mouse) => self.mouse(mouse),
                        Event::Paste(text) => self.paste(&text),
                        _ => {}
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

    fn is_idle(&self) -> bool {
        !matches!(self.status.state.as_str(), "playing" | "loading" | "paused")
    }

    /// The light on the deck
    fn lamp(&self) -> (&'static str, &'static str, Color) {
        let look = self.look;
        match self.status.state.as_str() {
            "playing" => ("●", "PLAY", look.good),
            "loading" => ("○", "WAIT", look.warn),
            "paused" => ("●", "PAUSE", look.warn),
            "stopped" => ("●", "NOT RUNNING", look.bad),
            _ if self.config.mode == Mode::Auto => ("●", "AUTO", look.second),
            _ => ("○", "READY", look.dim),
        }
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
        let Some(Reply { status: Some(mut status), .. }) = self.ask(Request::Status { text_id: known, unseen: false }) else { return };
        if let Some(text) = status.text.take() {
            self.seconds = library::seconds(&text, 1.0);
            self.text = text;
            self.wrapped = (0, 0);
            self.scrolled = None;
        }
        if status.exported != self.status.exported && !status.export_name.is_empty() && status.export_problem.is_empty() {
            self.done = Some((status.export_name.clone(), Instant::now()));
            self.list_saved();
        } else if status.notice_id != self.status.notice_id {
            self.say(status.notice.clone(), true);
        }
        if status.export.is_some() {
            self.done = None;
        }
        if status.state == "playing" {
            self.turn -= self.turned.elapsed().as_secs_f32().min(0.3) * 2.2 * self.config.speed;
        }
        self.turned = Instant::now();
        self.status = status;
    }

    fn set(&mut self, key: &str, value: &str) {
        // From the file, which may have been changed elsewhere since.
        let changed = Config::load().and_then(|c| c.set(key, value)).and_then(|c| c.save().map(|()| c));
        match changed {
            Ok(config) => {
                self.look = Look::of(config.screen);
                if config.volume > 0.0 {
                    self.loud = config.volume;
                }
                self.config = config;
                self.ask(Request::Reload);
            }
            Err(e) => self.say(format!("{e:#}"), true),
        }
    }

    fn speed(&mut self, by: f32) {
        self.set("speed", &(self.config.speed + by).to_string());
    }

    fn volume(&mut self, by: f32) {
        self.set("volume", &(self.config.volume + by).to_string());
    }

    /// Go to this share of the text.
    fn seek(&mut self, share: f32) {
        if !self.text.is_empty() {
            let at = (self.text.len() as f32 * share.clamp(0.0, 1.0)) as usize;
            self.ask(Request::Seek { at: at.min(self.text.len() - 1) });
        }
    }

    fn done_share(&self) -> f32 {
        if self.is_idle() { 0.0 } else { self.status.word.0 as f32 / self.text.len().max(1) as f32 }
    }

    fn export(&mut self, index: usize) {
        if self.status.recent.is_empty() {
            return self.say("There is no text to save yet", true);
        }
        if self.ask(Request::ExportRecent { index }).is_some() {
            self.done = None;
            self.status.export = Some((0, 0)); // seen at once
        }
    }

    fn copy(&mut self) {
        if self.text.is_empty() {
            return;
        }
        match self.to_clipboard() {
            Ok(()) => self.say("Copied", false),
            Err(e) => self.say(format!("It could not be copied: {e:#}"), true),
        }
    }

    #[cfg(target_os = "linux")]
    fn to_clipboard(&mut self) -> Result<()> {
        // Kept, as the program that copied something is the one that hands it out.
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new()?);
        }
        Ok(self.clipboard.as_mut().unwrap().set_text(self.text.clone())?)
    }

    #[cfg(windows)]
    fn to_clipboard(&mut self) -> Result<()> {
        use std::io::Write;
        let mut clip = std::process::Command::new("clip").stdin(std::process::Stdio::piped()).spawn()?;
        let bytes: Vec<u8> = "\u{feff}".encode_utf16().chain(self.text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        clip.stdin.take().unwrap().write_all(&bytes)?;
        clip.wait()?;
        Ok(())
    }

    fn list_saved(&mut self) {
        match library::saved() {
            Ok(saved) => self.saved = saved,
            Err(e) => self.say(format!("{e:#}"), true),
        }
    }

    fn go(&mut self, tab: Tab) {
        self.tab = tab;
        self.typing = None;
        if tab == Tab::Library {
            self.list_saved();
        }
    }

    /// How many rows the open page has to choose from.
    fn rows(&self) -> usize {
        match self.tab {
            Tab::Now => 0,
            Tab::Voices => self.found.len(),
            Tab::Library if self.mp3s => self.saved.len(),
            Tab::Library => self.status.recent.len(),
            Tab::Settings => SETTINGS.len(),
        }
    }

    fn chosen(&self) -> usize {
        self.at[self.tab as usize]
    }

    // Voices

    fn own_language(&self) -> Shelf {
        voices::find(&self.config.voice).map_or(Shelf::Everything, |v| Shelf::Language(&v.language))
    }

    /// The voices of the chosen language, or what fits the search, and how many each language has.
    fn list_voices(&mut self) {
        let fits: Vec<&'static VoiceInfo> = voices::search(&self.query)
            .into_iter()
            .filter(|v| self.gender.is_empty() || v.gender == self.gender)
            .collect();
        let favorites: Vec<_> = self.config.favorites.iter().filter_map(|id| fits.iter().find(|v| v.id == *id).copied()).collect();
        let mut languages: Vec<&'static str> = fits.iter().map(|v| v.language.as_str()).collect();
        languages.sort();
        languages.dedup();
        // Your own before the others: the voice's, and the system's
        let system = std::env::var("LANG").unwrap_or_default();
        let system = system.split(['_', '.']).next().unwrap_or_default();
        let own = self.own_language();
        languages.sort_by_key(|language| {
            let systems = voices::all().iter().find(|v| v.language == *language).is_some_and(|v| v.id.split('-').next() == Some(system));
            (Shelf::Language(language) != own, !systems)
        });
        self.shelves = vec![(Shelf::Favourites, favorites.len()), (Shelf::Everything, fits.len())];
        self.shelves.extend(languages.into_iter().map(|l| (Shelf::Language(l), fits.iter().filter(|v| v.language == l).count())));
        if !self.shelves.iter().any(|(shelf, _)| *shelf == self.shelf) {
            self.shelf = Shelf::Everything;
        }
        let country = voices::find(&self.config.voice).map_or("", |v| v.country.as_str());
        self.found = match self.shelf {
            Shelf::Favourites => favorites,
            Shelf::Everything => fits,
            Shelf::Language(language) => fits.into_iter().filter(|v| v.language == language).collect(),
        };
        match self.shelf {
            Shelf::Favourites => {}
            Shelf::Everything => self.found.sort_by_key(|v| (&v.language, &v.country)),
            Shelf::Language(_) => self.found.sort_by_key(|v| (v.country != country, &v.country)),
        }
        self.at[Tab::Voices as usize] = self.found.iter().position(|v| v.id == self.config.voice).unwrap_or(0);
    }

    fn take_shelf(&mut self, row: usize) {
        if let Some((shelf, _)) = self.shelves.get(row) {
            self.shelf = *shelf;
            self.list_voices();
        }
    }

    fn star(&mut self) {
        let Some(voice) = self.found.get(self.chosen()).copied() else { return };
        let mut favorites = self.config.favorites.clone();
        match favorites.iter().position(|id| *id == voice.id) {
            Some(at) => drop(favorites.remove(at)),
            None => favorites.push(voice.id.clone()),
        }
        self.set("favorites", &favorites.join(","));
        let was = self.chosen();
        self.list_voices();
        let place = self.found.iter().position(|v| v.id == voice.id);
        self.at[Tab::Voices as usize] = place.unwrap_or(was.min(self.found.len().saturating_sub(1)));
    }

    /// Scroll the text by hand. It goes back to the word being read after a while.
    fn scroll(&mut self, by: isize) {
        let last = self.lines.len().saturating_sub(self.text_height);
        self.scrolled = Some((self.text_top.saturating_add_signed(by).min(last), Instant::now()));
    }

    // Keys

    fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.asking.is_some() {
            return self.key_asking(key.code);
        }
        if self.typing.is_some() {
            return self.key_typing(key);
        }
        if self.key_page(key.code) {
            return;
        }
        let at = TABS.iter().position(|(tab, _)| *tab == self.tab).unwrap();
        match key.code {
            KeyCode::Tab => self.go(TABS[(at + 1) % TABS.len()].0),
            KeyCode::BackTab => self.go(TABS[(at + TABS.len() - 1) % TABS.len()].0),
            KeyCode::Char(c @ '1'..='4') => self.go(TABS[c as usize - '1' as usize].0),
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.asking = Some(Asking::Help),
            KeyCode::Char('n') => {
                self.go(Tab::Now);
                self.typing = Some((Field::NewText, String::new()));
            }
            KeyCode::Char('/') => {
                self.go(Tab::Voices);
                self.in_languages = false;
                self.typing = Some((Field::Search, self.query.clone()));
            }
            KeyCode::Char(' ') if self.status.state == "stopped" => {
                if let Err(e) = Client::connect_or_start().map(|client| self.client = Some(client)) {
                    self.say(format!("{e:#}"), true);
                }
            }
            KeyCode::Char(' ') => drop(self.ask(Request::Toggle)),
            KeyCode::Char('s') => drop(self.ask(Request::Stop)),
            KeyCode::Char('[') => drop(self.ask(Request::Previous)),
            KeyCode::Char(']') => drop(self.ask(Request::Next)),
            KeyCode::Char('+' | '=') => self.speed(0.05),
            KeyCode::Char('-') => self.speed(-0.05),
            KeyCode::Char('.') => self.volume(0.05),
            KeyCode::Char(',') => self.volume(-0.05),
            KeyCode::Char('>') => self.seek(self.done_share() + 0.1),
            KeyCode::Char('<') => self.seek(self.done_share() - 0.1),
            KeyCode::Char('m') => {
                let volume = if self.config.volume > 0.0 { 0.0 } else { self.loud };
                self.set("volume", &volume.to_string());
            }
            KeyCode::Char('e') => self.export(0),
            KeyCode::Char('c') => self.copy(),
            KeyCode::Char('o') => self.attempt(library::open_folder()),
            KeyCode::Char('p') if self.done.is_some() => {
                let name = self.done.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
                self.attempt(library::play(&name));
            }
            KeyCode::Char('w') => self.attempt(crate::ipc::open_app()),
            _ => {}
        }
    }

    fn attempt(&mut self, outcome: Result<()>) {
        if let Err(e) = outcome {
            self.say(format!("{e:#}"), true);
        }
    }

    /// The keys that only the open page has. False if this isn't one.
    fn key_page(&mut self, code: KeyCode) -> bool {
        if self.tab != Tab::Now && self.move_row(code) {
            return true;
        }
        let at = self.chosen();
        match (self.tab, code) {
            (Tab::Now, KeyCode::Right) => drop(self.ask(Request::Next)),
            (Tab::Now, KeyCode::Left) => drop(self.ask(Request::Previous)),
            (Tab::Now, KeyCode::Up) => self.scroll(-1),
            (Tab::Now, KeyCode::Down) => self.scroll(1),
            (Tab::Now, KeyCode::PageUp) => self.scroll(2 - self.text_height.max(3) as isize),
            (Tab::Now, KeyCode::PageDown) => self.scroll(self.text_height.max(3) as isize - 2),
            (Tab::Now, KeyCode::Home) => self.scroll(isize::MIN),
            (Tab::Now, KeyCode::End) => self.scroll(isize::MAX),
            // Back to the word being read
            (Tab::Now, KeyCode::Enter) => self.scrolled = None,

            (Tab::Voices, KeyCode::Enter | KeyCode::Right) if self.in_languages => self.in_languages = false,
            (Tab::Voices, KeyCode::Left | KeyCode::Char('l')) => self.in_languages = true,
            (Tab::Voices, KeyCode::Right) => {}
            (Tab::Voices, KeyCode::Enter) => {
                if let Some(voice) = self.found.get(at).copied() {
                    self.set("voice", &voice.id);
                    self.say(format!("{} reads from now on", voice.name), false);
                }
            }
            (Tab::Voices, KeyCode::Char('h')) => {
                if let Some(voice) = self.found.get(at) {
                    self.ask(Request::Read { text: PREVIEW.into(), voice: Some(voice.id.clone()) });
                }
            }
            (Tab::Voices, KeyCode::Char('f')) => self.star(),
            (Tab::Voices, KeyCode::Char('g')) => {
                self.gender = match self.gender { "" => "Female", "Female" => "Male", _ => "" };
                self.list_voices();
            }
            (Tab::Voices, KeyCode::Esc) if !(self.query.is_empty() && self.gender.is_empty()) => {
                self.query.clear();
                self.gender = "";
                self.shelf = self.own_language();
                self.list_voices();
            }

            (Tab::Library, KeyCode::Left | KeyCode::Right) => {
                self.mp3s = !self.mp3s;
                self.at[Tab::Library as usize] = 0;
            }
            (Tab::Library, KeyCode::Enter) if self.mp3s => {
                if let Some(file) = self.saved.get(at) {
                    self.attempt(library::play(&file.name));
                }
            }
            (Tab::Library, KeyCode::Enter) if at < self.status.recent.len() => {
                if self.ask(Request::ReadRecent { index: at }).is_some() {
                    self.at[Tab::Library as usize] = 0; // where it has just gone
                    self.go(Tab::Now);
                }
            }
            (Tab::Library, KeyCode::Char('e')) if !self.mp3s => self.export(at),
            (Tab::Library, KeyCode::Char('d') | KeyCode::Delete) if !self.mp3s && at < self.status.recent.len() => {
                self.ask(Request::Forget { index: Some(at) });
            }
            (Tab::Library, KeyCode::Char('D')) if !self.mp3s && !self.status.recent.is_empty() => {
                self.asking = Some(Asking::ClearLibrary);
            }

            (Tab::Settings, KeyCode::Left | KeyCode::Right | KeyCode::Enter) => {
                let setting = &SETTINGS[at];
                match &setting.change {
                    Change::Step(step) => {
                        let value = step(&self.config, if code == KeyCode::Left { -1 } else { 1 });
                        self.set(setting.key, &value);
                    }
                    Change::Type if code == KeyCode::Enter => {
                        self.typing = Some((Field::Setting, (setting.show)(&self.config)));
                    }
                    Change::Type => {}
                }
            }
            _ => return false,
        }
        true
    }

    fn move_row(&mut self, code: KeyCode) -> bool {
        if self.tab == Tab::Voices && self.in_languages {
            let now = self.shelves.iter().position(|(shelf, _)| *shelf == self.shelf).unwrap_or(0);
            let Some(to) = moved(now, self.shelves.len(), code) else { return false };
            self.take_shelf(to);
            return true;
        }
        let count = self.rows();
        let row = &mut self.at[self.tab as usize];
        let Some(to) = moved(*row, count, code) else { return false };
        *row = to;
        true
    }

    fn key_asking(&mut self, code: KeyCode) {
        match self.asking.take() {
            Some(Asking::StartAtLogin) => match code {
                KeyCode::Char('y') | KeyCode::Enter => self.set("start_at_login", "true"),
                KeyCode::Char('n') | KeyCode::Esc => self.set("start_at_login", "false"),
                _ => self.asking = Some(Asking::StartAtLogin),
            },
            Some(Asking::ClearLibrary) => match code {
                KeyCode::Char('y') | KeyCode::Enter => drop(self.ask(Request::Forget { index: None })),
                KeyCode::Char('n') | KeyCode::Esc => {}
                _ => self.asking = Some(Asking::ClearLibrary),
            },
            Some(Asking::Help) | None => {}
        }
    }

    fn key_typing(&mut self, key: KeyEvent) {
        let Some((field, typed)) = &mut self.typing else { return };
        let field = *field;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => {
                self.typing = None;
                if field == Field::Search {
                    self.query.clear();
                    self.shelf = self.own_language();
                    self.list_voices();
                }
                return;
            }
            KeyCode::Up | KeyCode::Down if field == Field::Search => {
                self.typing = None;
                self.move_row(key.code);
                return;
            }
            KeyCode::Char('j') if ctrl && field == Field::NewText => typed.push('\n'),
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) && field == Field::NewText => typed.push('\n'),
            KeyCode::Enter => return self.typed(),
            KeyCode::Backspace => drop(typed.pop()),
            KeyCode::Char('u') if ctrl => typed.clear(),
            KeyCode::Char('w') if ctrl => {
                let kept = typed.trim_end().rfind(char::is_whitespace).map_or(0, |at| at + 1);
                typed.truncate(kept);
            }
            KeyCode::Char(c) if !ctrl => typed.push(c),
            _ => return,
        }
        if field == Field::Search {
            self.query.clone_from(&self.typing.as_ref().unwrap().1);
            self.shelf = Shelf::Everything;
            self.list_voices();
        }
    }

    /// Enter, after typing
    fn typed(&mut self) {
        let Some((field, typed)) = self.typing.take() else { return };
        match field {
            Field::Setting => self.set(SETTINGS[self.at[Tab::Settings as usize]].key, typed.trim()),
            Field::Search => {}
            Field::NewText if typed.trim().is_empty() => {}
            Field::NewText => {
                let text = match library::as_path(&typed) {
                    Some(path) => library::text_file(&path),
                    None => Ok(typed.clone()),
                };
                match text {
                    Ok(text) => {
                        if self.ask(Request::Read { text, voice: None }).is_none() {
                            self.typing = Some((field, typed));
                        }
                    }
                    Err(e) => {
                        self.say(format!("{e:#}"), true);
                        self.typing = Some((field, typed));
                    }
                }
            }
        }
    }

    fn paste(&mut self, text: &str) {
        if self.asking.is_some() {
            return;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        match &mut self.typing {
            Some((Field::NewText, typed)) if typed.len() + text.len() > LONGEST => {
                self.say("That is too large: 2 MB of text is the most", true);
            }
            Some((Field::NewText, typed)) => typed.push_str(&text),
            Some((field, typed)) => {
                typed.push_str(&text.replace('\n', " "));
                if *field == Field::Search {
                    self.query.clone_from(typed);
                    self.shelf = Shelf::Everything;
                    self.list_voices();
                }
            }
            None => {
                self.go(Tab::Now);
                self.typing = Some((Field::NewText, String::new()));
                self.paste(&text);
            }
        }
    }

    // Mouse

    fn mouse(&mut self, mouse: MouseEvent) {
        let place = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp => return self.wheel(place, KeyCode::Up),
            MouseEventKind::ScrollDown => return self.wheel(place, KeyCode::Down),
            MouseEventKind::Down(MouseButton::Left) => {}
            MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {}
            _ => return,
        }
        // What was drawn last is on top.
        let Some(&(area, hit)) = self.hits.iter().rev().find(|(area, _)| area.contains(place)) else { return };
        let share = (place.x - area.x) as f32 / area.width.saturating_sub(1).max(1) as f32;
        match (mouse.kind, hit) {
            // Quiet while dragging, as each step would start the speech anew.
            (MouseEventKind::Up(_), Hit::Seek) => self.seek(share),
            (MouseEventKind::Down(_) | MouseEventKind::Drag(_), Hit::Volume) => {
                let volume = (share * 20.0).round() / 20.0;
                if volume != self.config.volume {
                    self.set("volume", &volume.to_string());
                }
            }
            (MouseEventKind::Up(_), Hit::Speed) => self.set("speed", &(0.5 + (share * 30.0).round() / 20.0).to_string()),
            (MouseEventKind::Down(_), Hit::Tab(tab)) if self.asking.is_none() => self.go(tab),
            (MouseEventKind::Down(_), Hit::Key(code)) => self.key(code.into()),
            (MouseEventKind::Down(_), Hit::Language(row)) => {
                self.in_languages = true;
                self.take_shelf(row);
            }
            (MouseEventKind::Down(_), Hit::Row(row)) => {
                if self.chosen() == row {
                    self.key(KeyCode::Enter.into());
                }
                self.at[self.tab as usize] = row;
                self.in_languages = false;
            }
            (MouseEventKind::Down(_), Hit::Text(top)) => {
                let Some(line) = self.lines.get(top + (place.y - area.y) as usize).cloned() else { return };
                let mut x = 0;
                let at = self.text[line.clone()].char_indices().find(|(_, c)| {
                    x += c.width().unwrap_or(0);
                    x > (place.x - area.x) as usize
                });
                if let Some((at, _)) = at {
                    self.ask(Request::Seek { at: line.start + at });
                }
            }
            _ => {}
        }
    }

    /// The list or the text under the mouse
    fn wheel(&mut self, place: Position, code: KeyCode) {
        if self.asking.is_some() || self.typing.is_some() {
            return;
        }
        if self.tab == Tab::Now {
            return self.scroll(if code == KeyCode::Up { -3 } else { 3 });
        }
        for (area, hit) in &self.hits {
            if let (true, Hit::Pane(languages)) = (area.contains(place), hit) {
                self.in_languages = *languages;
            }
        }
        self.move_row(code);
    }
}

/// Where a key goes from row `at` of `count`. None if it is not for moving.
fn moved(at: usize, count: usize, code: KeyCode) -> Option<usize> {
    let last = count.saturating_sub(1);
    Some(match code {
        KeyCode::Up => at.checked_sub(1).unwrap_or(last),
        KeyCode::Down => if at >= last { 0 } else { at + 1 },
        KeyCode::PageUp => at.saturating_sub(10),
        KeyCode::PageDown => (at + 10).min(last),
        KeyCode::Home => 0,
        KeyCode::End => last,
        _ => return None,
    })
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

    const SIZES: [(u16, u16); 6] = [(130, 45), (100, 30), (80, 24), (40, 12), (12, 6), (2, 2)];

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
        let draw = |app: &mut App| SIZES.iter().for_each(|&(width, height)| drop(screen(app, width, height)));
        draw(&mut app);
        app.text = "Some *text* to read, 日本語 and more. ".repeat(40);
        app.status = Status {
            state: "playing".into(),
            text_id: 3,
            word: (5, 11),
            length: app.text.len(),
            levels: vec![0.5; 48],
            recent: vec!["One".into(), "日本語 ".repeat(60)],
            recent_lengths: vec![3, 240],
            export: Some((1, 4)),
            ..Status::default()
        };
        app.saved = vec![Saved { name: "日本語.mp3".into(), size: 123_456, seconds: 20, at: Some(1) }];
        for (tab, _) in TABS {
            app.tab = tab;
            draw(&mut app);
        }
        app.tab = Tab::Library;
        app.mp3s = true;
        draw(&mut app);
        for asking in [Asking::StartAtLogin, Asking::ClearLibrary, Asking::Help] {
            app.asking = Some(asking);
            draw(&mut app);
        }
        app.asking = None;
        for (tab, field) in [(Tab::Settings, Field::Setting), (Tab::Voices, Field::Search), (Tab::Now, Field::NewText)] {
            app.tab = tab;
            app.typing = Some((field, "a long 日本語 value\n".repeat(20)));
            draw(&mut app);
        }
    }

    #[test]
    fn finds_voices() {
        let mut app = App::new(Config::default());
        app.key(KeyCode::Char('/').into());
        "sonia".chars().for_each(|c| app.key(KeyCode::Char(c).into()));
        assert_eq!(app.found.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["en-GB-SoniaNeural"]);
        assert!(screen(&mut app, 90, 24).contains("Sonia"));
        app.key(KeyCode::Esc.into());
        assert!(!app.quit && app.found.len() > 30);
        assert_eq!(app.found[app.chosen()].id, app.config.voice);
        // Your own country's come first.
        assert_eq!(app.found[0].country, "United States");
        app.key(KeyCode::Char('g').into());
        assert!(app.found.iter().all(|v| v.gender == "Female" && v.language == "English"));
        app.config.favorites = vec!["en-GB-SoniaNeural".into()];
        app.list_voices();
        app.key(KeyCode::Left.into());
        app.key(KeyCode::Home.into());
        assert_eq!(app.found.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Sonia"]);
        app.key(KeyCode::Down.into());
        assert!(app.shelf == Shelf::Everything && app.found.len() > 100);
    }

    #[test]
    fn scrolls_the_text() {
        let mut app = App::new(Config::default());
        app.text = "One more line to read.\n".repeat(200);
        app.status = Status { state: "playing".into(), text_id: 3, word: (0, 3), length: app.text.len(), ..Status::default() };
        screen(&mut app, 120, 40);
        assert_eq!(app.text_top, 0);
        app.wheel(Position::new(50, 10), KeyCode::Down);
        screen(&mut app, 120, 40);
        assert_eq!(app.text_top, 3);
        app.key(KeyCode::End.into());
        screen(&mut app, 120, 40);
        assert_eq!(app.text_top, app.lines.len() - app.text_height);
        app.key(KeyCode::Enter.into());
        screen(&mut app, 120, 40);
        assert_eq!(app.text_top, 0);
    }

    #[test]
    fn clicks_land_where_they_look() {
        let mut app = App::new(Config::default());
        screen(&mut app, 120, 40);
        let click = |app: &mut App, wanted: fn(&Hit) -> bool| {
            let area = app.hits.iter().find(|(_, hit)| wanted(hit)).unwrap().0;
            app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: area.x, row: area.y, modifiers: KeyModifiers::NONE });
        };
        click(&mut app, |hit| matches!(hit, Hit::Tab(Tab::Settings)));
        assert!(app.tab == Tab::Settings);
        screen(&mut app, 120, 40);
        click(&mut app, |hit| matches!(hit, Hit::Row(5)));
        assert_eq!(app.chosen(), 5);
    }

    #[test]
    fn typing_and_pasting() {
        let mut app = App::new(Config::default());
        app.tab = Tab::Voices;
        app.paste("two\r\nlines");
        assert!(app.tab == Tab::Now);
        assert_eq!(app.typing.as_ref().unwrap().1, "two\nlines");
        app.key(KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL));
        assert_eq!(app.typing.as_ref().unwrap().1, "two\n");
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
        // and none is missing: a voice and the favourites are chosen on their own page
        let table = toml::Table::try_from(&config).unwrap();
        for (key, value) in table {
            let there = SETTINGS.iter().any(|s| s.key == key || s.key.starts_with(&format!("{key}.")));
            assert!(there || value.is_table() || ["voice", "favorites"].contains(&key.as_str()), "{key}");
        }
    }
}
