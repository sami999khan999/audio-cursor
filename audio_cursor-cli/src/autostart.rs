//! Starting with the desktop, through the autostart folder every Linux desktop reads.

use anyhow::{Context, Result};
use std::path::PathBuf;

fn file() -> Result<PathBuf> {
    Ok(dirs::config_dir().context("no config folder")?.join("autostart").join("audio-cursor.desktop"))
}

/// Make it so. Also run at each start, as an update can move the program.
pub fn set(on: bool) -> Result<()> {
    let file = file()?;
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    // Quoted by the rules for .desktop files
    let mut quoted = String::new();
    for c in exe.to_string_lossy().chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Audio Cursor\nComment=Reads the selected text aloud\n\
         Exec=\"{quoted}\" daemon\nNoDisplay=true\n"
    );
    if std::fs::read_to_string(&file).is_ok_and(|old| old == entry) {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(&file, entry).with_context(|| format!("writing {}", file.display()))
}
