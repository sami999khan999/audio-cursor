//! Reads one text aloud at a time: fetches speech ahead, plays it, and knows
//! which word is being said.
//!
//! Every start, seek or stop begins a new generation; a worker thread belongs to
//! one and quits when it is no longer the current one.

use crate::chunk;
use crate::config::Config;
use crate::edge::{Cancelled, Event, Session, Voice};
use crate::sound::{Resampler, Softener};
use anyhow::{Context, Result};
use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, SampleRate, Source};
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub const RATE: u32 = 24_000;
const CHUNK_SIZE: usize = 300;
/// Speech held ready ahead of what is playing.
const AHEAD: usize = RATE as usize * 25;
const RECYCLE_AFTER: usize = 25;
const RETRY_PAUSES: [u64; 3] = [250, 800, 2000];
/// Samples handed to the device at a time, and so how finely position is known.
const BLOCK: usize = 240;
const LEVELS: usize = 100;

/// What each sample is multiplied by, as the bits of an f32.
static GAIN: AtomicU32 = AtomicU32::new(0x3F80_0000);

/// 0 to 1. The ear hears the square of it as even steps.
pub fn set_volume(volume: f32) {
    GAIN.store((volume * volume).to_bits(), Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Idle,
    Playing,
    Paused,
}

struct Mark {
    sample: u64,
    word: Range<usize>,
}

/// Speech waiting to be played, and the words in it.
#[derive(Default)]
struct Queue {
    pcm: VecDeque<i16>,
    played: u64,
    marks: VecDeque<Mark>,
    word: Range<usize>,
    levels: VecDeque<f32>,
    /// Nothing more will be added.
    complete: bool,
}

impl Queue {
    fn end(&self) -> u64 {
        self.played + self.pcm.len() as u64
    }

    fn take(&mut self, out: &mut VecDeque<i16>) {
        let n = BLOCK.min(self.pcm.len());
        out.extend(self.pcm.drain(..n));
        self.played += n as u64;
        while self.marks.front().is_some_and(|m| m.sample < self.played) {
            self.word = self.marks.pop_front().unwrap().word;
        }
        let peak = out.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        self.levels.push_back(peak as f32 / 32768.0);
        if self.levels.len() > LEVELS * 2 {
            self.levels.pop_front();
        }
    }

    /// Forget speech from `sample` on that has not been played yet.
    fn cut(&mut self, sample: u64) {
        let keep = sample.saturating_sub(self.played) as usize;
        self.pcm.truncate(keep);
        self.marks.retain(|m| m.sample < sample);
    }
}

type Shared = Arc<Mutex<Queue>>;

/// What the audio device pulls from. Never ends: it is silent when there is
/// nothing ready, and goes away with the device.
struct Feed {
    queue: Shared,
    block: VecDeque<i16>,
    silence: usize,
    softener: Softener,
    resampler: Resampler,
    rate: SampleRate,
}

impl Feed {
    fn new(queue: Shared, rate: SampleRate) -> Self {
        Self {
            queue,
            block: VecDeque::new(),
            silence: 0,
            softener: Softener::new(RATE),
            resampler: Resampler::new(RATE, rate.get()),
            rate,
        }
    }
}

impl Iterator for Feed {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let Self { queue, block, silence, softener, resampler, .. } = self;
        let sample = resampler.next(|| softener.soften(speech(queue, block, silence)));
        Some(sample * f32::from_bits(GAIN.load(Ordering::Relaxed)))
    }
}

/// The next sample of speech, or of silence when none is ready.
fn speech(queue: &Shared, block: &mut VecDeque<i16>, silence: &mut usize) -> f32 {
    if block.is_empty() {
        if *silence > 0 {
            *silence -= 1;
            return 0.0;
        }
        queue.lock().unwrap().take(block);
        if block.is_empty() {
            *silence = BLOCK;
        }
    }
    block.pop_front().map_or(0.0, |s| s as f32 / 32768.0)
}

impl Source for Feed {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::MIN
    }
    fn sample_rate(&self) -> SampleRate {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// The audio device lives on a thread of its own, open only while it is needed.
struct Output(Sender<(Option<Shared>, Sender<Result<()>>)>);

impl Output {
    fn new() -> Self {
        let (tx, rx) = channel::<(Option<Shared>, Sender<Result<()>>)>();
        std::thread::spawn(move || {
            let mut device: Option<MixerDeviceSink> = None;
            for (queue, done) in rx {
                drop(device.take());
                let result = match queue {
                    None => Ok(()),
                    Some(queue) => DeviceSinkBuilder::open_default_sink()
                        .context("no sound device could be opened")
                        .map(|mut sink| {
                            sink.log_on_drop(false);
                            let rate = sink.config().sample_rate();
                            sink.mixer().add(Feed::new(queue, rate));
                            device = Some(sink);
                        }),
                };
                let _ = done.send(result);
            }
        });
        Self(tx)
    }

    fn set(&self, queue: Option<Shared>) -> Result<()> {
        let (tx, rx) = channel();
        self.0.send((queue, tx)).context("the sound thread is gone")?;
        rx.recv().context("the sound thread is gone")?
    }
}

/// A text ready to be spoken: what will be said, and the pieces it is sent in.
#[derive(Default, Clone)]
struct Reading {
    text: String,
    pieces: Vec<Range<usize>>,
    sentences: Vec<usize>,
}

impl Reading {
    fn new(text: &str, config: &Config) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let markdown = config.markdown && chunk::looks_like_markdown(&text);
        let mut spoken = String::new();
        let mut pieces = Vec::new();
        for c in chunk::chunk_text(&text, CHUNK_SIZE, config.speak_code, markdown) {
            let start = spoken.len();
            spoken.push_str(&c.spoken);
            // Text with no letter or digit makes no sound, and the service calls that an error.
            if c.spoken.chars().any(char::is_alphanumeric) {
                pieces.push(start..spoken.len());
            }
        }
        let sentences = chunk::sentence_starts(&spoken);
        Self { text: spoken, pieces, sentences }
    }

    /// The start of the word that byte `at` is in.
    fn word_at(&self, at: usize) -> usize {
        let at = (0..=at.min(self.text.len())).rev().find(|&i| self.text.is_char_boundary(i)).unwrap_or(0);
        self.text[..at].char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8())
    }

    /// What is left to say from `from` on.
    fn from(&self, from: usize) -> Vec<Range<usize>> {
        self.pieces
            .iter()
            .filter(|p| p.end > from)
            .map(|p| p.start.max(from)..p.end)
            .filter(|p| self.text[p.clone()].chars().any(char::is_alphanumeric))
            .collect()
    }
}

struct Inner {
    state: State,
    generation: u64,
    text_id: u64,
    reading: Reading,
    voice: Voice,
    queue: Shared,
}

pub struct Engine {
    inner: Mutex<Inner>,
    output: Mutex<Output>,
    on_error: Box<dyn Fn(&str) + Send + Sync>,
}

pub struct Snapshot {
    pub state: State,
    pub text_id: u64,
    pub word: Range<usize>,
    pub length: usize,
    /// Playing, but the speech has not arrived yet.
    pub loading: bool,
    pub levels: Vec<f32>,
}

impl Engine {
    pub fn new(on_error: impl Fn(&str) + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(Inner {
                state: State::Idle,
                generation: 0,
                text_id: 0,
                reading: Reading::default(),
                voice: Config::default().voice(),
                queue: Shared::default(),
            }),
            output: Mutex::new(Output::new()),
            on_error: Box::new(on_error),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    pub fn state(&self) -> State {
        self.inner().state
    }

    /// Start reading `text`, in place of anything being read.
    pub fn read(self: &Arc<Self>, text: &str, config: &Config, voice: Voice) -> Result<()> {
        let reading = Reading::new(text, config);
        anyhow::ensure!(!reading.pieces.is_empty(), "there is nothing to read in that");
        {
            let mut inner = self.inner();
            inner.text_id += 1;
            inner.reading = reading;
            inner.voice = voice;
        }
        self.start(0)
    }

    fn start(self: &Arc<Self>, from: usize) -> Result<()> {
        let output = self.output.lock().unwrap();
        let (generation, queue, pieces) = {
            let mut inner = self.inner();
            inner.generation += 1;
            inner.queue = Arc::new(Mutex::new(Queue { word: from..from, ..Queue::default() }));
            inner.state = State::Playing;
            (inner.generation, inner.queue.clone(), inner.reading.from(from))
        };
        if let Err(e) = output.set(Some(queue.clone())) {
            self.inner().state = State::Idle;
            return Err(e);
        }
        drop(output);
        let engine = self.clone();
        std::thread::spawn(move || engine.work(generation, queue, pieces));
        Ok(())
    }

    fn work(&self, generation: u64, queue: Shared, pieces: Vec<Range<usize>>) {
        let stale = || self.inner().generation != generation;
        let (text, voice) = {
            let inner = self.inner();
            (inner.reading.text.clone(), inner.voice.clone())
        };
        let mut session = None;
        let mut result = Ok(());
        for (n, piece) in pieces.into_iter().enumerate() {
            while queue.lock().unwrap().pcm.len() > AHEAD {
                if stale() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            // A connection gets slower the more it has spoken.
            if n % RECYCLE_AFTER == RECYCLE_AFTER - 1 {
                session = None;
            }
            result = fetch(&mut session, &queue, &text, piece, &voice, &stale);
            if result.is_err() {
                break;
            }
        }
        drop(session);
        if stale() || result.as_ref().is_err_and(|e| e.is::<Cancelled>()) {
            return;
        }
        queue.lock().unwrap().complete = true;
        // Say what did arrive, then let the device play out its last moments.
        while !queue.lock().unwrap().pcm.is_empty() {
            std::thread::sleep(Duration::from_millis(40));
            if stale() {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
        let error = result.err().map(|e| format!("{e:#}"));
        // The device lock comes first, as in `start`, so a new read can't be cut off.
        let output = self.output.lock().unwrap();
        {
            let mut inner = self.inner();
            if inner.generation != generation {
                return;
            }
            inner.state = State::Idle;
        }
        let _ = output.set(None);
        drop(output);
        if let Some(error) = error {
            (self.on_error)(&error);
        }
    }

    pub fn stop(&self) {
        let output = self.output.lock().unwrap();
        {
            let mut inner = self.inner();
            inner.generation += 1;
            inner.state = State::Idle;
        }
        let _ = output.set(None);
    }

    /// Pause, resume, or read the last text again.
    pub fn toggle(self: &Arc<Self>) -> Result<()> {
        let state = self.state();
        if state == State::Idle {
            anyhow::ensure!(!self.inner().reading.pieces.is_empty(), "nothing has been read yet");
            return self.start(0);
        }
        let output = self.output.lock().unwrap();
        let queue = {
            let mut inner = self.inner();
            match inner.state {
                State::Playing => {
                    inner.state = State::Paused;
                    None
                }
                State::Paused => {
                    inner.state = State::Playing;
                    Some(inner.queue.clone())
                }
                // It finished in the meantime.
                State::Idle => return Ok(()),
            }
        };
        output.set(queue)
    }

    /// Move by sentences: 1 is the next one, -1 the start of this one or the one before.
    pub fn skip(self: &Arc<Self>, by: i32) -> Result<()> {
        let target = {
            let inner = self.inner();
            if inner.state == State::Idle {
                return Ok(());
            }
            let at = inner.queue.lock().unwrap().word.start;
            let starts = &inner.reading.sentences;
            if by > 0 {
                starts.iter().copied().find(|&s| s > at)
            } else {
                Some(starts.iter().copied().rev().find(|&s| s + 12 < at).unwrap_or(0))
            }
        };
        match target {
            Some(at) if !self.inner().reading.from(at).is_empty() => self.start(at),
            _ => {
                self.stop();
                Ok(())
            }
        }
    }

    /// Read on from the word at byte `at`, also when the reading was over.
    pub fn seek(self: &Arc<Self>, at: usize) -> Result<()> {
        let from = {
            let inner = self.inner();
            anyhow::ensure!(!inner.reading.pieces.is_empty(), "nothing has been read yet");
            inner.reading.word_at(at)
        };
        if self.inner().reading.from(from).is_empty() {
            self.stop();
            return Ok(());
        }
        self.start(from)
    }

    /// Use a new voice, from the word being said if something is.
    pub fn set_voice(self: &Arc<Self>, voice: Voice) -> Result<()> {
        let (state, at) = {
            let mut inner = self.inner();
            if inner.voice == voice {
                return Ok(());
            }
            inner.voice = voice;
            let at = inner.queue.lock().unwrap().word.start;
            (inner.state, at)
        };
        match state {
            State::Idle => Ok(()),
            State::Playing => self.start(at),
            State::Paused => {
                self.start(at)?;
                self.toggle()
            }
        }
    }

    pub fn text(&self) -> String {
        self.inner().reading.text.clone()
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = self.inner();
        let queue = inner.queue.lock().unwrap();
        let mut levels: Vec<f32> = queue.levels.iter().copied().collect();
        // Two blocks to a bar
        levels = levels.chunks(2).map(|c| c.iter().copied().fold(0.0, f32::max)).collect();
        Snapshot {
            state: inner.state,
            text_id: inner.text_id,
            word: queue.word.clone(),
            length: inner.reading.text.len(),
            loading: inner.state == State::Playing && queue.pcm.is_empty() && !queue.complete,
            levels,
        }
    }
}

/// Fetch one piece into the queue, retrying from the last word that arrived.
fn fetch(
    session: &mut Option<Session>,
    queue: &Shared,
    text: &str,
    piece: Range<usize>,
    voice: &Voice,
    stale: &dyn Fn() -> bool,
) -> Result<()> {
    let mut from = piece.start;
    let mut attempt = 0;
    loop {
        let base = queue.lock().unwrap().end();
        let mut decoder = Mp3::new();
        let mut cursor = from;
        let mut last_mark = None;
        let result = (|| {
            if session.is_none() {
                *session = Some(Session::open()?);
            }
            session.as_mut().unwrap().speak(&text[from..piece.end], voice, stale, &mut |event| match event {
                Event::Audio(bytes) => {
                    let mut queue = queue.lock().unwrap();
                    decoder.feed(bytes, |pcm| queue.pcm.extend(pcm));
                }
                Event::Word { at, text: word } => {
                    if let Some(found) = text[cursor..piece.end].find(&word) {
                        let start = cursor + found;
                        cursor = start + word.len();
                        let sample = base + (at.as_secs_f64() * RATE as f64) as u64;
                        last_mark = Some((sample, start));
                        queue.lock().unwrap().marks.push_back(Mark { sample, word: start..cursor });
                    }
                }
            })
        })();
        let Err(error) = result else {
            let mut queue = queue.lock().unwrap();
            decoder.finish(|pcm| queue.pcm.extend(pcm));
            return Ok(());
        };
        *session = None;
        if error.is::<Cancelled>() || stale() || attempt == RETRY_PAUSES.len() {
            return Err(error);
        }
        let (sample, position) = last_mark.unwrap_or((base, from));
        queue.lock().unwrap().cut(sample);
        from = position;
        std::thread::sleep(Duration::from_millis(RETRY_PAUSES[attempt]));
        attempt += 1;
    }
}

/// Decodes MP3 as it trickles in.
struct Mp3 {
    decoder: nanomp3::Decoder,
    pending: Vec<u8>,
    pcm: Vec<i16>,
}

/// 24 kHz, 96 kbit/s: every frame is this long.
const FRAME: usize = 288;

impl Mp3 {
    fn new() -> Self {
        Self {
            decoder: nanomp3::Decoder::new(),
            pending: Vec::new(),
            pcm: vec![0; nanomp3::MAX_SAMPLES_PER_FRAME],
        }
    }

    fn feed(&mut self, bytes: &[u8], out: impl FnMut(&[i16])) {
        self.pending.extend_from_slice(bytes);
        // The decoder looks past a frame to be sure of it, so keep a few back.
        self.decode(FRAME * 4, out);
    }

    fn finish(&mut self, out: impl FnMut(&[i16])) {
        self.decode(0, out);
    }

    fn decode(&mut self, keep: usize, mut out: impl FnMut(&[i16])) {
        let mut at = 0;
        while self.pending.len() - at > keep {
            let (used, frame) = self.decoder.decode(&self.pending[at..], &mut self.pcm);
            if used == 0 {
                break;
            }
            at += used;
            if let Ok(frame) = frame {
                out(&self.pcm[..frame.samples_produced]);
            }
        }
        self.pending.drain(..at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readings_skip_what_makes_no_sound() {
        let config = Config::default();
        assert!(Reading::new("--- *** ...", &config).pieces.is_empty());
        let reading = Reading::new("One two. Three four.\r\nFive.", &config);
        assert_eq!(reading.text, "One two. Three four.\nFive.");
        assert_eq!(reading.from(9), vec![9..26]);
        assert!(reading.from(25).is_empty());
        assert_eq!([0, 3, 4, 6, 999].map(|at| reading.word_at(at)), [0, 0, 4, 4, 21]);
        assert_eq!(Reading::new("আমার সোনার", &config).word_at(17), 13);
    }

    #[test]
    fn queue_follows_the_words() {
        let mut queue = Queue { pcm: vec![100; 1000].into(), ..Queue::default() };
        queue.marks = [(0, 0..3), (300, 4..7), (900, 8..9)].map(|(sample, word)| Mark { sample, word }).into();
        let mut out = VecDeque::new();
        queue.take(&mut out);
        assert_eq!((queue.word.clone(), out.len()), (0..3, BLOCK));
        queue.take(&mut out);
        assert_eq!(queue.word, 4..7);
        queue.cut(900);
        assert_eq!((queue.end(), queue.marks.len()), (900, 0));
        queue.cut(10);
        assert_eq!(queue.end(), 480, "what was played stays played");
    }
}
