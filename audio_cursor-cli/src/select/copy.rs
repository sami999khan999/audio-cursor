//! Hyprland: the selection of an app that keeps it to itself, or whose sharing the
//! desktop blocks (`misc:middle_click_paste = false`). The app is asked to copy,
//! and what was on the clipboard is put back.
//!
//! That takes a key press, so it only happens when the user asks for a reading,
//! goes to that one window, and never to a fullscreen window, a game or a
//! password manager.

use super::wayland::{Saved, Watcher};
use super::{Selection, cut};
use crate::config::Config;
use crate::hyprland::{self, Window};
use anyhow::{Context, Result};
use std::time::Duration;

/// Programs that are terminals, whatever class their window was given.
const TERMINALS: [&str; 17] = [
    "kitty", "alacritty", "foot", "footclient", "ghostty", "wezterm-gui", "konsole", "gnome-terminal-server",
    "ptyxis", "kgx", "xfce4-terminal", "terminator", "tilix", "rio", "contour", "warp-terminal", "st",
];

/// Text the user copied this recently is what they mean, if nothing is selected:
/// tmux and others copy by themselves and drop the selection.
const RECENT: Duration = Duration::from_secs(10);

pub fn selected(watcher: &Watcher, config: &Config) -> Result<Selection> {
    let _one_at_a_time = watcher.copying.lock().unwrap();
    if let Some(selection) = watcher.primary_since(hyprland::last_focus_change()) {
        return Ok(selection);
    }
    let recent = watcher.clipboard_within(RECENT);
    let window = match hyprland::active_window()? {
        Some(window) => window,
        None => return recent.context("nothing is selected"),
    };
    if let Some(reason) = off_limits(&window, config) {
        return recent
            .with_context(|| format!("no keys are sent to {reason}: copy the text yourself, then press the hotkey"));
    }
    match copy(watcher, &window)? {
        Some(selection) => Ok(selection),
        None => recent.with_context(|| format!("nothing is selected in {}", window.class)),
    }
}

fn copy(watcher: &Watcher, window: &Window) -> Result<Option<Selection>> {
    let saved = watcher.save()?;
    let terminal = TERMINALS.contains(&window.program.as_str());
    // Not Ctrl+C: in a terminal, VS Code's own included, that interrupts what is running.
    let (modifiers, key) = if terminal { ("CTRL SHIFT", "C") } else { ("CTRL", "Insert") };
    let wait = Duration::from_millis(if terminal { 400 } else { 700 });

    let quiet = watcher.quiet();
    let before = watcher.changes();
    hyprland::send_key(window, modifiers, key)?;
    if !watcher.wait_for_copy(before, wait) {
        return Ok(None);
    }
    let copied = watcher.save_any();
    watcher.restore(saved)?;
    drop(quiet);
    let copied = copied?;
    if copied.is_secret() || copied.is_whole_line() {
        return Ok(None);
    }
    Ok(text_of(&copied).map(|text| Selection { text, change: watcher.changes() }))
}

fn text_of(copied: &Saved) -> Option<String> {
    copied.text().map(cut).filter(|text| !text.trim().is_empty())
}

/// Whether the window in front is one to leave alone altogether.
pub fn do_not_disturb(config: &Config) -> bool {
    hyprland::active_window().ok().flatten().is_some_and(|window| off_limits(&window, config).is_some())
}

/// Why no key may be sent to this window, if none may.
fn off_limits(window: &Window, config: &Config) -> Option<String> {
    let (class, program) = (window.class.to_lowercase(), window.program.to_lowercase());
    if window.fullscreen {
        return Some("a fullscreen window".into());
    }
    let game = config.games.iter().map(|g| g.to_lowercase()).any(|g| {
        let g = g.trim_end_matches(".exe");
        !g.is_empty() && (class.trim_end_matches(".exe") == g || program == g)
    });
    if game || class.starts_with("steam_app_") || class == "gamescope" || class.ends_with(".exe") {
        return Some(format!("{}, a game", window.class));
    }
    let ignored = |app: &String| !app.is_empty() && class.contains(&app.to_lowercase());
    config.ignored_apps.iter().any(ignored).then(|| format!("{}, which is on your list", window.class))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn some_windows_get_no_keys() {
        let mut config = Config::default();
        config.games = vec!["Osu.exe".into()];
        let window = |class: &str, fullscreen| Window {
            address: "0x1".into(),
            class: class.into(),
            program: "x".into(),
            fullscreen,
        };
        for class in ["steam_app_730", "gamescope", "osu", "Factorio.exe", "org.keepassxc.KeePassXC"] {
            assert!(off_limits(&window(class, false), &config).is_some(), "{class}");
        }
        assert!(off_limits(&window("firefox", true), &config).is_some());
        assert!(off_limits(&window("firefox", false), &config).is_none());
    }
}
