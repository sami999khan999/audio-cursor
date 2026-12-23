//! Watches the primary selection and the clipboard over wlr-data-control
//! (Hyprland, Sway, KDE, niri and others), and can put a clipboard back.

use super::{MAX_BYTES, OnChange, Selection, cut};
use anyhow::{Context, Result, anyhow, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::pipe::{PipeFlags, pipe_with};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
    zwlr_data_control_source_v1::{self as source, ZwlrDataControlSourceV1 as Source},
};

const TEXT_TYPES: [&str; 5] =
    ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// Password managers put this next to what they copy.
const SECRET_TYPE: &str = "x-kde-passwordManagerHint";
const READ_TIMEOUT: Duration = Duration::from_secs(3);
/// Marks a clipboard we put back, to know it from something newly copied.
const RESTORED_TYPE: &str = "application/x-audio-cursor-restored";
/// A clipboard bigger than this, or slower to read, is not copied over.
const SAVE_BYTES: usize = 64 << 20;
const SAVE_TIME: Duration = Duration::from_secs(2);
/// Requests in X11's clipboard protocol that look like types.
const NOT_DATA: [&str; 5] = ["TARGETS", "SAVE_TARGETS", "TIMESTAMP", "MULTIPLE", "DELETE"];

type Types = Mutex<Vec<String>>;

struct Slot {
    offer: Offer,
    change: u64,
    /// None for what was there before we were.
    at: Option<Instant>,
}

type Data = Arc<Vec<(String, Vec<u8>)>>;

/// A clipboard, whole: each type and its data.
#[derive(Default)]
pub struct Saved {
    types: Data,
    change: u64,
    at: Option<Instant>,
}

impl Saved {
    pub fn text(&self) -> Option<String> {
        let (_, bytes) = TEXT_TYPES.iter().find_map(|t| self.types.iter().find(|(name, _)| name == t))?;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn is_secret(&self) -> bool {
        self.types.iter().any(|(name, _)| name == SECRET_TYPE)
    }

    /// VS Code copies the whole line when nothing is selected, and says so.
    pub fn is_whole_line(&self) -> bool {
        const SAYS_SO: &[u8] = b"\"isFromEmptySelection\":true";
        self.types.iter().any(|(name, bytes)| {
            if name != "chromium/x-web-custom-data" && !name.starts_with("vscode") {
                return false;
            }
            // Chromium keeps it as UTF-16.
            let narrow: Vec<u8> = bytes.iter().copied().filter(|b| *b != 0).collect();
            narrow.windows(SAYS_SO.len()).any(|part| part == SAYS_SO)
        })
    }
}

#[derive(Default)]
struct Slots {
    primary: Option<Slot>,
    clipboard: Option<Slot>,
    changes: u64,
    lost: bool,
    /// We are copying: changes are ours, not news.
    quiet: bool,
    /// Which change, and when, the clipboard being put back was.
    restoring: (u64, Option<Instant>),
    /// The clipboard we put back, while it is still the one.
    held: Option<(Source, Data)>,
}

pub struct Watcher {
    connection: Connection,
    manager: Manager,
    device: Device,
    handle: QueueHandle<Listener>,
    slots: Mutex<Slots>,
    changed: Condvar,
    /// Held while the clipboard is borrowed.
    pub copying: Mutex<()>,
}

/// While it lives, changes are not told.
pub struct Quiet<'a>(&'a Watcher);

impl Drop for Quiet<'_> {
    fn drop(&mut self) {
        self.0.slots.lock().unwrap().quiet = false;
    }
}

pub struct Listener {
    watcher: Arc<Watcher>,
    on_change: Arc<OnChange>,
    ready: bool,
}

impl Slots {
    fn check(&self) -> Result<()> {
        if self.lost {
            bail!("the connection to the desktop was lost: run `audio-cursor quit` and try again");
        }
        Ok(())
    }
}

impl Watcher {
    pub fn start(on_change: Arc<OnChange>) -> Result<Arc<Self>> {
        let connection = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<Listener>(&connection)?;
        let handle = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ())?;
        // Version 2 is the first with the primary selection.
        let manager: Manager =
            globals.bind(&handle, 2..=2, ()).context("the desktop doesn't share selections")?;
        let device = manager.get_data_device(&seat, &handle, ());

        let watcher = Arc::new(Self {
            connection,
            manager,
            device,
            handle,
            slots: Mutex::default(),
            changed: Condvar::new(),
            copying: Mutex::default(),
        });
        let mut listener = Listener { watcher: watcher.clone(), on_change, ready: false };
        queue.roundtrip(&mut listener)?;
        queue.roundtrip(&mut listener)?;
        {
            // Which came first is not known for what was there already: take the selection.
            let mut slots = watcher.slots.lock().unwrap();
            if let Some(slot) = &mut slots.clipboard {
                slot.change = 1;
                slot.at = None;
            }
            if let Some(slot) = &mut slots.primary {
                slot.change = 2;
                slot.at = None;
            }
            slots.changes = 2;
        }
        listener.ready = true;
        std::thread::spawn(move || {
            while queue.blocking_dispatch(&mut listener).is_ok() {}
            listener.watcher.slots.lock().unwrap().lost = true;
        });
        Ok(watcher)
    }

    pub fn latest(&self) -> Result<Selection> {
        let (offer, mime, change) = {
            let slots = self.slots.lock().unwrap();
            slots.check()?;
            let mut found: Vec<_> = [&slots.primary, &slots.clipboard]
                .into_iter()
                .flatten()
                .filter_map(|slot| Some((slot.offer.clone(), text_type(&slot.offer)?, slot.change)))
                .collect();
            found.sort_by_key(|(_, _, change)| *change);
            found.pop().context("nothing is selected")?
        };
        let bytes = self.receive(&offer, mime, MAX_BYTES, Instant::now() + READ_TIMEOUT)?;
        let text = cut(String::from_utf8_lossy(&bytes).into_owned());
        if text.trim().is_empty() {
            bail!("nothing is selected");
        }
        Ok(Selection { text, change })
    }

    /// Ask for one type of an offer. Reads a little past `limit` at most.
    fn receive(&self, offer: &Offer, mime: String, limit: usize, deadline: Instant) -> Result<Vec<u8>> {
        let (reader, writer) = pipe_with(PipeFlags::CLOEXEC)?;
        offer.receive(mime, writer.as_fd());
        self.connection.flush()?;
        drop(writer);

        let mut file = File::from(reader);
        let mut bytes = Vec::new();
        let mut buffer = [0; 64 * 1024];
        while bytes.len() <= limit {
            let left = deadline.saturating_duration_since(Instant::now());
            let timeout = Timespec { tv_sec: left.as_secs() as _, tv_nsec: left.subsec_nanos() as _ };
            if poll(&mut [PollFd::new(&file, PollFlags::IN)], Some(&timeout))? == 0 {
                bail!("the app did not hand over its selection");
            }
            match file.read(&mut buffer)? {
                0 => break,
                n => bytes.extend_from_slice(&buffer[..n]),
            }
        }
        Ok(bytes)
    }

    fn text_in(&self, offer: Offer, change: u64) -> Option<Selection> {
        let mime = text_type(&offer)?;
        let bytes = self.receive(&offer, mime, MAX_BYTES, Instant::now() + READ_TIMEOUT).ok()?;
        let text = cut(String::from_utf8_lossy(&bytes).into_owned());
        (!text.trim().is_empty()).then_some(Selection { text, change })
    }

    /// The primary selection, if it was made after `moment`: an older one belongs to
    /// another window.
    pub fn primary_since(&self, moment: Option<Instant>) -> Option<Selection> {
        let (offer, change) = {
            let slots = self.slots.lock().unwrap();
            let slot = slots.primary.as_ref()?;
            let at = slot.at?;
            if moment.is_some_and(|moment| at < moment) {
                return None;
            }
            (slot.offer.clone(), slot.change)
        };
        self.text_in(offer, change)
    }

    /// The clipboard, if it was filled no longer ago than `age`.
    pub fn clipboard_within(&self, age: Duration) -> Option<Selection> {
        let (offer, change) = {
            let slots = self.slots.lock().unwrap();
            let slot = slots.clipboard.as_ref()?;
            if slot.at?.elapsed() > age {
                return None;
            }
            (slot.offer.clone(), slot.change)
        };
        self.text_in(offer, change)
    }

    pub fn changes(&self) -> u64 {
        self.slots.lock().unwrap().changes
    }

    pub fn quiet(&self) -> Quiet<'_> {
        self.slots.lock().unwrap().quiet = true;
        Quiet(self)
    }

    /// Wait until something has been copied after change number `before`.
    pub fn wait_for_copy(&self, before: u64, wait: Duration) -> bool {
        let slots = self.slots.lock().unwrap();
        let nothing = |slots: &mut Slots| !slots.lost && slots.clipboard.as_ref().is_none_or(|s| s.change <= before);
        let (slots, result) = self.changed.wait_timeout_while(slots, wait, nothing).unwrap();
        let copied = !result.timed_out() && !slots.lost;
        drop(slots);
        if copied {
            // Some apps fill the clipboard in steps.
            std::thread::sleep(Duration::from_millis(30));
        }
        copied
    }

    /// Everything on the clipboard, to put back later. Fails if that could not be
    /// done in full, and for a password, which its manager has to be able to clear.
    pub fn save(&self) -> Result<Saved> {
        let saved = self
            .save_any()
            .map_err(|e| anyhow!("your clipboard could not be kept safe ({e:#}): copy the text yourself, then press the hotkey"))?;
        if saved.is_secret() {
            bail!("there is a password on the clipboard: copy the text yourself, then press the hotkey");
        }
        Ok(saved)
    }

    pub fn save_any(&self) -> Result<Saved> {
        let (offer, change, at) = {
            let slots = self.slots.lock().unwrap();
            slots.check()?;
            match &slots.clipboard {
                Some(slot) => (slot.offer.clone(), slot.change, slot.at),
                None => return Ok(Saved::default()),
            }
        };
        let mut names: Vec<String> = Vec::new();
        for name in offer.data::<Types>().context("no types")?.lock().unwrap().iter() {
            if name != RESTORED_TYPE && !NOT_DATA.contains(&name.as_str()) && !names.contains(name) {
                names.push(name.clone());
            }
        }
        // Apps offer a picture in every format they know; one, without loss, is enough.
        if names.iter().any(|n| n == "image/png") {
            names.retain(|n| n == "image/png" || !n.starts_with("image/"));
        }
        let deadline = Instant::now() + SAVE_TIME;
        let mut types = Vec::new();
        let mut size = 0;
        for name in names {
            let bytes = self.receive(&offer, name.clone(), SAVE_BYTES - size, deadline)?;
            size += bytes.len();
            if size > SAVE_BYTES {
                bail!("it is too big");
            }
            types.push((name, bytes));
        }
        Ok(Saved { types: Arc::new(types), change, at })
    }

    pub fn restore(&self, saved: Saved) -> Result<()> {
        let change = self.changes();
        if saved.types.is_empty() {
            self.device.set_selection(None);
        } else {
            let source = self.manager.create_data_source(&self.handle, saved.types.clone());
            for (name, _) in saved.types.iter() {
                source.offer(name.clone());
            }
            source.offer(RESTORED_TYPE.into());
            {
                let mut slots = self.slots.lock().unwrap();
                slots.restoring = (saved.change, saved.at);
                slots.held = Some((source.clone(), saved.types));
            }
            self.device.set_selection(Some(&source));
        }
        self.connection.flush()?;
        // Until it is back, a change would pass for the user's.
        let slots = self.slots.lock().unwrap();
        let _ = self.changed.wait_timeout_while(slots, Duration::from_millis(300), |s| s.changes <= change).unwrap();
        Ok(())
    }

    /// A clipboard goes away with the program that holds it: give ours to `wl-copy`,
    /// if there is one, before we stop.
    pub fn hand_over(&self) {
        let Some((_, types)) = self.slots.lock().unwrap().held.take() else { return };
        let best = TEXT_TYPES.iter().find_map(|t| types.iter().find(|(name, _)| name == t));
        let Some((name, bytes)) = best.or_else(|| types.iter().find(|(name, _)| !name.starts_with("chromium/"))) else {
            return;
        };
        let child = Command::new("wl-copy")
            .args(["--type", name])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            let _ = child.stdin.take().map(|mut stdin| stdin.write_all(bytes));
            let _ = child.wait();
        }
    }
}

fn is_restored(offer: &Offer) -> bool {
    offer.data::<Types>().is_some_and(|types| types.lock().unwrap().iter().any(|t| t == RESTORED_TYPE))
}

/// The best text type an offer has, if it has one and isn't a password.
fn text_type(offer: &Offer) -> Option<String> {
    let types = offer.data::<Types>()?.lock().unwrap();
    if types.iter().any(|t| t == SECRET_TYPE) {
        return None;
    }
    TEXT_TYPES.iter().find(|t| types.iter().any(|x| x == *t)).map(|t| t.to_string())
}

impl Dispatch<Device, ()> for Listener {
    fn event(
        listener: &mut Self,
        _: &Device,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let (id, primary) = match event {
            device::Event::Selection { id } => (id, false),
            device::Event::PrimarySelection { id } => (id, true),
            _ => return,
        };
        let set = id.is_some();
        let quiet = {
            let mut slots = listener.watcher.slots.lock().unwrap();
            slots.changes += 1;
            let ours = id.as_ref().is_some_and(is_restored);
            let (change, at) = if ours { slots.restoring } else { (slots.changes, Some(Instant::now())) };
            let slot = if primary { &mut slots.primary } else { &mut slots.clipboard };
            let old = std::mem::replace(slot, id.map(|offer| Slot { offer, change, at }));
            if let Some(old) = old {
                old.offer.destroy();
            }
            slots.quiet || ours
        };
        listener.watcher.changed.notify_all();
        if set && listener.ready && !quiet {
            (listener.on_change)();
        }
    }

    event_created_child!(Listener, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, Types::default()),
    ]);
}

impl Dispatch<Offer, Types> for Listener {
    fn event(
        _: &mut Self,
        _: &Offer,
        event: offer::Event,
        types: &Types,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            types.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<Source, Data> for Listener {
    fn event(
        listener: &mut Self,
        source: &Source,
        event: source::Event,
        types: &Data,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { mime_type, fd } => {
                let types = types.clone();
                // Whoever asked may be slow to read.
                std::thread::spawn(move || {
                    if let Some((_, bytes)) = types.iter().find(|(name, _)| *name == mime_type) {
                        let _ = File::from(fd).write_all(bytes);
                    }
                });
            }
            source::Event::Cancelled => {
                let mut slots = listener.watcher.slots.lock().unwrap();
                if slots.held.as_ref().is_some_and(|(held, _)| held == source) {
                    slots.held = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

macro_rules! ignore_events {
    ($($proxy:ty, $data:ty);*) => {$(
        impl Dispatch<$proxy, $data> for Listener {
            fn event(
                _: &mut Self,
                _: &$proxy,
                _: <$proxy as Proxy>::Event,
                _: &$data,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}
ignore_events!(wl_registry::WlRegistry, GlobalListContents; wl_seat::WlSeat, (); Manager, ());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_line_nobody_selected() {
        let saved = |json: &str| Saved {
            types: Arc::new(vec![
                ("chromium/x-web-custom-data".into(), json.encode_utf16().flat_map(u16::to_le_bytes).collect()),
                ("text/plain".into(), b"a line".to_vec()),
            ]),
            ..Saved::default()
        };
        assert!(saved(r#"{"version":1,"isFromEmptySelection":true}"#).is_whole_line());
        assert!(!saved(r#"{"version":1,"isFromEmptySelection":false}"#).is_whole_line());
        assert_eq!(saved("").text().unwrap(), "a line");
    }
}
