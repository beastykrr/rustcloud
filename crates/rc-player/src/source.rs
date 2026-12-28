//! The stream-source contract: where audio bytes come from, and how to cancel them.
//!
//! Playback needs more than a `MediaSource`. It needs:
//!
//! * **open at a position** — a seek restarts the byte stream at a segment boundary, not at byte 0;
//! * **an abort handle** — 10 chaotic seek clicks per second must unblock a decoder stuck inside a
//!   `read`, immediately and without waiting for a network round-trip;
//! * **frame alignment** — when the chosen segment starts *before* the requested position, the
//!   decoder must discard the leading audio so the first sample heard is exactly the requested one;
//! * **duration and metadata** — the UI needs to draw a progress bar before the first frame arrives.
//!
//! [`StreamSource`] captures all four. Every implementation — local file, HLS, progressive HTTP —
//! is interchangeable behind it, so the cancellation and epoch logic in [`crate::coordinator`] is
//! exercised identically whether the bytes come from disk or the network.

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rc_audio::{GrowingBuffer, StreamDecoder};
use symphonia::core::io::MediaSource;

/// Everything a freshly opened source hands to the decode pump.
pub struct OpenedStream {
    /// Symphonia source positioned at the start of the segment that contains the target.
    pub source: Box<dyn MediaSource>,
    /// Cancel handle. Aborting unblocks any pending read with an I/O error.
    pub abort: AbortHandle,
    /// Frames at the *source* rate to discard so output begins at the requested position.
    pub skip_frames: u64,
    /// Total duration of the media, if known.
    pub duration_ms: u64,
    /// Container extension hint for the probe (`"mp4"`, `"mp3"`, `"m4a"`, ...).
    pub extension_hint: Option<String>,
    /// Human-readable description for diagnostics and the UI ("local file", "HLS 128 kbps").
    pub label: String,
}

impl fmt::Debug for OpenedStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenedStream")
            .field("skip_frames", &self.skip_frames)
            .field("duration_ms", &self.duration_ms)
            .field("extension_hint", &self.extension_hint)
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Cheap, clonable abort signal shared between the coordinator and a source's producer thread.
#[derive(Clone, Default)]
pub struct AbortHandle {
    flag: Arc<AtomicBool>,
}

impl AbortHandle {
    pub fn new() -> Self {
        Self { flag: Arc::new(AtomicBool::new(false)) }
    }

    /// Request cancellation. Idempotent and safe from any thread, including the audio callback.
    pub fn abort(&self) {
        self.flag.store(true, Ordering::Release);
    }

    pub fn is_aborted(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl fmt::Debug for AbortHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.is_aborted() { "AbortHandle(aborted)" } else { "AbortHandle(armed)" })
    }
}

/// Errors a source can produce while opening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// The track exists but its audio cannot be obtained (DRM, Go+, region lock, removed).
    Unavailable(String),
    /// The request was rejected for authentication reasons — refresh the client id and retry once.
    Auth(String),
    /// Transient network or I/O failure; retrying later may succeed.
    Transient(String),
    /// The source was aborted before it could open.
    Aborted,
    /// Locally invalid request (bad path, unsupported format, zero-length file).
    Invalid(String),
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SourceError::Unavailable(m) => write!(f, "unavailable: {m}"),
            SourceError::Auth(m) => write!(f, "authentication rejected: {m}"),
            SourceError::Transient(m) => write!(f, "transient failure: {m}"),
            SourceError::Aborted => f.write_str("aborted"),
            SourceError::Invalid(m) => write!(f, "invalid source: {m}"),
        }
    }
}

impl std::error::Error for SourceError {}

impl SourceError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, SourceError::Transient(_) | SourceError::Auth(_))
    }

    pub fn is_auth(&self) -> bool {
        matches!(self, SourceError::Auth(_))
    }
}

/// A source of playable audio bytes for one track.
///
/// Implementations must be `Send + Sync` so the coordinator can hold them in its registry while a
/// worker thread is opening a stream from the same value.
pub trait StreamSource: Send + Sync + fmt::Debug {
    /// Stable identifier used to decide whether a queued request is still relevant.
    fn id(&self) -> u64;

    /// Catalog identity for reconciling a UI queue; distinct from this source instance's id.
    fn catalog_track_id(&self) -> u64 { self.id() }

    /// Human-readable label for diagnostics.
    fn label(&self) -> String;

    /// Known duration, if the source knows it without opening (a SoundCloud track carries it in
    /// its metadata; a local file needs the container).
    fn duration_ms(&self) -> u64;

    /// Open the byte stream so that decoded audio begins at `start_ms`.
    ///
    /// Implementations block until the first bytes are available; they must return promptly with
    /// [`SourceError::Aborted`] once `abort` fires. Returning is not enough — a blocked decoder
    /// inside `read` must also be released, so implementations that stream in a background thread
    /// abort the pending [`GrowingBuffer`] as well.
    fn open_at(&self, start_ms: u64, abort: &AbortHandle) -> Result<OpenedStream, SourceError>;
}

// ---------------------------------------------------------------------------------------------
// Local file source
// ---------------------------------------------------------------------------------------------

/// Plays a file from disk. Exercises the full open/seek/abort contract without any network.
///
/// The file is read fully into memory once per open so that a seek is a pure in-memory slice — the
/// point is to validate the coordinator's epoch/cancel logic, not to stress the filesystem.
#[derive(Debug, Clone)]
pub struct LocalFileSource {
    id: u64,
    path: PathBuf,
    duration_ms: u64,
}

impl LocalFileSource {
    /// Create a source for `path`. The duration is left at zero until the first open probes the
    /// container; call [`LocalFileSource::with_duration`] when it is already known.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            path: path.into(),
            duration_ms: 0,
        }
    }

    pub fn with_duration(mut self, duration_ms: u64) -> Self {
        self.duration_ms = duration_ms;
        self
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// Guess a container extension from the file name.
    fn extension(&self) -> Option<String> {
        self.path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase())
    }
}

impl StreamSource for LocalFileSource {
    fn id(&self) -> u64 {
        self.id
    }

    fn label(&self) -> String {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_owned())
            .unwrap_or_else(|| self.path.display().to_string())
    }

    fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    fn open_at(&self, start_ms: u64, abort: &AbortHandle) -> Result<OpenedStream, SourceError> {
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }
        let bytes = std::fs::read(&self.path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => SourceError::Invalid(format!("file not found: {}", self.path.display())),
            std::io::ErrorKind::PermissionDenied => {
                SourceError::Invalid(format!("permission denied: {}", self.path.display()))
            }
            _ => SourceError::Transient(format!("{}: {e}", self.path.display())),
        })?;
        if bytes.is_empty() {
            return Err(SourceError::Invalid("file is empty".into()));
        }
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }

        let ext = self.extension();
        // Probe once to learn the true duration and the sample rate, which is what `skip_frames`
        // must be expressed in. This is exactly the work the pump would do, done early so the
        // seek offset is correct.
        let probe = StreamDecoder::open(Box::new(std::io::Cursor::new(bytes.clone())), ext.as_deref())
            .map_err(|e| SourceError::Invalid(e.to_string()))?;
        let rate = probe.sample_rate().max(1) as u64;
        let duration_ms = self.duration_ms.max(probe_duration_ms(&probe, bytes.len(), rate));

        let skip_frames = start_ms.saturating_mul(rate) / 1000;
        let source: Box<dyn MediaSource> = Box::new(std::io::Cursor::new(bytes));
        Ok(OpenedStream {
            source,
            abort: abort.clone(),
            skip_frames,
            duration_ms,
            extension_hint: ext,
            label: self.label(),
        })
    }
}

/// Estimate the media duration from a probe. Symphonia exposes per-track durations in the codec
/// parameters; when they are absent (fragmented MP4, live streams) the caller's metadata wins.
fn probe_duration_ms(decoder: &StreamDecoder, _byte_len: usize, rate: u64) -> u64 {
    let _ = rate;
    decoder
        .declared_duration_frames()
        .map(|frames| frames.saturating_mul(1000) / rate.max(1))
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------------------------
// Shared helper: a GrowingBuffer-backed source skeleton
// ---------------------------------------------------------------------------------------------

/// A byte stream that a background producer fills while the decoder reads.
///
/// HLS, progressive HTTP and any future transport share this shape: build a [`GrowingBuffer`],
/// spawn a producer that appends bytes (and honours [`AbortHandle`]), hand the reader side to the
/// decoder. [`StreamFeeder`] bundles the buffer, the reader side and the cancel plumbing so a
/// source only has to describe *which* bytes to fetch.
pub struct StreamFeeder {
    writer: GrowingBuffer,
    abort: AbortHandle,
    label: String,
}

impl StreamFeeder {
    pub fn new(label: impl Into<String>) -> (Self, GrowingBuffer) {
        let writer = GrowingBuffer::new();
        let reader = writer.clone();
        (
            Self { writer, abort: AbortHandle::new(), label: label.into() },
            reader,
        )
    }

    /// Append bytes. Silently ignored once the stream is closed or aborted.
    pub fn push(&self, bytes: &[u8]) {
        self.writer.push(bytes);
    }

    /// Signal clean end of stream.
    pub fn finish(&self) {
        self.writer.close();
    }

    /// Abort the stream: unblocks a decoder parked inside `read` immediately.
    pub fn abort(&self, reason: &str) {
        self.abort.abort();
        self.writer.cancel(reason);
    }

    pub fn abort_handle(&self) -> AbortHandle {
        self.abort.clone()
    }

    pub fn is_aborted(&self) -> bool {
        self.abort.is_aborted()
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn writer(&self) -> &GrowingBuffer {
        &self.writer
    }
}

// ---------------------------------------------------------------------------------------------
// Unplayable placeholder source
// ---------------------------------------------------------------------------------------------

/// A source that immediately reports [`SourceError::Unavailable`].
///
/// Used to keep queue indices aligned with the UI list when a track cannot be streamed (DRM,
/// Go+, region lock). The coordinator treats the failure as skippable and advances to the next
/// entry, with a fuse after three consecutive failures.
#[derive(Debug, Clone)]
pub struct UnavailableSource {
    id: u64,
    catalog_id: Option<u64>,
    label: String,
    duration_ms: u64,
    reason: String,
}

impl UnavailableSource {
    pub fn new(label: impl Into<String>, reason: impl Into<String>, duration_ms: u64) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            catalog_id: None,
            label: label.into(),
            duration_ms,
            reason: reason.into(),
        }
    }

    pub fn with_track_id(mut self, track_id: u64) -> Self {
        self.catalog_id = Some(track_id);
        self
    }
}

impl StreamSource for UnavailableSource {
    fn catalog_track_id(&self) -> u64 {
        self.catalog_id.unwrap_or(self.id)
    }

    fn id(&self) -> u64 {
        self.id
    }

    fn label(&self) -> String {
        self.label.clone()
    }

    fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    fn open_at(&self, _start_ms: u64, abort: &AbortHandle) -> Result<OpenedStream, SourceError> {
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }
        Err(SourceError::Unavailable(self.reason.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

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
            let v = ((i as f32 * 0.05).sin() * 8000.0) as i16;
            out.extend_from_slice(&v.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        let path = dir.join(name);
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&out).unwrap();
        f.flush().unwrap();
        path
    }

    #[test]
    fn local_file_opens_and_reports_duration() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 2.0);
        let src = LocalFileSource::new(&path);
        let abort = AbortHandle::new();
        let opened = src.open_at(0, &abort).unwrap();
        assert_eq!(opened.extension_hint.as_deref(), Some("wav"));
        assert_eq!(opened.skip_frames, 0);
        assert!((opened.duration_ms as i64 - 2000).abs() < 120, "duration {}", opened.duration_ms);
        assert!(!src.label().is_empty());
        assert_ne!(src.id(), 0);
    }

    #[test]
    fn local_file_seek_offset_is_in_source_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 3.0);
        let src = LocalFileSource::new(&path);
        let abort = AbortHandle::new();
        let opened = src.open_at(1_500, &abort).unwrap();
        // 1.5 s at 16 kHz.
        assert_eq!(opened.skip_frames, 24_000);
    }

    #[test]
    fn local_file_reports_missing_and_empty_files() {
        let dir = tempfile::tempdir().unwrap();
        let abort = AbortHandle::new();
        let missing = LocalFileSource::new(dir.path().join("nope.mp3"));
        assert!(matches!(missing.open_at(0, &abort), Err(SourceError::Invalid(_))));

        let empty_path = dir.path().join("empty.mp3");
        std::fs::File::create(&empty_path).unwrap();
        let empty = LocalFileSource::new(&empty_path);
        assert!(matches!(empty.open_at(0, &abort), Err(SourceError::Invalid(_))));
    }

    #[test]
    fn abort_before_open_short_circuits() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 0.5);
        let src = LocalFileSource::new(&path);
        let abort = AbortHandle::new();
        abort.abort();
        assert_eq!(src.open_at(0, &abort).unwrap_err(), SourceError::Aborted);
    }

    #[test]
    fn open_at_returns_a_readable_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = temp_wav(dir.path(), "tone.wav", 1.0);
        let src = LocalFileSource::new(&path);
        let abort = AbortHandle::new();
        let mut opened = src.open_at(0, &abort).unwrap();
        let mut head = vec![0u8; 4];
        opened.source.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"RIFF");
    }

    #[test]
    fn feeder_abort_unblocks_a_blocked_reader() {
        let (feeder, reader) = StreamFeeder::new("test");
        let mut reader = reader;
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 8];
            reader.read(&mut buf).map_err(|e| e.to_string())
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        feeder.abort("cancelled by test");
        let res = h.join().unwrap();
        assert!(res.is_err(), "reader should have been released with an error");
    }

    #[test]
    fn feeder_push_then_finish_delivers_all_bytes() {
        let (feeder, mut reader) = StreamFeeder::new("test");
        feeder.push(b"hello ");
        feeder.push(b"world");
        feeder.finish();
        let mut out = String::new();
        reader.read_to_string(&mut out).unwrap();
        assert_eq!(out, "hello world");
    }

    #[test]
    fn abort_handle_is_shared_across_clones() {
        let a = AbortHandle::new();
        let b = a.clone();
        assert!(!a.is_aborted());
        b.abort();
        assert!(a.is_aborted());
    }
}
