//! The coordinator thread: the only place that mutates playback state.
//!
//! The UI never touches the ring buffer, the decoder or the audio host directly. It sends a
//! [`Command`] and reads a [`PlayerSnapshot`]. That asymmetry is what keeps the UI thread free of
//! locks the audio path cares about, and it is why a hung decoder can never freeze a frame.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, Receiver, Sender};
use rc_audio::{
    list_output_devices, AudioHost, DeviceInfo, HostCommand, HostEvent, SharedAudio,
};
use rc_core::{Effect, Failure, Fsm, Generation, PlaybackPhase, PlayerEvent, RebindCause, TrackId};

use crate::queue::{Queue, RepeatMode};
use crate::source::{AbortHandle, SourceError, StreamSource};
use crate::{eq_bands_for_preset, phase_code, Snapshot};

/// Ring capacity: target queue plus a margin so a burst decode does not block on a full ring.
const RING_FRAMES: usize = 147_456;
/// How often the coordinator wakes to drain effects and refresh the snapshot position.
const TICK: Duration = Duration::from_millis(8);

/// Setup for a [`Player`].
#[derive(Clone, Debug)]
pub struct PlayerConfig {
    /// Output device id, `None` = system default.
    pub device: Option<String>,
    /// Initial volume, `0.0..=2.0`.
    pub volume: f32,
    /// Open an audio stream on start. Tests run with this off so the crate stays headless.
    pub open_audio: bool,
    /// Ring capacity in frames.
    pub ring_frames: usize,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            device: None,
            volume: 0.8,
            open_audio: true,
            ring_frames: RING_FRAMES,
        }
    }
}

impl PlayerConfig {
    /// Headless configuration for unit tests: no cpal stream, small ring.
    pub fn headless() -> Self {
        Self { device: None, volume: 0.8, open_audio: false, ring_frames: 16_384 }
    }
}

/// Commands the UI sends to the coordinator.
#[derive(Clone, Debug)]
pub enum Command {
    /// Append a source to the queue and play it.
    EnqueueAndPlay(Arc<dyn StreamSource>),
    /// Append a source to the queue and start playback at `start_ms`.
    EnqueueAndPlayAt { source: Arc<dyn StreamSource>, start_ms: u64 },
    /// Append without starting playback.
    Enqueue(Arc<dyn StreamSource>),
    /// Insert after the current track and play it next.
    PlayNext(Arc<dyn StreamSource>),
    /// Like [`Command::PlayNext`], but reports the exact queue index the entry landed on.
    ///
    /// The UI mirrors the queue in parallel; an auto-advance between reading the snapshot and
    /// the coordinator processing the insert would otherwise make the mirror diverge.
    PlayNextSync {
        source: Arc<dyn StreamSource>,
        reply: std::sync::mpsc::SyncSender<usize>,
    },
    /// Replace the queue with a playback context and start at `start`.
    PlayContext { sources: Vec<Arc<dyn StreamSource>>, start: usize },

    /// Play the queue entry at `index`.
    PlayIndex(usize),
    /// Play a resolved track id (a queue entry id).
    PlayTrack(TrackId),
    /// Toggle between playing and paused.
    TogglePause,
    /// Seek the current track to `ms`.
    Seek(u64),
    /// Jump to the next queue entry (wraps).
    Next,
    /// Jump to the previous queue entry.
    Previous,
    /// Stop playback and clear the pipeline, keeping the queue.
    Stop,

    /// Set the master volume, `0.0..=2.0`.
    SetVolume(f32),
    /// Enable or bypass the 10-band EQ.
    SetEqEnabled(bool),
    /// EQ input gain; bypass preserves the chosen gain without applying it.
    SetEqPreamp(f32),
    /// Set one band gain in dB.
    SetEqBand { index: usize, gain_db: f32 },
    /// Load a named preset.
    SetEqPreset(String),
    /// Replace all band gains at once.
    SetEqGains([f32; 10]),

    /// Queue mutations that do not start playback.
    RemoveAt(usize),
    /// Validate the requested catalog identity and return the authoritative post-operation view.
    RemoveChecked {
        index: usize,
        expected_track_id: u64,
        reply: std::sync::mpsc::SyncSender<QueueRemoval>,
    },
    /// Move a queue entry, `from` -> `to`.
    MoveEntry { from: usize, to: usize },
    /// Clear the queue and stop.
    ClearQueue,
    /// Toggle shuffle and return the new state.
    SetShuffle(bool),
    /// Set repeat mode.
    SetRepeat(RepeatMode),

    /// Switch output device (`None` = default). Playback resumes at the saved position.
    SetDevice(Option<String>),
    /// Skip unavailable/protected entries without bypassing access restrictions.
    SetAutoSkipUnavailable(bool),
    /// Ask for the current device list; the result arrives as [`PlayerEventOut::Devices`].
    ListDevices,

    /// Shut the coordinator down and join its threads.
    Shutdown,
}

/// Notifications the coordinator sends back to the UI, beyond the polled snapshot.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerEventOut {
    /// The queue changed; re-read the snapshot to refresh the list.
    QueueChanged,
    /// A track finished naturally and playback moved on (or stopped).
    TrackEnded { next: Option<usize> },
    /// A playback attempt failed; `message` is user-facing.
    Failed { message: String, retryable: bool },
    /// Playback moved to a new track.
    TrackStarted { index: usize },
    /// Available output devices.
    Devices(Vec<DeviceInfo>),
}

#[derive(Debug)]
pub struct QueueRemoval {
    pub removed: bool,
    pub track_ids: Vec<u64>,
    pub current: Option<usize>,
}

/// Handle held by the UI.
#[derive(Clone)]
pub struct PlayerHandle {
    cmd_tx: Sender<Command>,
    snapshot: Arc<Snapshot>,
    events: Receiver<PlayerEventOut>,
    /// Shared audio state: ring, DSP parameters, clock and the mono visualiser tap.
    audio: Arc<SharedAudio>,
}

impl PlayerHandle {
    /// Send a command. Cheap, non-blocking, never touches the audio path.
    pub fn send(&self, cmd: Command) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn enqueue_and_play(&self, source: Arc<dyn StreamSource>) {
        self.send(Command::EnqueueAndPlay(source));
    }

    pub fn enqueue_and_play_at(&self, source: Arc<dyn StreamSource>, start_ms: u64) {
        self.send(Command::EnqueueAndPlayAt { source, start_ms });
    }

    pub fn enqueue(&self, source: Arc<dyn StreamSource>) {
        self.send(Command::Enqueue(source));
    }

    pub fn play_next(&self, source: Arc<dyn StreamSource>) {
        self.send(Command::PlayNext(source));
    }

    /// Insert after the current track and wait for the index the coordinator actually chose.
    /// Returns `None` when the coordinator is gone or does not answer in time.
    pub fn play_next_sync(&self, source: Arc<dyn StreamSource>) -> Option<usize> {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        self.send(Command::PlayNextSync { source, reply });
        rx.recv_timeout(std::time::Duration::from_millis(500)).ok()
    }

    /// Atomically validate and remove a mirrored entry. A stale request never removes a
    /// different track. Wait for the actual result rather than timing out a queued mutation.
    pub fn remove_at_sync(&self, index: usize, expected_track_id: u64) -> Option<QueueRemoval> {
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        self.cmd_tx.send(Command::RemoveChecked { index, expected_track_id, reply }).ok()?;
        rx.recv().ok()
    }

    pub fn play_context(&self, sources: Vec<Arc<dyn StreamSource>>, start: usize) {
        self.send(Command::PlayContext { sources, start });
    }

    pub fn play_index(&self, index: usize) {
        self.send(Command::PlayIndex(index));
    }

    pub fn toggle_pause(&self) {
        self.send(Command::TogglePause);
    }

    pub fn seek_ms(&self, ms: u64) {
        self.send(Command::Seek(ms));
    }

    pub fn next(&self) {
        self.send(Command::Next);
    }

    pub fn previous(&self) {
        self.send(Command::Previous);
    }

    pub fn set_volume(&self, volume: f32) {
        self.send(Command::SetVolume(volume));
    }

    pub fn set_eq_band(&self, index: usize, gain_db: f32) {
        self.send(Command::SetEqBand { index, gain_db });
    }

    pub fn set_eq_enabled(&self, on: bool) {
        self.send(Command::SetEqEnabled(on));
    }

    pub fn set_eq_preset(&self, key: impl Into<String>) {
        self.send(Command::SetEqPreset(key.into()));
    }

    pub fn set_shuffle(&self, on: bool) {
        self.send(Command::SetShuffle(on));
    }

    pub fn set_repeat(&self, mode: RepeatMode) {
        self.send(Command::SetRepeat(mode));
    }

    pub fn set_device(&self, id: Option<String>) {
        self.send(Command::SetDevice(id));
    }

    /// The current state. Never blocks for longer than a snapshot copy.
    pub fn snapshot(&self) -> crate::PlayerSnapshot {
        self.snapshot.read()
    }

    /// Poll one coordinator event, if any.
    pub fn try_recv(&self) -> Option<PlayerEventOut> {
        self.events.try_recv().ok()
    }

    /// Block for an event with a timeout, used by tests.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<PlayerEventOut> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Shared audio state, for the visualiser and the position clock.
    pub fn audio(&self) -> Arc<SharedAudio> {
        self.audio.clone()
    }
}

/// The player: owns the coordinator thread, the audio host and the visualiser tap.
pub struct Player {
    handle: PlayerHandle,
    audio: Arc<SharedAudio>,
    coordinator: Option<JoinHandle<()>>,
    shutdown_tx: Sender<Command>,
}

impl Player {
    /// Start the coordinator. `open_audio = false` keeps the crate headless for tests.
    pub fn start(config: PlayerConfig) -> std::io::Result<Self> {
        let audio = Arc::new(SharedAudio::new(config.ring_frames, 8192));
        let (cmd_tx, cmd_rx) = bounded::<Command>(256);
        let (evt_tx, evt_rx) = bounded::<PlayerEventOut>(256);
        let snapshot = Arc::new(Snapshot::new(audio.clone()));
        snapshot.set_volume(config.volume);

        let host = if config.open_audio { Some(AudioHost::spawn(audio.clone())) } else { None };

        let coordinator_audio = audio.clone();
        let coordinator_snapshot = snapshot.clone();
        let join = std::thread::Builder::new()
            .name("rc-player-coordinator".into())
            .spawn(move || {
                let mut c = Coordinator::new(
                    config,
                    coordinator_audio,
                    coordinator_snapshot,
                    cmd_rx,
                    evt_tx,
                    host,
                );
                c.run();
            })?;

        let handle = PlayerHandle {
            cmd_tx: cmd_tx.clone(),
            snapshot,
            events: evt_rx,
            audio: audio.clone(),
        };

        Ok(Self {
            handle,
            audio,
            coordinator: Some(join),
            shutdown_tx: cmd_tx,
        })
    }

    /// The UI-facing handle.
    pub fn handle(&self) -> &PlayerHandle {
        &self.handle
    }

    pub fn audio(&self) -> Arc<SharedAudio> {
        self.audio.clone()
    }

    /// Graceful shutdown: stop the pipeline, close the audio host, join everything.
    pub fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(Command::Shutdown);
        if let Some(j) = self.coordinator.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(Command::Shutdown);
        if let Some(j) = self.coordinator.take() {
            let _ = j.join();
        }
    }
}

/// A job handed to a pump thread.
struct PumpJob {
    gen: Generation,
    source: Arc<dyn StreamSource>,
    start_ms: u64,
    abort: AbortHandle,
    on_done: Sender<PumpDone>,
}

/// What the pump reports back.
enum PumpDone {
    /// The source opened; `duration_ms` is what the container declared (0 when unknown).
    Opened { gen: Generation, duration_ms: u64 },
    /// End of stream reached; `frames` were produced.
    Eof { gen: Generation },
    /// The pump failed. `aborted` distinguishes a superseded job from a real error.
    Failed { gen: Generation, error: SourceError },
}

struct Coordinator {
    config: PlayerConfig,
    audio: Arc<SharedAudio>,
    snapshot: Arc<Snapshot>,
    cmds: Receiver<Command>,
    events: Sender<PlayerEventOut>,
    host: Option<AudioHost>,
    fsm: Fsm,
    queue: Queue,
    current_gen: Option<Generation>,
    current_abort: Option<AbortHandle>,
    /// Generation whose pump reached EOF; playback advances once the ring has drained.
    pending_eof: Option<Generation>,
    /// Consecutive unplayable-track skips since the last successful open (fuse at 3).
    consecutive_failures: u32,
    auto_skip_unavailable: bool,
    eq_preamp_db: f32,
    pump_rx: Receiver<PumpDone>,
    pump_tx: Sender<PumpDone>,
    devices: Vec<DeviceInfo>,
    position_ms: u64,
    /// True once the pump has set the audio clock for the current generation. Until then the
    /// requested position must not be overwritten with the stale clock of the previous track.
    clock_live: bool,
    last_tick: Instant,
}

impl Coordinator {
    fn new(
        config: PlayerConfig,
        audio: Arc<SharedAudio>,
        snapshot: Arc<Snapshot>,
        cmds: Receiver<Command>,
        events: Sender<PlayerEventOut>,
        host: Option<AudioHost>,
    ) -> Self {
        let (pump_tx, pump_rx) = bounded::<PumpDone>(64);
        let devices = list_output_devices();
        let mut snapshot = snapshot;
        if let Some(host) = &host {
            let _ = host;
        }
        let _ = &mut snapshot;
        Self {
            config,
            audio,
            snapshot,
            cmds,
            events,
            host,
            fsm: Fsm::new(),
            queue: Queue::new(),
            current_gen: None,
            current_abort: None,
            pending_eof: None,
            consecutive_failures: 0,
            auto_skip_unavailable: true,
            eq_preamp_db: 0.0,
            pump_rx,
            pump_tx,
            devices,
            position_ms: 0,
            clock_live: false,
            last_tick: Instant::now(),
        }
    }

    fn run(&mut self) {
        if self.config.open_audio {
            if let Some(host) = &self.host {
                host.send(HostCommand::Open { device_id: self.config.device.clone() });
            }
        }
        self.audio.params.set_volume(self.config.volume);

        loop {
            // 1. Commands (bounded wait so the tick still runs when idle).
            match self.cmds.recv_timeout(TICK) {
                Ok(Command::Shutdown) => break,
                Ok(cmd) => self.on_command(cmd),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }

            // 2. Drain whatever else is queued, so a burst of seeks collapses before any work.
            while let Ok(cmd) = self.cmds.try_recv() {
                if matches!(cmd, Command::Shutdown) {
                    self.shutdown();
                    return;
                }
                self.on_command(cmd);
            }

            // 3. Pump results.
            while let Ok(done) = self.pump_rx.try_recv() {
                self.on_pump_done(done);
            }

            // 3b. Advance past EOF only once the buffered tail has actually played out.
            self.maybe_finish_eof();

            // 4. Audio host events (device open/lost).
            self.drain_host_events();

            // 5. Underrun detection: playing intent but the ring ran dry.
            self.check_underrun();

            // 6. Position clock, throttled to the tick.
            self.refresh_position();

            std::thread::yield_now();
        }
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(abort) = self.current_abort.take() {
            abort.abort();
        }
        self.audio.ring.advance_epoch();
        self.audio.params.set_playing(false);
        if let Some(host) = self.host.take() {
            host.send(HostCommand::Shutdown);
            std::mem::forget(host);
        }
        self.snapshot.set_phase(phase_code(&PlaybackPhase::Idle));
        self.snapshot.set_playing(false);
    }

    fn on_command(&mut self, cmd: Command) {
        match cmd {
            Command::Shutdown => {}
            Command::EnqueueAndPlay(source) => {
                self.queue.push(source);
                self.publish_queue();
                let index = self.queue.len() - 1;
                self.start_manual(index, 0);
            }
            Command::EnqueueAndPlayAt { source, start_ms } => {
                self.queue.push(source);
                self.publish_queue();
                let index = self.queue.len() - 1;
                self.start_manual(index, start_ms);
            }
            Command::Enqueue(source) => {
                self.queue.push(source);
                self.publish_queue();
            }
            Command::PlayNext(source) => {
                self.queue.insert_next(source);
                self.publish_queue();
            }
            Command::PlayNextSync { source, reply } => {
                let at = self.queue.insert_next(source);
                self.publish_queue();
                if let Some(index) = self.queue.index_of_track(TrackId(at)) {
                    let _ = reply.try_send(index);
                }
            }
            Command::PlayContext { sources, start } => {
                let picked = self.queue.play_context(sources, start);
                self.publish_queue();
                match picked {
                    Some(index) => self.start_manual(index, 0),
                    None => {
                        self.cancel_pump();
                        self.dispatch(PlayerEvent::Stop);
                        self.audio.ring.advance_epoch();
                        self.audio.params.set_playing(false);
                        self.snapshot.set_playing(false);
                        self.snapshot.set_current(None);
                        self.snapshot.set_next(None);
                        self.position_ms = 0;
                        self.snapshot.set_position(0);
                        self.clock_live = false;
                        if !self.queue.is_empty() {
                            self.fail_ui("queue entry does not exist", false);
                        }
                    }
                }
            }
            Command::PlayIndex(index) => {
                if index < self.queue.len() {
                    self.start_manual(index, 0);
                } else {
                    self.fail_ui("queue entry does not exist", false);
                }
            }
            Command::PlayTrack(id) => match self.queue.index_of_track(id) {
                Some(index) => self.start_manual(index, 0),
                None => self.fail_ui("track is no longer in the queue", false),
            },
            Command::TogglePause => self.dispatch(PlayerEvent::TogglePause),
            Command::Seek(ms) => {
                let duration = self.current_duration();
                let ms = if duration > 0 { ms.min(duration) } else { ms };
                self.position_ms = ms;
                self.snapshot.set_position(ms);
                self.clock_live = false;
                self.dispatch(PlayerEvent::Seek { target_ms: ms });
            }
            Command::Next => {
                if let Some(index) = self.queue.advance(false) {
                    self.start_manual(index, 0);
                }
            }
            Command::Previous => {
                if let Some(index) = self.queue.retreat() {
                    self.start_manual(index, 0);
                }
            }
            Command::Stop => {
                self.cancel_pump();
                self.dispatch(PlayerEvent::Stop);
                self.audio.ring.advance_epoch();
                self.audio.params.set_playing(false);
                self.snapshot.set_playing(false);
                self.snapshot.set_current(None);
                self.snapshot.set_next(None);
                self.position_ms = 0;
                self.snapshot.set_position(0);
                self.clock_live = false;
            }
            Command::SetVolume(v) => {
                let v = v.clamp(0.0, 2.0);
                self.audio.params.set_volume(v);
                self.snapshot.set_volume(v);
            }
            Command::SetEqPreamp(db) => {
                if db.is_finite() {
                    self.eq_preamp_db = db.clamp(-12.0, 12.0);
                    if self.audio.params.snapshot().eq_enabled { self.audio.params.set_preamp_db(self.eq_preamp_db); }
                }
            }
            Command::SetEqEnabled(on) => {
                self.audio.params.set_preamp_db(if on { self.eq_preamp_db } else { 0.0 });
                self.audio.params.set_eq_enabled(on);
                self.publish_eq();
            }
            Command::SetEqBand { index, gain_db } => {
                if index < 10 {
                    let snap = self.audio.params.snapshot();
                    self.audio.params.set_band(
                        index,
                        snap.freqs[index],
                        gain_db.clamp(-24.0, 24.0),
                        snap.qs[index],
                    );
                    self.publish_eq();
                }
            }
            Command::SetEqPreset(key) => match eq_bands_for_preset(&key) {
                Some(bands) => {
                    self.audio.params.set_eq_bands(&bands);
                    self.publish_eq();
                }
                None => self.fail_ui(format!("unknown EQ preset: {key}"), false),
            },
            Command::SetEqGains(gains) => {
                let bands: Vec<rc_core::EqBandSetting> = rc_core::default_eq_bands()
                    .into_iter()
                    .zip(gains.iter())
                    .map(|(mut band, gain)| {
                        band.gain_db = gain.clamp(-24.0, 24.0);
                        band
                    })
                    .collect();
                self.audio.params.set_eq_bands(&bands);
                self.publish_eq();
            }
            Command::RemoveAt(index) => {
                self.remove_queue_entry(index);
            }
            Command::RemoveChecked { index, expected_track_id, reply } => {
                let matches = self.queue.get(index)
                    .is_some_and(|source| source.catalog_track_id() == expected_track_id);
                if matches {
                    self.remove_queue_entry(index);
                }
                let _ = reply.try_send(QueueRemoval {
                    removed: matches,
                    track_ids: self.queue.catalog_track_ids(),
                    current: self.queue.current_index(),
                });
            }
            Command::MoveEntry { from, to } => {
                self.queue.move_item(from, to);
                self.snapshot.set_current(self.queue.current_index());
                self.publish_queue();
            }
            Command::ClearQueue => {
                self.cancel_pump();
                self.dispatch(PlayerEvent::Stop);
                self.queue.clear();
                self.audio.ring.advance_epoch();
                self.audio.params.set_playing(false);
                self.snapshot.set_playing(false);
                self.snapshot.set_current(None);
                self.position_ms = 0;
                self.snapshot.set_position(0);
                self.clock_live = false;
                self.publish_queue();
            }
            Command::SetShuffle(on) => {
                self.queue.set_shuffle(on);
                self.snapshot.set_shuffle(on);
                self.snapshot.set_next(self.queue.peek_next(true));
            }
            Command::SetRepeat(mode) => {
                self.queue.set_repeat(mode);
                self.snapshot.set_repeat(mode);
                self.snapshot.set_next(self.queue.peek_next(true));
            }
            Command::SetAutoSkipUnavailable(on) => self.auto_skip_unavailable = on,
            Command::SetDevice(id) => {
                if let Some(host) = &self.host {
                    host.send(HostCommand::Open { device_id: id });
                } else {
                    self.fail_ui("audio output is disabled in this configuration", false);
                }
            }
            Command::ListDevices => {
                self.devices = list_output_devices();
                let _ = self.events.send(PlayerEventOut::Devices(self.devices.clone()));
            }
        }
    }

    fn current_duration(&self) -> u64 {
        self.snapshot.read().duration_ms
    }

    /// Start queue entry `index` because the user asked for it: also clears the auto-skip fuse.
    fn start_manual(&mut self, index: usize, start_ms: u64) {
        self.consecutive_failures = 0;
        self.start_index(index, start_ms);
    }

    /// Start playing queue entry `index` at `start_ms`.
    fn start_index(&mut self, index: usize, start_ms: u64) {
        let Some(track) = self.queue.track_id_at(index) else {
            self.fail_ui("track is no longer in the queue", false);
            return;
        };
        let Some(source) = self.queue.get(index) else {
            return;
        };
        self.queue.set_current(Some(index));
        self.snapshot.set_current(Some(index));
        self.snapshot.set_next(self.queue.peek_next(true));
        self.snapshot.set_error(None);
        self.snapshot.set_duration(source.duration_ms());
        self.position_ms = start_ms;
        self.snapshot.set_position(start_ms);
        self.clock_live = false;

        let next = self.queue.peek_next(true).and_then(|i| self.queue.track_id_at(i));

        let fx = self.fsm.handle(PlayerEvent::Play { track, next, target_ms: start_ms });
        self.execute_with_source(fx, source);
        let _ = self.events.send(PlayerEventOut::TrackStarted { index });
    }

    fn dispatch(&mut self, event: PlayerEvent) {
        let fx = self.fsm.handle(event);
        self.execute(fx);
    }

    fn execute(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::CancelOlder { .. } => self.cancel_pump(),
                Effect::BeginResolve { gen, track, target_ms } => {
                    self.begin_job(gen, track, target_ms);
                }
                Effect::BeginDecode { gen, track, target_ms } => {
                    self.begin_job(gen, track, target_ms);
                }
                Effect::PauseAudio => {
                    self.audio.params.set_playing(false);
                    self.snapshot.set_playing(false);
                }
                Effect::ResumeAudio => {
                    self.audio.params.set_playing(true);
                    self.snapshot.set_playing(true);
                }
                Effect::StopPipeline => {
                    self.cancel_pump();
                    self.audio.ring.advance_epoch();
                    self.audio.params.set_playing(false);
                    self.snapshot.set_playing(false);
                }
                Effect::RequestNext { .. } => {
                    let _ = self.events.send(PlayerEventOut::TrackEnded {
                        next: self.queue.current_index(),
                    });
                }
                Effect::RebuildAudio { target_ms, resume } => {
                    if let Some(host) = &self.host {
                        host.send(HostCommand::Rebuild);
                    }
                    self.position_ms = target_ms;
                    self.snapshot.set_position(target_ms);
                    let _ = resume;
                }
                // Prefetch and position persistence are not part of this revision.
                Effect::StartPrefetch { .. }
                | Effect::CancelPrefetch
                | Effect::RefreshPrefetchAuth { .. }
                | Effect::SavePosition { .. } => {}
            }
        }
    }

    /// Same as [`Self::execute`], but supplies the source for the first BeginResolve/BeginDecode
    /// (which `execute` does not know about).
    fn execute_with_source(&mut self, effects: Vec<Effect>, source: Arc<dyn StreamSource>) {
        let mut pending = Some(source);
        for effect in effects {
            match effect {
                Effect::BeginResolve { gen, track, target_ms } | Effect::BeginDecode { gen, track, target_ms } => {
                    if let Some(src) = pending.take() {
                        self.begin_job_with(gen, track, target_ms, src);
                    } else {
                        self.begin_job(gen, track, target_ms);
                    }
                }
                other => self.execute(vec![other]),
            }
        }
    }

    fn begin_job(&mut self, gen: Generation, track: TrackId, target_ms: u64) {
        match self.queue.index_of_track(track).and_then(|i| self.queue.get(i)) {
            Some(source) => self.begin_job_with(gen, track, target_ms, source),
            None => {
                self.cancel_pump();
                self.dispatch(PlayerEvent::StreamFailed {
                    gen,
                    failure: Failure::Unavailable,
                    retryable: false,
                });
            }
        }
    }

    fn begin_job_with(
        &mut self,
        gen: Generation,
        _track: TrackId,
        target_ms: u64,
        source: Arc<dyn StreamSource>,
    ) {
        self.cancel_pump();
        self.audio.ring.advance_epoch();
        // A paused user intent survives buffering: the first frames may arrive while paused, but
        // they must stay silent until the user explicitly resumes.
        let playing = self.fsm.desired_playing();
        self.audio.params.set_playing(playing);
        self.snapshot.set_playing(playing);
        self.position_ms = target_ms;
        self.snapshot.set_position(target_ms);
        self.clock_live = false;

        let abort = AbortHandle::new();
        self.current_abort = Some(abort.clone());
        self.current_gen = Some(gen);

        let job = PumpJob {
            gen,
            source,
            start_ms: target_ms,
            abort,
            on_done: self.pump_tx.clone(),
        };
        let audio = self.audio.clone();
        std::thread::Builder::new()
            .name(format!("rc-pump-{}", gen.0))
            .spawn(move || run_pump(audio, job))
            .ok();
    }

    fn cancel_pump(&mut self) {
        if let Some(abort) = self.current_abort.take() {
            abort.abort();
        }
        self.current_gen = None;
        self.pending_eof = None;
    }

    fn on_pump_done(&mut self, done: PumpDone) {
        match done {
            PumpDone::Opened { gen, duration_ms } => {
                if self.current_gen != Some(gen) {
                    return;
                }
                self.consecutive_failures = 0;
                // A container that declares nothing (fragmented MP4, live HLS) leaves this at 0;
                // the UI then falls back to the source metadata it already has.
                if duration_ms > 0 {
                    self.snapshot.set_duration(duration_ms);
                }
                self.clock_live = true;
                // This is the coordinator's "decoder started" signal: it moves the FSM out of
                // Starting (Playing, or Paused + PauseAudio when the user paused while loading).
                self.dispatch(PlayerEvent::AudioStarted { gen });
            }
            PumpDone::Eof { gen } => {
                if self.current_gen != Some(gen) {
                    return;
                }
                // Defer the end-of-track transition until the ring has drained so the last
                // buffered seconds are actually heard before the next track starts.
                self.current_gen = None;
                self.pending_eof = Some(gen);
            }
            PumpDone::Failed { gen, error } => {
                if self.current_gen != Some(gen) {
                    return;
                }
                self.current_gen = None;
                if matches!(error, SourceError::Aborted) {
                    return;
                }
                let failure = crate::source_failure(&error);
                let retryable = error.is_retryable();
                let message = failure.to_string();
                let was_desired = self.fsm.desired_playing();
                self.clock_live = false;
                self.dispatch(PlayerEvent::StreamFailed { gen, failure: failure.clone(), retryable });
                self.snapshot.set_playing(false);
                self.audio.params.set_playing(false);
                self.fail_ui(message, retryable);

                if self.auto_skip_unavailable && matches!(failure, crate::Failure::DrmProtected | crate::Failure::Unavailable) {
                    self.consecutive_failures += 1;
                    if self.consecutive_failures < 3 {
                        match self.queue.advance(true) {
                            Some(index) => {
                                self.start_index(index, 0);
                                if !was_desired {
                                    // The user paused while loading; don't auto-start the skip.
                                    self.dispatch(PlayerEvent::Pause);
                                }
                            }
                            None => {
                                self.dispatch(PlayerEvent::Stop);
                                self.queue.set_current(None);
                                self.snapshot.set_current(None);
                                self.position_ms = 0;
                                self.snapshot.set_position(0);
                            }
                        }
                    } else {
                        // Fuse: three unplayable tracks in a row stop the auto-skip.
                        self.dispatch(PlayerEvent::Stop);
                        self.queue.set_current(None);
                        self.snapshot.set_current(None);
                        self.snapshot.set_next(None);
                        self.position_ms = 0;
                        self.snapshot.set_position(0);
                    }
                }
            }
        }
    }

    /// Complete a deferred end-of-track once nothing is left in the ring.
    fn maybe_finish_eof(&mut self) {
        let Some(gen) = self.pending_eof else {
            return;
        };
        if self.current_gen == Some(gen) {
            return;
        }
        if !self.audio.ring.is_empty() {
            return;
        }
        if !self.fsm.desired_playing() {
            // Paused: keep the advanced track pending until the user resumes.
            return;
        }
        self.pending_eof = None;
        self.dispatch(PlayerEvent::TrackEnded { gen });
        match self.queue.advance(true) {
            Some(index) => self.start_index(index, 0),
            None => {
                // End of queue and repeat is off.
                self.dispatch(PlayerEvent::Stop);
                self.queue.set_current(None);
                self.snapshot.set_current(None);
                self.snapshot.set_next(None);
                self.position_ms = 0;
                self.snapshot.set_position(0);
            }
        }
    }

    fn fail_ui(&mut self, message: impl Into<String>, retryable: bool) {
        let message = message.into();
        self.snapshot.set_error(Some(message.clone()));
        let _ = self.events.send(PlayerEventOut::Failed { message, retryable });
    }

    fn remove_queue_entry(&mut self, index: usize) {
        let was_current = self.queue.current_index() == Some(index);
        if self.queue.remove(index).is_none() {
            return;
        }
        if was_current {
            self.cancel_pump();
            self.dispatch(PlayerEvent::Stop);
            self.audio.ring.advance_epoch();
            self.audio.params.set_playing(false);
            self.snapshot.set_playing(false);
            // Removing the playing item stops playback: do not leave a selected successor
            // in the queue while the transport snapshot reports an idle cursor.
            self.queue.set_current(None);
            self.snapshot.set_duration(0);
            self.position_ms = 0;
            self.snapshot.set_position(0);
            self.clock_live = false;
        }
        self.snapshot.set_current(self.queue.current_index());
        self.publish_queue();
    }

    fn publish_queue(&mut self) {
        self.snapshot.set_queue(self.queue.len());
        self.snapshot.set_next(self.queue.peek_next(true));
        self.snapshot.set_shuffle(self.queue.shuffle());
        self.snapshot.set_repeat(self.queue.repeat());
        let _ = self.events.send(PlayerEventOut::QueueChanged);
    }

    fn publish_eq(&mut self) {
        let snap = self.audio.params.snapshot();
        self.snapshot.set_eq(snap.eq_enabled, snap.gains);
    }

    fn drain_host_events(&mut self) {
        let Some(host) = self.host.take() else {
            return;
        };
        let mut lost: Option<String> = None;
        let mut open_failed: Option<String> = None;
        let mut opened: Option<rc_audio::DeviceStatus> = None;
        while let Some(evt) = host.try_recv() {
            match evt {
                HostEvent::Opened(status) => opened = Some(status),
                HostEvent::DeviceLost { error } => lost = Some(error),
                HostEvent::OpenFailed { error } => open_failed = Some(error),
                HostEvent::Closed => {}
            }
        }
        self.host = Some(host);
        if let Some(error) = open_failed {
            self.snapshot.set_device(None);
            self.fail_ui(error, true);
        }
        if let Some(status) = opened {
            self.audio.set_sample_rate(status.sample_rate);
            self.snapshot.set_device(Some(format!(
                "{} @ {} Hz",
                status.name, status.sample_rate
            )));
            self.dispatch(PlayerEvent::DeviceRebound);
        }
        if let Some(error) = lost {
            // An output that has genuinely disappeared must not remain listed as active.
            if !self.audio.is_open() {
                self.snapshot.set_device(None);
            }
            let position = self.position_ms;
            self.dispatch(PlayerEvent::DeviceLost {
                cause: RebindCause::DeviceLost,
                position_ms: position,
            });
            self.fail_ui(error, true);
        }
    }

    fn check_underrun(&mut self) {
        if self.pending_eof.is_some() {
            return;
        }
        let playing = self.audio.params.is_playing();
        let starving = self.audio.is_starving();
        if !playing {
            return;
        }
        let Some(gen) = self.current_gen else {
            return;
        };
        if starving && matches!(self.fsm.phase(), PlaybackPhase::Playing { .. }) {
            self.dispatch(PlayerEvent::Underrun { gen });
        } else if !starving && matches!(self.fsm.phase(), PlaybackPhase::Starved { .. }) {
            self.dispatch(PlayerEvent::Refilled { gen });
        }
    }

    fn refresh_position(&mut self) {
        if self.last_tick.elapsed() < TICK {
            return;
        }
        self.last_tick = Instant::now();
        if self.clock_live {
            let pos = self.audio.position_ms();
            self.position_ms = pos;
            self.snapshot.set_position(pos);
        }
        self.snapshot.set_phase(phase_code(self.fsm.phase()));
        self.snapshot.set_playing(self.audio.params.is_playing());
    }
}

// -------------------------------------------------------------------------------------------
// Pump thread
// -------------------------------------------------------------------------------------------

/// Open, decode, resample and fill the ring until end of stream or cancellation.
fn run_pump(audio: Arc<SharedAudio>, job: PumpJob) {
    enum Outcome {
        Eof,
        Aborted,
        Failed(SourceError),
    }

    let outcome = match job.source.open_at(job.start_ms, &job.abort) {
        Ok(opened) => {
            // Anchor the playback clock at the requested position even when the container cannot
            // report a duration (fragmented MP4 / live HLS).
            audio.set_position_ms(job.start_ms);
            let _ = job.on_done.send(PumpDone::Opened {
                gen: job.gen,
                duration_ms: opened.duration_ms,
            });
            match pump_stream(&audio, &job, opened) {
                Ok(()) => Outcome::Eof,
                Err(SourceError::Aborted) => Outcome::Aborted,
                Err(e) => Outcome::Failed(e),
            }
        }
        Err(SourceError::Aborted) => Outcome::Aborted,
        Err(e) => Outcome::Failed(e),
    };

    let msg = match outcome {
        Outcome::Eof => PumpDone::Eof { gen: job.gen },
        // An aborted job is superseded by definition; reporting it would just be noise, and the
        // coordinator ignores generation-mismatched results anyway.
        Outcome::Aborted => PumpDone::Failed { gen: job.gen, error: SourceError::Aborted },
        Outcome::Failed(e) => PumpDone::Failed { gen: job.gen, error: e },
    };
    let _ = job.on_done.send(msg);
}

/// Pull frames out of the decoder and push them into the ring.
fn pump_stream(
    audio: &Arc<SharedAudio>,
    job: &PumpJob,
    opened: crate::source::OpenedStream,
) -> Result<(), SourceError> {
    let mut decoder = rc_audio::StreamDecoder::open(opened.source, opened.extension_hint.as_deref())
        .map_err(|e| SourceError::Transient(e.to_string()))?;
    let source_rate = decoder.sample_rate();
    let mut resampler = rc_audio::StereoResampler::new(source_rate, audio.sample_rate());
    let mut skip = opened.skip_frames;
    let mut out_buf: Vec<rc_audio::Frame> = Vec::with_capacity(4096);
    let epoch = audio.ring.epoch();

    loop {
        if job.abort.is_aborted() {
            return Err(SourceError::Aborted);
        }
        let (packet_rate, chunk) = match decoder.next_chunk_with_rate() {
            Ok(Some(c)) => c,
            Ok(None) => return Ok(()),
            Err(e) => return Err(SourceError::Transient(e.to_string())),
        };

        let output_rate = audio.sample_rate();
        if packet_rate != resampler.in_rate() || output_rate != resampler.out_rate() {
            resampler.reset(packet_rate, output_rate);
        }

        // Drop the leading frames of a seek inside a segment's start.
        let mut frames: &[f32] = chunk;
        if skip > 0 {
            let skip_frames = (skip as usize).min(frames.len() / 2);
            frames = &frames[skip_frames * 2..];
            skip -= skip_frames as u64;
            if frames.is_empty() {
                continue;
            }
        }

        out_buf.clear();
        const MAX_PUMP_FRAMES: usize = 1_048_576;
        if !resampler.process_interleaved_bounded(frames, &mut out_buf, MAX_PUMP_FRAMES) {
            return Err(SourceError::Transient("resampled packet exceeds frame limit".into()));
        }

        for frame in &out_buf {
            // Back-pressure: wait for the ring to drain instead of spinning.
            let deadline = Instant::now() + Duration::from_millis(200);
            while audio.ring.free_frames() == 0 {
                if job.abort.is_aborted() {
                    return Err(SourceError::Aborted);
                }
                if Instant::now() > deadline {
                    std::thread::sleep(Duration::from_millis(2));
                    break;
                }
                std::thread::yield_now();
            }
            if audio.ring.free_frames() == 0 {
                continue;
            }
            audio.ring.push(frame.l, frame.r, epoch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::LocalFileSource;
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::atomic::Ordering;

    fn temp_wav(dir: &std::path::Path, name: &str, seconds: f32) -> PathBuf {
        let rate = 16_000u32;
        let frames = (rate as f32 * seconds) as usize;
        let data_len = frames * 2 * 2;
        let mut out = Vec::with_capacity(44 + data_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 4).to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        for i in 0..frames {
            let v = ((i as f32 * 0.02).sin() * 6000.0) as i16;
            out.extend_from_slice(&v.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&out).unwrap();
        f.flush().unwrap();
        path
    }

    fn wait_for(handle: &PlayerHandle, pred: impl Fn(&crate::PlayerSnapshot) -> bool) -> crate::PlayerSnapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snap = handle.snapshot();
            if pred(&snap) {
                return snap;
            }
            assert!(Instant::now() < deadline, "timed out; last snapshot: {snap:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn enqueue_and_play_produces_snapshot_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 0.5);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.enqueue_and_play(Arc::new(LocalFileSource::new(&path)));

        let snap = wait_for(handle, |s| s.queue_len == 1 && s.current == Some(0) && s.duration_ms > 0);
        assert_eq!(snap.current, Some(0));
        assert_eq!(snap.queue_len, 1);
        assert!(snap.duration_ms > 0, "duration should be probed from the container");
        player.shutdown();
    }

    #[test]
    fn remove_before_current_and_double_remove_keep_snapshot_on_playing_track() {
        let dir = tempfile::tempdir().unwrap();
        let wav = temp_wav(dir.path(), "current.wav", 1.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = player.handle();
        let sources: Vec<Arc<dyn StreamSource>> = (0..4)
            .map(|_| Arc::new(LocalFileSource::new(&wav)) as Arc<dyn StreamSource>).collect();
        let ids: Vec<_> = sources.iter().map(|s| s.catalog_track_id()).collect();
        handle.play_context(sources, 2);
        wait_for(handle, |s| s.queue_len == 4 && s.current == Some(2));

        handle.send(Command::RemoveAt(0));
        wait_for(handle, |s| s.queue_len == 3 && s.current == Some(1));
        handle.send(Command::RemoveAt(0));
        wait_for(handle, |s| s.queue_len == 2 && s.current == Some(0));
        let stale = handle.remove_at_sync(0, ids[0]).unwrap();
        assert!(!stale.removed);
        assert_eq!(stale.track_ids, ids[2..]);
        assert_eq!(stale.current, Some(0));
        let ok = handle.remove_at_sync(0, ids[2]).unwrap();
        assert!(ok.removed);
        assert_eq!(ok.track_ids, ids[3..]);
        assert_eq!(ok.current, None);
        assert_eq!(handle.snapshot().current, None);
        player.shutdown();
    }

    #[test]
    fn moving_entries_across_and_including_current_keeps_snapshot_in_sync() {
        let dir = tempfile::tempdir().unwrap();
        let wav = temp_wav(dir.path(), "current.wav", 1.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = player.handle();
        let sources: Vec<Arc<dyn StreamSource>> = (0..4)
            .map(|_| Arc::new(LocalFileSource::new(&wav)) as Arc<dyn StreamSource>).collect();
        handle.play_context(sources, 2);
        wait_for(handle, |s| s.current == Some(2));
        for (from, to, want) in [(0, 3, 1), (3, 0, 2), (2, 0, 0)] {
            handle.send(Command::MoveEntry { from, to });
            wait_for(handle, |s| s.current == Some(want));
        }
        player.shutdown();
    }

    #[test]
    fn queue_commands_update_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let a = temp_wav(dir.path(), "a.wav", 0.2);
        let b = temp_wav(dir.path(), "b.wav", 0.2);
        let c = temp_wav(dir.path(), "c.wav", 0.2);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.enqueue(Arc::new(LocalFileSource::new(&a)));
        handle.enqueue(Arc::new(LocalFileSource::new(&b)));
        handle.enqueue(Arc::new(LocalFileSource::new(&c)));

        let snap = wait_for(handle, |s| s.queue_len == 3);
        assert_eq!(snap.queue_len, 3);

        handle.send(Command::MoveEntry { from: 0, to: 2 });
        let snap = wait_for(handle, |s| s.queue_len == 3);
        assert_eq!(snap.queue_len, 3);

        handle.send(Command::RemoveAt(0));
        let snap = wait_for(handle, |s| s.queue_len == 2);
        assert_eq!(snap.queue_len, 2);

        handle.send(Command::SetShuffle(true));
        handle.send(Command::SetRepeat(RepeatMode::All));
        let snap = wait_for(handle, |s| s.shuffle && s.repeat == RepeatMode::All);
        assert!(snap.shuffle);

        handle.send(Command::ClearQueue);
        let snap = wait_for(handle, |s| s.queue_len == 0);
        assert_eq!(snap.queue_len, 0);
        player.shutdown();
    }

    /// Pop buffered frames so a headless player reaches EOF, then wait for `pred`.
    fn drain_until(
        handle: &PlayerHandle,
        player: &Player,
        pred: impl Fn(&crate::PlayerSnapshot) -> bool,
    ) -> crate::PlayerSnapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            while player.audio().ring.pop().is_some() {}
            let snap = handle.snapshot();
            if pred(&snap) {
                return snap;
            }
            assert!(Instant::now() < deadline, "timed out draining; last snapshot: {snap:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn play_context_starts_at_selected_index_and_auto_advances_after_drain() {
        let dir = tempfile::tempdir().unwrap();
        let a = temp_wav(dir.path(), "a.wav", 0.25);
        let b = temp_wav(dir.path(), "b.wav", 0.30);
        let c = temp_wav(dir.path(), "c.wav", 0.40);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.play_context(
            vec![
                Arc::new(LocalFileSource::new(&a)),
                Arc::new(LocalFileSource::new(&b)),
                Arc::new(LocalFileSource::new(&c)),
            ],
            1,
        );
        let snap = wait_for(handle, |s| {
            s.queue_len == 3 && s.current == Some(1) && (s.duration_ms as i64 - 300).abs() < 30
        });
        assert_eq!(snap.current, Some(1), "selected index must start first");

        // Draining the buffered audio of index 1 must auto-advance to index 2, then stop at
        // the end of the queue with Repeat::Off.
        let snap = drain_until(handle, &player, |s| {
            s.current.is_none() && !s.playing && (s.duration_ms as i64 - 400).abs() < 30
        });
        assert_eq!(snap.queue_len, 3);
        let mut started = Vec::new();
        while let Some(evt) = handle.try_recv() {
            if let PlayerEventOut::TrackStarted { index } = evt {
                started.push(index);
            }
        }
        assert_eq!(started, vec![1, 2], "selected track then auto-advanced next");
        player.shutdown();
    }

    #[test]
    fn enqueue_and_play_next_do_not_interrupt_current_track() {
        let dir = tempfile::tempdir().unwrap();
        let a = temp_wav(dir.path(), "a.wav", 0.25);
        let b = temp_wav(dir.path(), "b.wav", 0.80);
        let c = temp_wav(dir.path(), "c.wav", 0.50);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.enqueue_and_play(Arc::new(LocalFileSource::new(&a)));
        wait_for(handle, |s| s.current == Some(0) && (s.duration_ms as i64 - 250).abs() < 30);

        handle.enqueue(Arc::new(LocalFileSource::new(&b)));
        let inserted = handle.play_next_sync(Arc::new(LocalFileSource::new(&c)));
        assert_eq!(inserted, Some(1), "coordinator must report the actual insertion index");
        let snap = wait_for(handle, |s| s.queue_len == 3);
        std::thread::sleep(Duration::from_millis(80));
        let snap_after = handle.snapshot();
        assert_eq!(snap_after.current, Some(0), "queue edits must not reset the current track");
        assert!(snap_after.playing);
        assert!((snap_after.duration_ms as i64 - 250).abs() < 30);
        assert_eq!(snap.queue_len, 3);

        // Play-next inserted c at index 1, so Next must pick c's duration (500 ms).
        handle.next();
        wait_for(handle, |s| {
            s.current == Some(1) && (s.duration_ms as i64 - 500).abs() < 30
        });
        player.shutdown();
    }

    #[test]
    fn unavailable_tracks_auto_skip_and_fuse_after_three_failures() {
        let dir = tempfile::tempdir().unwrap();
        let ok = temp_wav(dir.path(), "ok.wav", 0.25);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.play_context(
            vec![
                Arc::new(crate::UnavailableSource::new("one", "go+", 1000)),
                Arc::new(crate::UnavailableSource::new("two", "drm-protected", 1000)),
                Arc::new(crate::UnavailableSource::new("three", "go+", 1000)),
                Arc::new(LocalFileSource::new(&ok)),
            ],
            0,
        );

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut failed = 0usize;
        let mut started = Vec::new();
        while Instant::now() < deadline && failed < 3 {
            if let Some(evt) = handle.recv_timeout(Duration::from_millis(50)) {
                match evt {
                    PlayerEventOut::Failed { .. } => failed += 1,
                    PlayerEventOut::TrackStarted { index } => started.push(index),
                    _ => {}
                }
            }
        }
        assert_eq!(failed, 3, "three unplayable tracks should each emit Failed");
        std::thread::sleep(Duration::from_millis(120));
        while let Some(evt) = handle.try_recv() {
            if let PlayerEventOut::TrackStarted { index } = evt {
                started.push(index);
            }
        }
        assert_eq!(started, vec![0, 1, 2], "fuse must stop before starting the fourth track");
        let snap = handle.snapshot();
        assert_eq!(snap.current, None);
        assert!(!snap.playing);
        assert!(snap.error.is_some());
        player.shutdown();
    }

    #[test]
    fn disabled_auto_skip_leaves_failed_entry_selected() {
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = player.handle();
        handle.send(Command::SetAutoSkipUnavailable(false));
        handle.play_context(vec![
            Arc::new(crate::UnavailableSource::new("one", "drm-protected", 1000)),
            Arc::new(crate::UnavailableSource::new("two", "unavailable", 1000)),
        ], 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut failed = false;
        while Instant::now() < deadline {
            if matches!(handle.recv_timeout(Duration::from_millis(100)), Some(PlayerEventOut::Failed { .. })) {
                failed = true;
                break;
            }
        }
        assert!(failed);
        assert_eq!(handle.snapshot().current, Some(0));
        assert!(!handle.snapshot().playing);
        player.shutdown();
    }

    #[test]
    fn live_callback_eq_rms_60hz_and_8khz() {
        const RATE: u32 = 48_000;
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = player.handle();
        let audio = player.audio();
        let mut render = rc_audio::output::output_renderer::<f32>(audio.clone(), 2, RATE);
        let wait = |predicate: &dyn Fn(rc_audio::ParamsSnapshot) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(4);
            while !predicate(audio.params.snapshot()) {
                assert!(Instant::now() < deadline, "DSP command did not arrive");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        audio.params.set_playing(true);
        let mut measure = || {
            let mut power = [0.0_f64; 2];
            let epoch = audio.ring.epoch();
            let mut pcm = [0.0_f32; 960];
            for block in 0..100 {
                for i in 0..480 {
                    let phase = std::f64::consts::TAU * (block * 480 + i) as f64 / f64::from(RATE);
                    assert!(audio.ring.push((0.02 * (phase * 60.).sin()) as f32, (0.02 * (phase * 8000.).sin()) as f32, epoch));
                }
                render(&mut pcm);
                if block >= 50 {
                    for pair in pcm.as_chunks::<2>().0 {
                        for ch in 0..2 { power[ch] += f64::from(pair[ch]).powi(2); }
                    }
                }
            }
            power.map(|p| (p / 24_000.).sqrt())
        };
        handle.set_eq_enabled(false);
        handle.set_eq_preset("flat");
        handle.set_eq_band(1, 12.);
        wait(&|s| !s.eq_enabled && s.gains[1] == 12.);
        let off = measure();
        assert!(off.iter().all(|x| *x > 0.005), "callback did not emit signal");
        handle.set_eq_enabled(true);
        wait(&|s| s.eq_enabled);
        let on = measure();
        let db = |a: f64, b: f64| 20. * (a / b).log10();
        let (low, high) = (db(on[0], off[0]), db(on[1], off[1]));
        println!("62 Hz band +12 dB, RMS delta 60 Hz: {low:.4} dB; 8 kHz: {high:.4} dB");
        assert!((10.5..12.2).contains(&low) && high.abs() < 0.15);
        handle.set_eq_preset("flat");
        handle.send(Command::SetEqPreamp(6.));
        wait(&|s| s.gains[1] == 0. && s.preamp_db == 6.);
        let pre = measure();
        for ch in 0..2 { assert!((db(pre[ch], off[ch]) - 6.).abs() < 0.12); }
        handle.set_eq_enabled(false);
        wait(&|s| !s.eq_enabled && s.preamp_db == 0.);
        let bypass = measure();
        assert!(db(bypass[0], off[0]).abs() < 0.1);
        player.shutdown();
    }

    #[test]
    fn eq_commands_reach_the_dsp_params() {
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        let audio = player.audio();

        handle.set_eq_preset("bass_boost");
        // The coordinator is asynchronous: wait until the gain lands.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let gains = audio.params.snapshot().gains;
            if (gains[0] - 6.0).abs() < 1e-3 {
                break;
            }
            assert!(Instant::now() < deadline, "preset never reached AtomicParams: {gains:?}");
            std::thread::sleep(Duration::from_millis(10));
        }

        handle.send(Command::SetEqBand { index: 4, gain_db: -7.5 });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let gains = audio.params.snapshot().gains;
            if (gains[4] + 7.5).abs() < 1e-3 {
                break;
            }
            assert!(Instant::now() < deadline, "band never applied: {gains:?}");
            std::thread::sleep(Duration::from_millis(10));
        }

        handle.set_eq_enabled(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if audio.params.snapshot().eq_enabled {
                break;
            }
            assert!(Instant::now() < deadline, "EQ enable never applied");
            std::thread::sleep(Duration::from_millis(10));
        }

        // Snapshot mirrors the DSP state.
        let snap = wait_for(handle, |s| s.eq_enabled && (s.eq_gains[0] - 6.0).abs() < 1e-3);
        assert!((snap.eq_gains[4] + 7.5).abs() < 1e-3);
        player.shutdown();
    }

    #[test]
    fn volume_command_updates_params_and_snapshot() {
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.set_volume(0.35);
        let snap = wait_for(handle, |s| (s.volume - 0.35).abs() < 1e-4);
        assert!((snap.volume - 0.35).abs() < 1e-4);
        assert!((player.audio().params.volume() - 0.35).abs() < 1e-4);
        player.shutdown();
    }

    #[test]
    fn missing_file_reports_an_error_without_panicking() {
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.enqueue_and_play(Arc::new(LocalFileSource::new("C:/definitely/not/here.wav")));
        let snap = wait_for(handle, |s| s.error.is_some());
        assert!(snap.error.is_some());
        // The player is still usable afterwards.
        handle.set_volume(0.5);
        let snap = wait_for(handle, |s| (s.volume - 0.5).abs() < 1e-4);
        assert!((snap.volume - 0.5).abs() < 1e-4);
        player.shutdown();
    }

    #[test]
    fn rapid_seeks_leave_the_player_consistent() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 2.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.enqueue_and_play(Arc::new(LocalFileSource::new(&path)));
        wait_for(handle, |s| s.duration_ms > 0);
        for i in 0..10u64 {
            handle.seek_ms((i + 1) * 100);
        }
        // Only the final target survives; the player must still be in a live phase.
        let snap = wait_for(handle, |s| s.phase == "playing" || s.phase == "paused" || s.phase == "starting");
        assert!(snap.phase != "failed", "rapid seeks must not fail playback: {snap:?}");
        player.shutdown();
    }

    /// Pop a bounded batch of ring frames between snapshot checks so tests never drain the next
    /// track completely before observing its state.
    fn drain_until_snapshot(
        handle: &PlayerHandle,
        player: &Player,
        pred: impl Fn(&crate::PlayerSnapshot) -> bool,
    ) -> crate::PlayerSnapshot {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            for _ in 0..1024 {
                if player.audio().ring.pop().is_none() {
                    break;
                }
            }
            let snap = handle.snapshot();
            if pred(&snap) {
                return snap;
            }
            assert!(Instant::now() < deadline, "timed out; last snapshot: {snap:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[derive(Debug)]
    struct BlockingSource {
        id: u64,
        inner: Arc<LocalFileSource>,
        delay: Duration,
        seen_abort: Arc<std::sync::Mutex<Option<AbortHandle>>>,
    }

    impl BlockingSource {
        fn new(
            inner: LocalFileSource,
            delay: Duration,
            seen_abort: Arc<std::sync::Mutex<Option<AbortHandle>>>,
        ) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(10_000);
            Self {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                inner: Arc::new(inner),
                delay,
                seen_abort,
            }
        }
    }

    impl crate::source::StreamSource for BlockingSource {
        fn id(&self) -> u64 {
            self.id
        }

        fn label(&self) -> String {
            self.inner.label()
        }

        fn duration_ms(&self) -> u64 {
            self.inner.duration_ms()
        }

        fn open_at(
            &self,
            start_ms: u64,
            abort: &AbortHandle,
        ) -> Result<crate::OpenedStream, SourceError> {
            *self.seen_abort.lock().unwrap() = Some(abort.clone());
            let deadline = Instant::now() + self.delay;
            while Instant::now() < deadline {
                if abort.is_aborted() {
                    return Err(SourceError::Aborted);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            if abort.is_aborted() {
                return Err(SourceError::Aborted);
            }
            self.inner.open_at(start_ms, abort)
        }
    }

    #[test]
    fn seek_before_duration_known_is_not_clamped_to_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 3.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.enqueue_and_play(Arc::new(LocalFileSource::new(&path)));
        // Duration is still 0 until the pump opens the file; seeking must keep the target.
        handle.seek_ms(1_500);
        let snap = wait_for(handle, |s| {
            (s.duration_ms as i64 - 3_000).abs() < 100 && s.phase == "playing"
        });
        assert!((1500..1700).contains(&snap.position_ms), "seek target lost: {snap:?}");
        player.shutdown();
    }

    #[test]
    fn seek_in_final_seconds_plays_remainder_then_advances_once() {
        let dir = tempfile::tempdir().unwrap();
        let first = temp_wav(dir.path(), "first.wav", 3.0);
        let second = temp_wav(dir.path(), "second.wav", 2.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.play_context(
            vec![
                Arc::new(LocalFileSource::new(&first)),
                Arc::new(LocalFileSource::new(&second)),
            ],
            0,
        );
        wait_for(handle, |s| {
            s.current == Some(0) && s.phase == "playing" && (s.duration_ms as i64 - 3_000).abs() < 100
        });
        handle.seek_ms(2_500);
        let snap = wait_for(handle, |s| {
            s.current == Some(0) && s.phase == "playing" && s.position_ms >= 2_400
        });
        assert!(snap.position_ms < 2_800, "seek position: {snap:?}");

        let advanced = drain_until_snapshot(handle, &player, |s| {
            s.current == Some(1) && s.phase == "playing" && (s.duration_ms as i64 - 2_000).abs() < 100
        });
        assert_eq!(advanced.current, Some(1));
        // The second track's pump must not be double-skipped by a stale EOF transition.
        std::thread::sleep(Duration::from_millis(150));
        let after = handle.snapshot();
        assert_eq!(after.current, Some(1), "advanced more than once: {after:?}");
        assert_eq!(after.phase, "playing");
        let mut started = Vec::new();
        while let Some(evt) = handle.try_recv() {
            if let PlayerEventOut::TrackStarted { index } = evt {
                started.push(index);
            }
        }
        assert_eq!(started, vec![0, 1], "one auto-advance only");
        player.shutdown();
    }

    #[test]
    fn pause_during_buffering_stays_paused_when_segment_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 1.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        let seen = Arc::new(std::sync::Mutex::new(None));
        handle.enqueue_and_play(Arc::new(BlockingSource::new(
            LocalFileSource::new(&path),
            Duration::from_millis(150),
            seen.clone(),
        )));
        wait_for(handle, |s| s.current == Some(0) && s.phase == "starting");
        handle.toggle_pause();
        // Wait for the delayed open to finish (AudioStarted) and decoded frames to reach the ring.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let snap = handle.snapshot();
            if snap.phase == "paused" && !player.audio().ring.is_empty() {
                break;
            }
            assert!(Instant::now() < deadline, "segment never arrived; snapshot {snap:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        let snap = handle.snapshot();
        assert!(!snap.playing, "paused during buffering must stay paused: {snap:?}");
        assert!(!player.audio().params.is_playing());
        handle.toggle_pause();
        let snap = wait_for(handle, |s| s.phase == "playing" && s.playing);
        assert!(snap.playing);
        player.shutdown();
    }

    #[test]
    fn unplayable_fuse_resets_on_successful_playback() {
        let dir = tempfile::tempdir().unwrap();
        let ok = temp_wav(dir.path(), "ok.wav", 0.25);
        let long = temp_wav(dir.path(), "long.wav", 2.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.play_context(
            vec![
                Arc::new(crate::UnavailableSource::new("bad0", "go+", 1000)),
                Arc::new(crate::UnavailableSource::new("bad1", "go+", 1000)),
                Arc::new(LocalFileSource::new(&ok)),
                Arc::new(crate::UnavailableSource::new("bad2", "go+", 1000)),
                Arc::new(crate::UnavailableSource::new("bad3", "go+", 1000)),
                Arc::new(LocalFileSource::new(&long)),
            ],
            0,
        );
        // bad0/bad1 then ok (resets the counter), then bad2/bad3 then long must still play.
        let snap = drain_until_snapshot(handle, &player, |s| {
            s.current == Some(5) && s.phase == "playing" && (s.duration_ms as i64 - 2_000).abs() < 100
        });
        assert_eq!(snap.current, Some(5));
        player.shutdown();
    }

    #[test]
    fn unplayable_fuse_resets_on_manual_start() {
        let dir = tempfile::tempdir().unwrap();
        let ok = temp_wav(dir.path(), "ok.wav", 1.0);
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.play_context(
            vec![
                Arc::new(crate::UnavailableSource::new("bad0", "go+", 1000)),
                Arc::new(crate::UnavailableSource::new("bad1", "go+", 1000)),
                Arc::new(crate::UnavailableSource::new("bad2", "go+", 1000)),
                Arc::new(crate::UnavailableSource::new("bad3", "go+", 1000)),
                Arc::new(LocalFileSource::new(&ok)),
            ],
            0,
        );
        let fused = wait_for(handle, |s| s.current.is_none() && s.error.is_some());
        assert!(!fused.playing);
        handle.play_index(3); // manual restart clears the fuse
        let snap = wait_for(handle, |s| {
            s.current == Some(4) && s.phase == "playing" && s.duration_ms > 900
        });
        assert_eq!(snap.current, Some(4));
        player.shutdown();
    }

    #[test]
    fn rapid_next_previous_aborts_previous_pumps() {
        let dir = tempfile::tempdir().unwrap();
        let wavs: Vec<_> = (0..5)
            .map(|i| temp_wav(dir.path(), &format!("t{i}.wav"), 0.5))
            .collect();
        let cells: Vec<Arc<std::sync::Mutex<Option<AbortHandle>>>> =
            (0..5).map(|_| Arc::new(std::sync::Mutex::new(None))).collect();
        let sources: Vec<Arc<dyn StreamSource>> = (0..5)
            .map(|i| {
                Arc::new(BlockingSource::new(
                    LocalFileSource::new(&wavs[i]),
                    Duration::from_millis(80),
                    cells[i].clone(),
                )) as Arc<dyn StreamSource>
            })
            .collect();
        let player = Player::start(PlayerConfig::headless()).unwrap();
        let handle = &player.handle();
        handle.play_context(sources, 0);
        for _ in 0..4 {
            handle.next();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if cells.iter().all(|c| c.lock().unwrap().is_some()) {
                break;
            }
            assert!(Instant::now() < deadline, "pumps never reached open_at");
            std::thread::sleep(Duration::from_millis(2));
        }
        for (i, cell) in cells.iter().enumerate().take(4) {
            let handle = cell.lock().unwrap().clone().expect("abort handle");
            assert!(handle.is_aborted(), "pump {i} was not aborted");
        }
        assert!(
            !cells[4].lock().unwrap().as_ref().unwrap().is_aborted(),
            "latest pump must stay alive"
        );
        let snap = wait_for(handle, |s| {
            s.current == Some(4) && s.phase == "playing" && s.playing
        });
        assert_eq!(snap.current, Some(4));

        // Prev also cancels the running pump and starts index 3 cleanly.
        handle.previous();
        let snap = wait_for(handle, |s| s.current == Some(3) && s.phase == "playing" && s.playing);
        assert_eq!(snap.current, Some(3));
        player.shutdown();
    }
}
