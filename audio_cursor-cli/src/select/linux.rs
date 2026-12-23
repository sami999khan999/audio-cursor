//! Linux: apps publish their selection, so mostly nothing has to be copied. On
//! Hyprland those that don't are asked to copy it (see `copy`).

use super::{OnChange, Selection, copy, wayland, x11};
use crate::config::Config;
use anyhow::{Context, Result};
use std::sync::Arc;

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

    /// What is selected in the focused app, for a hotkey.
    pub fn selected(&self, config: &Config) -> Result<Selection> {
        match self {
            Self::Wayland(watcher) if crate::hyprland::running() => copy::selected(watcher, config),
            _ => self.latest(),
        }
    }

    /// Keep what we put back on the clipboard there after we are gone.
    pub fn leave(&self) {
        if let Self::Wayland(watcher) = self {
            watcher.hand_over();
        }
    }

    pub fn latest(&self) -> Result<Selection> {
        match self {
            Self::Wayland(watcher) => watcher.latest(),
            Self::X11(watcher) => watcher.latest(),
        }
    }
}

pub use super::copy::do_not_disturb;

/// The class of the focused window, where the system tells.
pub fn focused_app() -> Option<String> {
    hyprland().or_else(x11::focused_app)
}

fn hyprland() -> Option<String> {
    Some(crate::hyprland::active_window().ok()??.class)
}
