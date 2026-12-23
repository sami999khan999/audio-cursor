//! The background process: owns the voice, watches the selection, takes requests.

use crate::config::{Config, Mode};
use crate::engine::{Engine, State};
use crate::export;
use crate::ipc::{self, Reply, Request, Status};
use crate::select::{Selection, Watcher, focused_app};
use anyhow::{Context, Result, bail};
use interprocess::local_socket::prelude::*;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Texts read lately are kept in memory only: they may be private.
const RECENT: usize = 20;

#[derive(Default)]
struct Memory {
    config: Config,
    config_error: Option<String>,
    /// The last selection read, to tell "stop" from "read this one".
    selection: String,
    /// The last change of selection dealt with.
    change: u64,
    recent: VecDeque<String>,
    export: Option<(usize, usize)>,
    hotkeys: String,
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
    daemon.config();
    // What was selected before we started is not news to automatic mode.
    #[cfg(target_os = "linux")]
    {
        daemon.memory.lock().unwrap().change = 2;
    }
    let automatic = daemon.clone();
    std::thread::spawn(move || automatic.follow(changes));
    #[cfg(windows)]
    daemon.clone().start_hotkeys();
    #[cfg(target_os = "linux")]
    {
        daemon.settle();
        let daemon = daemon.clone();
        crate::hyprland::on_reload(move || daemon.settle());
    }

    for stream in listener.incoming().filter_map(Result::ok) {
        let daemon = daemon.clone();
        std::thread::spawn(move || ipc::serve(stream, |request| daemon.handle(request)));
    }
    Ok(())
}

/// Tell the user something, where they are looking.
fn tell(memory: &Mutex<Memory>, message: &str) {
    let watched = {
        let mut memory = memory.lock().unwrap();
        memory.notice = message.to_string();
        memory.notice_id += 1;
        memory.watched.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
    };
    if !watched {
        notify(message);
    }
}

/// A desktop notification; on Windows, where that takes an installed app, a sound.
pub fn notify(message: &str) {
    #[cfg(target_os = "linux")]
    {
        let sent = std::process::Command::new("notify-send")
            .args(["--app-name=Audio Cursor", "--expire-time=4000", "--", "Audio Cursor", message])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if sent.is_err() {
            eprintln!("audio-cursor: {message}");
        }
    }
    #[cfg(windows)]
    {
        eprintln!("audio-cursor: {message}");
        unsafe { windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(0) };
    }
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
                let config = self.config();
                reply.message = Some(self.export(self.selected(&config)?.text, config)?);
            }
            Request::ExportRecent { index } => {
                reply.message = Some(self.export(self.recent(index)?, self.config())?);
            }
            Request::Toggle => self.engine.toggle()?,
            Request::Stop => self.engine.stop(),
            Request::Next => self.engine.skip(1)?,
            Request::Previous => self.engine.skip(-1)?,
            Request::Reload => {
                let config = self.config();
                self.engine.set_voice(config.voice())?;
                #[cfg(windows)]
                hotkeys::reload();
                #[cfg(target_os = "linux")]
                self.settle();
            }
            Request::Status { text_id } => reply.status = Some(self.status(text_id)),
            Request::Quit => {
                self.engine.stop();
                #[cfg(target_os = "linux")]
                let _ = crate::hyprland::clear();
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
        self.memory.lock().unwrap().hotkeys = problem;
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
        Ok(())
    }

    fn recent(&self, index: usize) -> Result<String> {
        self.memory.lock().unwrap().recent.get(index).cloned().context("that text is no longer remembered")
    }

    fn watcher(&self) -> Result<&Watcher> {
        self.watcher.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
    }

    #[allow(unused_variables)]
    fn selected(&self, config: &Config) -> Result<Selection> {
        #[cfg(windows)]
        return self.watcher()?.selected(config);
        #[cfg(not(windows))]
        self.watcher()?.latest()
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
        self.read(&selection.text)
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

    /// Start saving `text`; says where it will be.
    fn export(&self, text: String, config: Config) -> Result<String> {
        let path = export::name_for(&text, &config.export_dir);
        {
            let mut memory = self.memory.lock().unwrap();
            if memory.export.is_some() {
                bail!("another export is still running");
            }
            memory.export = Some((0, 0));
        }
        let message = format!("Saving {}", path.display());
        let memory = self.memory.clone();
        std::thread::spawn(move || {
            let result = export::export(&text, &config, &path, &|done, total| {
                memory.lock().unwrap().export = Some((done, total));
            });
            memory.lock().unwrap().export = None;
            match result {
                Ok(outcome) => tell(&memory, &outcome.describe()),
                Err(e) => tell(&memory, &format!("The MP3 could not be saved: {e:#}")),
            }
        });
        Ok(message)
    }

    fn status(&self, text_id: u64) -> Status {
        let now = self.engine.snapshot();
        let text = (now.text_id != text_id).then(|| self.engine.text());
        let mut memory = self.memory.lock().unwrap();
        // Only the terminal UI asks with a text it knows, over and over.
        if text_id != 0 {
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
            hotkeys: memory.hotkeys.clone(),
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
                        if !taken.is_empty() {
                            tell(&daemon.memory, &format!("Not free to use as a hotkey: {}", taken.join(", ")));
                        }
                    },
                    |pressed| {
                        let request = [Request::ReadSelection, Request::Toggle, Request::ExportSelection][pressed].clone();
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
