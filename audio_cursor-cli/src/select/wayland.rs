//! Watches the primary selection and the clipboard over wlr-data-control
//! (Hyprland, Sway, KDE, niri and others).

use super::{MAX_BYTES, OnChange, Selection, cut};
use anyhow::{Context, Result, bail};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::pipe::{PipeFlags, pipe_with};
use std::fs::File;
use std::io::Read;
use std::os::fd::AsFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{self as device, ZwlrDataControlDeviceV1 as Device},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1 as Manager,
    zwlr_data_control_offer_v1::{self as offer, ZwlrDataControlOfferV1 as Offer},
};

const TEXT_TYPES: [&str; 5] =
    ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
/// Password managers put this next to what they copy.
const SECRET_TYPE: &str = "x-kde-passwordManagerHint";
const READ_TIMEOUT: Duration = Duration::from_secs(3);

type Types = Mutex<Vec<String>>;

struct Slot {
    offer: Offer,
    change: u64,
}

#[derive(Default)]
struct Slots {
    primary: Option<Slot>,
    clipboard: Option<Slot>,
    changes: u64,
    lost: bool,
}

pub struct Watcher {
    connection: Connection,
    slots: Mutex<Slots>,
}

struct Listener {
    watcher: Arc<Watcher>,
    on_change: Arc<OnChange>,
    ready: bool,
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
        manager.get_data_device(&seat, &handle, ());

        let watcher = Arc::new(Self { connection, slots: Mutex::default() });
        let mut listener = Listener { watcher: watcher.clone(), on_change, ready: false };
        queue.roundtrip(&mut listener)?;
        queue.roundtrip(&mut listener)?;
        {
            // Which came first is not known for what was there already: take the selection.
            let mut slots = watcher.slots.lock().unwrap();
            if let Some(slot) = &mut slots.clipboard {
                slot.change = 1;
            }
            if let Some(slot) = &mut slots.primary {
                slot.change = 2;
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
            if slots.lost {
                bail!("the connection to the desktop was lost: run `audio-cursor quit` and try again");
            }
            let mut found: Vec<_> = [&slots.primary, &slots.clipboard]
                .into_iter()
                .flatten()
                .filter_map(|slot| Some((slot.offer.clone(), text_type(&slot.offer)?, slot.change)))
                .collect();
            found.sort_by_key(|(_, _, change)| *change);
            found.pop().context("nothing is selected")?
        };
        let (reader, writer) = pipe_with(PipeFlags::CLOEXEC)?;
        offer.receive(mime, writer.as_fd());
        self.connection.flush()?;
        drop(writer);

        let mut file = File::from(reader);
        let mut bytes = Vec::new();
        let mut buffer = [0; 16 * 1024];
        let deadline = Instant::now() + READ_TIMEOUT;
        while bytes.len() < MAX_BYTES {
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
        let text = cut(String::from_utf8_lossy(&bytes).into_owned());
        if text.trim().is_empty() {
            bail!("nothing is selected");
        }
        Ok(Selection { text, change })
    }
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
        {
            let mut slots = listener.watcher.slots.lock().unwrap();
            slots.changes += 1;
            let change = slots.changes;
            let slot = if primary { &mut slots.primary } else { &mut slots.clipboard };
            let old = std::mem::replace(slot, id.map(|offer| Slot { offer, change }));
            if let Some(old) = old {
                old.offer.destroy();
            }
        }
        if set && listener.ready {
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
