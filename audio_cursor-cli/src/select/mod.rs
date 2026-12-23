//! What is selected in whatever app is in use, and which app that is.

#[cfg(target_os = "linux")]
mod copy;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
pub use linux::{Watcher, do_not_disturb, focused_app};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{Watcher, do_not_disturb, focused_app, run_hotkeys, valid_hotkey};

/// Text longer than this is cut: it would take most of a day to read.
pub const MAX_BYTES: usize = 1 << 20;

#[derive(Debug, Clone)]
pub struct Selection {
    pub text: String,
    /// Goes up with every change, so an old selection can be told from a new one.
    pub change: u64,
}

pub type OnChange = Box<dyn Fn() + Send + Sync>;

fn cut(mut text: String) -> String {
    text.truncate(text.floor_char_boundary(MAX_BYTES));
    text
}
