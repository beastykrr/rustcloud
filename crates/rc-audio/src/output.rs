//! WASAPI (via cpal) output host: device enumeration, stream lifecycle, real-time callback.
//!
//! cpal's `Stream` is `!Send` on Windows, so a dedicated **host thread** owns it for its whole
//! lifetime. Everything else — the decode pump, the coordinator, the UI — talks to the host
//! through a command channel and receives lifecycle events back:
//!
//! ```text
//!   UI / coordinator ──HostCommand──▶ host thread ──owns──▶ cpal::Stream
//!        ▲                               │  (building / playing / retrying)
//!        └──────── HostEvent ◀───────────┘
//! ```
//!
//! The real-time callback itself never allocates, locks, or does I/O. It reads parameters from
//! [`AtomicParams`], pops frames from the lock-free [`RingBuffer`], runs the [`Processor`] (gain
//! ramps, EQ, limiter, soft clip), feeds the [`AudioTap`], writes the host buffer, and bumps the
//! lock-free clock (`frames_rendered`). Device loss (unplugged Bluetooth headset, DAC rate change,
//! driver invalidation) arrives on the error callback, wakes the host thread, and triggers the
//! rebuild loop: the player sees [`HostEvent::DeviceLost`], saves the playback position, and
//! resumes from that position on the new stream once [`HostEvent::Opened`] comes back.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, SampleFormat, SizedSample, StreamConfig};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;

use crate::dsp::{AtomicParams, Processor};
use crate::ring::{AudioTap, RingBuffer};

/// Ring capacity in stereo frames (~0.68 s at 48 kHz). Big enough to absorb scheduler hiccups,
/// small enough that a seek discards little audio.
pub const DEFAULT_RING_FRAMES: usize = 32_768;
/// Mono tap capacity for the visualiser (power of two, ~0.17 s at 48 kHz).
pub const DEFAULT_TAP_SAMPLES: usize = 8_192;

// ---------------------------------------------------------------------------------------------
// Shared lock-free state
// ---------------------------------------------------------------------------------------------

/// State shared between the host thread's callback and the rest of the process.
///
/// All fields are lock-free. `frames_rendered` and `base_frames` implement the playback clock:
///
/// ```text
/// position_frames = max(0, frames_rendered - base_frames)
/// position_ms     = position_frames * 1000 / sample_rate
/// ```
///
/// The player sets `base_frames` when it starts a track (`frames_rendered - start_frames`) and
/// at a gapless/crossfade handoff (`frames_rendered + queued_frames`), so the UI position flips
/// to zero for the next track at the exact frame its first sample is heard.
pub struct SharedAudio {
    pub ring: Arc<RingBuffer>,
    pub params: Arc<AtomicParams>,
    pub tap: Arc<AudioTap>,
    /// Sample rate of the currently open output stream.
    pub sample_rate: AtomicU32,
    /// Total frames consumed from the ring by the callback since process start.
    pub frames_rendered: AtomicU64,
    /// Reference frame corresponding to position 0 of the current track.
    pub base_frames: AtomicI64,
    /// True while the callback is starving (playing intent but ring empty).
    pub starving: AtomicBool,
    /// Number of starve episodes since stream open.
    pub underruns: AtomicU64,
    /// Frames in the most recent callback buffer (telemetry / latency estimate).
    pub last_buffer_frames: AtomicU32,
    /// Set by the host thread to the currently opened stream's rate.
    pub stream_open: AtomicBool,
}

impl SharedAudio {
    pub fn new(ring_frames: usize, tap_samples: usize) -> Self {
        Self {
            ring: Arc::new(RingBuffer::new(ring_frames)),
            params: Arc::new(AtomicParams::new()),
            tap: Arc::new(AudioTap::new(tap_samples)),
            sample_rate: AtomicU32::new(48_000),
            frames_rendered: AtomicU64::new(0),
            base_frames: AtomicI64::new(0),
            starving: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            last_buffer_frames: AtomicU32::new(0),
            stream_open: AtomicBool::new(false),
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Acquire).max(1)
    }

    pub fn set_sample_rate(&self, rate: u32) {
        self.sample_rate.store(rate.max(1), Ordering::Release);
    }

    pub fn frames_rendered(&self) -> u64 {
        self.frames_rendered.load(Ordering::Acquire)
    }

    pub fn queued_frames(&self) -> usize {
        self.ring.len()
    }

    pub fn position_frames(&self) -> u64 {
        let rendered = self.frames_rendered() as i64;
        let base = self.base_frames.load(Ordering::Acquire);
        (rendered - base).max(0) as u64
    }

    pub fn position_ms(&self) -> u64 {
        (self.position_frames() as u128 * 1000 / self.sample_rate() as u128) as u64
    }

    /// Set the playback clock so that the current frame counter maps to `ms`.
    pub fn set_position_ms(&self, ms: u64) {
        let rate = self.sample_rate() as u128;
        let frames = ((ms as u128 * rate) / 1000) as i64;
        let rendered = self.frames_rendered() as i64;
        self.base_frames.store(rendered - frames, Ordering::Release);
    }

    /// Gapless / crossfade handoff: position becomes zero for the *new* track exactly when the
    /// frames already queued in the ring have been consumed.
    pub fn mark_track_boundary(&self) {
        let rendered = self.frames_rendered() as i64;
        let queued = self.ring.len() as i64;
        self.base_frames.store(rendered + queued, Ordering::Release);
    }

    /// Reset the clock so the next consumed frame is position zero.
    pub fn reset_clock(&self) {
        self.base_frames.store(self.frames_rendered() as i64, Ordering::Release);
    }

    pub fn underruns(&self) -> u64 {
        self.underruns.load(Ordering::Relaxed)
    }

    pub fn is_starving(&self) -> bool {
        self.starving.load(Ordering::Relaxed)
    }

    pub fn is_open(&self) -> bool {
        self.stream_open.load(Ordering::Relaxed)
    }
}

impl Default for SharedAudio {
    fn default() -> Self {
        Self::new(DEFAULT_RING_FRAMES, DEFAULT_TAP_SAMPLES)
    }
}

// ---------------------------------------------------------------------------------------------
// Host commands / events
// ---------------------------------------------------------------------------------------------

/// An output device as presented in the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Stable platform device id (`HostId:device_id` string form from cpal).
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Status of an opened output stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceStatus {
    pub device_id: String,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: String,
}

#[derive(Clone, Debug)]
pub enum HostCommand {
    /// Open (or switch to) a device. `None` = system default output device.
    Open { device_id: Option<String> },
    /// Force a rebuild of the current stream (after a device loss or a settings change).
    Rebuild,
    /// Stop the stream and terminate the host thread.
    Shutdown,
}

#[derive(Clone, Debug)]
pub enum HostEvent {
    /// A stream was opened. After a device loss this doubles as "rebound".
    Opened(DeviceStatus),
    /// Opening a device failed. The host stays alive and waits for the next command.
    OpenFailed { error: String },
    /// The active stream reported a fatal device error and has been torn down. The host thread
    /// automatically starts retrying (same device, then default device after 3 s).
    DeviceLost { error: String },
    /// The host thread exited.
    Closed,
}

/// Enumerate output devices on the default host (WASAPI on Windows).
pub fn list_output_devices() -> Vec<DeviceInfo> {
    let host = cpal::default_host();
    let default_id = host.default_output_device().and_then(|d| d.id().ok()).map(|id| id.to_string());
    let mut out = Vec::new();
    if let Ok(devices) = host.output_devices() {
        for d in devices {
            let Ok(id) = d.id() else { continue };
            let id = id.to_string();
            let name = d
                .description()
                .map(|desc| desc.name().to_string())
                .unwrap_or_else(|_| d.to_string());
            let is_default = default_id.as_deref() == Some(id.as_str());
            out.push(DeviceInfo { id, name, is_default });
        }
    }
    // Put the default device first.
    out.sort_by_key(|a| std::cmp::Reverse(a.is_default));
    out
}

/// Id of the current default output device, if any.
pub fn default_output_device_id() -> Option<String> {
    cpal::default_host().default_output_device().and_then(|d| d.id().ok()).map(|id| id.to_string())
}

// ---------------------------------------------------------------------------------------------
// Device loss signal from the error callback
// ---------------------------------------------------------------------------------------------

struct LostFlag {
    set: AtomicBool,
    msg: Mutex<String>,
}

impl LostFlag {
    fn new() -> Arc<Self> {
        Arc::new(Self { set: AtomicBool::new(false), msg: Mutex::new(String::new()) })
    }

    fn signal(&self, msg: String) {
        // First message wins (later callbacks are consequences of the same failure).
        let mut slot = self.msg.lock();
        if !self.set.swap(true, Ordering::Release) {
            *slot = msg;
        }
    }

    fn is_set(&self) -> bool {
        self.set.load(Ordering::Acquire)
    }

    fn take_message(&self) -> String {
        let msg = self.msg.lock().clone();
        self.reset();
        msg
    }

    fn reset(&self) {
        *self.msg.lock() = String::new();
        self.set.store(false, Ordering::Release);
    }
}

// ---------------------------------------------------------------------------------------------
// Stream construction
// ---------------------------------------------------------------------------------------------

fn build_stream(
    audio: &Arc<SharedAudio>,
    device_id: Option<&str>,
    lost: &Arc<LostFlag>,
) -> Result<(cpal::Stream, DeviceStatus), String> {
    let host = cpal::default_host();
    let device: Device = match device_id {
        Some(id) => {
            let parsed: cpal::DeviceId = id.parse().map_err(|e| format!("invalid device id '{id}': {e}"))?;
            host.device_by_id(&parsed).ok_or_else(|| format!("output device '{id}' is not available"))?
        }
        None => host.default_output_device().ok_or_else(|| "no default output device".to_string())?,
    };
    let status_id = device.id().map(|id| id.to_string()).unwrap_or_default();
    let status_name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| device.to_string());
    let supported = device.default_output_config().map_err(|e| format!("default output config: {e}"))?;
    let format = supported.sample_format();
    let format_name = format.to_string();
    let config: StreamConfig = supported.config();
    let sample_rate = config.sample_rate;
    let channels = config.channels;

    let stream = match format {
        SampleFormat::F32 => run_stream::<f32>(&device, config, audio, lost),
        SampleFormat::F64 => run_stream::<f64>(&device, config, audio, lost),
        SampleFormat::I16 => run_stream::<i16>(&device, config, audio, lost),
        SampleFormat::I32 => run_stream::<i32>(&device, config, audio, lost),
        SampleFormat::I64 => run_stream::<i64>(&device, config, audio, lost),
        SampleFormat::U16 => run_stream::<u16>(&device, config, audio, lost),
        SampleFormat::U32 => run_stream::<u32>(&device, config, audio, lost),
        SampleFormat::U64 => run_stream::<u64>(&device, config, audio, lost),
        SampleFormat::I8 => run_stream::<i8>(&device, config, audio, lost),
        SampleFormat::U8 => run_stream::<u8>(&device, config, audio, lost),
        SampleFormat::I24 => run_stream::<cpal::I24>(&device, config, audio, lost),
        SampleFormat::U24 => run_stream::<cpal::U24>(&device, config, audio, lost),
        other => Err(format!("unsupported sample format {other}")),
    }?;

    stream.play().map_err(|e| format!("stream play: {e}"))?;
    audio.set_sample_rate(sample_rate);
    audio.stream_open.store(true, Ordering::Release);

    Ok((
        stream,
        DeviceStatus {
            device_id: status_id,
            name: status_name,
            sample_rate,
            channels,
            sample_format: format_name,
        },
    ))
}

/// Production output callback without device setup. The same renderer can be driven
/// offline for PCM-level regression tests. No allocation or I/O inside the callback.
pub fn output_renderer<T>(audio: Arc<SharedAudio>, channels: usize, rate: u32) -> impl FnMut(&mut [T])
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = channels.max(1);
    let shared = audio;
    let ring = shared.ring.clone();
    let params = shared.params.clone();
    let tap = shared.tap.clone();

    let mut proc = Processor::new(rate);
    let mut was_starving = false;
    let silence = T::from_sample(0.0f32);

    move |data: &mut [T]| {
        let frames = data.len() / channels;
        if frames == 0 {
            return;
        }
        shared.last_buffer_frames.store(frames as u32, Ordering::Relaxed);
        let snap = params.snapshot();
        proc.prepare(&snap);

        // Fully paused: transport already ramped to zero. Output silence without touching the
        // ring so the exact next frame is preserved for resume.
        if !snap.playing && proc.transport_silent() {
            for s in data.iter_mut() {
                *s = silence;
            }
            proc.housekeeping();
            if was_starving {
                was_starving = false;
            }
            shared.starving.store(false, Ordering::Relaxed);
            return;
        }

        let mut consumed = 0u64;
        let mut starved_any = false;
        let mut starve_armed = false;
        let mut idx = 0usize;

        for _ in 0..frames {
            let (l, r) = match ring.pop() {
                Some((l, r)) => {
                    if starved_any {
                        proc.on_resume();
                        starved_any = false;
                    }
                    consumed += 1;
                    proc.process_frame(l, r)
                }
                None => {
                    if !starve_armed {
                        proc.on_starve();
                        starve_armed = true;
                    }
                    starved_any = true;
                    proc.starve_frame()
                }
            };
            let ls = T::from_sample(l);
            let rs = T::from_sample(r);
            if channels == 1 {
                data[idx] = T::from_sample((l + r) * 0.5);
                idx += 1;
            } else if channels == 2 {
                data[idx] = ls;
                data[idx + 1] = rs;
                idx += 2;
            } else {
                data[idx] = ls;
                data[idx + 1] = rs;
                for c in 2..channels {
                    data[idx + c] = silence;
                }
                idx += channels;
            }
            tap.push((l + r) * 0.5);
        }

        if consumed > 0 {
            shared.frames_rendered.fetch_add(consumed, Ordering::Relaxed);
        }
        if starved_any {
            shared.starving.store(true, Ordering::Relaxed);
            if !was_starving {
                shared.underruns.fetch_add(1, Ordering::Relaxed);
                was_starving = true;
            }
        } else {
            shared.starving.store(false, Ordering::Relaxed);
            was_starving = false;
        }
        proc.housekeeping();
    }
}

fn run_stream<T>(
    device: &Device,
    config: StreamConfig,
    audio: &Arc<SharedAudio>,
    lost: &Arc<LostFlag>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = config.channels.max(1) as usize;
    let rate = config.sample_rate.max(1);
    let mut render = output_renderer::<T>(audio.clone(), channels, rate);
    let data_cb = move |data: &mut [T], _: &cpal::OutputCallbackInfo| render(data);
    let lost_cb = lost.clone();
    let error_cb = move |err: cpal::Error| {
        match err.kind() {
            // Xruns and realtime-denied are informational: audio keeps flowing.
            cpal::ErrorKind::Xrun | cpal::ErrorKind::RealtimeDenied => {}
            // The backend rerouted the default stream to a new device automatically.
            cpal::ErrorKind::DeviceChanged => {}
            // Anything else (DeviceNotAvailable, StreamInvalidated, BackendError, ...) means
            // this stream instance is dead: report it so the host thread can rebuild.
            _ => lost_cb.signal(err.to_string()),
        }
    };

    device
        .build_output_stream::<T, _, _>(config, data_cb, error_cb, None)
        .map_err(|e| format!("build output stream: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Host thread handle
// ---------------------------------------------------------------------------------------------

/// Owner handle for the audio host thread.
pub struct AudioHost {
    cmd_tx: Sender<HostCommand>,
    evt_rx: Receiver<HostEvent>,
    join: Option<JoinHandle<()>>,
}

impl AudioHost {
    /// Spawn the host thread. No stream is opened until [`HostCommand::Open`] is sent.
    pub fn spawn(audio: Arc<SharedAudio>) -> Self {
        let (cmd_tx, cmd_rx) = bounded::<HostCommand>(32);
        let (evt_tx, evt_rx) = bounded::<HostEvent>(64);
        let join = thread::Builder::new()
            .name("rc-audio-host".into())
            .spawn(move || host_loop(audio, cmd_rx, evt_tx))
            .ok();
        Self { cmd_tx, evt_rx, join }
    }

    pub fn send(&self, cmd: HostCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn try_recv(&self) -> Option<HostEvent> {
        self.evt_rx.try_recv().ok()
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<HostEvent> {
        self.evt_rx.recv_timeout(timeout).ok()
    }

    /// Ask the host thread to stop and wait for it to exit. Non-blocking if the thread has
    /// already gone away.
    pub fn shutdown(mut self) {
        let _ = self.cmd_tx.send(HostCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for AudioHost {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(HostCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn host_loop(audio: Arc<SharedAudio>, cmd_rx: Receiver<HostCommand>, evt_tx: Sender<HostEvent>) {
    let mut stream: Option<cpal::Stream> = None;
    let mut desired_device: Option<String> = None;
    let lost = LostFlag::new();
    // When `Some`, the host is in the rebuild loop that started at this instant.
    let mut retrying_since: Option<Instant> = None;
    let mut next_retry = Instant::now();
    let mut tried_default_fallback = false;

    let shutdown_stream = |stream: &mut Option<cpal::Stream>, audio: &Arc<SharedAudio>| {
        if stream.take().is_some() {
            audio.stream_open.store(false, Ordering::Release);
        }
    };

    loop {
        let timeout = if retrying_since.is_some() { Duration::from_millis(20) } else { Duration::from_millis(50) };
        match cmd_rx.recv_timeout(timeout) {
            Ok(HostCommand::Shutdown) => {
                shutdown_stream(&mut stream, &audio);
                let _ = evt_tx.send(HostEvent::Closed);
                break;
            }
            Err(RecvTimeoutError::Disconnected) => {
                shutdown_stream(&mut stream, &audio);
                break;
            }
            Ok(HostCommand::Open { device_id }) => {
                shutdown_stream(&mut stream, &audio);
                desired_device = device_id;
                lost.reset();
                retrying_since = None;
                tried_default_fallback = false;
                match build_stream(&audio, desired_device.as_deref(), &lost) {
                    Ok((s, status)) => {
                        stream = Some(s);
                        let _ = evt_tx.send(HostEvent::Opened(status));
                    }
                    Err(error) => {
                        let _ = evt_tx.send(HostEvent::OpenFailed { error });
                    }
                }
            }
            Ok(HostCommand::Rebuild) => {
                shutdown_stream(&mut stream, &audio);
                lost.reset();
                if retrying_since.is_none() {
                    retrying_since = Some(Instant::now());
                    next_retry = Instant::now();
                    tried_default_fallback = false;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }

        // 1. Detect device loss reported by the error callback of the active stream.
        if stream.is_some() && lost.is_set() {
            let error = lost.take_message();
            shutdown_stream(&mut stream, &audio);
            let _ = evt_tx.send(HostEvent::DeviceLost { error });
            if retrying_since.is_none() {
                retrying_since = Some(Instant::now());
            }
            next_retry = Instant::now();
            tried_default_fallback = false;
        }

        // 2. Rebuild loop: retry until the device is back, fall back to the default device after
        //    three seconds if the user-selected device does not return, give up after 30 s.
        if stream.is_none() {
            if let Some(since) = retrying_since {
                let elapsed = since.elapsed();
                if !tried_default_fallback && desired_device.is_some() && elapsed > Duration::from_secs(3) {
                    // The chosen device did not come back (classic Bluetooth headset power-off).
                    // Fall back to whatever the system default is now.
                    desired_device = None;
                    tried_default_fallback = true;
                    next_retry = Instant::now();
                }
                if Instant::now() >= next_retry {
                    lost.reset();
                    match build_stream(&audio, desired_device.as_deref(), &lost) {
                        Ok((s, status)) => {
                            stream = Some(s);
                            retrying_since = None;
                            let _ = evt_tx.send(HostEvent::Opened(status));
                        }
                        Err(_) => {
                            next_retry = Instant::now() + Duration::from_millis(400);
                            if elapsed > Duration::from_secs(30) {
                                retrying_since = None;
                                let _ = evt_tx.send(HostEvent::OpenFailed {
                                    error: "audio output device unavailable for 30 s; playback paused".to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    audio.stream_open.store(false, Ordering::Release);
    audio.stream_open.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_maps_frames_to_position_and_back() {
        let a = SharedAudio::new(1024, 256);
        a.set_sample_rate(48_000);
        assert_eq!(a.position_ms(), 0);
        a.frames_rendered.fetch_add(24_000, Ordering::Relaxed);
        assert_eq!(a.position_ms(), 500);
        a.set_position_ms(61_000);
        assert_eq!(a.position_ms(), 61_000);
        // Advance another second of rendered frames: position moves to 62 s.
        a.frames_rendered.fetch_add(48_000, Ordering::Relaxed);
        assert_eq!(a.position_ms(), 62_000);
        // Base ahead of rendered frames clamps to zero (just queued new track).
        a.base_frames.store(a.frames_rendered() as i64 + 500, Ordering::Relaxed);
        assert_eq!(a.position_ms(), 0);
        // Gapless boundary: position zero until the queued frames are consumed.
        a.reset_clock();
        let e = a.ring.advance_epoch();
        for _ in 0..480 {
            assert!(a.ring.push(0.01, 0.01, e));
        }
        a.mark_track_boundary();
        assert_eq!(a.position_frames(), 0);
        for _ in 0..480 {
            assert!(a.ring.pop().is_some());
        }
        a.frames_rendered.fetch_add(480, Ordering::Relaxed);
        assert_eq!(a.position_frames(), 0);
        a.frames_rendered.fetch_add(480, Ordering::Relaxed);
        assert_eq!(a.position_ms(), 10);
    }

    #[test]
    fn lost_flag_keeps_first_message_and_resets() {
        let lost = LostFlag::new();
        assert!(!lost.is_set());
        lost.signal("device removed".into());
        lost.signal("second error".into());
        assert!(lost.is_set());
        let msg = lost.take_message();
        assert_eq!(msg, "device removed");
        assert!(!lost.is_set());
        lost.signal("again".into());
        assert_eq!(lost.take_message(), "again");
    }

    #[test]
    fn enumerate_output_devices_does_not_panic() {
        // The test machine may or may not have an output device; enumeration must be safe.
        let devices = list_output_devices();
        for d in &devices {
            assert!(!d.name.is_empty() || !d.id.is_empty());
        }
        let defaults: Vec<_> = devices.iter().filter(|d| d.is_default).collect();
        assert!(defaults.len() <= 1);
        // Sorted: default first.
        if devices.len() > 1 {
            let first_default = devices[0].is_default;
            let any_default = devices.iter().any(|d| d.is_default);
            assert!(!any_default || first_default);
        }
    }

    #[test]
    fn host_accepts_open_failure_and_shutdown_cleanly() {
        let audio = Arc::new(SharedAudio::new(DEFAULT_RING_FRAMES, DEFAULT_TAP_SAMPLES));
        let host = AudioHost::spawn(audio);
        // A bogus device id must fail cleanly with OpenFailed, not panic or hang.
        host.send(HostCommand::Open { device_id: Some("nonexistent:device:id".into()) });
        let mut got_failure = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(ev) = host.recv_timeout(Duration::from_millis(200)) {
                match ev {
                    HostEvent::OpenFailed { error } => {
                        assert!(!error.is_empty());
                        got_failure = true;
                        break;
                    }
                    HostEvent::Opened(_) => panic!("bogus device id unexpectedly opened"),
                    _ => {}
                }
            }
        }
        assert!(got_failure, "expected OpenFailed event");
        host.shutdown();
    }
}
