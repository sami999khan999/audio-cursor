//! One connection to Edge's speech service, spoken over one text at a time.
//!
//! Any failure mid-text drops the connection: a half-delivered answer can't be
//! told from the start of the next one. The caller opens another and retries.

use crate::token;
use anyhow::{Context, Result, anyhow, bail};
use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{HandshakeError, Message, WebSocket};

const HOST: &str = "speech.platform.bing.com:443";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
/// No answer at all for this long: the request is dead.
const SILENCE_TIMEOUT: Duration = Duration::from_secs(12);
/// How often a waiting read looks up to see whether it was cancelled.
const POLL: Duration = Duration::from_millis(150);

/// Seconds the server's clock is ahead of ours, learnt from a refused handshake.
static CLOCK_OFFSET: AtomicI64 = AtomicI64::new(0);

#[derive(Debug, Clone, PartialEq)]
pub struct Voice {
    pub id: String,
    pub speed: f32,
    pub pitch: f32,
}

pub enum Event<'a> {
    /// MP3 frames, 24 kHz mono, 48 kbit/s.
    Audio(&'a [u8]),
    /// A word starts this far into the text's audio.
    Word { at: Duration, text: String },
}

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("cancelled")
    }
}
impl std::error::Error for Cancelled {}

pub struct Session {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// 32 hex digits, unique enough to name a connection or a request.
fn new_id() -> String {
    use std::hash::{BuildHasher, RandomState};
    let half = || RandomState::new().hash_one(Instant::now());
    format!("{:016x}{:016x}", half(), half())
}

fn timestamp() -> String {
    httpdate::fmt_http_date(SystemTime::now())
}

const NO_VOICE: &str = "the voice service gave no speech: this voice may be down right now, so try another";

impl Session {
    pub fn open() -> Result<Self> {
        match Self::handshake() {
            Ok(session) => Ok(session),
            // The token holds the time: a refusal may only mean our clock is off.
            Err((_, Some(server_date))) => {
                let offset = server_date as i64 - now() as i64;
                CLOCK_OFFSET.store(offset, Ordering::Relaxed);
                Self::handshake().map_err(|(error, _)| error)
            }
            Err((error, None)) => Err(error),
        }
    }

    fn handshake() -> Result<Self, (anyhow::Error, Option<u64>)> {
        let plain = |e: anyhow::Error| (e, None);
        let stream = Self::tcp().map_err(plain)?;
        let clock = now().saturating_add_signed(CLOCK_OFFSET.load(Ordering::Relaxed));
        let mut request =
            token::synth_url(clock, &new_id()).into_client_request().map_err(|e| plain(e.into()))?;
        let headers = request.headers_mut();
        for (name, value) in [
            ("Pragma", "no-cache"),
            ("Cache-Control", "no-cache"),
            ("Origin", "chrome-extension://jdiccldimpdaibmpdkjnbmckianbfold"),
            (
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                 Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0",
            ),
        ] {
            headers.insert(name, value.parse().expect("a valid header"));
        }
        let mut socket = match tungstenite::client_tls(request, stream) {
            Ok((socket, _)) => socket,
            Err(HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                let date = response
                    .headers()
                    .get("date")
                    .and_then(|d| httpdate::parse_http_date(d.to_str().ok()?).ok())
                    .and_then(|d| Some(d.duration_since(UNIX_EPOCH).ok()?.as_secs()));
                return Err((anyhow!("the voice service refused ({})", response.status()), date));
            }
            Err(e) => return Err(plain(anyhow!("could not reach the voice service: {e}"))),
        };
        let config = r#"{"context":{"synthesis":{"audio":{"metadataoptions":{"sentenceBoundaryEnabled":"false","wordBoundaryEnabled":"true"},"outputFormat":"audio-24khz-48kbitrate-mono-mp3"}}}}"#;
        socket
            .send(Message::text(format!(
                "X-Timestamp:{}\r\nContent-Type:application/json; charset=utf-8\r\nPath:speech.config\r\n\r\n{config}",
                timestamp()
            )))
            .map_err(|e| plain(e.into()))?;
        let tcp = match socket.get_ref() {
            MaybeTlsStream::Plain(s) => Some(s),
            #[cfg(target_os = "linux")]
            MaybeTlsStream::Rustls(s) => Some(&s.sock),
            #[cfg(windows)]
            MaybeTlsStream::NativeTls(s) => Some(s.get_ref()),
            _ => None,
        };
        if let Some(tcp) = tcp {
            tcp.set_read_timeout(Some(POLL)).map_err(|e| plain(e.into()))?;
        }
        Ok(Self { socket })
    }

    fn tcp() -> Result<TcpStream> {
        let addresses = HOST.to_socket_addrs().context("no internet connection")?;
        let mut last = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
                Ok(stream) => {
                    stream.set_nodelay(true)?;
                    stream.set_read_timeout(Some(CONNECT_TIMEOUT))?;
                    stream.set_write_timeout(Some(CONNECT_TIMEOUT))?;
                    return Ok(stream);
                }
                Err(e) => last = Some(e),
            }
        }
        Err(last.map_or_else(|| anyhow!("no address"), Into::into))
            .context("could not reach the voice service")
    }

    /// Speak `text`, handing over audio and words as they arrive.
    pub fn speak(
        &mut self,
        text: &str,
        voice: &Voice,
        cancelled: &dyn Fn() -> bool,
        on_event: &mut dyn FnMut(Event),
    ) -> Result<()> {
        self.socket.send(Message::text(format!(
            "X-RequestId:{}\r\nContent-Type:application/ssml+xml\r\nX-Timestamp:{}\r\nPath:ssml\r\n\r\n{}",
            new_id(),
            timestamp(),
            ssml(text, voice)
        )))?;
        let mut last_heard = Instant::now();
        let mut audio = false;
        loop {
            if cancelled() {
                return Err(Cancelled.into());
            }
            let message = match self.socket.read() {
                Ok(message) => message,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    if last_heard.elapsed() > SILENCE_TIMEOUT {
                        bail!(if audio { "the voice service stopped answering" } else { NO_VOICE });
                    }
                    continue;
                }
                // It takes any request, and hangs up on those for a voice that is down.
                Err(_) if !audio => bail!(NO_VOICE),
                Err(e) => return Err(e.into()),
            };
            last_heard = Instant::now();
            match message {
                Message::Binary(bytes) => {
                    if let Some(body) = audio_body(&bytes) {
                        audio = true;
                        on_event(Event::Audio(body));
                    }
                }
                Message::Text(text) => {
                    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                    if head.contains("Path:turn.end") {
                        return if audio { Ok(()) } else { Err(anyhow!("the voice service sent no audio")) };
                    }
                    if head.contains("Path:audio.metadata") {
                        words(body).into_iter().for_each(&mut *on_event);
                    }
                }
                Message::Close(_) => bail!(if audio { "the voice service hung up" } else { NO_VOICE }),
                _ => {}
            }
        }
    }
}

/// The MP3 bytes of a frame: two bytes of header length, the header, then audio.
fn audio_body(frame: &[u8]) -> Option<&[u8]> {
    let length = u16::from_be_bytes([*frame.first()?, *frame.get(1)?]) as usize;
    let header = frame.get(2..2 + length)?;
    let body = &frame[2 + length..];
    let is_audio = String::from_utf8_lossy(header).contains("Path:audio");
    (is_audio && !body.is_empty()).then_some(body)
}

fn words(json: &str) -> Vec<Event<'static>> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let items = value["Metadata"].as_array().cloned().unwrap_or_default();
    items
        .iter()
        .filter(|item| item["Type"] == "WordBoundary")
        .filter_map(|item| {
            let data = &item["Data"];
            // Offsets are in units of 100 ns.
            let at = Duration::from_nanos(data["Offset"].as_u64()? * 100);
            Some(Event::Word { at, text: unescape(data["text"]["Text"].as_str()?) })
        })
        .collect()
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// XML text: escaped, without the control characters XML has no way to hold.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\n' | '\t' | '\r' => out.push(c),
            c if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn ssml(text: &str, voice: &Voice) -> String {
    let locale: String = voice.id.splitn(3, '-').take(2).collect::<Vec<_>>().join("-");
    format!(
        "<speak version=\"1.0\" xmlns=\"http://www.w3.org/2001/10/synthesis\" xml:lang=\"{}\">\
         <voice name=\"{}\"><prosody pitch=\"{:+}Hz\" rate=\"{:+}%\" volume=\"+0%\">{}</prosody></voice></speak>",
        escape(&locale),
        escape(&voice.id),
        ((voice.pitch - 1.0) * 50.0).round() as i32,
        ((voice.speed - 1.0) * 100.0).round() as i32,
        escape(text)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssml_is_escaped() {
        let voice = Voice { id: "en-US-JennyNeural".into(), speed: 1.25, pitch: 0.8 };
        let out = ssml("a < b & \u{1b}[0m", &voice);
        assert!(out.contains("a &lt; b &amp;  [0m"));
        assert!(out.contains("rate=\"+25%\""));
        assert!(out.contains("pitch=\"-10Hz\""));
        assert!(out.contains("xml:lang=\"en-US\""));
    }

    #[test]
    fn frames_are_split() {
        assert_eq!(audio_body(b"\x00\x0cPath:audio\r\nMP3"), Some(&b"MP3"[..]));
        assert_eq!(audio_body(b"\x00\x0cPath:audio\r\n"), None);
        assert_eq!(audio_body(b"\x00\xffshort"), None);
        assert_eq!(audio_body(b""), None);
    }

    /// Needs the internet: `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn speaks() {
        let voice = Voice { id: "en-US-JennyNeural".into(), speed: 1.0, pitch: 1.0 };
        let mut session = Session::open().unwrap();
        for _ in 0..2 {
            let (mut bytes, mut heard) = (0, Vec::new());
            session
                .speak("Hello there, friend.", &voice, &|| false, &mut |e| match e {
                    Event::Audio(a) => bytes += a.len(),
                    Event::Word { text, at } => heard.push((text, at)),
                })
                .unwrap();
            assert!(bytes > 4000, "{bytes}");
            assert_eq!(heard.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), ["Hello", "there", "friend"]);
            assert!(heard[0].1 < Duration::from_secs(1), "each text starts its own clock");
        }
    }
}
