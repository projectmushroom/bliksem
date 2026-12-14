//! Plays a DI stream through exactly one socket per play, because DI allows one stream per key and the newest wins.
//! Hopping waits for the old socket to close before opening the new one, so we never kick ourselves.
use crate::log::note;
use crate::meter::{Blocks, Meter};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::{Consumer, Producer, RingBuffer};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    Connecting,
    Buffering,
    Playing,
    Reconnecting,
    Refused,
    NoAudio,
}

#[derive(Clone)]
pub struct Timing {
    /// Waits after a network failure; the last one repeats forever.
    pub retry: Vec<Duration>,
    /// Waits after a 401 or 403, then give up.
    pub refused: Vec<Duration>,
    /// A cut this soon is likely a kick. Reconnect once in case it was a blip; a second one means another device
    /// wants the key, and fighting it would kill both.
    pub kick_window: Duration,
    pub kick_limit: u32,
    pub preroll: f32,
    /// No bytes for this long means the stream is dead.
    pub stall: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        let secs = |v: &[f32]| v.iter().map(|s| Duration::from_secs_f32(*s)).collect();
        Self {
            retry: secs(&[0.5, 1.0, 2.0, 4.0, 8.0, 15.0, 30.0]),
            refused: secs(&[1.5, 5.0, 15.0, 30.0]),
            kick_window: Duration::from_secs(30),
            kick_limit: 2,
            preroll: 1.0,
            stall: Duration::from_secs(10),
        }
    }
}

/// Where the sound goes. `Silent` runs at real speed with no device, so tests make no noise.
#[derive(Clone, Copy, PartialEq)]
pub enum Sink {
    Device,
    Silent,
}

#[derive(Default)]
struct Cancel {
    fired: AtomicBool,
    socket: Mutex<Option<TcpStream>>,
}

impl Cancel {
    fn fire(&self) {
        self.fired.store(true, Relaxed);
        if let Some(s) = self.socket.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
    fn fired(&self) -> bool {
        self.fired.load(Relaxed)
    }
}

#[derive(Default)]
struct Replay {
    available: AtomicU32,
    delay: AtomicU32,
}

/// The callback owns the entire tape. Keep live audio at full precision and store
/// only the rewind copy as stereo PCM16 (about 101 MiB at 44.1 kHz).
struct Tape {
    frames: Vec<[i16; 2]>,
    head: usize,
    used: usize,
    delay: usize,
    previous: (f32, f32),
    fade: f32,
}

impl Tape {
    fn new(rate: u32) -> Self {
        Self {
            frames: vec![[0; 2]; rate as usize * 600],
            head: 0, used: 0, delay: 0, previous: (0.0, 0.0), fade: 0.0,
        }
    }

    fn seek(&mut self, delay: usize, last: (f32, f32)) {
        let delay = delay.min(self.used);
        if delay != self.delay {
            self.delay = delay;
            self.previous = last;
            self.fade = 1.0;
        }
    }

    fn push(&mut self, live: (f32, f32), step: f32) -> (f32, f32) {
        let n = self.frames.len();
        let (l, r) = if self.delay == 0 {
            live
        } else {
            let [l, r] = self.frames[(self.head + n - self.delay) % n];
            (l as f32 / 32768.0, r as f32 / 32768.0)
        };
        self.frames[self.head] = [(live.0 * 32768.0) as i16, (live.1 * 32768.0) as i16];
        self.head = (self.head + 1) % n;
        self.used = (self.used + 1).min(n);
        self.fade = (self.fade - step).max(0.0);
        (l + (self.previous.0 - l) * self.fade, r + (self.previous.1 - r) * self.fade)
    }
}

struct Shared {
    volume: AtomicU32,
    replay: Replay,
    state: Mutex<State>,
    frames: AtomicU64,
    rate: AtomicU32,
}

impl Shared {
    fn new(volume: u32) -> Self {
        Self {
            volume: AtomicU32::new(volume),
            replay: Replay::default(),
            state: Mutex::new(State::Idle),
            frames: AtomicU64::new(0),
            rate: AtomicU32::new(44100),
        }
    }
}

pub struct Radio {
    pub meter: Arc<Meter>,
    pub timing: Timing,
    pub sink: Sink,
    shared: Arc<Shared>,
    job: Option<(Arc<Cancel>, JoinHandle<()>)>,
    closing: Option<JoinHandle<()>>,
}

impl Radio {
    pub fn new(sink: Sink) -> Self {
        Self {
            meter: Arc::default(),
            timing: Timing::default(),
            sink,
            shared: Arc::new(Shared::new(100)),
            job: None,
            closing: None,
        }
    }

    pub fn state(&self) -> State {
        *self.shared.state.lock().unwrap()
    }

    /// Seconds of audio rendered since the last play.
    pub fn rendered(&self) -> f64 {
        self.shared.frames.load(Relaxed) as f64 / self.shared.rate.load(Relaxed) as f64
    }

    pub fn set_volume(&self, percent: u8) {
        self.shared.volume.store(percent.min(100) as u32, Relaxed);
    }

    pub fn delay(&self) -> u32 {
        self.shared.replay.delay.load(Relaxed)
    }

    pub fn available(&self) -> u32 {
        self.shared.replay.available.load(Relaxed)
    }

    pub fn rewind(&self, seconds: u32) {
        self.shared.replay.delay.store(seconds.min(self.available()), Relaxed);
    }

    pub fn play(&mut self, urls: Vec<String>) {
        self.halt();
        *self.shared.state.lock().unwrap() = State::Connecting;
        let cancel = Arc::new(Cancel::default());
        let previous = self.closing.take();
        let ctx = Ctx { cancel: cancel.clone(), shared: self.shared.clone(), meter: self.meter.clone(), timing: self.timing.clone(), sink: self.sink, flow: Arc::default() };
        let handle = thread::spawn(move || {
            if let Some(p) = previous {
                let _ = p.join();
            }
            ctx.shared.frames.store(0, Relaxed);
            run(urls, &ctx);
        });
        self.job = Some((cancel, handle));
    }

    pub fn stop(&mut self) {
        self.halt();
        *self.shared.state.lock().unwrap() = State::Idle;
    }

    /// Cuts the socket at once and leaves the join to the next play, so the UI never waits on the network.
    fn halt(&mut self) {
        if let Some((cancel, handle)) = self.job.take() {
            cancel.fire();
            self.closing = Some(handle);
            // The outgoing callback can still write its last few frames during the fade.
            self.shared = Arc::new(Shared::new(self.shared.volume.load(Relaxed)));
            self.meter = Arc::default();
        }
    }
}

impl Drop for Radio {
    fn drop(&mut self) {
        self.halt();
    }
}

#[derive(Default)]
struct Flow {
    started: AtomicBool,
    lost: AtomicBool,
    /// The output is going away: fade out, then say so.
    closing: AtomicBool,
    faded: AtomicBool,
    // Counted where they happen, written out by `report`: the audio thread must not touch the disk.
    xruns: AtomicU32,
    dry: AtomicU32,
    clips: AtomicU32,
    decode_errors: AtomicU32,
    late_ms: AtomicU32,
}

impl Flow {
    fn report(&self) {
        let [xruns, dry, clips, decode_errors, late_ms] = [&self.xruns, &self.dry, &self.clips, &self.decode_errors, &self.late_ms].map(|n| n.swap(0, Relaxed));
        if xruns + dry + clips + decode_errors + late_ms > 0 {
            note("audio_health", json!({ "xruns": xruns, "dry": dry, "clips": clips, "decode_errors": decode_errors, "late_ms": late_ms }));
        }
    }
}

/// An underrun is a blip the output recovers from by itself. Treating it as a lost device rebuilt the output and
/// reconnected the stream, turning one small glitch into a big one.
fn fatal(kind: cpal::ErrorKind) -> bool {
    !matches!(kind, cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied)
}

struct Ctx {
    cancel: Arc<Cancel>,
    shared: Arc<Shared>,
    meter: Arc<Meter>,
    timing: Timing,
    sink: Sink,
    flow: Arc<Flow>,
}

impl Ctx {
    fn set(&self, s: State) {
        // Under the lock, so a worker that was cancelled can never overwrite the state of its replacement.
        let mut state = self.shared.state.lock().unwrap();
        if !self.cancel.fired() && *state != s {
            *state = s;
            drop(state);
            note("state", json!({ "state": format!("{s:?}") }));
        }
    }
    fn state(&self) -> State {
        *self.shared.state.lock().unwrap()
    }
    /// False if cancelled during the wait.
    fn wait(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.cancel.fired() {
                return false;
            }
            thread::sleep(Duration::from_millis(20).min(end - Instant::now()));
        }
        !self.cancel.fired()
    }
}

enum End {
    Refused,
    /// Could not connect, or the server answered with an error.
    Failed,
    /// Was connected and streaming, then it ended.
    Cut { lasted: Duration, got_audio: bool },
    OutputLost,
    NoDevice,
    Cancelled,
}

impl End {
    fn describe(&self) -> serde_json::Value {
        match self {
            End::Refused => json!({ "why": "refused" }),
            End::Failed => json!({ "why": "failed" }),
            End::Cut { lasted, got_audio } => json!({ "why": "cut", "lasted_s": lasted.as_secs(), "got_audio": got_audio }),
            End::OutputLost => json!({ "why": "output_lost" }),
            End::NoDevice => json!({ "why": "no_device" }),
            End::Cancelled => json!({ "why": "cancelled" }),
        }
    }
}

fn run(urls: Vec<String>, ctx: &Ctx) {
    let t = &ctx.timing;
    let (mut server, mut attempts, mut refusals, mut kicks) = (0usize, 0usize, 0usize, 0u32);
    let mut output: Option<Output> = None;
    loop {
        let retry = |attempts: &mut usize| {
            if ctx.state() != State::Refused {
                ctx.set(State::Reconnecting);
            }
            let d = t.retry[(*attempts).min(t.retry.len() - 1)];
            *attempts += 1;
            d
        };
        let end = session(&urls[server % urls.len()], ctx, &mut output, &mut attempts, &mut refusals);
        if !matches!(end, End::Cancelled) {
            note("stream_end", end.describe());
        }
        let delay = match end {
            End::Cancelled => return,
            End::NoDevice => return ctx.set(State::NoAudio),
            End::OutputLost => {
                // AirPods in or out. The buffered audio went with the old output, so start over straight away.
                output = None;
                ctx.set(State::Connecting);
                continue;
            }
            End::Refused => {
                ctx.set(if refusals >= 1 { State::Refused } else { State::Reconnecting });
                let Some(d) = t.refused.get(refusals) else { return ctx.set(State::Refused) };
                refusals += 1;
                *d
            }
            End::Failed => {
                server += 1;
                retry(&mut attempts)
            }
            End::Cut { lasted, got_audio } => {
                if got_audio && lasted < t.kick_window {
                    kicks += 1;
                    if kicks >= t.kick_limit {
                        return ctx.set(State::Refused);
                    }
                } else {
                    kicks = 0;
                }
                retry(&mut attempts)
            }
        };
        if !ctx.wait(delay) {
            return;
        }
    }
}

/// shortcut: plain http only, because DI's playlists only list http://premN.di.fm URLs. Add TLS if that changes.
fn split_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("http://")?;
    Some(match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    })
}

/// Sends the request and reads the headers. Returns the status and any body bytes that came along. Never logs the
/// URL: it carries the listen key.
fn open(url: &str, ctx: &Ctx) -> io::Result<(TcpStream, u16, Vec<u8>)> {
    let (host, path) = split_url(url).ok_or_else(|| io::Error::other("not an http url"))?;
    let authority = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let mut last = io::Error::other("no address");
    let mut stream = None;
    for addr in authority.to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, ctx.timing.stall) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) => last = e,
        }
    }
    let mut stream = stream.ok_or(last)?;
    stream.set_read_timeout(Some(Duration::from_millis(250)))?;
    *ctx.cancel.socket.lock().unwrap() = Some(stream.try_clone()?);
    if ctx.cancel.fired() {
        return Err(io::Error::other("cancelled"));
    }
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: BLIKSEM\r\nConnection: close\r\n\r\n")?;

    let (mut buf, mut chunk, start) = (Vec::new(), [0u8; 4096], Instant::now());
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        // Server input: a real header block is small, so don't buffer forever.
        if buf.len() > 64 * 1024 || start.elapsed() > ctx.timing.stall || ctx.cancel.fired() {
            return Err(io::Error::other("bad response"));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    };
    // "HTTP/1.0 200 OK" or Icecast's old "ICY 200 OK".
    let status = String::from_utf8_lossy(&buf[..end]).split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let rest = buf.split_off(end);
    Ok((stream, status, rest))
}

/// The response body as a plain reader for the decoder, watching cancel, stalls and the output while it waits.
struct Body {
    stream: TcpStream,
    early: Vec<u8>,
    cancel: Arc<Cancel>,
    shared: Arc<Shared>,
    flow: Arc<Flow>,
    stall: Duration,
    device: Option<String>,
    checked: Instant,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.early.is_empty() {
            let n = buf.len().min(self.early.len());
            buf[..n].copy_from_slice(&self.early[..n]);
            self.early.drain(..n);
            return Ok(n);
        }
        let quiet = Instant::now();
        loop {
            if self.cancel.fired() || self.flow.lost.load(Relaxed) {
                return Err(io::Error::other("stopped"));
            }
            if !self.flow.started.load(Relaxed) {
                // Ran dry with the connection still up: show that, without letting a cancelled worker write.
                let mut state = self.shared.state.lock().unwrap();
                if *state == State::Playing && !self.cancel.fired() {
                    *state = State::Buffering;
                }
            }
            // The system output moved (AirPods). Linux follows by itself through PipeWire; this catches the Mac.
            if self.device.is_some() && self.checked.elapsed() > Duration::from_secs(2) {
                self.checked = Instant::now();
                if default_device_id() != self.device {
                    self.flow.lost.store(true, Relaxed);
                }
            }
            match self.stream.read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => {
                    if quiet.elapsed() > self.stall {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
}

fn session(url: &str, ctx: &Ctx, output: &mut Option<Output>, attempts: &mut usize, refusals: &mut usize) -> End {
    if ctx.cancel.fired() {
        return End::Cancelled;
    }
    let (stream, status, early) = match open(url, ctx) {
        Ok(v) => v,
        Err(_) if ctx.cancel.fired() => return End::Cancelled,
        Err(_) => return End::Failed,
    };
    note("stream_open", json!({ "status": status }));
    match status {
        200 => {}
        401 | 403 => return End::Refused,
        _ => return End::Failed,
    }
    let connected = Instant::now();
    *attempts = 0;
    let body = Body {
        stream,
        early,
        cancel: ctx.cancel.clone(),
        shared: ctx.shared.clone(),
        flow: ctx.flow.clone(),
        stall: ctx.timing.stall,
        device: output.as_ref().and_then(|o| o.device_id.clone()),
        checked: Instant::now(),
    };
    let got_audio = match decode(body, ctx, output, refusals) {
        Ok(got) => got,
        Err(end) => return end,
    };
    if ctx.cancel.fired() {
        return End::Cancelled;
    }
    if ctx.flow.lost.load(Relaxed) {
        return End::OutputLost;
    }
    End::Cut { lasted: connected.elapsed(), got_audio }
}

/// Decodes until the stream ends. Returns whether any audio came out.
fn decode(body: Body, ctx: &Ctx, output: &mut Option<Output>, refusals: &mut usize) -> Result<bool, End> {
    let source = MediaSourceStream::new(Box::new(ReadOnlySource::new(body)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3"); // premium_high is always MP3
    let Ok(mut format) = symphonia::default::get_probe().probe(&hint, source, FormatOptions::default(), MetadataOptions::default()) else { return Ok(false) };
    let Some(track) = format.default_track(TrackType::Audio) else { return Ok(false) };
    let track_id = track.id;
    let Some(params) = track.codec_params.as_ref().and_then(|p| p.audio()) else { return Ok(false) };
    let Ok(mut decoder) = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default()) else { return Ok(false) };

    let (mut got_audio, mut interleaved, mut stereo) = (false, Vec::<f32>::new(), Vec::<f32>::new());
    let mut reported = Instant::now();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            _ => return Ok(got_audio),
        };
        if packet.track_id != track_id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(a) => a,
            Err(DecodeError::DecodeError(_)) => {
                // One bad frame on a live stream is not worth a reconnect.
                ctx.flow.decode_errors.fetch_add(1, Relaxed);
                continue;
            }
            Err(_) => return Ok(got_audio),
        };
        let rate = audio.spec().rate();
        let channels = audio.spec().channels().count().max(1);
        interleaved.resize(audio.samples_interleaved(), 0.0);
        audio.copy_to_slice_interleaved(&mut interleaved);
        stereo.clear();
        for frame in interleaved.chunks_exact(channels) {
            stereo.push(frame[0]);
            stereo.push(*frame.get(1).unwrap_or(&frame[0]));
        }
        if output.as_ref().is_none_or(|o| o.source_rate != rate) {
            *output = None;
            *output = Some(Output::new(ctx, rate).ok_or(End::NoDevice)?);
        }
        let out = output.as_mut().unwrap();
        if !out.push(&stereo, &ctx.cancel) {
            return Err(End::Cancelled);
        }
        got_audio = true;
        *refusals = 0;
        if reported.elapsed() >= Duration::from_secs(10) {
            reported = Instant::now();
            ctx.flow.report();
        }
        if !ctx.flow.started.load(Relaxed) && out.queued_secs() >= ctx.timing.preroll {
            ctx.flow.started.store(true, Relaxed);
        }
        if ctx.flow.started.load(Relaxed) {
            ctx.set(State::Playing);
        } else if ctx.state() != State::Refused {
            ctx.set(State::Buffering);
        }
    }
}

fn default_device_id() -> Option<String> {
    cpal::default_host().default_output_device()?.id().ok().map(|id| id.to_string())
}

/// Runs inside the audio callback: no locks that can block, no allocation.
struct Render {
    consumer: Consumer<f32>,
    tape: Tape,
    flow: Arc<Flow>,
    shared: Arc<Shared>,
    meter: Arc<Meter>,
    blocks: Blocks,
    rate: u32,
    /// How far up the fade is, 0 to 1. Sound never starts or stops at full level: that step is the pop.
    gain: f32,
    last: (f32, f32),
    called: Option<Instant>,
}

const FADE_SECS: f32 = 0.02;

impl Render {
    fn new(consumer: Consumer<f32>, ctx: &Ctx, rate: u32) -> Self {
        ctx.shared.replay.available.store(0, Relaxed);
        ctx.shared.replay.delay.store(0, Relaxed);
        Self { consumer, tape: Tape::new(rate), flow: ctx.flow.clone(), shared: ctx.shared.clone(), meter: ctx.meter.clone(), blocks: Blocks::new(rate), rate, gain: 0.0, last: (0.0, 0.0), called: None }
    }

    fn fill(&mut self, out: &mut [f32], channels: usize) {
        let now = Instant::now();
        if let Some(previous) = self.called {
            let (gap, expected) = (now.duration_since(previous).as_secs_f32(), (out.len() / channels.max(1)) as f32 / self.rate as f32);
            if gap > expected * 2.0 {
                self.flow.late_ms.fetch_max((gap * 1000.0) as u32, Relaxed);
            }
        }
        self.called = Some(now);
        let step = 1.0 / (self.rate as f32 * FADE_SECS);
        let volume = self.shared.volume.load(Relaxed) as f32 / 100.0;
        let replay = &self.shared.replay;
        self.tape.seek(replay.delay.load(Relaxed) as usize * self.rate as usize, self.last);
        for frame in out.chunks_mut(channels) {
            if self.flow.started.load(Relaxed) {
                if self.consumer.slots() >= 2 {
                    let live = (self.consumer.pop().unwrap_or(0.0), self.consumer.pop().unwrap_or(0.0));
                    self.last = self.tape.push(live, step);
                    self.blocks.add(self.last.0, self.last.1, &self.meter);
                    self.shared.frames.fetch_add(1, Relaxed);
                    if self.last.0.abs() > 1.0 || self.last.1.abs() > 1.0 {
                        self.flow.clips.fetch_add(1, Relaxed);
                    }
                } else {
                    // Ran dry: hold until there is enough to play smoothly again.
                    self.flow.started.store(false, Relaxed);
                    self.flow.dry.fetch_add(1, Relaxed);
                }
            }
            let closing = self.flow.closing.load(Relaxed);
            let up = self.flow.started.load(Relaxed) && !closing;
            let target = if up { volume } else { 0.0 };
            self.gain += (target - self.gain).clamp(-step, step);
            if closing && self.gain == 0.0 {
                self.flow.faded.store(true, Relaxed);
            }
            let sample = (self.last.0 * self.gain, self.last.1 * self.gain);
            match frame {
                [mono] => *mono = (sample.0 + sample.1) * 0.5,
                [l, r, rest @ ..] => {
                    (*l, *r) = sample;
                    rest.fill(0.0);
                }
                [] => {}
            }
        }
        if !self.flow.closing.load(Relaxed) {
            replay.available.store(self.tape.used as u32 / self.rate, Relaxed);
        }
    }
}

enum Target {
    /// Held only to keep the sound running.
    Device(#[allow(dead_code)] cpal::Stream),
    Silent(Arc<AtomicBool>, Option<JoinHandle<()>>),
}

struct Output {
    producer: Producer<f32>,
    source_rate: u32,
    rate: u32,
    phase: f64,
    last: (f32, f32),
    device_id: Option<String>,
    flow: Arc<Flow>,
    _target: Target,
}

impl Drop for Output {
    /// Fades before the stream goes, so stopping or hopping never cuts the sound off mid-wave.
    fn drop(&mut self) {
        self.flow.closing.store(true, Relaxed);
        let start = Instant::now();
        while !self.flow.faded.load(Relaxed) && start.elapsed() < Duration::from_millis(300) {
            thread::sleep(Duration::from_millis(5));
        }
        if matches!(self._target, Target::Device(_)) {
            // What the callback already handed over still has to play out.
            thread::sleep(Duration::from_secs_f32(2.0 * PERIOD as f32 / self.rate as f32));
        }
        self.flow.report();
    }
}

/// Frames per callback on Linux. About 46 ms, twice the usual: a music player has no use for low latency, and ordinary
/// thread scheduling can miss a much tighter deadline while the screen draws. Hold it to the size the device offers.
const PERIOD: u32 = 2048;

fn steady_buffer(range: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    match range {
        cpal::SupportedBufferSize::Range { min, max } if cfg!(target_os = "linux") && *min <= PERIOD && PERIOD * 2 <= *max => cpal::BufferSize::Fixed(PERIOD),
        _ => cpal::BufferSize::Default,
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        if let Target::Silent(stop, handle) = self {
            stop.store(true, Relaxed);
            if let Some(h) = handle.take() {
                let _ = h.join();
            }
        }
    }
}

impl Output {
    fn new(ctx: &Ctx, source_rate: u32) -> Option<Self> {
        ctx.flow.started.store(false, Relaxed);
        ctx.flow.lost.store(false, Relaxed);
        ctx.flow.closing.store(false, Relaxed);
        ctx.flow.faded.store(false, Relaxed);
        let open_device = || -> Option<(cpal::Device, cpal::StreamConfig)> {
            let device = cpal::default_host().default_output_device()?;
            // Prefer the stream's own rate so nothing gets resampled.
            let exact = device.supported_output_configs().ok()?.find(|c| c.sample_format() == cpal::SampleFormat::F32 && c.channels() == 2 && c.min_sample_rate() <= source_rate && source_rate <= c.max_sample_rate());
            let (mut config, range): (cpal::StreamConfig, _) = match exact {
                Some(c) => {
                    let range = *c.buffer_size();
                    (c.with_sample_rate(source_rate).config(), range)
                }
                None => {
                    let c = device.default_output_config().ok()?;
                    let range = *c.buffer_size();
                    (c.config(), range)
                }
            };
            config.buffer_size = steady_buffer(&range);
            Some((device, config))
        };
        let device = if ctx.sink == Sink::Device { Some(open_device()?) } else { None };
        let rate = device.as_ref().map_or(source_rate, |(_, c)| c.sample_rate);
        ctx.shared.rate.store(rate, Relaxed);
        let (producer, consumer) = RingBuffer::new(rate as usize * 2 * 6);
        let mut render = Render::new(consumer, ctx, rate);
        let (target, device_id) = match device {
            Some((device, config)) => {
                let channels = config.channels as usize;
                let flow = ctx.flow.clone();
                let name = device.id().ok().map(|i| i.to_string());
                note("audio_open", json!({ "device": name, "source_rate": source_rate, "rate": rate, "channels": channels, "buffer": format!("{:?}", config.buffer_size) }));
                // Linux follows the system output by itself through PipeWire, so only the Mac needs to watch for changes.
                let id = name.filter(|_| cfg!(target_os = "macos"));
                let on_error = move |e: cpal::Error| {
                    if fatal(e.kind()) {
                        note("output_lost", json!({ "kind": format!("{:?}", e.kind()) }));
                        flow.lost.store(true, Relaxed);
                    } else if e.kind() == cpal::ErrorKind::Xrun {
                        flow.xruns.fetch_add(1, Relaxed);
                    }
                };
                let stream = device.build_output_stream(config, move |data: &mut [f32], _: &cpal::OutputCallbackInfo| render.fill(data, channels), on_error, None).ok()?;
                stream.play().ok()?;
                (Target::Device(stream), id)
            }
            None => {
                let stop = Arc::new(AtomicBool::new(false));
                let flag = stop.clone();
                let handle = thread::spawn(move || {
                    let (mut last, mut buf) = (Instant::now(), vec![0f32; 0]);
                    while !flag.load(Relaxed) {
                        thread::sleep(Duration::from_millis(5));
                        let frames = (last.elapsed().as_secs_f64() * rate as f64) as usize;
                        last += Duration::from_secs_f64(frames as f64 / rate as f64);
                        buf.resize(frames * 2, 0.0);
                        render.fill(&mut buf, 2);
                    }
                });
                (Target::Silent(stop, Some(handle)), None)
            }
        };
        Some(Self { producer, source_rate, rate, phase: 0.0, last: (0.0, 0.0), device_id, flow: ctx.flow.clone(), _target: target })
    }

    fn queued_secs(&self) -> f32 {
        let used = self.producer.buffer().capacity() - self.producer.slots();
        used as f32 / 2.0 / self.rate as f32
    }

    /// Queue stereo audio, waiting while the ring is full. False if cancelled.
    fn push(&mut self, stereo: &[f32], cancel: &Cancel) -> bool {
        // shortcut: linear resampling, only when the device refuses the stream's rate. Add a real resampler if that ever shows up in practice.
        let step = self.source_rate as f64 / self.rate as f64;
        for frame in stereo.chunks_exact(2) {
            let (l, r) = (frame[0], frame[1]);
            while self.phase < 1.0 {
                let p = self.phase as f32;
                let out = (self.last.0 + (l - self.last.0) * p, self.last.1 + (r - self.last.1) * p);
                while self.producer.slots() < 2 {
                    if cancel.fired() {
                        return false;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                let _ = self.producer.push(out.0);
                let _ = self.producer.push(out.1);
                self.phase += step;
            }
            self.phase -= 1.0;
            self.last = (l, r);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    const TONE: &[u8] = include_bytes!("../assets/test-tone.mp3");

    fn render_with_loud_audio() -> (Render, Producer<f32>, Arc<Flow>) {
        let (producer, consumer) = RingBuffer::new(44100 * 2);
        let shared = Arc::new(Shared::new(100));
        let ctx = Ctx { cancel: Arc::default(), shared, meter: Arc::default(), timing: Timing::default(), sink: Sink::Silent, flow: Arc::default() };
        (Render::new(consumer, &ctx, 44100), producer, ctx.flow.clone())
    }

    /// The biggest jump between neighbouring samples. Full-scale audio jumping straight from silence would be 1.0.
    fn biggest_step(start: f32, out: &[f32]) -> f32 {
        out.chunks(2).fold((start, 0f32), |(last, big), f| (f[0], big.max((f[0] - last).abs()))).1
    }

    #[test]
    fn replay_wraps_and_live_keeps_moving() {
        let mut tape = Tape::new(1);
        for _ in 0..601 {
            tape.push((0.25, -0.5), 1.0);
        }
        tape.seek(999, (0.0, 0.0));
        assert_eq!(tape.delay, 600);
        assert_eq!(tape.push((0.5, 0.5), 1.0), (0.25, -0.5));
        tape.seek(1, (0.0, 0.0));
        assert_eq!(tape.push((0.1, 0.1), 1.0), (0.5, 0.5));
        tape.seek(0, (0.0, 0.0));
        assert_eq!(tape.push((1.1, -0.8), 1.0), (1.1, -0.8));
    }

    #[test]
    fn output_volume_ramps_to_mute_without_stopping_the_tape() {
        let (mut r, mut p, flow) = render_with_loud_audio();
        for _ in 0..12000 { p.push(1.0).unwrap(); }
        flow.started.store(true, Relaxed);
        let mut buf = [0.0; 4000];
        r.shared.volume.store(42, Relaxed);
        r.fill(&mut buf, 2);
        assert_eq!(buf[3999], 0.42);
        r.shared.volume.store(0, Relaxed);
        r.fill(&mut buf, 2);
        assert!(biggest_step(0.42, &buf) < 0.01);
        assert_eq!(buf[3999], 0.0);
        assert_eq!(r.tape.used, 4000);
    }

    #[test]
    fn sound_fades_in_and_out_instead_of_popping() {
        let (mut r, mut p, flow) = render_with_loud_audio();
        for _ in 0..44100 {
            let _ = p.push(1.0);
        }
        flow.started.store(true, Relaxed);
        let mut out = vec![0.0; 4410];
        r.fill(&mut out, 2);
        assert!(biggest_step(0.0, &out) < 0.01, "starts gently: {}", biggest_step(0.0, &out));
        assert_eq!(out[out.len() - 2], 1.0, "reaches full level");

        flow.closing.store(true, Relaxed);
        let mut out = vec![1.0; 4410];
        r.fill(&mut out, 2);
        assert!(biggest_step(1.0, &out) < 0.01, "stops gently: {}", biggest_step(1.0, &out));
        assert_eq!(out[out.len() - 2], 0.0);
        assert!(flow.faded.load(Relaxed), "lets the output go away");
    }

    #[test]
    fn running_dry_fades_and_is_counted() {
        let (mut r, mut p, flow) = render_with_loud_audio();
        for _ in 0..4000 {
            let _ = p.push(1.0);
        }
        flow.started.store(true, Relaxed);
        let mut out = vec![0.0; 8000];
        r.fill(&mut out, 2);
        assert!(biggest_step(0.0, &out) < 0.01, "no click where the audio runs out: {}", biggest_step(0.0, &out));
        assert_eq!(flow.dry.load(Relaxed), 1);
        assert!(!flow.started.load(Relaxed));
    }

    #[test]
    fn samples_over_full_scale_are_counted() {
        let (mut r, mut p, flow) = render_with_loud_audio();
        for v in [0.5, 0.5, 1.2, -1.2] {
            let _ = p.push(v);
        }
        flow.started.store(true, Relaxed);
        r.fill(&mut [0.0; 4], 2);
        assert_eq!(flow.clips.load(Relaxed), 1);
    }

    #[test]
    fn an_underrun_is_not_a_lost_device() {
        assert!(!fatal(cpal::ErrorKind::Xrun));
        assert!(!fatal(cpal::ErrorKind::RealtimeDenied));
        assert!(fatal(cpal::ErrorKind::DeviceNotAvailable));
    }

    /// A local stand-in for DI's Icecast, so playback tests never touch a real key or stream.
    struct Fake {
        url: String,
        connections: Arc<AtomicUsize>,
        most_at_once: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
    }

    #[derive(Clone, Copy)]
    struct Rules {
        refuse_until: usize,
        cut_after: Option<f32>,
        stall_after: Option<f32>,
    }

    const SERVE: Rules = Rules { refuse_until: 0, cut_after: None, stall_after: None };

    impl Fake {
        fn start(rules: Rules) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/techno_hi?listen_key=fake", listener.local_addr().unwrap());
            let (connections, most, active, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
            let (c, m, halt) = (connections.clone(), most.clone(), stop.clone());
            listener.set_nonblocking(true).unwrap();
            thread::spawn(move || {
                while !halt.load(Relaxed) {
                    let Ok((sock, _)) = listener.accept() else {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    };
                    sock.set_nonblocking(false).unwrap();
                    let n = c.fetch_add(1, Relaxed) + 1;
                    let (active, most, halt) = (active.clone(), m.clone(), halt.clone());
                    thread::spawn(move || serve(sock, n, rules, active, most, halt));
                }
            });
            Self { url, connections, most_at_once: most, stop }
        }
        fn connections(&self) -> usize {
            self.connections.load(Relaxed)
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.stop.store(true, Relaxed);
        }
    }

    fn serve(mut sock: TcpStream, n: usize, rules: Rules, active: Arc<AtomicUsize>, most: Arc<AtomicUsize>, halt: Arc<AtomicBool>) {
        let mut req = [0u8; 2048];
        let _ = sock.read(&mut req);
        if n <= rules.refuse_until {
            let _ = sock.write_all(b"HTTP/1.0 401 Authentication Required\r\nContent-Length: 0\r\n\r\n");
            return;
        }
        most.fetch_max(active.fetch_add(1, Relaxed) + 1, Relaxed);
        // A blocked read returns the moment the client hangs up, so the count of open sockets is exact.
        let (mut watch, gone) = (sock.try_clone().unwrap(), Arc::new(AtomicBool::new(false)));
        let (flag, count) = (gone.clone(), active.clone());
        thread::spawn(move || {
            let mut b = [0u8; 64];
            while !matches!(watch.read(&mut b), Ok(0) | Err(_)) {}
            flag.store(true, Relaxed);
            count.fetch_sub(1, Relaxed);
        });
        let _ = sock.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: audio/mpeg\r\n\r\n");
        // Icecast's 2s burst, then real time at the file's 128 kbps.
        let (mut sent, start) = (0usize, Instant::now());
        while !gone.load(Relaxed) && !halt.load(Relaxed) {
            let t = start.elapsed().as_secs_f32();
            if rules.cut_after.is_some_and(|c| t > c) {
                let _ = sock.shutdown(Shutdown::Both);
                return;
            }
            if !rules.stall_after.is_some_and(|s| t > s) {
                let want = 32000 + (t * 16000.0) as usize;
                while sent < want {
                    let at = sent % TONE.len();
                    let piece = &TONE[at..TONE.len().min(at + want - sent)];
                    if sock.write_all(piece).is_err() {
                        return;
                    }
                    sent += piece.len();
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn radio() -> Radio {
        let mut r = Radio::new(Sink::Silent);
        r.timing.preroll = 0.2;
        r.timing.retry = vec![Duration::from_millis(50)];
        r.timing.refused = vec![Duration::from_millis(50), Duration::from_millis(100)];
        r
    }

    fn until(what: &str, secs: f32, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs_f32(secs);
        while Instant::now() < end {
            if f() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }

    #[test]
    fn plays_past_the_old_ten_second_drop_on_one_connection() {
        let server = Fake::start(SERVE);
        let mut r = radio();
        r.play(vec![server.url.clone()]);
        until("playing", 3.0, || r.state() == State::Playing);
        thread::sleep(Duration::from_secs(12));
        assert_eq!(r.state(), State::Playing);
        assert!(r.rendered() > 11.0, "rendered {}", r.rendered());
        assert_eq!(server.connections(), 1, "one socket per play");
    }

    #[test]
    fn replay_never_reconnects_or_survives_stop() {
        let server = Fake::start(SERVE);
        let mut r = radio();
        r.set_volume(35);
        r.play(vec![server.url.clone()]);
        until("audio history", 5.0, || r.available() >= 1);
        r.rewind(600);
        assert!(r.delay() > 0 && r.delay() <= r.available());
        until("live audio while replaying", 3.0, || r.available() >= 2);
        r.rewind(0);
        assert_eq!(r.delay(), 0);
        assert_eq!(server.connections(), 1);
        r.rewind(1);
        r.stop();
        assert_eq!((r.available(), r.delay()), (0, 0));
        assert_eq!(r.shared.volume.load(Relaxed), 35);
    }

    #[test]
    fn decoded_audio_moves_the_meter() {
        let server = Fake::start(SERVE);
        let mut r = radio();
        r.play(vec![server.url.clone()]);
        until("playing", 3.0, || r.state() == State::Playing);
        thread::sleep(Duration::from_millis(300));
        let v = r.meter.read();
        // The fixture is a sine peaking at 1/16 on each channel, so RMS is about 0.044 and peak/RMS is the square root of 2.
        assert!((0.03..0.05).contains(&v.rms_l) && (0.03..0.05).contains(&v.rms_r), "{v:?}");
        assert!((v.peak_l / v.rms_l - std::f32::consts::SQRT_2).abs() < 0.05, "not a clean sine: {v:?}");
        assert!(!r.meter.recent(5).is_empty());
        r.stop();
        until("the meter to fall", 1.0, || r.meter.read().rms_l == 0.0);
    }

    #[test]
    fn reconnects_after_a_cut_and_goes_back_to_playing() {
        let server = Fake::start(Rules { cut_after: Some(0.8), ..SERVE });
        let mut r = radio();
        r.timing.kick_window = Duration::ZERO; // not testing kicks here
        r.play(vec![server.url.clone()]);
        until("a second connection", 4.0, || server.connections() >= 2);
        until("playing again", 3.0, || r.state() == State::Playing);
    }

    #[test]
    fn stops_fighting_when_kicked_twice() {
        let server = Fake::start(Rules { cut_after: Some(0.5), ..SERVE });
        let mut r = radio();
        r.play(vec![server.url.clone()]);
        until("refused", 6.0, || r.state() == State::Refused);
        thread::sleep(Duration::from_millis(400));
        assert_eq!(server.connections(), 2, "gave up instead of fighting the other device");
    }

    #[test]
    fn a_refused_key_gives_up_after_the_bounded_retries() {
        let server = Fake::start(Rules { refuse_until: usize::MAX, ..SERVE });
        let mut r = radio();
        r.play(vec![server.url.clone()]);
        until("refused", 3.0, || r.state() == State::Refused && server.connections() >= 3);
        thread::sleep(Duration::from_millis(400));
        assert_eq!(server.connections(), 3, "first try plus the two waits");
        assert_eq!(r.state(), State::Refused);
    }

    #[test]
    fn recovers_when_the_refusal_clears() {
        let server = Fake::start(Rules { refuse_until: 2, ..SERVE });
        let mut r = radio();
        r.play(vec![server.url.clone()]);
        until("playing", 4.0, || r.state() == State::Playing);
        assert_eq!(server.connections(), 3);
    }

    #[test]
    fn falls_back_to_the_next_server() {
        // Bind then drop, so this port is closed.
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let server = Fake::start(SERVE);
        let mut r = radio();
        r.play(vec![format!("http://{dead}/x"), server.url.clone()]);
        until("playing", 4.0, || r.state() == State::Playing);
    }

    #[test]
    fn a_stalled_stream_counts_as_dead() {
        let server = Fake::start(Rules { stall_after: Some(0.3), ..SERVE });
        let mut r = radio();
        r.timing.stall = Duration::from_millis(500);
        r.timing.kick_window = Duration::ZERO;
        r.play(vec![server.url.clone()]);
        until("a reconnect", 6.0, || server.connections() >= 2);
    }

    #[test]
    fn hopping_never_overlaps_connections() {
        let (a, b) = (Fake::start(SERVE), Fake::start(SERVE));
        let mut r = radio();
        for i in 0..6 {
            r.play(vec![if i % 2 == 0 { a.url.clone() } else { b.url.clone() }]);
            thread::sleep(Duration::from_millis(150));
        }
        until("playing", 3.0, || r.state() == State::Playing);
        assert_eq!(a.most_at_once.load(Relaxed), 1);
        assert_eq!(b.most_at_once.load(Relaxed), 1);
        // Same server over and over is the real case for a kick.
        let c = Fake::start(SERVE);
        for _ in 0..5 {
            r.play(vec![c.url.clone()]);
            thread::sleep(Duration::from_millis(80));
        }
        assert_eq!(c.most_at_once.load(Relaxed), 1);
    }

    #[test]
    fn stop_closes_the_socket_and_goes_idle() {
        let server = Fake::start(SERVE);
        let mut r = radio();
        r.play(vec![server.url.clone()]);
        until("playing", 3.0, || r.state() == State::Playing);
        r.stop();
        assert_eq!(r.state(), State::Idle);
        thread::sleep(Duration::from_millis(200));
        let at = r.rendered();
        thread::sleep(Duration::from_millis(200));
        assert_eq!(r.rendered(), at, "nothing plays after stop");
        assert_eq!(r.state(), State::Idle, "the old worker must not overwrite the state");
        assert_eq!(server.connections(), 1);
    }

    #[test]
    fn urls_split_and_https_is_rejected() {
        assert_eq!(split_url("http://prem1.di.fm:80/techno_hi?x=1"), Some(("prem1.di.fm:80", "/techno_hi?x=1")));
        assert_eq!(split_url("http://host"), Some(("host", "/")));
        assert_eq!(split_url("https://host/x"), None);
    }
}
