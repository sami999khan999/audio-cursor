//! Watches the primary selection and the clipboard on X11.

use super::{OnChange, Selection, cut};
use anyhow::{Context, Result, bail};
use arboard::{Clipboard, GetExtLinux, LinuxClipboardKind};
use std::sync::{Arc, Mutex};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, WindowClass};
use x11rb::rust_connection::RustConnection;

#[derive(Default)]
struct Changes {
    primary: u64,
    clipboard: u64,
    count: u64,
}

pub struct Watcher(Mutex<Changes>);

fn atom(connection: &RustConnection, name: &str) -> Result<Atom> {
    Ok(connection.intern_atom(false, name.as_bytes())?.reply()?.atom)
}

impl Watcher {
    pub fn start(on_change: Arc<OnChange>) -> Result<Arc<Self>> {
        let (connection, screen) = x11rb::connect(None).context("no X11 display")?;
        let root = connection.setup().roots[screen].root;
        let window = connection.generate_id()?;
        connection.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new())?;
        connection.xfixes_query_version(5, 0)?.reply()?;
        let primary: Atom = AtomEnum::PRIMARY.into();
        for selection in [primary, atom(&connection, "CLIPBOARD")?] {
            connection
                .xfixes_select_selection_input(window, selection, SelectionEventMask::SET_SELECTION_OWNER)?
                .check()?;
        }
        let watcher = Arc::new(Self(Mutex::new(Changes { primary: 2, clipboard: 1, count: 2 })));
        let ours = watcher.clone();
        std::thread::spawn(move || {
            while let Ok(event) = connection.wait_for_event() {
                let Event::XfixesSelectionNotify(event) = event else { continue };
                {
                    let mut changes = ours.0.lock().unwrap();
                    changes.count += 1;
                    let count = changes.count;
                    if event.selection == primary {
                        changes.primary = count;
                    } else {
                        changes.clipboard = count;
                    }
                }
                if event.owner != x11rb::NONE {
                    on_change();
                }
            }
        });
        Ok(watcher)
    }

    pub fn latest(&self) -> Result<Selection> {
        let mut order = {
            let changes = self.0.lock().unwrap();
            [(changes.primary, LinuxClipboardKind::Primary), (changes.clipboard, LinuxClipboardKind::Clipboard)]
        };
        order.sort_by_key(|(change, _)| std::cmp::Reverse(*change));
        let mut clipboard = Clipboard::new()?;
        for (change, kind) in order {
            if let Ok(text) = clipboard.get().clipboard(kind).text()
                && !text.trim().is_empty()
            {
                return Ok(Selection { text: cut(text), change });
            }
        }
        bail!("nothing is selected")
    }
}

pub fn focused_app() -> Option<String> {
    let (connection, screen) = x11rb::connect(None).ok()?;
    let root = connection.setup().roots[screen].root;
    let active = atom(&connection, "_NET_ACTIVE_WINDOW").ok()?;
    let property = |window, name: Atom, kind: AtomEnum| {
        connection.get_property(false, window, name, kind, 0, 256).ok()?.reply().ok()
    };
    let window = property(root, active, AtomEnum::WINDOW)?.value32()?.next()?;
    let class = property(window, AtomEnum::WM_CLASS.into(), AtomEnum::STRING)?.value;
    // Two names, each ended by a zero: the second is the class.
    let class = class.split(|b| *b == 0).nth(1)?;
    Some(String::from_utf8_lossy(class).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arboard::SetExtLinux;
    use std::time::Duration;

    /// Needs an X11 display, and changes its selection: `cargo test x11 -- --ignored`
    #[test]
    #[ignore]
    fn sees_a_new_selection() {
        let (told, heard) = std::sync::mpsc::channel();
        let watcher = Watcher::start(Arc::new(Box::new(move || told.send(()).unwrap()))).unwrap();
        let mut owner = Clipboard::new().unwrap();
        owner.set().clipboard(LinuxClipboardKind::Primary).text("from X11").unwrap();
        heard.recv_timeout(Duration::from_secs(2)).unwrap();
        let selection = watcher.latest().unwrap();
        assert_eq!((selection.text.as_str(), selection.change), ("from X11", 3));
    }
}
