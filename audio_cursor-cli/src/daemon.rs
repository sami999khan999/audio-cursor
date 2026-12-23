//! The background process: owns the voice, watches the selection, takes requests.

use crate::config::{Config, Mode};
use crate::engine::{Engine, State};
use crate::export;
use crate::ipc::{self, Reply, Request, Status};
use crate::notify::notify;
use crate::select::{Selection, Watcher, focused_app};
use anyhow::{Context, Result, bail};
use interprocess::local_socket::prelude::*;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
const AUTOMATIC_BLOCKED: &str =
    "Hyprland keeps selections from other programs (misc:middle_click_paste is off), so only what you copy is read";

/// Texts read lately are kept in memory only: they may be private.
const RECENT: usize = 20;

#[derive(Default)]
pub struct Memory {
    config: Config,
    config_error: Option<String>,
    /// The last selection read, to tell "stop" from "read this one".
    selection: String,
    /// The last change of selection dealt with.
    change: u64,
    recent: VecDeque<String>,
    pub export: Option<(usize, usize)>,
    pub export_name: String,
    pub exported: u64,
    pub export_problem: String,
    hotkeys: String,
    automatic: String,
    notice: String,
    notice_id: u64,
    /// When a terminal UI last asked how things are: it shows notices itself.
    watched: Option<Instant>,
}

struct Daemon {
    engine: Arc<Engine>,
    watcher: Result<Watcher, String>,
    memory: Arc<Mutex<Memory>>,
}

pub fn run() -> Result<()> {
    let listener = ipc::listen()?;
    let memory = Arc::new(Mutex::new(Memory::default()));
    let (changed, changes) = channel();
    let told = memory.clone();
    let daemon = Arc::new(Daemon {
        engine: Engine::new(move |error| tell(&told, error)),
        watcher: Watcher::start(Box::new(move || {
            let _ = changed.send(());
        })).map_err(|e| format!("{e:#}")),
        memory,
    });
    daemon.apply_sound();
    daemon.restore_texts();
    // What was selected before we started is not news to automatic mode.
    #[cfg(target_os = "linux")]
    {
        daemon.memory.lock().unwrap().change = 2;
    }
    let automatic = daemon.clone();
    std::thread::spawn(move || automatic.follow(changes));
    #[cfg(windows)]
    {
        daemon.clone().start_hotkeys();
        let _ = crate::autostart::set(daemon.config().start_at_login);
    }
    #[cfg(target_os = "linux")]
    {
        daemon.settle();
        let daemon = daemon.clone();
        crate::hyprland::watch(move || daemon.settle());
    }

    for stream in listener.incoming().filter_map(Result::ok) {
        let daemon = daemon.clone();
        std::thread::spawn(move || ipc::serve(stream, |request| daemon.handle(request)));
    }
    Ok(())
}

/// For this user's eyes only, which on Windows a user's own folder is already.
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().unwrap_or(path))?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)
}

impl Memory {
    fn note(&mut self, message: &str) {
        self.notice = message.to_string();
        self.notice_id += 1;
    }

    /// The app or the terminal UI is what the user is looking at.
    pub fn is_watched(&self) -> bool {
        self.watched.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
    }
}

/// Tell the user something, where they are looking.
fn tell(memory: &Mutex<Memory>, message: &str) {
    let watched = {
        let mut memory = memory.lock().unwrap();
        memory.note(message);
        memory.is_watched()
    };
    if !watched {
        let message = message.to_string();
        std::thread::spawn(move || notify(&message));
    }
}

/// Whether nothing could be heard. No, if there is no telling.
#[cfg(target_os = "linux")]
fn speakers_are_off() -> bool {
    let ask = |what| {
        let answer = std::process::Command::new("pactl").args([what, "@DEFAULT_SINK@"]).env("LC_ALL", "C").output();
        answer.map(|a| String::from_utf8_lossy(&a.stdout).into_owned()).unwrap_or_default()
    };
    is_silent(&ask("get-sink-mute"), &ask("get-sink-volume"))
}

#[cfg(target_os = "linux")]
fn is_silent(mute: &str, volume: &str) -> bool {
    let mut levels = volume.split_whitespace().filter_map(|word| word.strip_suffix('%')).peekable();
    mute.contains("yes") || (levels.peek().is_some() && levels.all(|level| level == "0"))
}

impl Daemon {
    /// The settings as they are in the file now. A broken file leaves the last good ones.
    fn config(&self) -> Config {
        let loaded = Config::load();
        let mut memory = self.memory.lock().unwrap();
        match loaded {
            Ok(config) => {
                memory.config = config;
                memory.config_error = None;
            }
            Err(e) => {
                let error = format!("{e:#}");
                let new = memory.config_error.as_ref() != Some(&error);
                memory.config_error = Some(error.clone());
                if new {
                    drop(memory);
                    tell(&self.memory, &error);
                    return self.memory.lock().unwrap().config.clone();
                }
            }
        }
        memory.config.clone()
    }

    fn handle(&self, request: Request) -> Result<Reply> {
        let from_hotkey = matches!(request, Request::ReadSelection | Request::Toggle | Request::ToggleSelection | Request::ExportSelection);
        let outcome = self.carry_out(request);
        // The command shows it as a notification; this is for the terminal UI.
        if let (true, Err(e)) = (from_hotkey, &outcome) {
            self.memory.lock().unwrap().note(&format!("{e:#}"));
        }
        outcome
    }

    fn carry_out(&self, request: Request) -> Result<Reply> {
        let mut reply = Reply { ok: true, ..Reply::default() };
        match request {
            Request::Read { text, voice: None } => self.read(&text)?,
            Request::Read { text, voice: Some(voice) } => {
                let config = self.config();
                let voice = crate::edge::Voice { id: voice, ..config.voice() };
                self.engine.read(&text, &config, voice)?;
            }
            Request::ReadSelection => self.read_selection()?,
            Request::ReadRecent { index } => {
                let text = self.recent(index)?;
                self.read(&text)?;
            }
            Request::ExportSelection => {
                // Shown at once: finding out what is selected can take most of a second.
                self.start_export()?;
                let config = self.config();
                let text = match self.selected(&config) {
                    Ok(selection) => selection.text,
                    Err(e) => {
                        self.memory.lock().unwrap().export = None;
                        return Err(e);
                    }
                };
                reply.message = Some(self.export(text, config));
            }
            Request::ExportRecent { index } => {
                let text = self.recent(index)?;
                self.start_export()?;
                reply.message = Some(self.export(text, self.config()));
            }
            Request::Toggle => self.engine.toggle()?,
            Request::ToggleSelection => self.toggle_selection()?,
            Request::Stop => self.engine.stop(),
            Request::Next => self.engine.skip(1)?,
            Request::Previous => self.engine.skip(-1)?,
            Request::Seek { at } => self.engine.seek(at)?,
            Request::Forget { index } => {
                {
                    let recent = &mut self.memory.lock().unwrap().recent;
                    match index {
                        Some(index) => drop(recent.remove(index)),
                        None => recent.clear(),
                    }
                }
                self.keep_texts();
            }
            Request::Reload => {
                let config = self.apply_sound();
                self.keep_texts();
                self.engine.set_voice(config.voice())?;
                #[cfg(windows)]
                {
                    hotkeys::reload();
                    if let Err(e) = crate::autostart::set(config.start_at_login) {
                        tell(&self.memory, &format!("Starting at login could not be changed: {e:#}"));
                    }
                }
                #[cfg(target_os = "linux")]
                self.settle();
            }
            Request::Status { text_id, unseen } => reply.status = Some(self.status(text_id, unseen)),
            Request::Quit => {
                self.engine.stop();
                #[cfg(target_os = "linux")]
                {
                    let _ = crate::hyprland::clear();
                    if let Ok(watcher) = self.watcher() {
                        watcher.leave();
                    }
                }
                // After the answer has gone out
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_millis(50));
                    std::process::exit(0);
                });
            }
        }
        Ok(reply)
    }

    /// Bring the hotkeys and the start at login in line with the settings.
    #[cfg(target_os = "linux")]
    fn settle(&self) {
        let config = self.config();
        let problem = if !crate::hyprland::running() {
            "This desktop needs to be told about the hotkeys: see `audio-cursor keys`".into()
        } else {
            match crate::hyprland::set(&config.hotkeys) {
                Ok(taken) if taken.is_empty() => String::new(),
                Ok(taken) => format!("Already used in your Hyprland config, so left alone: {}", taken.join(", ")),
                Err(e) => format!("The hotkeys could not be set: {e:#}"),
            }
        };
        let blocked = config.mode == Mode::Auto && crate::hyprland::running() && crate::hyprland::blocks_selections();
        {
            let mut memory = self.memory.lock().unwrap();
            memory.hotkeys = problem;
            memory.automatic = if blocked { AUTOMATIC_BLOCKED.into() } else { String::new() };
        }
        if let Err(e) = crate::autostart::set(config.start_at_login) {
            tell(&self.memory, &format!("Starting at login could not be changed: {e:#}"));
        }
    }

    fn read(&self, text: &str) -> Result<()> {
        let config = self.config();
        self.engine.read(text, &config, config.voice())?;
        let mut memory = self.memory.lock().unwrap();
        memory.recent.retain(|t| t != text);
        memory.recent.push_front(text.to_string());
        memory.recent.truncate(RECENT);
        drop(memory);
        self.keep_texts();
        Ok(())
    }

    fn apply_sound(&self) -> Config {
        let config = self.config();
        crate::engine::set_volume(config.volume);
        config
    }

    fn restore_texts(&self) {
        let mut memory = self.memory.lock().unwrap();
        if memory.config.remember_texts
            && let Ok(file) = std::fs::read(crate::config::texts_path())
        {
            memory.recent = serde_json::from_slice(&file).unwrap_or_default();
        }
    }

    /// Write the last texts down if they are to be remembered, or else see that they are not.
    fn keep_texts(&self) {
        let memory = self.memory.lock().unwrap();
        let path = crate::config::texts_path();
        if !memory.config.remember_texts || memory.recent.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        if let Err(e) = write_private(&path, &serde_json::to_vec(&memory.recent).unwrap_or_default()) {
            drop(memory);
            tell(&self.memory, &format!("The last texts could not be kept: {e}"));
        }
    }

    fn recent(&self, index: usize) -> Result<String> {
        self.memory.lock().unwrap().recent.get(index).cloned().context("that text is no longer remembered")
    }

    fn watcher(&self) -> Result<&Watcher> {
        self.watcher.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn selected(&self, config: &Config) -> Result<Selection> {
        self.watcher()?.selected(config)
    }

    fn read_selection(&self) -> Result<()> {
        let selection = match self.selected(&self.config()) {
            Ok(selection) => selection,
            // Nothing selected any more: the key can still stop what it started.
            Err(_) if self.engine.state() != State::Idle => {
                self.engine.stop();
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let same = {
            let mut memory = self.memory.lock().unwrap();
            memory.change = selection.change;
            std::mem::replace(&mut memory.selection, selection.text.clone()) == selection.text
        };
        if same && self.engine.state() != State::Idle {
            self.engine.stop();
            return Ok(());
        }
        self.read_aloud(&selection.text)
    }

    /// Pauses or resumes right away, as finding out what is selected can take most of a
    /// second, and then moves on to the selection if it is a new one.
    fn toggle_selection(&self) -> Result<()> {
        let idle = self.engine.state() == State::Idle;
        if !idle {
            self.engine.toggle()?;
        }
        let selection = match self.selected(&self.config()) {
            Ok(selection) => selection,
            Err(_) if !idle => return Ok(()),
            Err(e) => return self.engine.toggle().map_err(|_| e),
        };
        {
            let mut memory = self.memory.lock().unwrap();
            let known = memory.selection == selection.text || memory.recent.front() == Some(&selection.text);
            if known && !idle {
                return Ok(());
            }
            memory.change = selection.change;
            memory.selection = selection.text.clone();
        }
        self.read_aloud(&selection.text)
    }

    /// Read, and say so if it can't be heard.
    fn read_aloud(&self, text: &str) -> Result<()> {
        self.read(text)?;
        #[cfg(target_os = "linux")]
        if speakers_are_off() {
            tell(&self.memory, "Reading, but your sound is muted or turned all the way down");
        }
        Ok(())
    }

    /// Automatic mode: read each new selection once it has settled.
    fn follow(&self, changes: Receiver<()>) {
        while changes.recv().is_ok() {
            let config = self.config();
            if config.mode != Mode::Auto {
                continue;
            }
            // A selection changes many times while the mouse is moving.
            loop {
                match changes.recv_timeout(Duration::from_millis(config.auto_delay_ms)) {
                    Ok(()) => {}
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            let app = focused_app().unwrap_or_default().to_lowercase();
            if config.ignored_apps.iter().any(|ignored| app.contains(&ignored.to_lowercase())) {
                continue;
            }
            let Some(selection) = self.watcher().and_then(Watcher::latest).ok() else { continue };
            {
                let mut memory = self.memory.lock().unwrap();
                let old = selection.change <= memory.change;
                memory.change = memory.change.max(selection.change);
                if old
                    || selection.text == memory.selection
                    || selection.text.trim().chars().count() < config.auto_min_chars
                {
                    continue;
                }
                memory.selection = selection.text.clone();
            }
            if let Err(e) = self.read(&selection.text) {
                tell(&self.memory, &format!("{e:#}"));
            }
        }
    }

    /// One at a time
    fn start_export(&self) -> Result<()> {
        let mut memory = self.memory.lock().unwrap();
        if memory.export.is_some() {
            bail!("another MP3 is still being saved");
        }
        memory.export = Some((0, 0));
        memory.export_name.clear();
        drop(memory);
        let memory = self.memory.clone();
        std::thread::spawn(move || crate::notify::saving(&memory));
        Ok(())
    }

    /// Save `text`, after `start_export`; says where it will be.
    fn export(&self, text: String, config: Config) -> String {
        let path = export::name_for(&text, &config.export_dir);
        self.memory.lock().unwrap().export_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let message = format!("Saving {}", path.display());
        let memory = self.memory.clone();
        std::thread::spawn(move || {
            let result = export::export(&text, &config, &path, &|done, total| {
                memory.lock().unwrap().export = Some((done, total));
            });
            let (message, problem) = match result {
                Ok(outcome) if outcome.skipped.is_empty() => (outcome.describe(), String::new()),
                Ok(outcome) => (
                    outcome.describe(),
                    format!("{} of {} parts could not be spoken and are missing", outcome.skipped.len(), outcome.parts),
                ),
                Err(e) => (format!("The MP3 could not be saved: {e:#}"), format!("{e:#}")),
            };
            let mut memory = memory.lock().unwrap();
            memory.export = None;
            memory.exported += 1;
            memory.export_problem = problem;
            memory.note(&message);
        });
        message
    }

    fn status(&self, text_id: u64, unseen: bool) -> Status {
        let now = self.engine.snapshot();
        let text = (now.text_id != text_id).then(|| self.engine.text());
        let mut memory = self.memory.lock().unwrap();
        // Only what shows the text asks with one it knows, over and over.
        if text_id != 0 && !unseen {
            memory.watched = Some(Instant::now());
        }
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            state: match now.state {
                State::Idle => "idle",
                State::Paused => "paused",
                State::Playing if now.loading => "loading",
                State::Playing => "playing",
            }
            .into(),
            text_id: now.text_id,
            text,
            word: (now.word.start, now.word.end),
            length: now.length,
            levels: now.levels,
            notice: memory.notice.clone(),
            notice_id: memory.notice_id,
            export: memory.export,
            export_name: memory.export_name.clone(),
            exported: memory.exported,
            export_problem: memory.export_problem.clone(),
            hotkeys: memory.hotkeys.clone(),
            automatic: memory.automatic.clone(),
            recent_lengths: memory.recent.iter().map(|t| t.chars().count()).collect(),
            recent: memory
                .recent
                .iter()
                .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(160).collect())
                .collect(),
        }
    }

    #[cfg(windows)]
    fn start_hotkeys(self: Arc<Self>) {
        std::thread::spawn(move || {
            loop {
                let hotkeys = self.config().hotkeys;
                let daemon = self.clone();
                crate::select::run_hotkeys(
                    &hotkeys,
                    |thread, taken| {
                        hotkeys::started(thread);
                        let problem = if taken.is_empty() {
                            String::new()
                        } else {
                            format!("Taken by another program, so choose another hotkey: {}", taken.join(", "))
                        };
                        let new = std::mem::replace(&mut daemon.memory.lock().unwrap().hotkeys, problem.clone()) != problem;
                        if new && !problem.is_empty() {
                            tell(&daemon.memory, &problem);
                        }
                    },
                    |pressed| {
                        let request = [Request::ReadSelection, Request::ToggleSelection, Request::ExportSelection][pressed].clone();
                        if let Err(e) = daemon.handle(request) {
                            tell(&daemon.memory, &format!("{e:#}"));
                        }
                    },
                );
            }
        });
    }
}

/// The hotkey thread, told to begin again when the settings change.
#[cfg(windows)]
mod hotkeys {
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};

    static THREAD: AtomicU32 = AtomicU32::new(0);

    pub fn started(thread: u32) {
        THREAD.store(thread, Ordering::SeqCst);
    }

    pub fn reload() {
        unsafe { PostThreadMessageW(THREAD.load(Ordering::SeqCst), WM_QUIT, 0, 0) };
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::is_silent;

    #[test]
    fn notices_silence() {
        assert!(is_silent("Mute: yes", "Volume: front-left: 32768 /  50% / -18.06 dB"));
        assert!(is_silent("Mute: no", "Volume: front-left: 0 /   0% / -inf dB,   front-right: 0 /   0% / -inf dB"));
        assert!(!is_silent("Mute: no", "Volume: front-left: 0 /   0% / -inf dB,   front-right: 9 /   5% / -9 dB"));
        assert!(!is_silent("", ""));
    }
}
