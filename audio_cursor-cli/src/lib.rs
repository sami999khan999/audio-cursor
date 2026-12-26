//! What the command, the background process and the app window share.

#[cfg(target_os = "linux")]
pub mod autostart;
#[cfg(windows)]
#[path = "autostart_windows.rs"]
pub mod autostart;
pub mod chunk;
pub mod config;
pub mod daemon;
pub mod edge;
pub mod engine;
pub mod export;
#[cfg(target_os = "linux")]
pub mod hyprland;
pub mod ipc;
pub mod library;
pub mod notify;
pub mod select;
pub mod sound;
pub mod token;
pub mod tui;
pub mod voices;
