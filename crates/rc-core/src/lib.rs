//! Core domain types, settings, persisted state and the pure player state machine.
//!
//! This crate has no I/O beyond local atomic file helpers and no async runtime.

pub mod fsm;
pub mod settings;
pub mod store;
pub mod types;

pub use fsm::{Effect, Failure, Fsm, Generation, PlaybackPhase, PlayerEvent, PrefetchPhase, RebindCause};
pub use settings::*;
pub use store::*;
pub use types::*;
