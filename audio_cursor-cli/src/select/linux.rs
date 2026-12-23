//! Linux: every app publishes its selection, so nothing has to be copied and no
//! key is ever pressed for the user.

use super::{OnChange, Selection, wayland, x11};
use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::time::Duration;

pub enum Watcher {
    Wayland(Arc<wayland::Watcher>),
    X11(Arc<x11::Watcher>),
}

impl Watcher {
    pub fn start(on_change: OnChange) -> Result<Self> {
        let on_change = Arc::new(on_change);
        let wayland = wayland::Watcher::start(on_change.clone());
        match wayland {
            Ok(watcher) => Ok(Self::Wayland(watcher)),
            // GNOME's Wayland doesn't let programs see the selection, but shares it with X11.
            Err(wayland) => x11::Watcher::start(on_change)
                .map(Self::X11)
                .with_context(|| format!("no way to see the selection here (Wayland: {wayland:#})")),
        }
    }

    pub fn latest(&self) -> Result<Selection> {
        match self {
            Self::Wayland(watcher) => watcher.latest(),
            Self::X11(watcher) => watcher.latest(),
        }
    }
}

/// The class of the focused window, where the system tells.
pub fn focused_app() -> Option<String> {
    hyprland().or_else(x11::focused_app)
}

fn hyprland() -> Option<String> {
    let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let path = dirs::runtime_dir()?.join("hypr").join(instance).join(".socket.sock");
    let mut socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    socket.write_all(b"j/activewindow").ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    let window: serde_json::Value = serde_json::from_str(&answer).ok()?;
    Some(window["class"].as_str()?.to_string())
}
