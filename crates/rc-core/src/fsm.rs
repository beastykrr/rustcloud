//! Pure player state machine.
//!
//! Every asynchronous result that can arrive late is tagged with a [`Generation`]. The FSM is the
//! single place that decides which generations are still relevant; stale results are dropped
//! without side effects. This is what makes chaotic seeking, device loss and prefetch failures
//! tractable: the UI thread and the pipeline threads never share mutable state, they only exchange
//! [`PlayerEvent`]s and [`Effect`]s.
//!
//! The FSM performs no I/O. Callers execute the returned effects and feed resulting events back.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::types::TrackId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(transparent)]
pub struct Generation(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebindCause {
    DeviceLost,
    DeviceChanged,
    BackendError,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Auth,
    RateLimited,
    DrmProtected,
    Unavailable,
    Network(String),
    Decode(String),
    AudioDevice(String),
}

impl Failure {
    /// Failures that will not go away by retrying the same track.
    pub fn is_fatal(&self) -> bool {
        matches!(self, Failure::Auth | Failure::DrmProtected | Failure::Unavailable)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Auth => write!(f, "authentication required (client_id rejected)"),
            Failure::RateLimited => write!(f, "rate limited by SoundCloud"),
            Failure::DrmProtected => write!(f, "DRM-protected stream (not playable)"),
            Failure::Unavailable => write!(f, "track is not streamable"),
            Failure::Network(e) => write!(f, "network error: {e}"),
            Failure::Decode(e) => write!(f, "decode error: {e}"),
            Failure::AudioDevice(e) => write!(f, "audio device error: {e}"),
        }
    }
}

/// Transport phase of the current track. Each variant carries exactly the data valid in that phase.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackPhase {
    Idle,
    /// Resolving the stream plan (`resolve == true`) or waiting for the decoder to start.
    Starting { gen: Generation, track: TrackId, target_ms: u64, resolve: bool },
    Playing { gen: Generation, track: TrackId },
    Paused { gen: Generation, track: TrackId },
    /// Ring buffer underrun while "playing": output is ramped to silence without a new generation.
    Starved { gen: Generation, track: TrackId },
    Rebinding { gen: Generation, track: TrackId, target_ms: u64, resume: bool, cause: RebindCause },
    Failed { track: TrackId, failure: Failure, retryable: bool },
}

/// Prefetch sub-state for the *next* track. It is deliberately independent of [`PlaybackPhase`]:
/// a prefetch failure never disturbs playback of the current track.
#[derive(Clone, Debug, PartialEq)]
pub enum PrefetchPhase {
    Idle,
    Resolving { gen: Generation, track: TrackId },
    /// The next-track request hit 401/403 and waits for a client_id refresh + single retry.
    AuthRefreshing { gen: Generation, track: TrackId, attempt: u8 },
    Ready { track: TrackId },
    Failed { track: TrackId, failure: Failure },
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayerEvent {
    // ---- user intent ----
    Play { track: TrackId, next: Option<TrackId>, target_ms: u64 },
    Seek { target_ms: u64 },
    TogglePause,
    Pause,
    Resume,
    Stop,
    // ---- current pipeline (all generation tagged) ----
    StreamReady { gen: Generation },
    StreamFailed { gen: Generation, failure: Failure, retryable: bool },
    AudioStarted { gen: Generation },
    Underrun { gen: Generation },
    Refilled { gen: Generation },
    TrackEnded { gen: Generation },
    /// The decode pump switched to the next track without flushing the ring (gapless / crossfade).
    AutoAdvanced { gen: Generation, track: TrackId, next: Option<TrackId> },
    // ---- output device ----
    DeviceLost { cause: RebindCause, position_ms: u64 },
    DeviceRebound,
    // ---- next-track prefetch ----
    PrefetchReady { gen: Generation, track: TrackId },
    PrefetchAuthFailed { gen: Generation, track: TrackId },
    PrefetchFailed { gen: Generation, track: TrackId, failure: Failure },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Drop pipeline work whose generation is older than `keep` (network, decode, prefetch).
    CancelOlder { keep: Generation },
    BeginResolve { gen: Generation, track: TrackId, target_ms: u64 },
    BeginDecode { gen: Generation, track: TrackId, target_ms: u64 },
    PauseAudio,
    ResumeAudio,
    StopPipeline,
    StartPrefetch { gen: Generation, track: TrackId },
    CancelPrefetch,
    RefreshPrefetchAuth { gen: Generation, track: TrackId },
    RebuildAudio { target_ms: u64, resume: bool },
    /// The current track ended and no gapless handoff happened; the coordinator picks the next track.
    RequestNext { from_gen: Generation },
    SavePosition { track: TrackId, ms: u64 },
}

pub struct Fsm {
    phase: PlaybackPhase,
    prefetch: PrefetchPhase,
    next_id: u64,
    desired_playing: bool,
    next_track: Option<TrackId>,
}

impl Default for Fsm {
    fn default() -> Self {
        Self::new()
    }
}

impl Fsm {
    pub fn new() -> Self {
        Self {
            phase: PlaybackPhase::Idle,
            prefetch: PrefetchPhase::Idle,
            next_id: 0,
            desired_playing: false,
            next_track: None,
        }
    }

    fn fresh(&mut self) -> Generation {
        self.next_id += 1;
        Generation(self.next_id)
    }

    pub fn phase(&self) -> &PlaybackPhase {
        &self.phase
    }

    pub fn prefetch(&self) -> &PrefetchPhase {
        &self.prefetch
    }

    pub fn desired_playing(&self) -> bool {
        self.desired_playing
    }

    pub fn next_track(&self) -> Option<TrackId> {
        self.next_track
    }

    /// `(generation, track)` of the active pipeline, if any.
    pub fn current(&self) -> Option<(Generation, TrackId)> {
        match &self.phase {
            PlaybackPhase::Idle | PlaybackPhase::Failed { .. } => None,
            PlaybackPhase::Starting { gen, track, .. }
            | PlaybackPhase::Playing { gen, track }
            | PlaybackPhase::Paused { gen, track }
            | PlaybackPhase::Starved { gen, track }
            | PlaybackPhase::Rebinding { gen, track, .. } => Some((*gen, *track)),
        }
    }

    pub fn is_playing_audio(&self) -> bool {
        matches!(self.phase, PlaybackPhase::Playing { .. } | PlaybackPhase::Starved { .. })
    }

    fn schedule_prefetch(&mut self, fx: &mut Vec<Effect>, next: Option<TrackId>) {
        self.next_track = next;
        fx.push(Effect::CancelPrefetch);
        self.prefetch = PrefetchPhase::Idle;
        if let Some(track) = next {
            let gen = self.fresh();
            self.prefetch = PrefetchPhase::Resolving { gen, track };
            fx.push(Effect::StartPrefetch { gen, track });
        }
    }

    pub fn handle(&mut self, event: PlayerEvent) -> Vec<Effect> {
        use Effect::*;
        let mut fx = Vec::new();
        match event {
            PlayerEvent::Play { track, next, target_ms } => {
                let gen = self.fresh();
                self.desired_playing = true;
                self.phase = PlaybackPhase::Starting { gen, track, target_ms, resolve: true };
                fx.push(CancelOlder { keep: gen });
                fx.push(BeginResolve { gen, track, target_ms });
                self.schedule_prefetch(&mut fx, next);
            }
            PlayerEvent::Seek { target_ms } => {
                enum Kind {
                    Resolve,
                    Decode,
                    Rebind(RebindCause, bool),
                    Ignore,
                }
                let (track, kind) = match &self.phase {
                    PlaybackPhase::Starting { track, resolve, .. } => {
                        (*track, if *resolve { Kind::Resolve } else { Kind::Decode })
                    }
                    // A seek from an established stream re-resolves first: signed segment URLs
                    // expire, and re-resolution also picks up a fresh client_id / rate-limit
                    // window. The resolver passes the target through, so start latency stays
                    // bounded by one resolve plus one segment fetch.
                    PlaybackPhase::Playing { track, .. }
                    | PlaybackPhase::Paused { track, .. }
                    | PlaybackPhase::Starved { track, .. } => (*track, Kind::Resolve),
                    PlaybackPhase::Rebinding { track, cause, resume, .. } => {
                        (*track, Kind::Rebind(*cause, *resume))
                    }
                    PlaybackPhase::Idle | PlaybackPhase::Failed { .. } => (track_placeholder(), Kind::Ignore),
                };
                let gen = self.fresh();
                match kind {
                    Kind::Ignore => {}
                    Kind::Rebind(cause, resume) => {
                        // The audio backend is being rebuilt. Remember the newest target; decode
                        // restarts from it as soon as `DeviceRebound` arrives.
                        self.phase = PlaybackPhase::Rebinding { gen, track, target_ms, resume, cause };
                    }
                    Kind::Resolve => {
                        self.phase = PlaybackPhase::Starting { gen, track, target_ms, resolve: true };
                        fx.push(CancelOlder { keep: gen });
                        fx.push(BeginResolve { gen, track, target_ms });
                    }
                    Kind::Decode => {
                        self.phase = PlaybackPhase::Starting { gen, track, target_ms, resolve: false };
                        fx.push(CancelOlder { keep: gen });
                        fx.push(BeginDecode { gen, track, target_ms });
                    }
                }
            }
            PlayerEvent::TogglePause => match self.phase.clone() {
                PlaybackPhase::Idle | PlaybackPhase::Failed { .. } => {}
                PlaybackPhase::Starting { .. } => {
                    // Before first audio: remember the intent and silence the ring immediately so
                    // the first decoded frames cannot start playing behind the user's back.
                    self.desired_playing = !self.desired_playing;
                    fx.push(if self.desired_playing { ResumeAudio } else { PauseAudio });
                }
                PlaybackPhase::Rebinding { gen, track, target_ms, cause, .. } => {
                    self.desired_playing = !self.desired_playing;
                    self.phase = PlaybackPhase::Rebinding {
                        gen,
                        track,
                        target_ms,
                        resume: self.desired_playing,
                        cause,
                    };
                    fx.push(if self.desired_playing { ResumeAudio } else { PauseAudio });
                }
                PlaybackPhase::Playing { gen, track } | PlaybackPhase::Starved { gen, track } => {
                    self.desired_playing = false;
                    self.phase = PlaybackPhase::Paused { gen, track };
                    fx.push(PauseAudio);
                }
                PlaybackPhase::Paused { gen, track } => {
                    self.desired_playing = true;
                    self.phase = PlaybackPhase::Playing { gen, track };
                    fx.push(ResumeAudio);
                }
            },
            PlayerEvent::Pause => {
                if self.desired_playing {
                    self.desired_playing = false;
                    match self.phase.clone() {
                        PlaybackPhase::Playing { gen, track }
                        | PlaybackPhase::Starved { gen, track } => {
                            self.phase = PlaybackPhase::Paused { gen, track };
                            fx.push(PauseAudio);
                        }
                        PlaybackPhase::Starting { .. } => {
                            fx.push(PauseAudio);
                        }
                        PlaybackPhase::Rebinding { gen, track, target_ms, cause, .. } => {
                            self.phase = PlaybackPhase::Rebinding {
                                gen,
                                track,
                                target_ms,
                                resume: false,
                                cause,
                            };
                        }
                        _ => {}
                    }
                }
            }
            PlayerEvent::Resume => {
                if !self.desired_playing {
                    self.desired_playing = true;
                    match self.phase.clone() {
                        PlaybackPhase::Paused { gen, track } => {
                            self.phase = PlaybackPhase::Playing { gen, track };
                            fx.push(ResumeAudio);
                        }
                        PlaybackPhase::Starting { .. } => {
                            fx.push(ResumeAudio);
                        }
                        PlaybackPhase::Rebinding { gen, track, target_ms, cause, .. } => {
                            self.phase = PlaybackPhase::Rebinding {
                                gen,
                                track,
                                target_ms,
                                resume: true,
                                cause,
                            };
                        }
                        _ => {}
                    }
                }
            }
            PlayerEvent::Stop => {
                if self.phase != PlaybackPhase::Idle || self.prefetch != PrefetchPhase::Idle {
                    self.phase = PlaybackPhase::Idle;
                    self.prefetch = PrefetchPhase::Idle;
                    self.next_track = None;
                    self.desired_playing = false;
                    fx.push(StopPipeline);
                    fx.push(CancelPrefetch);
                }
            }
            PlayerEvent::StreamReady { gen } => {
                if let PlaybackPhase::Starting { gen: g, track, target_ms, resolve } = self.phase.clone() {
                    if g == gen && resolve {
                        self.phase = PlaybackPhase::Starting { gen, track, target_ms, resolve: false };
                        fx.push(BeginDecode { gen, track, target_ms });
                    }
                }
            }
            PlayerEvent::StreamFailed { gen, failure, retryable } => {
                match self.phase.clone() {
                    PlaybackPhase::Starting { gen: g, track, .. } if g == gen => {
                        self.phase = PlaybackPhase::Failed { track, failure, retryable };
                        // A failed start supersedes any pending seek for the same generation.
                        fx.push(CancelOlder { keep: gen });
                    }
                    PlaybackPhase::Rebinding { gen: g, track, .. } if g == gen => {
                        self.phase = PlaybackPhase::Failed { track, failure, retryable };
                    }
                    PlaybackPhase::Playing { gen: g, track }
                    | PlaybackPhase::Paused { gen: g, track }
                    | PlaybackPhase::Starved { gen: g, track }
                        if g == gen =>
                    {
                        self.phase = PlaybackPhase::Failed { track, failure, retryable };
                        fx.push(StopPipeline);
                    }
                    _ => {}
                }
            }
            PlayerEvent::AudioStarted { gen } => {
                if let PlaybackPhase::Starting { gen: g, track, .. } = self.phase.clone() {
                    if g == gen {
                        if self.desired_playing {
                            self.phase = PlaybackPhase::Playing { gen, track };
                        } else {
                            self.phase = PlaybackPhase::Paused { gen, track };
                            fx.push(PauseAudio);
                        }
                    }
                }
            }
            PlayerEvent::Underrun { gen } => {
                if let PlaybackPhase::Playing { gen: g, track } = self.phase.clone() {
                    if g == gen {
                        self.phase = PlaybackPhase::Starved { gen, track };
                    }
                }
            }
            PlayerEvent::Refilled { gen } => {
                if let PlaybackPhase::Starved { gen: g, track } = self.phase.clone() {
                    if g == gen && self.desired_playing {
                        self.phase = PlaybackPhase::Playing { gen, track };
                    }
                }
            }
            PlayerEvent::TrackEnded { gen } => match self.phase {
                PlaybackPhase::Playing { gen: g, .. }
                | PlaybackPhase::Paused { gen: g, .. }
                | PlaybackPhase::Starved { gen: g, .. }
                    if g == gen =>
                {
                    fx.push(RequestNext { from_gen: gen });
                }
                _ => {}
            },
            PlayerEvent::AutoAdvanced { gen, track, next } => {
                if let Some((g, current)) = self.current() {
                    if g == gen && current != track {
                        self.phase = if self.desired_playing {
                            PlaybackPhase::Playing { gen, track }
                        } else {
                            PlaybackPhase::Paused { gen, track }
                        };
                        fx.push(SavePosition { track, ms: 0 });
                        self.schedule_prefetch(&mut fx, next);
                    }
                }
            }
            PlayerEvent::DeviceLost { cause, position_ms } => match self.phase.clone() {
                PlaybackPhase::Playing { gen, track }
                | PlaybackPhase::Paused { gen, track }
                | PlaybackPhase::Starved { gen, track } => {
                    let resume = self.desired_playing;
                    self.phase = PlaybackPhase::Rebinding { gen, track, target_ms: position_ms, resume, cause };
                    fx.push(SavePosition { track, ms: position_ms });
                    fx.push(RebuildAudio { target_ms: position_ms, resume });
                }
                PlaybackPhase::Starting { gen, track, .. } => {
                    let resume = self.desired_playing;
                    self.phase = PlaybackPhase::Rebinding { gen, track, target_ms: position_ms, resume, cause };
                    fx.push(RebuildAudio { target_ms: position_ms, resume });
                }
                PlaybackPhase::Rebinding { .. } | PlaybackPhase::Idle | PlaybackPhase::Failed { .. } => {}
            },
            PlayerEvent::DeviceRebound => {
                if let PlaybackPhase::Rebinding { track, target_ms, resume, .. } = self.phase.clone() {
                    let gen = self.fresh();
                    self.desired_playing = resume;
                    self.phase = PlaybackPhase::Starting { gen, track, target_ms, resolve: false };
                    fx.push(CancelOlder { keep: gen });
                    fx.push(BeginDecode { gen, track, target_ms });
                }
            }
            PlayerEvent::PrefetchReady { gen, track } => match self.prefetch.clone() {
                PrefetchPhase::Resolving { gen: g, track: t } | PrefetchPhase::AuthRefreshing { gen: g, track: t, .. }
                    if g == gen && t == track =>
                {
                    self.prefetch = PrefetchPhase::Ready { track };
                }
                _ => {}
            },
            PlayerEvent::PrefetchAuthFailed { gen, track } => {
                if let PrefetchPhase::Resolving { gen: g, track: t } = self.prefetch.clone() {
                    if g == gen && t == track {
                        self.prefetch = PrefetchPhase::AuthRefreshing { gen, track, attempt: 1 };
                        fx.push(RefreshPrefetchAuth { gen, track });
                    }
                }
            }
            PlayerEvent::PrefetchFailed { gen, track, failure } => match self.prefetch.clone() {
                PrefetchPhase::Resolving { gen: g, track: t } | PrefetchPhase::AuthRefreshing { gen: g, track: t, .. }
                    if g == gen && t == track =>
                {
                    self.prefetch = PrefetchPhase::Failed { track, failure };
                }
                _ => {}
            },
        }
        fx
    }
}

fn track_placeholder() -> TrackId {
    TrackId(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T1: TrackId = TrackId(1);
    const T2: TrackId = TrackId(2);
    const T3: TrackId = TrackId(3);

    fn main_gen(fx: &[Effect]) -> Generation {
        fx.iter()
            .find_map(|e| match e {
                Effect::BeginResolve { gen, .. } | Effect::BeginDecode { gen, .. } => Some(*gen),
                _ => None,
            })
            .expect("effect with generation")
    }

    fn prefetch_gen(fsm: &Fsm) -> Option<Generation> {
        match fsm.prefetch() {
            PrefetchPhase::Resolving { gen, .. } | PrefetchPhase::AuthRefreshing { gen, .. } => Some(*gen),
            _ => None,
        }
    }

    /// Play T1 with T2 queued as next, resolve the stream and start audio.
    fn playing(fsm: &mut Fsm) -> Generation {
        let fx = fsm.handle(PlayerEvent::Play { track: T1, next: Some(T2), target_ms: 0 });
        let gen = main_gen(&fx);
        assert!(matches!(fsm.phase(), PlaybackPhase::Starting { resolve: true, .. }));
        let fx = fsm.handle(PlayerEvent::StreamReady { gen });
        assert!(matches!(fx.as_slice(), [Effect::BeginDecode { gen: g, .. }] if *g == gen));
        let fx = fsm.handle(PlayerEvent::AudioStarted { gen });
        assert!(fx.is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { gen: g, track } if *g == gen && *track == T1));
        gen
    }

    #[test]
    fn scenario1_rapid_seeks_drop_stale_generations() {
        let mut fsm = Fsm::new();
        let first_gen = playing(&mut fsm);
        assert!(first_gen < Generation(100));

        // 10 seeks in one second while the track is not yet cached.
        let mut seek_gens = Vec::new();
        for i in 0..10u64 {
            let fx = fsm.handle(PlayerEvent::Seek { target_ms: (i + 1) * 1_000 });
            let gen = main_gen(&fx);
            assert_eq!(fx[0], Effect::CancelOlder { keep: gen });
            assert!(matches!(
                fx[1],
                Effect::BeginResolve { gen: g, track: T1, target_ms } if g == gen && target_ms == (i + 1) * 1_000
            ));
            seek_gens.push(gen);
        }

        // Late results of all but the newest generation must be ignored completely.
        for stale in &seek_gens[..seek_gens.len() - 1] {
            assert!(fsm.handle(PlayerEvent::StreamReady { gen: *stale }).is_empty());
            assert!(fsm.handle(PlayerEvent::AudioStarted { gen: *stale }).is_empty());
            assert!(fsm.handle(PlayerEvent::StreamFailed {
                gen: *stale,
                failure: Failure::Network("late".into()),
                retryable: true
            })
            .is_empty());
            assert!(matches!(
                fsm.phase(),
                PlaybackPhase::Starting { gen: g, resolve: true, target_ms: 10_000, .. } if *g == seek_gens[9]
            ));
        }

        // Only the newest generation completes.
        let newest = seek_gens[9];
        let fx = fsm.handle(PlayerEvent::StreamReady { gen: newest });
        assert!(matches!(fx.as_slice(), [Effect::BeginDecode { gen: g, target_ms: 10_000, .. }] if *g == newest));
        // A duplicate StreamReady is a no-op.
        assert!(fsm.handle(PlayerEvent::StreamReady { gen: newest }).is_empty());
        assert!(fsm.handle(PlayerEvent::AudioStarted { gen: newest }).is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { gen: g, track: T1 } if *g == newest));

        // Prefetch of the next track was never touched by seeking.
        let pg = prefetch_gen(&fsm).expect("prefetch still pending");
        fsm.handle(PlayerEvent::PrefetchReady { gen: pg, track: T2 });
        assert_eq!(fsm.prefetch(), &PrefetchPhase::Ready { track: T2 });
    }

    #[test]
    fn scenario1_seek_while_plan_is_known_goes_straight_to_decode() {
        let mut fsm = Fsm::new();
        let fx = fsm.handle(PlayerEvent::Play { track: T1, next: None, target_ms: 0 });
        let gen = main_gen(&fx);
        let fx = fsm.handle(PlayerEvent::StreamReady { gen });
        assert_eq!(gen, main_gen(&fx)); // now Starting{resolve:false}
        let fx = fsm.handle(PlayerEvent::Seek { target_ms: 4_200 });
        let seek_gen = main_gen(&fx);
        assert!(matches!(fx.as_slice(), [Effect::CancelOlder { .. }, Effect::BeginDecode { gen, target_ms: 4_200, .. }] if *gen == seek_gen));
        // The pre-seek pipeline finishing late is ignored.
        assert!(fsm.handle(PlayerEvent::AudioStarted { gen }).is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Starting { gen: g, resolve: false, .. } if *g == seek_gen));
    }

    #[test]
    fn scenario2_device_loss_rebinds_and_resumes_at_position() {
        let mut fsm = Fsm::new();
        let old_gen = playing(&mut fsm);

        let fx = fsm.handle(PlayerEvent::DeviceLost { cause: RebindCause::DeviceLost, position_ms: 61_000 });
        assert_eq!(
            fx,
            vec![
                Effect::SavePosition { track: T1, ms: 61_000 },
                Effect::RebuildAudio { target_ms: 61_000, resume: true }
            ]
        );
        assert!(matches!(
            fsm.phase(),
            PlaybackPhase::Rebinding { track: T1, target_ms: 61_000, resume: true, cause: RebindCause::DeviceLost, .. }
        ));

        // Audio callbacks from the dead device are stale now.
        assert!(fsm.handle(PlayerEvent::Underrun { gen: old_gen }).is_empty());
        assert!(fsm.handle(PlayerEvent::AudioStarted { gen: old_gen }).is_empty());
        assert!(fsm.handle(PlayerEvent::TrackEnded { gen: old_gen }).is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Rebinding { .. }));

        // A seek while the device is being rebound only moves the resume target.
        assert!(fsm.handle(PlayerEvent::Seek { target_ms: 5_000 }).is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Rebinding { target_ms: 5_000, .. }));

        let fx = fsm.handle(PlayerEvent::DeviceRebound);
        let new_gen = main_gen(&fx);
        assert_ne!(new_gen, old_gen);
        assert_eq!(
            fx,
            vec![
                Effect::CancelOlder { keep: new_gen },
                Effect::BeginDecode { gen: new_gen, track: T1, target_ms: 5_000 }
            ]
        );
        assert!(matches!(
            fsm.phase(),
            PlaybackPhase::Starting { gen: g, track: T1, target_ms: 5_000, resolve: false } if *g == new_gen
        ));

        assert!(fsm.handle(PlayerEvent::AudioStarted { gen: new_gen }).is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { gen: g, track: T1 } if *g == new_gen));
    }

    #[test]
    fn scenario2_device_loss_while_paused_stays_paused_after_rebind() {
        let mut fsm = Fsm::new();
        let gen = playing(&mut fsm);
        let fx = fsm.handle(PlayerEvent::TogglePause);
        assert_eq!(fx, vec![Effect::PauseAudio]);
        assert!(matches!(fsm.phase(), PlaybackPhase::Paused { gen: g, .. } if *g == gen));

        let fx = fsm.handle(PlayerEvent::DeviceLost { cause: RebindCause::DeviceChanged, position_ms: 30_000 });
        assert!(matches!(fx.as_slice(), [Effect::SavePosition { .. }, Effect::RebuildAudio { resume: false, .. }]));
        let fx = fsm.handle(PlayerEvent::DeviceRebound);
        let new_gen = main_gen(&fx);
        let fx = fsm.handle(PlayerEvent::AudioStarted { gen: new_gen });
        assert_eq!(fx, vec![Effect::PauseAudio]);
        assert!(matches!(fsm.phase(), PlaybackPhase::Paused { gen: g, .. } if *g == new_gen));
    }

    #[test]
    fn scenario3_prefetch_auth_failure_does_not_touch_playback() {
        let mut fsm = Fsm::new();
        let gen = playing(&mut fsm);
        let pg = prefetch_gen(&fsm).unwrap();

        let fx = fsm.handle(PlayerEvent::PrefetchAuthFailed { gen: pg, track: T2 });
        assert_eq!(fx, vec![Effect::RefreshPrefetchAuth { gen: pg, track: T2 }]);
        assert_eq!(fsm.prefetch(), &PrefetchPhase::AuthRefreshing { gen: pg, track: T2, attempt: 1 });
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { gen: g, .. } if *g == gen));

        // Stale prefetch generations are ignored.
        assert!(fsm.handle(PlayerEvent::PrefetchFailed { gen: Generation(999), track: T2, failure: Failure::Auth }).is_empty());
        assert!(matches!(fsm.prefetch(), PrefetchPhase::AuthRefreshing { .. }));

        // Refresh worked: prefetch becomes ready, playback never stopped.
        let fx = fsm.handle(PlayerEvent::PrefetchReady { gen: pg, track: T2 });
        assert!(fx.is_empty());
        assert_eq!(fsm.prefetch(), &PrefetchPhase::Ready { track: T2 });
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { .. }));

        // Track end asks the coordinator for the next step but keeps Playing until the pump
        // performs the gapless handoff.
        let fx = fsm.handle(PlayerEvent::TrackEnded { gen });
        assert_eq!(fx, vec![Effect::RequestNext { from_gen: gen }]);
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { .. }));

        let fx = fsm.handle(PlayerEvent::AutoAdvanced { gen, track: T2, next: Some(T3) });
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { gen: g, track: T2 } if *g == gen));
        assert_eq!(fx[0], Effect::SavePosition { track: T2, ms: 0 });
        assert!(matches!(fx[1], Effect::CancelPrefetch));
        assert!(matches!(fx[2], Effect::StartPrefetch { track: T3, .. }));
        assert!(matches!(fsm.prefetch(), PrefetchPhase::Resolving { track: T3, .. }));
    }

    #[test]
    fn scenario3_refresh_failure_marks_prefetch_failed_and_playback_continues() {
        let mut fsm = Fsm::new();
        let gen = playing(&mut fsm);
        let pg = prefetch_gen(&fsm).unwrap();
        fsm.handle(PlayerEvent::PrefetchAuthFailed { gen: pg, track: T2 });
        let fx = fsm.handle(PlayerEvent::PrefetchFailed { gen: pg, track: T2, failure: Failure::Auth });
        assert!(fx.is_empty());
        assert_eq!(fsm.prefetch(), &PrefetchPhase::Failed { track: T2, failure: Failure::Auth });
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { gen: g, .. } if *g == gen));
    }

    #[test]
    fn scenario4_drm_failure_is_terminal_until_next_play() {
        let mut fsm = Fsm::new();
        let fx = fsm.handle(PlayerEvent::Play { track: T1, next: Some(T2), target_ms: 0 });
        let gen = main_gen(&fx);
        let fx = fsm.handle(PlayerEvent::StreamFailed { gen, failure: Failure::DrmProtected, retryable: false });
        assert!(matches!(fx.as_slice(), [Effect::CancelOlder { keep: g }] if *g == gen));
        assert_eq!(
            fsm.phase(),
            &PlaybackPhase::Failed { track: T1, failure: Failure::DrmProtected, retryable: false }
        );
        assert!(fsm.handle(PlayerEvent::TogglePause).is_empty());
        assert!(fsm.handle(PlayerEvent::Seek { target_ms: 1_000 }).is_empty());
        assert!(fsm.handle(PlayerEvent::AudioStarted { gen }).is_empty());
        assert!(matches!(fsm.phase(), PlaybackPhase::Failed { .. }));

        // A new Play recovers with a fresh generation.
        let fx = fsm.handle(PlayerEvent::Play { track: T3, next: None, target_ms: 0 });
        let gen2 = main_gen(&fx);
        assert!(gen2 > gen);
        assert!(matches!(fsm.phase(), PlaybackPhase::Starting { gen: g, track: T3, resolve: true, .. } if *g == gen2));
    }

    #[test]
    fn pause_before_first_audio_is_applied_on_audio_started() {
        let mut fsm = Fsm::new();
        let fx = fsm.handle(PlayerEvent::Play { track: T1, next: None, target_ms: 0 });
        let gen = main_gen(&fx);
        assert_eq!(fsm.handle(PlayerEvent::TogglePause), vec![Effect::PauseAudio]);
        assert!(!fsm.desired_playing());
        let fx = fsm.handle(PlayerEvent::StreamReady { gen });
        assert!(matches!(fx.as_slice(), [Effect::BeginDecode { .. }]));
        let fx = fsm.handle(PlayerEvent::AudioStarted { gen });
        assert_eq!(fx, vec![Effect::PauseAudio]);
        assert!(matches!(fsm.phase(), PlaybackPhase::Paused { gen: g, .. } if *g == gen));
        let fx = fsm.handle(PlayerEvent::TogglePause);
        assert_eq!(fx, vec![Effect::ResumeAudio]);
        assert!(matches!(fsm.phase(), PlaybackPhase::Playing { .. }));
    }

    #[test]
    fn underrun_starves_and_refills_without_new_generation() {
        let mut fsm = Fsm::new();
        let gen = playing(&mut fsm);
        assert!(fsm.handle(PlayerEvent::Underrun { gen }).is_empty());
        assert_eq!(fsm.phase(), &PlaybackPhase::Starved { gen, track: T1 });
        assert!(fsm.handle(PlayerEvent::Refilled { gen }).is_empty());
        assert_eq!(fsm.phase(), &PlaybackPhase::Playing { gen, track: T1 });
        // Pausing while starved and refilling keeps it paused (no auto-resume against user intent).
        fsm.handle(PlayerEvent::Underrun { gen });
        fsm.handle(PlayerEvent::TogglePause);
        fsm.handle(PlayerEvent::Refilled { gen });
        assert!(matches!(fsm.phase(), PlaybackPhase::Paused { gen: g, .. } if *g == gen));
    }

    #[test]
    fn stop_clears_everything() {
        let mut fsm = Fsm::new();
        let _ = playing(&mut fsm);
        let fx = fsm.handle(PlayerEvent::Stop);
        assert_eq!(fx, vec![Effect::StopPipeline, Effect::CancelPrefetch]);
        assert_eq!(fsm.phase(), &PlaybackPhase::Idle);
        assert_eq!(fsm.prefetch(), &PrefetchPhase::Idle);
        assert!(fsm.current().is_none());
    }
}
