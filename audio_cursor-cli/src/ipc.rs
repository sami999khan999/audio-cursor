//! How the commands and the terminal UI talk to the background process: one line
//! of JSON each way over a local socket (a named pipe on Windows).
//!
//! `{"action":"read","text":"…"}` and `{"action":"toggle"}` are the requests the
//! extension's `bin/speak.js` takes, answered the same way.

use anyhow::{Context, Result, bail};
use interprocess::local_socket::{Listener, ListenerOptions, Name, Stream, prelude::*};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Request {
    Read {
        text: String,
        /// Try this voice, just once and without remembering the text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        voice: Option<String>,
    },
    /// Read what is selected, or stop if that is what is being read.
    ReadSelection,
    ReadRecent { index: usize },
    ExportSelection,
    ExportRecent { index: usize },
    Toggle,
    Stop,
    Next,
    Previous,
    /// The settings file has changed.
    Reload,
    Status {
        /// The text the caller already has; it is only sent if there is another.
        #[serde(default)]
        text_id: u64,
    },
    Quit,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    #[serde(flatten)]
    request: Request,
    /// More requests will follow on this connection.
    #[serde(default)]
    keep: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub pid: u32,
    /// "idle", "loading", "playing" or "paused"
    pub state: String,
    pub text_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Bytes of the text: the word being said.
    pub word: (usize, usize),
    pub length: usize,
    pub levels: Vec<f32>,
    /// The latest thing worth telling, and a number that goes up with each.
    pub notice: String,
    pub notice_id: u64,
    /// Parts done and parts in all, while an export is running.
    pub export: Option<(usize, usize)>,
    /// What is wrong with the hotkeys, if anything.
    #[serde(default)]
    pub hotkeys: String,
    /// The start of each text read lately, the last one first.
    pub recent: Vec<String>,
}

fn name() -> Result<Name<'static>> {
    #[cfg(unix)]
    {
        use interprocess::local_socket::GenericFilePath;
        Ok(socket_path()?.to_fs_name::<GenericFilePath>()?)
    }
    #[cfg(windows)]
    {
        use interprocess::local_socket::GenericNamespaced;
        let user = std::env::var("USERNAME").unwrap_or_default();
        let name = std::env::var("AUDIO_CURSOR_SOCKET").unwrap_or_else(|_| format!("audio-cursor-{user}"));
        Ok(name.to_ns_name::<GenericNamespaced>()?)
    }
}

#[cfg(unix)]
fn socket_path() -> Result<std::path::PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    if let Some(path) = std::env::var_os("AUDIO_CURSOR_SOCKET") {
        return Ok(path.into());
    }
    // Not the extension's own `audio-cursor` folder: its clients list what is in there.
    let dir = match dirs::runtime_dir() {
        Some(dir) => dir.join("audio-cursor-desktop"),
        None => dirs::cache_dir().context("no home folder")?.join("audio-cursor-desktop"),
    };
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    if std::fs::metadata(&dir)?.permissions().mode() & 0o077 != 0 {
        bail!("{} is open to other users (owner {})", dir.display(), std::fs::metadata(&dir)?.uid());
    }
    Ok(dir.join("daemon.sock"))
}

pub struct Client(BufReader<Stream>);

impl Client {
    pub fn connect() -> Result<Self> {
        Ok(Self(BufReader::new(Stream::connect(name()?)?)))
    }

    /// Connect to the background process, starting it if need be, and starting it
    /// again if it is left over from another version and has nothing to do.
    pub fn connect_or_start() -> Result<Self> {
        if let Ok(mut client) = Self::connect() {
            let status = client.ask(Request::Status { text_id: 0 })?.status.unwrap_or_default();
            if status.version == env!("CARGO_PKG_VERSION") || status.state != "idle" || status.export.is_some() {
                return Ok(client);
            }
            client.ask(Request::Quit)?;
            std::thread::sleep(Duration::from_millis(200));
        }
        spawn_daemon()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match Self::connect() {
                Ok(client) => return Ok(client),
                Err(e) if Instant::now() > deadline => {
                    return Err(e).context("the background process did not start: run `audio-cursor daemon` to see why");
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }

    /// Send a request; a refusal comes back as an error.
    pub fn ask(&mut self, request: Request) -> Result<Reply> {
        let mut line = serde_json::to_string(&Envelope { request, keep: true })?;
        line.push('\n');
        self.0.get_mut().write_all(line.as_bytes())?;
        line.clear();
        if self.0.read_line(&mut line)? == 0 {
            bail!("the background process has gone");
        }
        let reply: Reply = serde_json::from_str(&line)?;
        if !reply.ok {
            bail!(reply.error.unwrap_or_else(|| "it did not work".into()));
        }
        Ok(reply)
    }
}

fn spawn_daemon() -> Result<()> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000 | 0x0000_0200); // no window, own group
    command.spawn().context("starting the background process")?;
    Ok(())
}

pub fn listen() -> Result<Listener> {
    if Client::connect().is_ok() {
        bail!("Audio Cursor is already running");
    }
    Ok(ListenerOptions::new().name(name()?).try_overwrite(true).create_sync()?)
}

/// Answer one caller until it leaves.
pub fn serve(stream: Stream, handle: impl Fn(Request) -> Result<Reply>) {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let (reply, keep) = match serde_json::from_str::<Envelope>(&line) {
            Ok(Envelope { request, keep }) => (handle(request), keep),
            Err(e) => (Err(anyhow::anyhow!("bad request: {e}")), false),
        };
        let reply = reply.unwrap_or_else(|e| Reply { error: Some(format!("{e:#}")), ..Reply::default() });
        let mut answer = serde_json::to_string(&reply).expect("a reply is plain data");
        answer.push('\n');
        if stream.get_mut().write_all(answer.as_bytes()).is_err() || !keep {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_extension_readers_requests() {
        let read: Envelope = serde_json::from_str(r#"{"action":"read","text":"hi"}"#).unwrap();
        assert!(matches!(read.request, Request::Read { text, voice: None } if text == "hi"));
        assert!(!read.keep);
        let toggle: Envelope = serde_json::from_str(r#"{"action":"toggle"}"#).unwrap();
        assert!(matches!(toggle.request, Request::Toggle));
        assert!(serde_json::from_str::<Envelope>(r#"{"action":"explode"}"#).is_err());
    }
}
