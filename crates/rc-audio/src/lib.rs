//! Real-time audio engine for RustCloud.
//!
//! Layering, from the decode pump down to the speaker:
//!
//! ```text
//!   network bytes ─▶ GrowingBuffer (blocking MediaSource)
//!                        │
//!                        ▼
//!                  StreamDecoder (symphonia → f32 stereo @ source rate)
//!                        │
//!                        ▼
//!                  StereoResampler (Hermite → device rate)
//!                        │
//!                        ▼
//!                  RingBuffer (lock-free SPSC, epoch-tagged)
//!                        │
//!                        ▼
//!   audio callback ─▶ Processor (gain ramps, EQ, limiter, soft clip) ─▶ device
//!                        │
//!                        └─▶ AudioTap ─▶ SpectrumAnalyzer (UI visualiser)
//! ```
//!
//! Invariants enforced here:
//!
//! * the callback path ([`output`]) performs no allocation, no locking and no I/O;
//! * every parameter (volume, EQ, transport) reaches the callback through atomics and is
//!   applied through sample-accurate smoothing, so live edits cannot click;
//! * flushing the ring on seek/track switch is done with an epoch bump, so stale frames are
//!   discarded by the consumer instead of racing with the producer;
//! * device loss is detected from the backend error callback and routed to the player as a
//!   [`output::HostEvent`] so playback can resume at the saved position.

pub mod buffer;
pub mod decode;
pub mod dsp;
pub mod output;
pub mod resample;
pub mod ring;
pub mod spectrum;

pub use buffer::GrowingBuffer;
pub use decode::{DecodeError, StreamDecoder};
pub use dsp::{AtomicParams, BiquadCoeffs, Limiter, ParamsSnapshot, Processor, SmoothedParam};
pub use output::{
    default_output_device_id, list_output_devices, AudioHost, DeviceInfo, DeviceStatus, HostCommand, HostEvent,
    SharedAudio, DEFAULT_RING_FRAMES, DEFAULT_TAP_SAMPLES,
};
pub use resample::{resample_interleaved, Frame, StereoResampler};
pub use ring::{AudioTap, RingBuffer};
pub use spectrum::{SpectrumAnalyzer, MAX_BANDS, MAX_FREQ_HZ, MIN_FREQ_HZ};
