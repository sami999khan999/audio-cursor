//! Desktop notifications: what went wrong, and how the saving of an MP3 goes when no window shows it.

use crate::daemon::Memory;
use std::sync::Mutex;
use std::time::Duration;

/// Say it once. On Windows this takes as long as the message is up.
pub fn notify(message: &str) {
    if send(&Note { text: message, ..Note::default() }).is_none() {
        eprintln!("audio-cursor: {message}");
    }
}

#[derive(Default)]
#[cfg_attr(windows, allow(dead_code))]
struct Note<'a> {
    text: &'a str,
    /// The one this takes the place of, where notifications have numbers
    old: Option<u32>,
    percent: Option<usize>,
    /// Gone at once: there is nothing more to say.
    over: bool,
}

/// From the press of the key to the finished file: one notification that is kept up to date.
pub fn saving(memory: &Mutex<Memory>) {
    let before = memory.lock().unwrap().exported;
    let mut old = None;
    let mut told = None;
    loop {
        let (export, watched, name) = {
            let memory = memory.lock().unwrap();
            (memory.export, memory.is_watched(), memory.export_name.clone())
        };
        let Some((done, total)) = export else { break };
        let percent = (done * 100).checked_div(total).unwrap_or(0);
        if !watched && told != Some((percent, name.clone())) && (cfg!(target_os = "linux") || told.is_none()) {
            let text = if name.is_empty() { "Saving an MP3…".into() } else { format!("Saving {name}") };
            let sent = send(&Note { text: &text, old, percent: Some(percent), over: false });
            old = sent.or(old);
            told = Some((percent, name));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let (ended, watched, name, problem) = {
        let memory = memory.lock().unwrap();
        (memory.exported != before, memory.is_watched(), memory.export_name.clone(), memory.export_problem.clone())
    };
    if !ended {
        // There was nothing to save, which whoever asked is told.
        if old.is_some() {
            send(&Note { text: "Nothing to save", old, over: true, ..Note::default() });
        }
    } else if !watched || old.is_some() {
        saved(&name, &problem, old);
    }
}

#[cfg(target_os = "linux")]
fn command(note: &Note) -> std::process::Command {
    let mut command = std::process::Command::new("notify-send");
    command.args(["--app-name=Audio Cursor", "--icon=audio-cursor", "--print-id"]);
    let time = match note {
        Note { over: true, .. } => 1,
        Note { percent: Some(_), .. } => 60_000,
        _ => 5000,
    };
    command.arg(format!("--expire-time={time}"));
    if let Some(old) = note.old {
        command.arg(format!("--replace-id={old}"));
    }
    if let Some(percent) = note.percent {
        command.args([format!("--hint=int:value:{percent}"), "--transient".into()]);
    }
    command.args(["--", "Audio Cursor", note.text]);
    command.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    command
}

/// The notification's number
#[cfg(target_os = "linux")]
fn send(note: &Note) -> Option<u32> {
    let output = command(note).output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// The end of it, with buttons to hear the file and to see it
#[cfg(target_os = "linux")]
fn saved(name: &str, problem: &str, old: Option<u32>) {
    let failed = !problem.is_empty() && !problem.contains("missing");
    let text = if failed {
        format!("The MP3 could not be saved: {problem}")
    } else if problem.is_empty() {
        format!("Saved {name}")
    } else {
        format!("Saved {name}, but {problem}")
    };
    let mut args = command(&Note { text: &text, old, ..Note::default() });
    if failed {
        let _ = args.output();
        return;
    }
    // This one waits until the notification has gone.
    let mut asking = std::process::Command::new("notify-send");
    asking.args(["--action=play=Play", "--action=folder=Open the folder"]).args(args.get_args());
    asking.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    let Ok(output) = asking.output() else { return };
    let answer = String::from_utf8_lossy(&output.stdout).into_owned();
    let _ = match answer.lines().last() {
        Some("play") => crate::library::play(name),
        Some("folder") => crate::library::open_folder(),
        _ => Ok(()),
    };
}

/// A message from the notification area, which Windows shows as a notification.
#[cfg(windows)]
fn send(note: &Note) -> Option<u32> {
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, IDI_INFORMATION, LoadIconW};
    if note.over || crate::select::do_not_disturb(&crate::config::Config::load().unwrap_or_default()) {
        return None;
    }
    fn put<const N: usize>(place: &mut [u16; N], text: &str) {
        let wide: Vec<u16> = text.encode_utf16().take(N - 1).collect();
        place[..wide.len()].copy_from_slice(&wide);
    }
    let class: Vec<u16> = "STATIC".encode_utf16().chain([0]).collect();
    // SAFETY: plain calls with a structure that says its own size; the window is made and destroyed here.
    unsafe {
        let none = std::ptr::null_mut();
        let window = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, none, none, std::ptr::null());
        if window.is_null() {
            return None;
        }
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = window;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_INFO | NIF_TIP;
        data.hIcon = LoadIconW(none, IDI_INFORMATION);
        data.dwInfoFlags = NIIF_INFO;
        put(&mut data.szTip, "Audio Cursor");
        put(&mut data.szInfoTitle, "Audio Cursor");
        put(&mut data.szInfo, note.text);
        let shown = Shell_NotifyIconW(NIM_ADD, &data) != 0;
        if shown {
            // It goes when its icon does.
            std::thread::sleep(Duration::from_secs(if note.percent.is_some() { 2 } else { 6 }));
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
        DestroyWindow(window);
        shown.then_some(0)
    }
}

#[cfg(windows)]
fn saved(name: &str, problem: &str, _old: Option<u32>) {
    let text = if problem.is_empty() { format!("Saved {name}") } else { format!("{name}: {problem}") };
    notify(&text);
}
