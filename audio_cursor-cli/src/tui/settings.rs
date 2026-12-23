//! The settings page, made from this list. The same ones as in the app.

use crate::config::{Config, Mode, Screen, Theme};

pub enum Change {
    /// ← and → step through it; so does Enter.
    Step(fn(&Config, i32) -> String),
    /// Enter opens it for typing.
    Type,
}

pub enum Kind {
    Switch,
    /// How far along it is
    Slider(fn(&Config) -> f32),
    Hotkey,
    Choice,
    Words,
}

pub struct Setting {
    pub group: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub show: fn(&Config) -> String,
    pub change: Change,
    pub kind: Kind,
}

fn on_off(on: bool) -> String {
    if on { "ON" } else { "OFF" }.into()
}

const HOTKEY_HELP: &str = "Super, Ctrl, Alt or Shift and one more key, like Super+Shift+R";

macro_rules! switch {
    ($group:literal, $key:ident, $label:literal, $help:literal) => {
        Setting {
            group: $group,
            key: stringify!($key),
            label: $label,
            help: $help,
            show: |c| on_off(c.$key),
            change: Change::Step(|c, _| (!c.$key).to_string()),
            kind: Kind::Switch,
        }
    };
}

macro_rules! slider {
    ($group:literal, $key:ident, $label:literal, $help:literal, $step:literal, $from:literal, $to:literal, $show:expr) => {
        Setting {
            group: $group,
            key: stringify!($key),
            label: $label,
            help: $help,
            show: $show,
            change: Change::Step(|c, by| (c.$key + $step * by as f32).to_string()),
            kind: Kind::Slider(|c| (c.$key - $from) / ($to - $from)),
        }
    };
}

macro_rules! typed {
    ($group:literal, $key:literal, $label:literal, $help:expr, $kind:ident, $show:expr) => {
        Setting { group: $group, key: $key, label: $label, help: $help, show: $show, change: Change::Type, kind: Kind::$kind }
    };
}

/// The first one of the right column
pub const SIDE: usize = 12;

pub const SETTINGS: &[Setting] = &[
    slider!("Sound", volume, "Volume", "Of what your system's volume lets through", 0.05, 0.0, 1.0, |c| format!("{:.0}%", c.volume * 100.0)),
    slider!("Sound", speed, "Speed", "0.5 to 2", 0.05, 0.5, 2.0, |c| format!("{:.2}×", c.speed)),
    slider!("Sound", pitch, "Pitch", "0 to 2; 1 is the voice's own", 0.1, 0.0, 2.0, |c| format!("{:.2}×", c.pitch)),
    Setting {
        group: "Reading",
        key: "mode",
        label: "Automatic mode",
        help: "Read a selection by itself, without a hotkey",
        show: |c| on_off(c.mode == Mode::Auto),
        change: Change::Step(|c, _| if c.mode == Mode::Auto { "hotkey" } else { "auto" }.into()),
        kind: Kind::Switch,
    },
    Setting {
        group: "Reading",
        key: "auto_delay_ms",
        label: "Wait before reading",
        help: "Automatic mode, once the selection stops changing",
        show: |c| format!("{} ms", c.auto_delay_ms),
        change: Change::Step(|c, by| (c.auto_delay_ms as i64 + 100 * by as i64).max(100).to_string()),
        kind: Kind::Choice,
    },
    Setting {
        group: "Reading",
        key: "auto_min_chars",
        label: "Shortest text",
        help: "Automatic mode leaves shorter ones alone",
        show: |c| format!("{} letters", c.auto_min_chars),
        change: Change::Step(|c, by| (c.auto_min_chars as i64 + by as i64).max(1).to_string()),
        kind: Kind::Choice,
    },
    switch!("Reading", markdown, "Read Markdown as prose", "Skip the #, * and ` signs"),
    switch!("Reading", speak_code, "Say code signs in words", "=== becomes \"strictly equals\""),
    typed!("Hotkeys", "hotkeys.read", "Read, or stop", HOTKEY_HELP, Hotkey, |c| c.hotkeys.read.clone()),
    typed!("Hotkeys", "hotkeys.pause", "Pause, or read a new one", HOTKEY_HELP, Hotkey, |c| c.hotkeys.pause.clone()),
    typed!("Hotkeys", "hotkeys.export", "Save as MP3", HOTKEY_HELP, Hotkey, |c| c.hotkeys.export.clone()),
    switch!("Hotkeys", start_at_login, "Start at login", "So the hotkeys always work"),
    Setting {
        group: "This app",
        key: "screen",
        label: "Colours",
        help: "Of this screen and of the display in the app window: a cassette deck, or an old green or amber monitor",
        show: |c| match c.screen { Screen::Deck => "DECK", Screen::Green => "GREEN", Screen::Amber => "AMBER" }.into(),
        change: Change::Step(|c, by| {
            const ALL: [(Screen, &str); 3] = [(Screen::Deck, "deck"), (Screen::Green, "green"), (Screen::Amber, "amber")];
            step(&ALL, c.screen, by)
        }),
        kind: Kind::Choice,
    },
    Setting {
        group: "This app",
        key: "theme",
        label: "Window theme",
        help: "Of the app window",
        show: |c| match c.theme { Theme::System => "SYSTEM", Theme::Light => "LIGHT", Theme::Dark => "DARK" }.into(),
        change: Change::Step(|c, by| {
            const ALL: [(Theme, &str); 3] = [(Theme::System, "system"), (Theme::Light, "light"), (Theme::Dark, "dark")];
            step(&ALL, c.theme, by)
        }),
        kind: Kind::Choice,
    },
    slider!("This app", text_size, "Window text size", "Of the text being read, in the app window", 0.1, 0.6, 2.0, |c| format!("{:.1}×", c.text_size)),
    switch!("This app", remember_texts, "Keep the last texts", "In a file on this computer, so they are still in the Library after a restart"),
    typed!("This app", "export_dir", "MP3 folder", "Where MP3s are saved", Words, |c| c.export_dir.display().to_string()),
    typed!("Other programs", "ignored_apps", "Leave these alone", "Password managers and other private apps, separated by commas", Words, |c| c.ignored_apps.join(", ")),
    typed!("Other programs", "games", "Games", "No key is sent to them; fullscreen windows are always left alone", Words, |c| c.games.join(", ")),
];

fn step<T: PartialEq + Copy>(all: &[(T, &str)], now: T, by: i32) -> String {
    let at = all.iter().position(|(one, _)| *one == now).unwrap_or(0) as i32;
    all[(at + by).rem_euclid(all.len() as i32) as usize].1.into()
}
