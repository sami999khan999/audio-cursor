//! Hotkeys on Hyprland, asked for while it runs, so nobody has to edit its config.
//!
//! They last until Hyprland reloads its config, so they are set again after that,
//! and are taken back when the background process is told to quit.

use crate::config::Hotkeys;
use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Starts the description of every hotkey of ours, to know it by.
const MARK: &str = "Audio Cursor: ";

fn socket(name: &str) -> Option<PathBuf> {
    let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let path = dirs::runtime_dir()?.join("hypr").join(instance).join(name);
    path.exists().then_some(path)
}

pub fn running() -> bool {
    socket(".socket.sock").is_some()
}

pub fn ask(request: &str) -> Result<String> {
    let mut stream = UnixStream::connect(socket(".socket.sock").context("Hyprland is not running")?)?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(request.as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

pub struct Window {
    pub address: String,
    pub class: String,
    /// The name of the program it belongs to.
    pub program: String,
    pub fullscreen: bool,
}

pub fn active_window() -> Result<Option<Window>> {
    let window: serde_json::Value = serde_json::from_str(&ask("j/activewindow")?)?;
    // To try another window without taking the focus from whoever is working here
    #[cfg(debug_assertions)]
    let window = match std::env::var("AUDIO_CURSOR_TEST_WINDOW") {
        Ok(address) => {
            let all: Vec<serde_json::Value> = serde_json::from_str(&ask("j/clients")?)?;
            all.into_iter().find(|w| w["address"] == address.as_str()).context("no such window")?
        }
        Err(_) => window,
    };
    let Some(address) = window["address"].as_str() else { return Ok(None) };
    // It becomes part of a command.
    if !address.strip_prefix("0x").is_some_and(|a| a.chars().all(|c| c.is_ascii_hexdigit())) {
        bail!("Hyprland gave an odd window address");
    }
    let program = std::fs::read_link(format!("/proc/{}/exe", window["pid"]))
        .ok()
        .and_then(|path| Some(path.file_name()?.to_string_lossy().trim_end_matches(" (deleted)").to_string()));
    Ok(Some(Window {
        address: address.into(),
        class: window["class"].as_str().unwrap_or("").into(),
        program: program.unwrap_or_default(),
        // 1 is only maximized.
        fullscreen: window["fullscreen"].as_u64().unwrap_or(0) >= 2,
    }))
}

/// Press a key in one window, wherever the focus is by now.
pub fn send_key(window: &Window, modifiers: &str, key: &str) -> Result<()> {
    let target = format!("address:{}", window.address);
    let answer = ask(&format!(
        "/eval hl.dispatch(hl.dsp.send_shortcut({{ mods = {}, key = {}, window = {} }}))",
        lua(modifiers),
        lua(key),
        lua(&target)
    ))?;
    if answer.trim() != "ok" {
        let answer = ask(&format!("/dispatch sendshortcut {modifiers},{key},{target}"))?;
        if answer.trim() != "ok" {
            bail!("Hyprland would not pass on the copy key: {}", answer.trim());
        }
    }
    Ok(())
}

/// Whether apps are kept from sharing what is selected.
pub fn blocks_selections() -> bool {
    let option = || -> Option<serde_json::Value> {
        serde_json::from_str(&ask("j/getoption misc:middle_click_paste").ok()?).ok()
    };
    option().is_some_and(|o| o["bool"] == false || o["int"] == 0)
}

static FOCUS_CHANGED: Mutex<Option<Instant>> = Mutex::new(None);

/// When the focus last went to another window, if it has since we started.
pub fn last_focus_change() -> Option<Instant> {
    *FOCUS_CHANGED.lock().unwrap()
}

/// Follow the focus, and run `on_reload` each time Hyprland has read its config again.
pub fn watch(on_reload: impl Fn() + Send + 'static) {
    let Some(stream) = socket(".socket2.sock").and_then(|path| UnixStream::connect(path).ok()) else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(stream).split(b'\n').map_while(Result::ok) {
            if line.starts_with(b"activewindowv2>>") {
                *FOCUS_CHANGED.lock().unwrap() = Some(Instant::now());
            }
            if line.starts_with(b"configreloaded>>") {
                std::thread::sleep(Duration::from_millis(200));
                on_reload();
            }
        }
    });
}

#[derive(Debug, PartialEq)]
struct Keys {
    modifiers: Vec<&'static str>,
    mask: u64,
    key: String,
}

/// `Super+Shift+R`, or None for something that isn't a hotkey.
fn parse(keys: &str) -> Option<Keys> {
    let mut parts: Vec<&str> = keys.split('+').map(str::trim).collect();
    let key = parts.pop()?.to_uppercase();
    // It becomes part of a line of config, so nothing but a key's name will do.
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let (mut modifiers, mut mask) = (Vec::new(), 0);
    for part in parts {
        let (name, bit) = match part.to_uppercase().as_str() {
            "SUPER" | "WIN" | "META" => ("SUPER", 64),
            "CTRL" | "CONTROL" => ("CTRL", 4),
            "ALT" => ("ALT", 8),
            "SHIFT" => ("SHIFT", 1),
            _ => return None,
        };
        modifiers.push(name);
        mask |= bit;
    }
    // A bare letter would be taken from every app.
    (mask != 0).then_some(Keys { modifiers, mask, key })
}

pub fn valid(keys: &str) -> bool {
    keys.is_empty() || parse(keys).is_some()
}

fn lua(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Keys {
    fn lua_name(&self) -> String {
        format!("{} + {}", self.modifiers.join(" + "), self.key)
    }

    fn bind(&self, command: &str, description: &str) -> Result<()> {
        let answer = ask(&format!(
            "/eval hl.bind({}, hl.dsp.exec_cmd({}), {{ description = {} }})",
            lua(&self.lua_name()),
            lua(command),
            lua(description)
        ))?;
        if answer.trim() == "ok" {
            return Ok(());
        }
        // A Hyprland with the older config language
        let answer = ask(&format!(
            "/keyword bindd {},{},{description},exec,{command}",
            self.modifiers.join(" "),
            self.key
        ))?;
        if answer.trim() != "ok" {
            bail!("Hyprland did not take {}: {}", self.lua_name(), answer.trim());
        }
        Ok(())
    }

    fn unbind(&self) -> Result<()> {
        if ask(&format!("/eval hl.unbind({})", lua(&self.lua_name())))?.trim() != "ok" {
            ask(&format!("/keyword unbind {},{}", self.modifiers.join(" "), self.key))?;
        }
        Ok(())
    }
}

fn binds() -> Result<Vec<serde_json::Value>> {
    Ok(serde_json::from_str(&ask("j/binds")?)?)
}

fn is_ours(bind: &serde_json::Value) -> bool {
    bind["description"].as_str().is_some_and(|d| d.starts_with(MARK))
}

fn uses(bind: &serde_json::Value, keys: &Keys) -> bool {
    bind["modmask"] == keys.mask
        && bind["submap"].as_str().unwrap_or("").is_empty()
        && bind["key"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(&keys.key))
}

/// Take back every hotkey of ours.
pub fn clear() -> Result<()> {
    const MODIFIERS: [(&str, u64); 4] = [("SUPER", 64), ("CTRL", 4), ("ALT", 8), ("SHIFT", 1)];
    for bind in binds()?.iter().filter(|b| is_ours(b)) {
        let mask = bind["modmask"].as_u64().unwrap_or(0);
        let modifiers = MODIFIERS.iter().filter(|(_, bit)| mask & bit != 0).map(|(name, _)| *name).collect();
        let key = bind["key"].as_str().unwrap_or("").to_uppercase();
        Keys { modifiers, mask, key }.unbind()?;
    }
    Ok(())
}

/// Set the hotkeys. Gives back those that something else has already.
pub fn set(hotkeys: &Hotkeys) -> Result<Vec<String>> {
    clear()?;
    let taken = binds()?;
    let exe = std::env::current_exe()?;
    let exe = format!("'{}'", exe.to_string_lossy().replace('\'', "'\\''"));
    let mut refused = Vec::new();
    for (keys, command, what) in [
        (&hotkeys.read, "read", "read the selection, or stop"),
        (&hotkeys.pause, "toggle --selection", "pause or resume, or read a new selection"),
        (&hotkeys.export, "export", "save the selection as MP3"),
    ] {
        let Some(parsed) = parse(keys) else { continue };
        if taken.iter().any(|bind| uses(bind, &parsed)) {
            refused.push(keys.clone());
        } else {
            parsed.bind(&format!("{exe} {command}"), &format!("{MARK}{what}"))?;
        }
    }
    Ok(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys_are_read_strictly() {
        let keys = parse("Super + shift+r").unwrap();
        assert_eq!((keys.mask, keys.lua_name().as_str()), (65, "SUPER + SHIFT + R"));
        for bad in ["R", "Shift+", "Super+R\") os.exit(", "Hyper+R", "Super+a,b"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        assert!(valid("") && !valid("R"));
        assert_eq!(lua(r#"a"b\"#), r#""a\"b\\""#);
    }
}
