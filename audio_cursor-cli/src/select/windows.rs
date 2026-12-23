//! Windows: apps don't publish their selection, so it is copied for a moment and
//! the clipboard put back.
//!
//! Copying means sending keys, and that is the one thing here an anti-cheat could
//! mind. So none are sent while a fullscreen program or a listed game is in
//! front, there is no keyboard hook, and nothing touches another process beyond
//! asking its name.

use super::{OnChange, Selection, cut};
use crate::config::{Config, Hotkeys};
use anyhow::{Context, Result, bail};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData, IsClipboardFormatAvailable,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::{
    CF_BITMAP, CF_ENHMETAFILE, CF_METAFILEPICT, CF_OWNERDISPLAY, CF_PALETTE, CF_UNICODETEXT,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, SendInput, UnregisterHotKey, VK_C, VK_CONTROL, VK_INSERT,
    VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::{
    QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetMessageW, GetWindowRect, GetWindowThreadProcessId, MSG, WM_HOTKEY,
};

/// Terminals copy with Ctrl+Insert: Ctrl+C would interrupt what is running.
const TERMINALS: [&str; 10] = [
    "windowsterminal", "conhost", "openconsole", "cmd", "powershell", "pwsh", "alacritty", "wezterm-gui", "mintty",
    "kitty",
];

pub struct Watcher {
    /// The clipboard's number after we last touched it ourselves.
    ours: std::sync::Arc<AtomicU32>,
}

impl Watcher {
    pub fn start(on_change: OnChange) -> Result<Self> {
        let ours = std::sync::Arc::new(AtomicU32::new(sequence()));
        let watched = ours.clone();
        std::thread::spawn(move || {
            let mut last = sequence();
            loop {
                std::thread::sleep(Duration::from_millis(200));
                let current = sequence();
                if current != last {
                    last = current;
                    if current != watched.load(Ordering::SeqCst) {
                        on_change();
                    }
                }
            }
        });
        Ok(Self { ours })
    }

    /// What was last copied, for automatic mode: no key is sent.
    pub fn latest(&self) -> Result<Selection> {
        let clipboard = Clipboard::open()?;
        if clipboard.is_secret() {
            bail!("that came from a password manager");
        }
        let text = clipboard.text().filter(|t| !t.trim().is_empty()).context("nothing was copied")?;
        Ok(Selection { text: cut(text), change: sequence() as u64 })
    }

    /// What is selected in the focused app, for a hotkey.
    pub fn selected(&self, config: &Config) -> Result<Selection> {
        let app = focused_app().unwrap_or_default();
        if let Some(reason) = off_limits(&app, config) {
            bail!("no keys are sent to {reason}: copy the text first, or leave it");
        }
        release_modifiers()?;
        let saved = Clipboard::open()?.save();
        let before = sequence();
        let key = if TERMINALS.contains(&app.to_lowercase().as_str()) { VK_INSERT } else { VK_C };
        // Asked again right before the keys go out: another window may have come to the front.
        if focused_app().unwrap_or_default() != app {
            bail!("another window came to the front");
        }
        press_with_ctrl(key)?;

        let deadline = Instant::now() + Duration::from_millis(700);
        while sequence() == before {
            if Instant::now() > deadline {
                bail!("nothing is selected");
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        // Some apps fill the clipboard in steps.
        std::thread::sleep(Duration::from_millis(40));
        let clipboard = Clipboard::open()?;
        let text = clipboard.text();
        clipboard.restore(&saved);
        drop(clipboard);
        self.ours.store(sequence(), Ordering::SeqCst);
        let text = text.filter(|t| !t.trim().is_empty()).context("nothing is selected")?;
        Ok(Selection { text: cut(text), change: sequence() as u64 })
    }
}

fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The program in front, without its folder or `.exe`.
pub fn focused_app() -> Option<String> {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut id);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let mut name = [0u16; 1024];
        let mut length = name.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut length);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&name[..length as usize]);
        Some(std::path::Path::new(&path).file_stem()?.to_string_lossy().into_owned())
    }
}

/// Whether the window in front is one to leave alone altogether.
pub fn do_not_disturb(config: &Config) -> bool {
    off_limits(&focused_app().unwrap_or_default(), config).is_some()
}

/// Why no key may be sent to the program in front, if none may.
fn off_limits(app: &str, config: &Config) -> Option<String> {
    let bare = |name: &str| name.to_lowercase().trim_end_matches(".exe").to_string();
    if app.is_empty() {
        return Some("a program that won't say what it is".into());
    }
    if config.games.iter().any(|game| bare(game) == bare(app)) {
        return Some(format!("{app}, which is in your list of games"));
    }
    let mut state = 0;
    let known = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
    let exclusive = known && matches!(state, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE);
    (exclusive || fills_the_screen(unsafe { GetForegroundWindow() })).then(|| "a fullscreen program".into())
}

fn fills_the_screen(window: HWND) -> bool {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        // The desktop itself
        if matches!(String::from_utf16_lossy(&class[..length]).as_str(), "Progman" | "WorkerW") {
            return false;
        }
        let mut area: RECT = std::mem::zeroed();
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        if GetWindowRect(window, &mut area) == 0
            || GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0
        {
            return true;
        }
        let screen = monitor.rcMonitor;
        area.left <= screen.left && area.top <= screen.top && area.right >= screen.right && area.bottom >= screen.bottom
    }
}

/// Wait until the hotkey's own keys are up, or the app would see them with ours.
fn release_modifiers() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let held = || [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].iter().any(|k| unsafe { GetAsyncKeyState(*k as i32) } < 0);
    while held() {
        if Instant::now() > deadline {
            bail!("let go of the keys and try again");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn press_with_ctrl(key: u16) -> Result<()> {
    let input = |key, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let inputs =
        [input(VK_CONTROL, 0), input(key, 0), input(key, KEYEVENTF_KEYUP), input(VK_CONTROL, KEYEVENTF_KEYUP)];
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        bail!("Windows did not let the text be copied");
    }
    Ok(())
}

/// The clipboard, held open until dropped.
struct Clipboard;

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

impl Clipboard {
    fn open() -> Result<Self> {
        for _ in 0..40 {
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return Ok(Self);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        bail!("another program is holding the clipboard")
    }

    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return None;
            }
            let data = GlobalLock(handle);
            if data.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(data as *const u8, GlobalSize(handle)).to_vec();
            GlobalUnlock(handle);
            Some(bytes)
        }
    }

    fn text(&self) -> Option<String> {
        let units: Vec<u16> = self
            .bytes(CF_UNICODETEXT as u32)?
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .take_while(|u| *u != 0)
            .collect();
        Some(String::from_utf16_lossy(&units))
    }

    fn is_secret(&self) -> bool {
        ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore"].iter().any(|name| unsafe {
            IsClipboardFormatAvailable(RegisterClipboardFormatW(wide(name).as_ptr())) != 0
        })
    }

    /// Everything on it that is plain memory. The rest (bitmaps and metafiles by
    /// handle) Windows makes again from what is.
    fn save(&self) -> Vec<(u32, Vec<u8>)> {
        let by_handle = [CF_BITMAP, CF_METAFILEPICT, CF_PALETTE, CF_ENHMETAFILE, CF_OWNERDISPLAY];
        let mut saved = Vec::new();
        let mut format = 0;
        loop {
            format = unsafe { EnumClipboardFormats(format) };
            if format == 0 {
                return saved;
            }
            // 0x0200..0x0400 are private and GDI handles
            if by_handle.iter().any(|f| *f as u32 == format) || (0x0200..0x0400).contains(&format) {
                continue;
            }
            if let Some(bytes) = self.bytes(format) {
                saved.push((format, bytes));
            }
        }
    }

    fn restore(&self, saved: &[(u32, Vec<u8>)]) {
        unsafe {
            EmptyClipboard();
            for (format, bytes) in saved {
                let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
                if handle.is_null() {
                    continue;
                }
                let data = GlobalLock(handle);
                if !data.is_null() {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), data as *mut u8, bytes.len());
                    GlobalUnlock(handle);
                }
                // The clipboard owns the memory once it has taken it.
                if data.is_null() || SetClipboardData(*format, handle).is_null() {
                    GlobalFree(handle);
                }
            }
        }
    }
}

fn parse_hotkey(keys: &str) -> Option<(u32, u32)> {
    let mut modifiers = MOD_NOREPEAT;
    let mut code = None;
    for part in keys.split('+').map(|p| p.trim().to_uppercase()) {
        match part.as_str() {
            "CTRL" | "CONTROL" => modifiers |= MOD_CONTROL,
            "ALT" => modifiers |= MOD_ALT,
            "SHIFT" => modifiers |= MOD_SHIFT,
            "WIN" | "SUPER" => modifiers |= MOD_WIN,
            key if key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric() => {
                code = Some(key.as_bytes()[0] as u32);
            }
            key => {
                let n: u32 = key.strip_prefix('F')?.parse().ok()?;
                code = (1..=24).contains(&n).then_some(0x6F + n);
            }
        }
    }
    // A bare letter would be taken from every program.
    (modifiers != MOD_NOREPEAT).then_some((modifiers, code?))
}

pub fn valid_hotkey(keys: &str) -> bool {
    parse_hotkey(keys).is_some()
}

/// Register the hotkeys and call `pressed` with 0 (read), 1 (pause) or 2 (export).
/// Runs until `stop` is sent a WM_QUIT; hands its thread's id to `started`.
pub fn run_hotkeys(hotkeys: &Hotkeys, started: impl FnOnce(u32, Vec<String>), pressed: impl Fn(usize)) {
    let all = [&hotkeys.read, &hotkeys.pause, &hotkeys.export];
    let mut taken = Vec::new();
    for (id, keys) in all.iter().enumerate() {
        let ok = parse_hotkey(keys)
            .is_some_and(|(modifiers, code)| unsafe { RegisterHotKey(null_mut(), id as i32, modifiers, code) } != 0);
        if !ok {
            taken.push(keys.to_string());
        }
    }
    started(unsafe { GetCurrentThreadId() }, taken);
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            if message.message == WM_HOTKEY {
                pressed(message.wParam);
            }
        }
        for id in 0..all.len() {
            UnregisterHotKey(null_mut(), id as i32);
        }
    }
}
