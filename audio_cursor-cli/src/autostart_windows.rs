//! Starting at login, through the user's own Run key, and being in the Start menu.
//! Windows' own tools do the writing: it happens seldom, and needs no more code here.

use anyhow::{Context, Result, bail};
use std::os::windows::process::CommandExt;
use std::process::Command;

const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Audio Cursor";
const NO_WINDOW: u32 = 0x0800_0000;

/// Make it so. Also run at each start, as an update can move the program.
pub fn set(on: bool) -> Result<()> {
    let mut reg = Command::new("reg");
    reg.creation_flags(NO_WINDOW);
    if !on {
        // It fails if there is nothing to delete, which is just as well.
        reg.args(["delete", RUN, "/v", NAME, "/f"]).output()?;
        return Ok(());
    }
    // Not the reader itself: that is a console program, and would open a console.
    let command = format!("\"{}\" --background", crate::ipc::app()?.display());
    let done = reg.args(["add", RUN, "/v", NAME, "/t", "REG_SZ", "/d", &command, "/f"]).output()?;
    if !done.status.success() {
        bail!("{}", String::from_utf8_lossy(&done.stderr).trim());
    }
    Ok(())
}

/// The app window's place in the Start menu, which it makes when it is opened.
pub fn add_to_menu() -> Result<()> {
    let exe = std::env::current_exe()?;
    let folder = dirs::data_local_dir().context("no data folder")?.join("audio-cursor");
    let made_for = folder.join("start-menu.txt");
    let here = exe.display().to_string();
    if std::fs::read_to_string(&made_for).is_ok_and(|old| old == here) {
        return Ok(());
    }
    std::fs::create_dir_all(&folder)?;
    let icon = folder.join("audio-cursor.ico");
    std::fs::write(&icon, include_bytes!("../ui/logo.ico"))?;
    let link = dirs::data_dir()
        .context("no data folder")?
        .join(r"Microsoft\Windows\Start Menu\Programs\Audio Cursor.lnk");
    // The paths go in as variables, so nothing in them is taken for code.
    let done = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command"])
        .arg(
            "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:AC_LINK); $s.TargetPath = $env:AC_EXE; \
             $s.IconLocation = $env:AC_ICON; $s.Description = 'Hear the text you select, in any app'; $s.Save()",
        )
        .envs([("AC_LINK", &link), ("AC_EXE", &exe), ("AC_ICON", &icon)])
        .creation_flags(NO_WINDOW)
        .output()?;
    if !done.status.success() {
        bail!("{}", String::from_utf8_lossy(&done.stderr).trim());
    }
    Ok(std::fs::write(made_for, here)?)
}
