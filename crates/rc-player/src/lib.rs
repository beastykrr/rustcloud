//! Playback coordinator.
//!
//! The crate owns three long-lived threads and nothing else:
//!
//! ```text
//!   PlayerHandle (UI)  --Command-->  coordinator  --job-->  pump thread(s)
//!                                          |                    |
//!                                          |                RingBuffer
//!                                          v                    |
//!                                   PlayerSnapshot        audio callback
//! ```
//!
//! * **coordinator** owns the [`Fsm`], the [`Queue`] and the audio host handle. It is the only
//!   place that decides what should be playing, and the only place that mutates the snapshot.
//! * **pump** is per playback generation. It opens the [`StreamSource`] at the target position,
//!   decodes, resamples to the device rate and fills the ring. It exits at end of stream, on
//!   error, or when its generation is superseded.
//! * **audio host** (see `rc_audio::AudioHost`) owns the cpal stream and the real-time callback.
//!
//! Cancellation is generation-based: every pump carries a `Generation` and an [`AbortHandle`].
//! Starting a new job bumps the generation, aborts the old handle and flushes the ring with a new
//! epoch, so a decoder blocked inside `read` returns immediately and no stale frame survives.
//!
//! This revision deliberately implements no gapless handoff and no crossfade: the end of a track
//! reports back to the coordinator, which then starts the next queue entry (or stops).

pub mod coordinator;
pub mod online;
pub mod queue;
pub mod source;

use std::sync::Arc;

use parking_lot::Mutex;
use rc_audio::SharedAudio;
use rc_core::{EqBandSetting, Failure, PlaybackPhase};

pub use coordinator::{Command, Player, PlayerConfig, PlayerEventOut, PlayerHandle, QueueRemoval};
pub use online::{SoundCloudFetcher, SoundCloudStreamSource, StreamFetcher};
pub use queue::{Queue, RepeatMode};
pub use source::{
    AbortHandle, LocalFileSource, OpenedStream, SourceError, StreamFeeder, StreamSource,
    UnavailableSource,
};

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Everything the UI needs to draw the transport bar, taken from one read.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerSnapshot {
    /// Decoded position of the current track, milliseconds.
    pub position_ms: u64,
    /// Duration of the current track, milliseconds (0 when unknown).
    pub duration_ms: u64,
    /// True when the user intent is "playing" (not merely "decoding").
    pub playing: bool,
    /// Transport phase as a short label: `idle`, `starting`, `playing`, `paused`, `starved`,
    /// `rebinding`, `failed`.
    pub phase: &'static str,
    /// Index of the current track inside the queue, `None` when idle.
    pub current: Option<usize>,
    /// Number of entries in the queue. Full queue contents are fetched separately via paging.
    pub queue_len: usize,
    /// Index of the track that will play next (respects shuffle and repeat), if any.
    pub next: Option<usize>,
    /// Last error shown to the user, cleared on the next successful start.
    pub error: Option<String>,
    /// Ring underruns since the stream was opened (audible glitches).
    pub underruns: u64,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    /// Current EQ band gains in dB.
    pub eq_gains: [f32; 10],
    pub eq_enabled: bool,
    /// Output device description, e.g. `Speakers (Realtek) @ 48000 Hz`.
    pub device: Option<String>,
}

impl Default for PlayerSnapshot {
    fn default() -> Self {
        Self {
            position_ms: 0,
            duration_ms: 0,
            playing: false,
            phase: "idle",
            current: None,
            queue_len: 0,
            next: None,
            error: None,
            underruns: 0,
            volume: 0.8,
            shuffle: false,
            repeat: RepeatMode::Off,
            eq_gains: [0.0; 10],
            eq_enabled: false,
            device: None,
        }
    }
}

/// Mutex-protected half of the snapshot: everything that is not a single word.
#[derive(Debug)]
struct SnapshotState {
    duration_ms: u64,
    current: Option<usize>,
    queue_len: usize,
    next: Option<usize>,
    error: Option<String>,
    device: Option<String>,
    eq_gains: [f32; 10],
}

impl Default for SnapshotState {
    fn default() -> Self {
        Self {
            duration_ms: 0,
            current: None,
            queue_len: 0,
            next: None,
            error: None,
            device: None,
            eq_gains: [0.0; 10],
        }
    }
}

pub(crate) struct Snapshot {
    audio: Arc<SharedAudio>,
    state: Mutex<SnapshotState>,
    playing: AtomicBool,
    phase: AtomicUsize,
    position_ms: AtomicU64,
    volume_bits: AtomicU32,
    eq_enabled: AtomicBool,
    shuffle: AtomicBool,
    repeat: AtomicUsize, // 0 off, 1 all, 2 one
}

const PHASE_IDLE: usize = 0;
const PHASE_STARTING: usize = 1;
const PHASE_PLAYING: usize = 2;
const PHASE_PAUSED: usize = 3;
const PHASE_STARVED: usize = 4;
const PHASE_REBINDING: usize = 5;
const PHASE_FAILED: usize = 6;

pub(crate) fn phase_code(phase: &PlaybackPhase) -> usize {
    match phase {
        PlaybackPhase::Idle => PHASE_IDLE,
        PlaybackPhase::Starting { .. } => PHASE_STARTING,
        PlaybackPhase::Playing { .. } => PHASE_PLAYING,
        PlaybackPhase::Paused { .. } => PHASE_PAUSED,
        PlaybackPhase::Starved { .. } => PHASE_STARVED,
        PlaybackPhase::Rebinding { .. } => PHASE_REBINDING,
        PlaybackPhase::Failed { .. } => PHASE_FAILED,
    }
}

fn phase_name(code: usize) -> &'static str {
    match code {
        PHASE_STARTING => "starting",
        PHASE_PLAYING => "playing",
        PHASE_PAUSED => "paused",
        PHASE_STARVED => "starved",
        PHASE_REBINDING => "rebinding",
        PHASE_FAILED => "failed",
        _ => "idle",
    }
}

fn repeat_code(mode: RepeatMode) -> usize {
    match mode {
        RepeatMode::Off => 0,
        RepeatMode::All => 1,
        RepeatMode::One => 2,
    }
}

fn repeat_from_code(code: usize) -> RepeatMode {
    match code {
        1 => RepeatMode::All,
        2 => RepeatMode::One,
        _ => RepeatMode::Off,
    }
}

impl Snapshot {
    pub(crate) fn new(audio: Arc<SharedAudio>) -> Self {
        Self {
            audio,
            state: Mutex::new(SnapshotState::default()),
            playing: AtomicBool::new(false),
            phase: AtomicUsize::new(PHASE_IDLE),
            position_ms: AtomicU64::new(0),
            volume_bits: AtomicU32::new(0.8f32.to_bits()),
            eq_enabled: AtomicBool::new(false),
            shuffle: AtomicBool::new(false),
            repeat: AtomicUsize::new(0),
        }
    }

    pub(crate) fn set_phase(&self, code: usize) {
        self.phase.store(code, Ordering::Relaxed);
    }

    pub(crate) fn set_position(&self, ms: u64) {
        self.position_ms.store(ms, Ordering::Relaxed);
    }

    pub(crate) fn set_playing(&self, on: bool) {
        self.playing.store(on, Ordering::Relaxed);
    }

    pub(crate) fn set_volume(&self, v: f32) {
        self.volume_bits.store(v.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn set_eq(&self, enabled: bool, gains: [f32; 10]) {
        self.eq_enabled.store(enabled, Ordering::Relaxed);
        self.state.lock().eq_gains = gains;
    }

    pub(crate) fn set_shuffle(&self, on: bool) {
        self.shuffle.store(on, Ordering::Relaxed);
    }

    pub(crate) fn set_repeat(&self, mode: RepeatMode) {
        self.repeat.store(repeat_code(mode), Ordering::Relaxed);
    }

    /// Replace the queue length and clamp the cursor in the same lock acquisition.
    pub(crate) fn set_queue(&self, queue_len: usize) {
        let mut g = self.state.lock();
        g.queue_len = queue_len;
        if g.current.map(|i| i >= g.queue_len).unwrap_or(false) {
            g.current = None;
        }
    }

    pub(crate) fn set_current(&self, index: Option<usize>) {
        let mut g = self.state.lock();
        g.current = match index {
            Some(i) if i < g.queue_len => Some(i),
            _ => None,
        };
    }

    pub(crate) fn set_next(&self, index: Option<usize>) {
        let mut g = self.state.lock();
        g.next = match index {
            Some(i) if i < g.queue_len => Some(i),
            _ => None,
        };
    }

    pub(crate) fn set_duration(&self, ms: u64) {
        self.state.lock().duration_ms = ms;
    }

    pub(crate) fn set_error(&self, err: Option<String>) {
        self.state.lock().error = err;
    }

    pub(crate) fn set_device(&self, device: Option<String>) {
        self.state.lock().device = device;
    }

    /// Take a coherent copy for the UI. One short lock per frame.
    ///
    /// The cursor and the queue are read under the *same* lock acquisition so the UI can never
    /// observe `current == 3` together with a two-element queue.
    pub(crate) fn read(&self) -> PlayerSnapshot {
        let mut g = self.state.lock();
        if g.current.map(|i| i >= g.queue_len).unwrap_or(false) {
            g.current = None;
        }
        PlayerSnapshot {
            position_ms: self.position_ms.load(Ordering::Relaxed),
            duration_ms: g.duration_ms,
            playing: self.playing.load(Ordering::Relaxed),
            phase: phase_name(self.phase.load(Ordering::Relaxed)),
            current: g.current,
            queue_len: g.queue_len,
            next: g.next,
            error: g.error.clone(),
            underruns: self.audio.underruns(),
            volume: f32::from_bits(self.volume_bits.load(Ordering::Relaxed)),
            shuffle: self.shuffle.load(Ordering::Relaxed),
            repeat: repeat_from_code(self.repeat.load(Ordering::Relaxed)),
            eq_gains: g.eq_gains,
            eq_enabled: self.eq_enabled.load(Ordering::Relaxed),
            device: g.device.clone(),
        }
    }
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.read();
        f.debug_struct("Snapshot")
            .field("phase", &s.phase)
            .field("current", &s.current)
            .field("position_ms", &s.position_ms)
            .finish_non_exhaustive()
    }
}

// -------------------------------------------------------------------------------------------
// Helpers shared by the coordinator and its tests
// -------------------------------------------------------------------------------------------

/// Convert a [`SourceError`] into the player-level [`Failure`] the FSM understands.
pub(crate) fn source_failure(err: &SourceError) -> Failure {
    match err {
        SourceError::Auth(_) => Failure::Auth,
        SourceError::Unavailable(m) => {
            if m.to_ascii_lowercase().contains("drm") {
                Failure::DrmProtected
            } else {
                Failure::Unavailable
            }
        }
        SourceError::Transient(m) => Failure::Network(m.clone()),
        SourceError::Invalid(m) => Failure::Decode(m.clone()),
        SourceError::Aborted => Failure::Network("aborted".into()),
    }
}

/// Named preset → full band set, or `None` for an unknown key.
pub fn eq_bands_for_preset(key: &str) -> Option<Vec<EqBandSetting>> {
    let (_, _, gains) = rc_core::EQ_PRESETS.iter().find(|(_, k, _)| *k == key)?;
    let mut bands = rc_core::default_eq_bands();
    for (band, gain) in bands.iter_mut().zip(gains.iter()) {
        band.gain_db = *gain;
    }
    Some(bands)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(volume: f32) -> Snapshot {
        let audio = Arc::new(SharedAudio::new(1024, 64));
        let s = Snapshot::new(audio);
        s.set_volume(volume);
        s
    }

    #[test]
    fn snapshot_reads_are_coherent() {
        let s = snap(0.8);
        s.set_phase(PHASE_PLAYING);
        s.set_queue(3);
        s.set_current(Some(2));
        let out = s.read();
        assert_eq!(out.phase, "playing");
        assert_eq!(out.current, Some(2));
        assert_eq!(out.queue_len, 3);
    }

    #[test]
    fn shrinking_the_queue_clears_a_stale_cursor() {
        let s = snap(0.8);
        s.set_queue(2);
        s.set_current(Some(1));
        assert_eq!(s.read().current, Some(1));
        s.set_queue(1);
        assert_eq!(s.read().current, None, "cursor must not point past the queue");
    }

    #[test]
    fn preset_lookup_returns_ten_bands_and_unknown_is_none() {
        let bands = eq_bands_for_preset("bass_boost").expect("preset exists");
        assert_eq!(bands.len(), 10);
        assert_eq!(bands[0].gain_db, 6.0);
        assert!(eq_bands_for_preset("nope").is_none());
    }

    #[test]
    fn source_errors_map_to_playback_failures() {
        assert_eq!(source_failure(&SourceError::Auth("401".into())), Failure::Auth);
        assert_eq!(
            source_failure(&SourceError::Unavailable("drm-protected-hls".into())),
            Failure::DrmProtected
        );
        assert_eq!(source_failure(&SourceError::Unavailable("go+".into())), Failure::Unavailable);
        assert!(matches!(
            source_failure(&SourceError::Transient("timeout".into())),
            Failure::Network(_)
        ));
    }

    #[test]
    fn repeat_codes_roundtrip() {
        for mode in [RepeatMode::Off, RepeatMode::All, RepeatMode::One] {
            assert_eq!(repeat_from_code(repeat_code(mode)), mode);
        }
    }

    #[test]
    fn volume_is_clamped_in_the_snapshot() {
        let s = snap(5.0);
        assert!((s.read().volume - 2.0).abs() < 1e-6);
    }
}
