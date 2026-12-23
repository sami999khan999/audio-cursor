//! Saves a text as one MP3, by the browser extension's rules: a few connections
//! at once, retired before they slow down; failed parts retried, then split,
//! then skipped and reported, so one bad passage can't lose the rest.

use crate::chunk::{chunk_text, looks_like_markdown};
use crate::config::Config;
use crate::edge::{Event, Session, Voice};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PART_SIZE: usize = 800;
const SPLIT_SIZE: usize = 300;
const LANES: usize = 4;
const RECYCLE_AFTER: usize = 25;
const RETRY_PAUSES: [u64; 2] = [400, 1200];
const PART_BUDGET: Duration = Duration::from_secs(75);

pub struct Outcome {
    pub path: PathBuf,
    pub parts: usize,
    /// Numbers of the parts that could not be spoken, from 1.
    pub skipped: Vec<usize>,
}

impl Outcome {
    pub fn describe(&self) -> String {
        let path = self.path.display();
        match self.skipped.len() {
            0 => format!("Saved {path}"),
            n => format!("Saved {path}, but {n} of {} parts could not be spoken and are missing", self.parts),
        }
    }
}

pub fn export(text: &str, config: &Config, path: &Path, progress: &(dyn Fn(usize, usize) + Sync)) -> Result<Outcome> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let markdown = config.markdown && looks_like_markdown(&text);
    let parts: Vec<String> = chunk_text(&text, PART_SIZE, config.speak_code, markdown)
        .into_iter()
        .map(|c| c.spoken)
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .collect();
    if parts.is_empty() {
        bail!("there is nothing to read in that");
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }

    let voice = config.voice();
    let audio = Mutex::new(vec![None; parts.len()]);
    let last_error = Mutex::new(None);
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    progress(0, parts.len());
    std::thread::scope(|scope| {
        for _ in 0..LANES.min(parts.len()) {
            scope.spawn(|| {
                let mut lane = Lane { session: None, spoken: 0 };
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(part) = parts.get(i) else { break };
                    match lane.part(part, &voice) {
                        Ok(bytes) => audio.lock().unwrap()[i] = Some(bytes),
                        Err(e) => *last_error.lock().unwrap() = Some(e),
                    }
                    progress(done.fetch_add(1, Ordering::Relaxed) + 1, parts.len());
                }
            });
        }
    });

    let audio = audio.into_inner().unwrap();
    let skipped: Vec<usize> =
        audio.iter().enumerate().filter(|(_, a)| a.is_none()).map(|(i, _)| i + 1).collect();
    if skipped.len() == parts.len() {
        return Err(last_error.into_inner().unwrap().context("no reason given")?);
    }
    let bytes: Vec<u8> = audio.into_iter().flatten().flatten().collect();
    let temporary = path.with_extension("mp3.part");
    std::fs::write(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, path))
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(Outcome { path: path.to_path_buf(), parts: parts.len(), skipped })
}

struct Lane {
    session: Option<Session>,
    spoken: usize,
}

impl Lane {
    fn part(&mut self, text: &str, voice: &Voice) -> Result<Vec<u8>> {
        let deadline = Instant::now() + PART_BUDGET;
        let error = match self.with_retries(text, voice, deadline) {
            Ok(bytes) => return Ok(bytes),
            Err(e) => e,
        };
        let pieces = chunk_text(text, SPLIT_SIZE, false, false);
        if pieces.len() < 2 || Instant::now() >= deadline {
            return Err(error);
        }
        let mut all = Vec::new();
        for piece in pieces.iter().filter(|p| p.spoken.chars().any(char::is_alphanumeric)) {
            all.extend(self.with_retries(&piece.spoken, voice, deadline)?);
        }
        Ok(all)
    }

    fn with_retries(&mut self, text: &str, voice: &Voice, deadline: Instant) -> Result<Vec<u8>> {
        let mut attempt = 0;
        loop {
            let error = match self.once(text, voice, deadline) {
                Ok(bytes) => return Ok(bytes),
                Err(e) => e,
            };
            self.session = None;
            if attempt == RETRY_PAUSES.len() || Instant::now() >= deadline {
                return Err(error);
            }
            std::thread::sleep(Duration::from_millis(RETRY_PAUSES[attempt]));
            attempt += 1;
        }
    }

    fn once(&mut self, text: &str, voice: &Voice, deadline: Instant) -> Result<Vec<u8>> {
        if self.spoken >= RECYCLE_AFTER {
            self.session = None;
        }
        if self.session.is_none() {
            self.session = Some(Session::open()?);
            self.spoken = 0;
        }
        let mut bytes = Vec::new();
        let late = || Instant::now() >= deadline;
        self.session.as_mut().unwrap().speak(text, voice, &late, &mut |event| {
            if let Event::Audio(audio) = event {
                bytes.extend_from_slice(audio);
            }
        })?;
        self.spoken += 1;
        Ok(bytes)
    }
}

/// A free name in `dir`, made from the first words of the text.
pub fn name_for(text: &str, dir: &Path) -> PathBuf {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
        .filter(|w| !w.is_empty())
        .take(6)
        .collect();
    let mut stem: String = words.join(" ").chars().take(60).collect();
    if stem.is_empty() {
        stem = "Audio Cursor".into();
    }
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{stem}.mp3") } else { format!("{stem} ({n}).mp3") }))
        .find(|path| !path.exists())
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe() {
        let dir = Path::new("/nonexistent");
        assert_eq!(name_for("../../etc/passwd: the file, of users!", dir), dir.join("etcpasswd the file of users.mp3"));
        assert_eq!(name_for("...", dir), dir.join("Audio Cursor.mp3"));
    }
}
