//! Starting with the desktop, through the autostart folder every Linux desktop reads,
//! and being in its menu.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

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
    let quoted = quote(&std::env::current_exe()?);
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Audio Cursor\nComment=Reads the selected text aloud\n\
         Exec=\"{quoted}\" daemon\nNoDisplay=true\n"
    );
    write(&file, &entry)
}

/// The app window's place in the menu, which it makes when it is opened.
pub fn add_to_menu() -> Result<()> {
    let data = dirs::data_dir().context("no data folder")?;
    let icon = data.join("icons/hicolor/scalable/apps/audio-cursor.svg");
    write(&icon, include_str!("../ui/logo.svg"))?;
    let exe = std::env::current_exe()?;
    // With TryExec, menus leave it out once the program is gone.
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Audio Cursor\nComment=Hear the text you select, in any app\n\
         Exec=\"{}\"\nTryExec={}\nIcon={}\nCategories=Utility;Accessibility;AudioVideo;Audio;\nStartupWMClass=audio-cursor\n",
        quote(&exe),
        exe.display(),
        icon.display()
    );
    write(&data.join("applications/audio-cursor.desktop"), &entry)
}

/// By the rules for .desktop files
fn quote(exe: &Path) -> String {
    let mut quoted = String::new();
    for c in exe.to_string_lossy().chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted
}

fn write(file: &Path, text: &str) -> Result<()> {
    if std::fs::read_to_string(file).is_ok_and(|old| old == text) {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().context("no folder")?)?;
    std::fs::write(file, text).with_context(|| format!("writing {}", file.display()))
}
