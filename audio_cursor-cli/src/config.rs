//! The settings file, `config.toml`. Everything writes it whole; the running
//! daemon picks up a change the next time it is asked for anything.

use crate::edge::Voice;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Reads when asked, by hotkey or command.
    Hotkey,
    /// Reads whatever is selected, as soon as it is.
    Auto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub voice: String,
    pub speed: f32,
    pub pitch: f32,
    pub mode: Mode,
    /// Automatic mode waits this long after the selection last changed.
    pub auto_delay_ms: u64,
    pub auto_min_chars: usize,
    /// Automatic mode stays silent in these (window class, or program name on Windows).
    pub ignored_apps: Vec<String>,
    /// Windows: no key is ever sent to these programs.
    pub games: Vec<String>,
    /// Say `===` as "strictly equals" and drop brackets.
    pub speak_code: bool,
    /// Read Markdown as prose.
    pub markdown: bool,
    pub export_dir: PathBuf,
    /// Linux: run the background process from login on, so the hotkeys are always there.
    pub start_at_login: bool,
    pub hotkeys: Hotkeys,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hotkeys {
    pub read: String,
    pub pause: String,
    pub export: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        let [read, pause, export] = if cfg!(windows) {
            ["Ctrl+Alt+R", "Ctrl+Alt+P", "Ctrl+Alt+M"]
        } else {
            ["Super+R", "Super+Shift+R", "Super+Shift+E"]
        };
        Self { read: read.into(), pause: pause.into(), export: export.into() }
    }
}

impl Default for Config {
    fn default() -> Self {
        let list = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        Self {
            voice: "en-US-JennyNeural".into(),
            speed: 1.0,
            pitch: 1.0,
            mode: Mode::Hotkey,
            auto_delay_ms: 600,
            auto_min_chars: 12,
            ignored_apps: list(&["keepassxc", "bitwarden", "1password", "proton-pass", "seahorse", "enpass"]),
            games: Vec::new(),
            speak_code: false,
            markdown: true,
            export_dir: dirs::audio_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_default()
                .join("Audio Cursor"),
            start_at_login: false,
            hotkeys: Hotkeys::default(),
        }
    }
}

pub fn path() -> PathBuf {
    match std::env::var_os("AUDIO_CURSOR_CONFIG") {
        Some(path) => path.into(),
        None => dirs::config_dir().unwrap_or_default().join("audio-cursor").join("config.toml"),
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = path();
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let config: Self =
            toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
        Ok(config.clamped())
    }

    pub fn save(&self) -> Result<()> {
        let path = path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("toml.new");
        std::fs::write(&temporary, toml::to_string_pretty(self)?)?;
        std::fs::rename(&temporary, &path).with_context(|| format!("writing {}", path.display()))
    }

    pub fn clamped(mut self) -> Self {
        let round = |x: f32| (x * 100.0).round() / 100.0;
        self.speed = round(self.speed.clamp(0.5, 2.0));
        self.pitch = round(self.pitch.clamp(0.0, 2.0));
        self.auto_delay_ms = self.auto_delay_ms.clamp(100, 10_000);
        self
    }

    pub fn voice(&self) -> Voice {
        Voice { id: self.voice.clone(), speed: self.speed, pitch: self.pitch }
    }

    /// Change one setting by the name it has in the file.
    pub fn set(&self, key: &str, value: &str) -> Result<Self> {
        if key == "voice" && !crate::voices::all().iter().any(|v| v.id == value) {
            bail!("no voice called {value}: see `audio-cursor voices`");
        }
        #[cfg(windows)]
        let valid = crate::select::valid_hotkey(value);
        #[cfg(target_os = "linux")]
        let valid = crate::hyprland::valid(value);
        if key.starts_with("hotkeys.") && !valid {
            bail!("a hotkey needs Ctrl, Alt, Shift or Super and one more key, like Ctrl+Alt+R");
        }
        let mut table = toml::Table::try_from(self)?;
        let (parent, name) = match key.split_once('.') {
            Some((parent, name)) => (
                table.get_mut(parent).and_then(|t| t.as_table_mut()).with_context(|| format!("no setting called {key}"))?,
                name,
            ),
            None => (&mut table, key),
        };
        let slot = parent.get_mut(name).with_context(|| format!("no setting called {key}"))?;
        *slot = match slot {
            toml::Value::String(_) => value.into(),
            toml::Value::Float(_) => value.parse::<f64>().context("that needs a number")?.into(),
            toml::Value::Integer(_) => value.parse::<i64>().context("that needs a whole number")?.into(),
            toml::Value::Boolean(_) => value.parse::<bool>().context("that needs true or false")?.into(),
            toml::Value::Array(_) => value
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| toml::Value::from(s.to_string()))
                .collect::<Vec<_>>()
                .into(),
            _ => bail!("{key} is a group of settings: use {key}.<name>"),
        };
        let config: Self = table.try_into().with_context(|| format!("{value} is not right for {key}"))?;
        Ok(config.clamped())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_the_file() {
        let config = Config::default();
        assert_eq!(toml::from_str::<Config>(&toml::to_string_pretty(&config).unwrap()).unwrap(), config);
        assert_eq!(toml::from_str::<Config>("speed = 1.5").unwrap().voice, config.voice);
        assert!(toml::from_str::<Config>("sped = 1.5").is_err());
    }

    #[test]
    fn sets_by_name() {
        let config = Config::default();
        assert_eq!(config.set("speed", "9").unwrap().speed, 2.0);
        assert_eq!(config.set("mode", "auto").unwrap().mode, Mode::Auto);
        assert_eq!(config.set("hotkeys.read", "Alt+X").unwrap().hotkeys.read, "Alt+X");
        assert_eq!(config.set("ignored_apps", "a, b").unwrap().ignored_apps, ["a", "b"]);
        for (key, value) in [("mode", "loud"), ("voice", "nobody"), ("nope", "1"), ("hotkeys", "x"), ("speed", "x")] {
            assert!(config.set(key, value).is_err(), "{key}={value}");
        }
    }
}
