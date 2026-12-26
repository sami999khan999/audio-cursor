//! The MP3s that were saved, and handing things to the rest of the system.

use crate::config::Config;
use crate::ipc::detach;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Saved {
    pub name: String,
    pub size: u64,
    /// How long it plays
    pub seconds: u64,
    /// Milliseconds since 1970
    pub at: Option<u64>,
}

/// How long an MP3 of ours plays: 96 kbit/s, or 48 for those saved by older versions.
fn play_time(path: &Path, size: u64) -> u64 {
    let mut head = [0; 3];
    let read = std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head));
    // The third byte of a frame starts with its bit rate; 10 stands for 96.
    let new = read.is_ok() && head[0] == 0xFF && head[2] >> 4 == 10;
    size / if new { 12_000 } else { 6_000 }
}

/// The MP3s in the export folder, the newest first.
pub fn saved() -> Result<Vec<Saved>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(Config::load()?.export_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(about) = entry.metadata() else { continue };
        if !about.is_file() || !name.to_lowercase().ends_with(".mp3") {
            continue;
        }
        let at = about.modified().ok().and_then(|t| Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64));
        let seconds = play_time(&entry.path(), about.len());
        files.push(Saved { name, size: about.len(), seconds, at });
    }
    files.sort_by_key(|file| std::cmp::Reverse(file.at));
    files.truncate(200);
    Ok(files)
}

/// Play one of the files `saved` lists, and nothing else.
pub fn play(name: &str) -> Result<()> {
    let plain = Path::new(name).file_name().is_some_and(|file| file == name);
    let path = Config::load()?.export_dir.join(name);
    ensure!(plain && name.to_lowercase().ends_with(".mp3") && path.is_file(), "{name} is not there any more");
    open(&path)
}

pub fn open_folder() -> Result<()> {
    let folder = Config::load()?.export_dir;
    std::fs::create_dir_all(&folder).with_context(|| format!("making {}", folder.display()))?;
    open(&folder)
}

/// Hand a file or folder to whatever the system opens it with.
fn open(path: &Path) -> Result<()> {
    let mut command = Command::new(if cfg!(windows) { "explorer" } else { "xdg-open" });
    detach(command.arg(path));
    command.spawn().with_context(|| format!("opening {}", path.display()))?;
    Ok(())
}

/// What a text file holds, if it is one.
pub fn text_file(path: &Path) -> Result<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?.len() > 2_000_000 {
        bail!("{name} is too large: 2 MB of text is the most");
    }
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') && !text.starts_with("%PDF") => Ok(text),
        _ => bail!("{name} is not a text file"),
    }
}

/// The file somebody means who types `text`, or drops a file on a terminal.
pub fn as_path(text: &str) -> Option<PathBuf> {
    let text = text.trim().trim_matches(['"', '\'']);
    let text = text.strip_prefix("file://").unwrap_or(text);
    if text.is_empty() || text.contains('\n') || text.len() > 4096 {
        return None;
    }
    let path = match text.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None => PathBuf::from(text),
    };
    // A lone word is a word, even if there is a file called that.
    (path.components().count() > 1 && path.is_file()).then_some(path)
}

/// Seconds it takes to say `text`, near enough.
pub fn seconds(text: &str, speed: f32) -> f32 {
    let letters: f32 = text
        .chars()
        // Chinese, Japanese and Korean say more with a letter.
        .map(|c| if matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}') { 3.0 } else { 1.0 })
        .sum();
    letters / 15.0 / speed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_how_long_an_mp3_plays() {
        let file = std::env::temp_dir().join(format!("audio-cursor-{}.mp3", std::process::id()));
        for (rate, seconds) in [(0xA4, 10), (0x64, 20)] {
            std::fs::write(&file, [0xFF, 0xF3, rate, 0xC4]).unwrap();
            assert_eq!(play_time(&file, 120_000), seconds);
        }
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn tells_a_path_from_a_text() {
        let file = format!("{}/Cargo.toml", env!("CARGO_MANIFEST_DIR"));
        for typed in [file.clone(), format!("'{file}' "), format!("file://{file}")] {
            assert_eq!(as_path(&typed), Some(PathBuf::from(&file)));
        }
        for typed in ["", "Cargo.toml", "and/or", "/nowhere/at/all.txt"] {
            assert_eq!(as_path(typed), None, "{typed}");
        }
        assert!(text_file(Path::new(&file)).unwrap().contains("audio-cursor"));
        assert!(text_file(&Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/logo.ico")).is_err());
    }
}
