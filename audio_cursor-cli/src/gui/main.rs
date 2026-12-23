//! The app window: a web page from `ui/`, built into the program. Like the
//! terminal UI it only shows and asks, over the same socket; the background
//! process does the work and stays when the window closes.
#![cfg_attr(windows, windows_subsystem = "windows")]

use anyhow::{Context, Result};
use audio_cursor::config::{Config, Theme};
use audio_cursor::ipc::{self, Client, Request, Status};
use audio_cursor::library;
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use wry::http::{Request as Asked, Response};
use wry::{WebContext, WebView, WebViewBuilder};

enum News {
    /// Run this in the page.
    Script(String),
    Show,
}

type Loop = EventLoopProxy<News>;

/// What the threads that work for the page share.
#[derive(Clone)]
struct Page {
    proxy: Loop,
    /// The window is the one in front.
    watched: Arc<AtomicBool>,
    /// The text the page has, in which it counts places its own way.
    text: Arc<Mutex<String>>,
}

/// What the page asks for.
#[derive(Deserialize)]
struct Call {
    id: u64,
    name: String,
    #[serde(default)]
    args: Value,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Started at login on Windows, where the reader itself would open a console.
    if args.iter().any(|arg| arg == "--background") {
        let _ = Client::connect_or_start();
        return;
    }
    if let Err(e) = run() {
        eprintln!("audio-cursor-gui: {e:#}");
        #[cfg(windows)]
        complain(&format!(
            "{e:#}\n\nThe window needs Microsoft's WebView2, which Windows 11 has and Windows 10 gets with Edge: \
             https://go.microsoft.com/fwlink/p/?LinkId=2124703"
        ));
        std::process::exit(1);
    }
}

/// There is no console to print to.
#[cfg(windows)]
fn complain(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(message).as_ptr(), wide("Audio Cursor").as_ptr(), MB_ICONERROR) };
}

fn run() -> Result<()> {
    let Some(first) = ipc::only_window()? else {
        return Ok(()); // the one that is open comes forward
    };
    std::thread::spawn(|| {
        let _ = audio_cursor::autostart::add_to_menu();
    });

    // The name its windows go by: the menu entry has the same.
    #[cfg(target_os = "linux")]
    gtk::glib::set_prgname(Some("audio-cursor"));
    let events = EventLoopBuilder::<News>::with_user_event().build();
    let proxy = events.create_proxy();
    {
        let proxy = proxy.clone();
        std::thread::spawn(move || {
            use interprocess::local_socket::traits::ListenerExt;
            for _ in first.incoming().flatten() {
                let _ = proxy.send_event(News::Show);
            }
        });
    }

    let theme = Config::load().unwrap_or_default().theme;
    let watched = Arc::new(AtomicBool::new(true));
    // Else WebView2 puts its files beside the program.
    let mut context = WebContext::new(dirs::cache_dir().map(|dir| dir.join("audio-cursor")));
    let page = Page { proxy, watched: watched.clone(), text: Arc::default() };
    let web = web_view(&mut context, theme, page);

    let window = WindowBuilder::new()
        .with_title("Audio Cursor")
        .with_inner_size(LogicalSize::new(1160.0, 760.0))
        .with_min_inner_size(LogicalSize::new(400.0, 440.0))
        .with_window_icon(tao::window::Icon::from_rgba(include_bytes!("../../ui/logo-64.rgba").to_vec(), 64, 64).ok())
        .build(&events)
        .context("opening the window")?;
    // The page's own colour, so nothing flashes before it is there.
    let view = build(web.with_background_color((23, 19, 15, 255)), &window)?;

    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(News::Script(script)) => drop(view.evaluate_script(&script)),
            Event::UserEvent(News::Show) => {
                window.set_minimized(false);
                window.set_focus();
            }
            Event::WindowEvent { event: WindowEvent::CloseRequested | WindowEvent::Destroyed, .. } => {
                *flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Focused(focused), .. } => watched.store(focused, Ordering::Relaxed),
            _ => {}
        }
    })
}

#[cfg(target_os = "linux")]
fn build(web: WebViewBuilder, window: &Window) -> Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    web.build_gtk(window.default_vbox().context("the window has no room")?).context("opening the page")
}

#[cfg(not(target_os = "linux"))]
fn build(web: WebViewBuilder, window: &Window) -> Result<WebView> {
    web.build(window).context("opening the page")
}

fn web_view<'a>(
    context: &'a mut WebContext,
    theme: Theme,
    shared: Page,
) -> WebViewBuilder<'a> {
    let theme = serde_json::to_value(theme).unwrap_or_default();
    let host = if cfg!(windows) { "http://ac.localhost" } else { "ac://localhost" };
    WebViewBuilder::new_with_web_context(context)
        .with_custom_protocol("ac".into(), |_, request| asset(request.uri().path()))
        .with_url(format!("{host}/index.html?theme={}", theme.as_str().unwrap_or("system")))
        .with_navigation_handler(move |url| url.starts_with(host))
        .with_ipc_handler(move |message: Asked<String>| {
            let Ok(call) = serde_json::from_str::<Call>(message.body()) else { return };
            let shared = shared.clone();
            // Saving an MP3 takes a while; other things go on meanwhile.
            std::thread::spawn(move || {
                let outcome = answer(&call, &shared);
                let (ok, value) = match outcome {
                    Ok(value) => (true, value),
                    Err(e) => (false, json!(format!("{e:#}"))),
                };
                tell(&shared.proxy, "reply", &format!("{}, {ok}, {value}", call.id));
            });
        })
}

fn tell(proxy: &Loop, what: &str, value: &str) {
    let _ = proxy.send_event(News::Script(format!("bridge.{what}({value})")));
}

/// The byte that JavaScript calls place `at`
fn byte_at(text: &str, at: usize) -> usize {
    let mut units = 0;
    text.char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > at
        })
        .map_or(text.len(), |(i, _)| i)
}

fn answer(call: &Call, page: &Page) -> Result<Value> {
    let text = |name: &str| call.args[name].as_str().with_context(|| format!("{name} is missing"));
    match call.name.as_str() {
        "init" => {
            // A failure shows as "not running", with its reason when the user tries again.
            let _ = Client::connect_or_start();
            Ok(json!({
                "config": Config::load().unwrap_or_default(),
                "voices": audio_cursor::voices::all(),
                "windows": cfg!(windows),
                "version": env!("CARGO_PKG_VERSION"),
            }))
        }
        "ready" => {
            let page = page.clone();
            std::thread::spawn(move || follow(&page));
            Ok(Value::Null)
        }
        "ask" => {
            let request: Request = serde_json::from_value(call.args.clone())?;
            Ok(serde_json::to_value(Client::connect_or_start()?.ask(request)?)?)
        }
        "seek" => {
            let at = call.args["at"].as_u64().context("at is missing")? as usize;
            let at = byte_at(&page.text.lock().unwrap(), at);
            Ok(serde_json::to_value(Client::connect_or_start()?.ask(Request::Seek { at })?)?)
        }
        "saved" => Ok(serde_json::to_value(library::saved()?)?),
        "play_saved" => library::play(text("name")?).map(|()| Value::Null),
        "set" => {
            let config = Config::load()?.set(text("key")?, text("value")?)?;
            config.save()?;
            if let Ok(mut client) = Client::connect() {
                client.ask(Request::Reload)?;
            }
            Ok(serde_json::to_value(config)?)
        }
        "start" => Client::connect_or_start().map(|_| Value::Null),
        "open_folder" => library::open_folder().map(|()| Value::Null),
        name => anyhow::bail!("no such call: {name}"),
    }
}

/// Tell the page what goes on, whenever that changes.
fn follow(page: &Page) {
    let mut client = None;
    let mut text_id = 0;
    let mut told = String::new();
    loop {
        if client.is_none() {
            client = Client::connect().ok();
            text_id = 0;
        }
        let request = Request::Status { text_id, unseen: !page.watched.load(Ordering::Relaxed) };
        let status = client.as_mut().and_then(|client| client.ask(request).ok()?.status);
        let (news, pause) = match status {
            Some(status) => {
                text_id = status.text_id;
                if let Some(new) = &status.text {
                    page.text.lock().unwrap().clone_from(new);
                }
                let pause = if status.state == "idle" { 200 } else { 50 };
                (page_status(status, &page.text.lock().unwrap()), pause)
            }
            None => {
                client = None;
                (json!({ "connected": false }), 500)
            }
        };
        let news = news.to_string();
        if news != told {
            tell(&page.proxy, "status", &news);
            told = news;
        }
        std::thread::sleep(Duration::from_millis(pause));
    }
}

/// The status as the page wants it: places in the text counted as JavaScript does.
fn page_status(status: Status, text: &str) -> Value {
    let place = |at: usize| -> usize {
        let at = (0..=at.min(text.len())).rev().find(|&i| text.is_char_boundary(i)).unwrap_or(0);
        text[..at].encode_utf16().count()
    };
    let start = place(status.word.0);
    json!({
        "connected": true,
        "state": status.state,
        "text": status.text,
        "start": start,
        "end": if status.word.1 > status.word.0 { place(status.word.1) } else { start },
        "progress": if status.length == 0 { 0.0 } else { (status.word.1 as f64 / status.length as f64).min(1.0) },
        "levels": status.levels,
        "notice": status.notice,
        "noticeId": status.notice_id,
        "export": status.export,
        "exportName": status.export_name,
        "exported": status.exported,
        "exportProblem": status.export_problem,
        "hotkeys": status.hotkeys,
        "automatic": status.automatic,
        "recent": status.recent,
        "recentLengths": status.recent_lengths,
    })
}

fn asset(path: &str) -> Response<Cow<'static, [u8]>> {
    macro_rules! files {
        ($($name:literal: $kind:literal),* $(,)?) => {
            match path.trim_start_matches('/') {
                $($name => Some((include_bytes!(concat!("../../ui/", $name)).as_slice(), $kind)),)*
                _ => None,
            }
        };
    }
    let found = files! {
        "index.html": "text/html; charset=utf-8",
        "tokens.css": "text/css; charset=utf-8",
        "ui.css": "text/css; charset=utf-8",
        "parts.css": "text/css; charset=utf-8",
        "app.css": "text/css; charset=utf-8",
        "fonts/fonts.css": "text/css; charset=utf-8",
        "theme.js": "text/javascript; charset=utf-8",
        "bridge.js": "text/javascript; charset=utf-8",
        "icons.js": "text/javascript; charset=utf-8",
        "ui.js": "text/javascript; charset=utf-8",
        "text.js": "text/javascript; charset=utf-8",
        "shared.js": "text/javascript; charset=utf-8",
        "deck.js": "text/javascript; charset=utf-8",
        "now.js": "text/javascript; charset=utf-8",
        "voices.js": "text/javascript; charset=utf-8",
        "library.js": "text/javascript; charset=utf-8",
        "settings.js": "text/javascript; charset=utf-8",
        "app.js": "text/javascript; charset=utf-8",
        "fonts/michroma-latin-400-normal.woff2": "font/woff2",
        "fonts/ibm-plex-sans-latin-400-normal.woff2": "font/woff2",
        "fonts/ibm-plex-sans-latin-ext-400-normal.woff2": "font/woff2",
        "fonts/ibm-plex-sans-latin-600-normal.woff2": "font/woff2",
        "fonts/ibm-plex-sans-latin-ext-600-normal.woff2": "font/woff2",
        "fonts/ibm-plex-mono-latin-400-normal.woff2": "font/woff2",
    };
    let (body, kind, status) = match found {
        Some((body, kind)) => (body, kind, 200),
        None => (b"".as_slice(), "text/plain", 404),
    };
    Response::builder()
        .status(status)
        .header("Content-Type", kind)
        .header("Content-Security-Policy", "default-src 'self'; style-src 'self' 'unsafe-inline'; connect-src 'none'")
        .body(Cow::Borrowed(body))
        .expect("a plain response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_places_as_javascript_does() {
        let text = "🎧 আমার word";
        let at = text.find("word").unwrap();
        let status = Status { word: (at, at + 4), length: text.len(), ..Status::default() };
        let page = page_status(status, text);
        assert_eq!((page["start"].as_u64(), page["end"].as_u64()), (Some(8), Some(12)));
        assert_eq!(page["progress"], 1.0);
        // Never inside a letter, or past the end
        assert_eq!([0, 1, 8, 99].map(|place| byte_at(text, place)), [0, 0, at, text.len()]);
        page_status(Status { word: (1, 999), length: 5, ..Status::default() }, text);
    }

    /// Every file a page asks for is built in.
    #[test]
    fn has_all_files() {
        for page in ["index.html", "fonts/fonts.css", "app.js", "deck.js", "settings.js", "now.js", "voices.js", "library.js", "shared.js"] {
            let body = asset(page).into_body();
            let text = std::str::from_utf8(&body).unwrap();
            let folder = page.rsplit_once('/').map_or("", |(folder, _)| folder);
            for part in text.split(['"', '\'']) {
                let file = part.trim_start_matches("./");
                if [".js", ".css", ".svg", ".woff2"].iter().any(|end| file.ends_with(end)) && !file.contains(' ') {
                    let path = if folder.is_empty() { file.into() } else { format!("{folder}/{file}") };
                    assert_eq!(asset(&path).status(), 200, "{page} asks for {path}");
                }
            }
        }
    }
}
