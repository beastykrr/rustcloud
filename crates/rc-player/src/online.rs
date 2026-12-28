//! Online source: SoundCloud audio delivered through `rc-net` and `rc-cache`.
//!
//! The source is a thin adapter between three existing pieces:
//!
//! * `rc-net` resolves a [`StreamPlan`] (HLS segment list or one progressive URL) and fetches
//!   media bytes, rotating the public `client_id` on 401/403;
//! * `rc-cache` stores the resolved plan as JSON (`kv_*`) and the media bytes as integrity-checked
//!   audio chunks (`*_audio_chunk`);
//! * [`StreamFeeder`] turns "which bytes to fetch" into the blocking [`MediaSource`] the decode
//!   pump wants, with an abort path that releases a reader parked inside `read`.
//!
//! Seeking never restarts the track: [`StreamPlan::seek_point`] picks the HLS segment containing
//! the target, the fetch begins at the segment's `EXT-X-MAP` (init) plus that segment, and the
//! remaining offset inside the segment is expressed as `skip_frames` at the source sample rate —
//! measured by probing the already-fetched prefix, so no second request is needed.
//!
//! DRM / Go+ / blocked tracks surface as [`SourceError::Unavailable`] before any media request, so
//! the coordinator reports a typed failure instead of stalling on a stream that will never decode.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rc_audio::{GrowingBuffer, StreamDecoder};
use rc_cache::Cache;
use rc_core::{StreamKind, StreamPlan, Track, TrackId};
use rc_net::{NetError, SoundCloudClient};

use crate::source::{AbortHandle, OpenedStream, SourceError, StreamFeeder, StreamSource};

/// Producer back-pressure: refuse to run more than this far ahead of the decode cursor. Bounds the
/// footprint of an abandoned stream to one window instead of the whole track.
const MAX_AHEAD_BYTES: u64 = 8 << 20;
/// How long a resolved stream plan may be reused from the metadata cache.
const PLAN_TTL_SECS: u64 = 1_800;
/// Sample rate assumed when the prefetched prefix cannot be probed (e.g. an exotic container).
const FALLBACK_RATE: u32 = 44_100;

// ---------------------------------------------------------------------------------------------
// Transport abstraction (mockable in tests, no sockets required)
// ---------------------------------------------------------------------------------------------

/// The two operations a [`SoundCloudStreamSource`] needs from the network.
///
/// Splitting them out keeps the source testable without a socket: the mock returns a canned
/// [`StreamPlan`] and canned bytes keyed by URL.
pub trait StreamFetcher: Send + Sync + fmt::Debug {
    /// Resolve what to download for a track. Must already handle `client_id` rotation.
    fn resolve(&self, track: TrackId) -> Result<StreamPlan, SourceError>;

    /// Fetch the body of one URL (HLS init, one media segment, or the whole progressive file).
    fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceError>;
}

/// [`StreamFetcher`] backed by the live `rc-net` client.
pub struct SoundCloudFetcher {
    client: Arc<SoundCloudClient>,
}

impl SoundCloudFetcher {
    pub fn new(client: Arc<SoundCloudClient>) -> Self {
        Self { client }
    }
}

impl fmt::Debug for SoundCloudFetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoundCloudFetcher").finish_non_exhaustive()
    }
}

impl StreamFetcher for SoundCloudFetcher {
    fn resolve(&self, track: TrackId) -> Result<StreamPlan, SourceError> {
        match self.client.resolve_stream(track) {
            Ok(plan) => Ok(plan),
            // `get_json` already retried once internally; a second rejection is stale discovery,
            // so rotate the id once more before giving up.
            Err(NetError::Auth) => {
                self.client.invalidate_client_id();
                self.client.resolve_stream(track).map_err(map_net)
            }
            Err(e) => Err(map_net(e)),
        }
    }

    fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceError> {
        match self.client.get_bytes(url) {
            Ok(bytes) => Ok(bytes),
            Err(NetError::Auth) => {
                self.client.invalidate_client_id();
                self.client.get_bytes(url).map_err(map_net)
            }
            Err(e) => Err(map_net(e)),
        }
    }
}

/// Map a transport error onto the source contract the coordinator understands.
fn map_net(e: NetError) -> SourceError {
    match e {
        NetError::Auth | NetError::TokenRejected => SourceError::Auth("SoundCloud rejected the credentials".into()),
        NetError::RateLimited => SourceError::Transient("rate limited by SoundCloud".into()),
        NetError::NotFound => SourceError::Unavailable("track or media no longer exists".into()),
        NetError::DrmProtected => SourceError::Unavailable("drm-protected stream".into()),
        NetError::PreviewOnly => SourceError::Unavailable("go+ preview only".into()),
        NetError::Unavailable => SourceError::Unavailable("track is not streamable".into()),
        NetError::Api(m) => SourceError::Transient(m),
        NetError::Network(m) => SourceError::Transient(m),
        NetError::Parse(m) => SourceError::Transient(m),
    }
}

// ---------------------------------------------------------------------------------------------
// The source
// ---------------------------------------------------------------------------------------------

/// Plays a SoundCloud track online.
///
/// One value per queue entry; `open_at` is cheap enough to call on every seek because the plan is
/// resolved once and the segment list is already in memory.
pub struct SoundCloudStreamSource {
    id: u64,
    track_id: TrackId,
    title: String,
    artist: String,
    duration_ms: u64,
    fetcher: Arc<dyn StreamFetcher>,
    cache: Option<Cache>,
    plan: Mutex<Option<StreamPlan>>,
}

impl SoundCloudStreamSource {
    fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// Build from a discovered track plus a live client. `cache` is optional so the crate stays
    /// usable (and tests stay hermetic) without a data directory.
    pub fn new(track: &Track, client: Arc<SoundCloudClient>, cache: Option<Cache>) -> Self {
        Self::with_fetcher(
            track.id,
            track.title.clone(),
            track.artist.clone(),
            track.duration_ms,
            Arc::new(SoundCloudFetcher::new(client)),
            cache,
        )
    }

    /// Build against an arbitrary [`StreamFetcher`]. Used by the tests and by callers that route
    /// media through their own transport.
    pub fn with_fetcher(
        track_id: TrackId,
        title: impl Into<String>,
        artist: impl Into<String>,
        duration_ms: u64,
        fetcher: Arc<dyn StreamFetcher>,
        cache: Option<Cache>,
    ) -> Self {
        let title = title.into();
        let artist = artist.into();
        Self {
            id: Self::next_id(),
            track_id,
            title,
            artist,
            duration_ms,
            fetcher,
            cache,
            plan: Mutex::new(None),
        }
    }

    pub fn track_id(&self) -> TrackId {
        self.track_id
    }

    fn plan_key(&self) -> String {
        format!("sc:plan:{}", self.track_id.0)
    }

    /// Cached plan (memory, then metadata cache), resolving through the transport on a miss.
    fn resolve_plan(&self, abort: &AbortHandle) -> Result<StreamPlan, SourceError> {
        if let Some(plan) = self.plan.lock().clone() {
            return Ok(plan);
        }
        if let Some(cache) = &self.cache {
            if let Ok(Some(plan)) = cache.kv_get_json::<StreamPlan>(&self.plan_key(), PLAN_TTL_SECS) {
                *self.plan.lock() = Some(plan.clone());
                return Ok(plan);
            }
        }
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }
        let plan = self.fetcher.resolve(self.track_id)?;
        if let Some(cache) = &self.cache {
            let _ = cache.kv_put_json(&self.plan_key(), &plan);
        }
        *self.plan.lock() = Some(plan.clone());
        Ok(plan)
    }

    /// Fetch one URL, serving it from the audio-chunk cache when present.
    fn fetch_cached(&self, url: &str, abort: &AbortHandle) -> Result<Vec<u8>, SourceError> {
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }
        if let Some(cache) = &self.cache {
            if let Some(bytes) = cache.get_audio_chunk(url) {
                return Ok(bytes);
            }
        }
        let bytes = self.fetcher.fetch(url)?;
        if bytes.is_empty() {
            return Err(SourceError::Unavailable(format!("empty media body from {url}")));
        }
        if let Some(cache) = &self.cache {
            let _ = cache.put_audio_chunk(url, &bytes);
        }
        Ok(bytes)
    }
}

impl fmt::Debug for SoundCloudStreamSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoundCloudStreamSource")
            .field("id", &self.id)
            .field("track", &self.track_id.0)
            .field("title", &self.title)
            .field("cached_plan", &self.plan.lock().is_some())
            .finish_non_exhaustive()
    }
}

impl StreamSource for SoundCloudStreamSource {
    fn catalog_track_id(&self) -> u64 {
        self.track_id.0
    }

    fn id(&self) -> u64 {
        self.id
    }

    fn label(&self) -> String {
        if self.artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} — {}", self.artist, self.title)
        }
    }

    fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    fn open_at(&self, start_ms: u64, abort: &AbortHandle) -> Result<OpenedStream, SourceError> {
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }
        let plan = self.resolve_plan(abort)?;
        let total_ms = if plan.total_ms > 0 { plan.total_ms } else { self.duration_ms };
        let target = start_ms.min(total_ms);
        let (base_ms, skip_ms, index) = plan.seek_point(target);
        debug_assert!(base_ms <= target, "seek point must not start past the target");
        let extension = extension_for(&plan.mime, &plan.kind);

        // Prefix needed to start decoding: the fMP4 init box (HLS) plus the segment that contains
        // the target. Fetching it here (rather than in the producer) lets us probe the real sample
        // rate, which is what `skip_frames` has to be expressed in.
        let mut prefetch: Vec<Vec<u8>> = Vec::new();
        let remaining: Vec<String> = match &plan.kind {
            StreamKind::Hls { init, segments } => {
                if let Some(init) = init {
                    prefetch.push(self.fetch_cached(init, abort)?);
                }
                let Some(segment) = segments.get(index) else {
                    return Err(SourceError::Unavailable("playlist has no media segments".into()));
                };
                prefetch.push(self.fetch_cached(&segment.url, abort)?);
                segments.iter().skip(index + 1).map(|s| s.url.clone()).collect()
            }
            StreamKind::Progressive { url } => {
                prefetch.push(self.fetch_cached(url, abort)?);
                Vec::new()
            }
        };
        if abort.is_aborted() {
            return Err(SourceError::Aborted);
        }

        let probe = prefetch.concat();
        if probe.is_empty() {
            return Err(SourceError::Unavailable("audio payload is empty".into()));
        }
        let rate = StreamDecoder::open(Box::new(std::io::Cursor::new(probe)), extension.as_deref())
            .map(|d| d.sample_rate().max(1))
            .unwrap_or(FALLBACK_RATE);
        let skip_frames = skip_ms.saturating_mul(rate as u64) / 1000;

        let (feeder, reader) = StreamFeeder::new(self.label());
        let producer = Producer {
            feeder,
            abort: abort.clone(),
            fetcher: self.fetcher.clone(),
            cache: self.cache.clone(),
        };
        std::thread::Builder::new()
            .name(format!("rc-sc-stream-{}", self.track_id.0))
            .spawn(move || producer.run(prefetch, remaining))
            .map_err(|e| SourceError::Transient(format!("cannot spawn stream producer: {e}")))?;

        Ok(OpenedStream {
            source: Box::new(reader),
            abort: abort.clone(),
            skip_frames,
            duration_ms: total_ms,
            extension_hint: extension,
            label: self.label(),
        })
    }
}

/// Container hint for the probe, derived from the transcoding mime type.
fn extension_for(mime: &str, kind: &StreamKind) -> Option<String> {
    let mime = mime.to_ascii_lowercase();
    let ext = if mime.contains("mpeg") || mime.contains("mp3") {
        "mp3"
    } else if mime.contains("mp4") || mime.contains("aac") || mime.contains("m4a") {
        "m4a"
    } else if mime.contains("wav") {
        "wav"
    } else if mime.contains("flac") {
        "flac"
    } else {
        match kind {
            StreamKind::Hls { .. } => "m4a",
            StreamKind::Progressive { .. } => return None,
        }
    };
    Some(ext.to_string())
}

// ---------------------------------------------------------------------------------------------
// Producer thread
// ---------------------------------------------------------------------------------------------

struct Producer {
    feeder: StreamFeeder,
    abort: AbortHandle,
    fetcher: Arc<dyn StreamFetcher>,
    cache: Option<Cache>,
}

impl Producer {
    fn run(self, prefetch: Vec<Vec<u8>>, remaining: Vec<String>) {
        for chunk in prefetch {
            if !self.wait_room() {
                return;
            }
            self.feeder.push(&chunk);
        }
        for url in remaining {
            if self.abort.is_aborted() {
                self.feeder.abort("cancelled");
                return;
            }
            if !self.wait_room() {
                return;
            }
            match fetch_cached(&*self.fetcher, self.cache.as_ref(), &url, &self.abort) {
                Ok(bytes) => self.feeder.push(&bytes),
                Err(SourceError::Aborted) => {
                    self.feeder.abort("cancelled");
                    return;
                }
                Err(e) => {
                    // The reader sees an I/O error instead of a truncated stream that looks like a
                    // clean end of track.
                    self.feeder.abort(&e.to_string());
                    return;
                }
            }
        }
        if self.abort.is_aborted() {
            self.feeder.abort("cancelled");
        } else {
            self.feeder.finish();
        }
    }

    /// Block until the decode cursor is within [`MAX_AHEAD_BYTES`] of the write head.
    /// Returns `false` when the stream was aborted while waiting.
    fn wait_room(&self) -> bool {
        loop {
            if self.abort.is_aborted() {
                self.feeder.abort("cancelled");
                return false;
            }
            let head: &GrowingBuffer = self.feeder.writer();
            if head.len().saturating_sub(head.position()) <= MAX_AHEAD_BYTES {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Cache-aware fetch shared by the source and its producer thread.
fn fetch_cached(
    fetcher: &dyn StreamFetcher,
    cache: Option<&Cache>,
    url: &str,
    abort: &AbortHandle,
) -> Result<Vec<u8>, SourceError> {
    if abort.is_aborted() {
        return Err(SourceError::Aborted);
    }
    if let Some(cache) = cache {
        if let Some(bytes) = cache.get_audio_chunk(url) {
            return Ok(bytes);
        }
    }
    let bytes = fetcher.fetch(url)?;
    if bytes.is_empty() {
        return Err(SourceError::Unavailable(format!("empty media body from {url}")));
    }
    if let Some(cache) = cache {
        let _ = cache.put_audio_chunk(url, &bytes);
    }
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------
// Tests — hermetic, driven by canned plans and bytes
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use rc_core::HlsSegment;
    use std::collections::HashMap;
    use std::io::Read;
    use std::sync::atomic::AtomicUsize;

    /// Deterministic WAV payload so the probe can report a real sample rate offline.
    fn wav_bytes(seconds: f32, rate: u32) -> Vec<u8> {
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
            let v = ((i as f32 * 0.03).sin() * 7000.0) as i16;
            out.extend_from_slice(&v.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    #[derive(Debug, Default)]
    struct MockFetcher {
        plan: Mutex<Option<Result<StreamPlan, SourceError>>>,
        bodies: Mutex<HashMap<String, Vec<u8>>>,
        fetched: Mutex<Vec<String>>,
        resolves: AtomicUsize,
    }

    impl MockFetcher {
        fn new(plan: Result<StreamPlan, SourceError>, bodies: Vec<(&str, Vec<u8>)>) -> Arc<Self> {
            let mock = MockFetcher::default();
            *mock.plan.lock() = Some(plan);
            {
                let mut map = mock.bodies.lock();
                for (url, bytes) in bodies {
                    map.insert(url.to_string(), bytes);
                }
            }
            Arc::new(mock)
        }

        fn fetched(&self) -> Vec<String> {
            self.fetched.lock().clone()
        }

        fn resolves(&self) -> usize {
            self.resolves.load(Ordering::Relaxed)
        }
    }

    impl StreamFetcher for MockFetcher {
        fn resolve(&self, _track: TrackId) -> Result<StreamPlan, SourceError> {
            self.resolves.fetch_add(1, Ordering::Relaxed);
            self.plan
                .lock()
                .clone()
                .unwrap_or_else(|| Err(SourceError::Transient("mock has no plan".into())))
        }

        fn fetch(&self, url: &str) -> Result<Vec<u8>, SourceError> {
            self.fetched.lock().push(url.to_string());
            self.bodies
                .lock()
                .get(url)
                .cloned()
                .ok_or_else(|| SourceError::Transient(format!("mock has no body for {url}")))
        }
    }

    fn progressive_plan(url: &str, total_ms: u64) -> StreamPlan {
        StreamPlan {
            track: TrackId(7),
            kind: StreamKind::Progressive { url: url.to_string() },
            preset: "mp3".into(),
            mime: "audio/wav".into(),
            total_ms,
        }
    }

    fn hls_plan(segments: &[(&str, u64)], total_ms: u64) -> StreamPlan {
        let mut start = 0u64;
        let list = segments
            .iter()
            .map(|(url, dur)| {
                let seg = HlsSegment { url: url.to_string(), duration_ms: *dur, start_ms: start };
                start += *dur;
                seg
            })
            .collect();
        StreamPlan {
            track: TrackId(7),
            kind: StreamKind::Hls { init: None, segments: list },
            preset: "aac_160k".into(),
            mime: "audio/mp4".into(),
            total_ms,
        }
    }

    fn source(
        fetcher: Arc<MockFetcher>,
        duration_ms: u64,
        cache: Option<Cache>,
    ) -> SoundCloudStreamSource {
        SoundCloudStreamSource::with_fetcher(
            TrackId(7),
            "Test Track",
            "Test Artist",
            duration_ms,
            fetcher,
            cache,
        )
    }

    #[test]
    fn progressive_seek_maps_to_frame_offset() {
        let body = wav_bytes(2.0, 16_000);
        let mock = MockFetcher::new(
            Ok(progressive_plan("https://cdn/x.wav", 2_000)),
            vec![("https://cdn/x.wav", body)],
        );
        let src = source(mock.clone(), 2_000, None);
        assert_eq!(src.label(), "Test Artist — Test Track");
        assert_eq!(src.duration_ms(), 2_000);

        let abort = AbortHandle::new();
        let opened = src.open_at(1_500, &abort).unwrap();
        assert_eq!(opened.extension_hint.as_deref(), Some("wav"));
        assert_eq!(opened.skip_frames, 24_000, "1500 ms at 16 kHz");
        assert_eq!(opened.duration_ms, 2_000);

        let mut reader = opened.source;
        let mut head = [0u8; 4];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"RIFF");
        assert_eq!(mock.fetched(), vec!["https://cdn/x.wav".to_string()]);
    }

    #[test]
    fn hls_seek_starts_at_the_containing_segment() {
        let seg0 = wav_bytes(1.0, 16_000);
        let seg1 = wav_bytes(1.0, 16_000);
        let seg2 = wav_bytes(1.0, 16_000);
        let mock = MockFetcher::new(
            Ok(hls_plan(&[("https://cdn/s0.m4s", 1_000), ("https://cdn/s1.m4s", 1_000), ("https://cdn/s2.m4s", 1_000)], 3_000)),
            vec![
                ("https://cdn/s0.m4s", seg0),
                ("https://cdn/s1.m4s", seg1),
                ("https://cdn/s2.m4s", seg2),
            ],
        );
        let src = source(mock.clone(), 3_000, None);
        let abort = AbortHandle::new();
        let opened = src.open_at(1_200, &abort).unwrap();
        // 200 ms into the second segment, at 16 kHz.
        assert_eq!(opened.skip_frames, 3_200);
        assert_eq!(opened.extension_hint.as_deref(), Some("m4a"));

        // The first fetch is the segment that contains the target — never segment 0.
        let fetched = mock.fetched();
        assert_eq!(fetched.first().map(String::as_str), Some("https://cdn/s1.m4s"));

        let mut reader = opened.source;
        let mut head = [0u8; 4];
        reader.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"RIFF");

        // Let the producer finish so the assertion below is deterministic.
        let mut rest = Vec::new();
        let _ = reader.read_to_end(&mut rest);
        let fetched = mock.fetched();
        assert!(fetched.contains(&"https://cdn/s2.m4s".to_string()), "producer must continue: {fetched:?}");
        assert!(!fetched.contains(&"https://cdn/s0.m4s".to_string()), "must not re-download earlier audio");
    }

    #[test]
    fn hls_init_segment_is_fetched_before_media() {
        let mut plan = hls_plan(&[("https://cdn/s0.m4s", 1_000)], 1_000);
        if let StreamKind::Hls { init, .. } = &mut plan.kind {
            *init = Some("https://cdn/init.mp4".into());
        }
        let media = wav_bytes(1.0, 16_000);
        let mock = MockFetcher::new(
            Ok(plan),
            vec![("https://cdn/init.mp4", b"\0\0\0\x18ftypM4A ".to_vec()), ("https://cdn/s0.m4s", media)],
        );
        let src = source(mock.clone(), 1_000, None);
        let opened = src.open_at(0, &AbortHandle::new()).unwrap();
        assert_eq!(opened.skip_frames, 0);
        assert_eq!(mock.fetched()[0], "https://cdn/init.mp4");
    }

    #[test]
    fn drm_preview_and_blocked_tracks_are_unavailable() {
        for (err, needle) in [
            (SourceError::Unavailable("drm-protected stream".into()), "drm"),
            (SourceError::Unavailable("go+ preview only".into()), "preview"),
            (SourceError::Unavailable("track is not streamable".into()), "streamable"),
        ] {
            let mock = MockFetcher::new(Err(err), vec![]);
            let src = source(mock, 100_000, None);
            let out = src.open_at(0, &AbortHandle::new()).unwrap_err();
            match out {
                SourceError::Unavailable(message) => {
                    assert!(message.contains(needle), "unexpected message {message}");
                }
                other => panic!("expected Unavailable, got {other:?}"),
            }
        }
    }

    #[test]
    fn transport_failures_map_to_retryable_errors() {
        let mock = MockFetcher::new(
            Ok(progressive_plan("https://cdn/x.wav", 1_000)),
            vec![], // no body registered -> transient fetch failure
        );
        let src = source(mock, 1_000, None);
        let out = src.open_at(0, &AbortHandle::new()).unwrap_err();
        assert!(matches!(out, SourceError::Transient(_)), "got {out:?}");
        assert!(out.is_retryable());
    }

    #[test]
    fn abort_before_open_returns_aborted_without_network() {
        let mock = MockFetcher::new(Ok(progressive_plan("https://cdn/x.wav", 1_000)), vec![]);
        let src = source(mock.clone(), 1_000, None);
        let abort = AbortHandle::new();
        abort.abort();
        assert_eq!(src.open_at(0, &abort).unwrap_err(), SourceError::Aborted);
        assert!(mock.fetched().is_empty());
        assert_eq!(mock.resolves(), 0, "an aborted open must not resolve a plan");
    }

    #[test]
    fn cache_serves_plan_and_bytes_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::open(dir.path(), 64 << 20).unwrap();
        let body = wav_bytes(1.0, 16_000);
        let mock = MockFetcher::new(
            Ok(progressive_plan("https://cdn/x.wav", 1_000)),
            vec![("https://cdn/x.wav", body)],
        );

        let first = source(mock.clone(), 1_000, Some(cache.clone()));
        first.open_at(0, &AbortHandle::new()).unwrap();
        let fetches_after_first = mock.fetched().len();
        assert_eq!(fetches_after_first, 1);
        assert_eq!(mock.resolves(), 1);

        // A fresh source value for the same track: the plan comes from kv, the body from blobs.
        let second = source(mock.clone(), 1_000, Some(cache.clone()));
        let opened = second.open_at(0, &AbortHandle::new()).unwrap();
        assert_eq!(opened.skip_frames, 0);
        assert_eq!(mock.resolves(), 1, "plan should be read from the metadata cache");
        assert_eq!(mock.fetched().len(), fetches_after_first, "bytes should be read from the blob cache");

        // And the plan really is in the metadata store.
        let stored: StreamPlan = cache.kv_get_json("sc:plan:7", PLAN_TTL_SECS).unwrap().expect("plan stored");
        assert_eq!(stored.total_ms, 1_000);
    }

    #[test]
    fn seek_past_the_end_clamps_to_the_last_segment() {
        let last = wav_bytes(1.0, 8_000);
        let mock = MockFetcher::new(
            Ok(hls_plan(&[("https://cdn/a.m4s", 5_000), ("https://cdn/b.m4s", 5_000)], 10_000)),
            vec![("https://cdn/a.m4s", wav_bytes(1.0, 8_000)), ("https://cdn/b.m4s", last)],
        );
        let src = source(mock.clone(), 10_000, None);
        let opened = src.open_at(9_999_999, &AbortHandle::new()).unwrap();
        // Clamped to 10_000 - 1, i.e. 4_999 ms into the second segment at 8 kHz.
        assert_eq!(opened.duration_ms, 10_000);
        assert_eq!(opened.skip_frames, 39_992);
        assert_eq!(mock.fetched()[0], "https://cdn/b.m4s");
    }

    #[test]
    fn empty_body_is_reported_as_unavailable() {
        let mock = MockFetcher::new(
            Ok(progressive_plan("https://cdn/x.wav", 1_000)),
            vec![("https://cdn/x.wav", Vec::new())],
        );
        let src = source(mock, 1_000, None);
        let out = src.open_at(0, &AbortHandle::new()).unwrap_err();
        assert!(matches!(out, SourceError::Unavailable(_)), "got {out:?}");
    }

    #[test]
    fn extension_hint_follows_the_transcoding_mime() {
        let hls = hls_plan(&[("https://cdn/a.m4s", 1_000)], 1_000);
        assert_eq!(extension_for("audio/mp4", &hls.kind).as_deref(), Some("m4a"));
        let prog = StreamKind::Progressive { url: "u".into() };
        assert_eq!(extension_for("audio/mpeg", &prog).as_deref(), Some("mp3"));
        assert_eq!(extension_for("audio/flac", &prog).as_deref(), Some("flac"));
        assert_eq!(extension_for("application/octet-stream", &prog), None);
        assert_eq!(extension_for("application/octet-stream", &hls.kind).as_deref(), Some("m4a"));
    }

    #[test]
    fn net_errors_map_to_source_errors() {
        assert!(matches!(map_net(NetError::DrmProtected), SourceError::Unavailable(_)));
        assert!(matches!(map_net(NetError::PreviewOnly), SourceError::Unavailable(_)));
        assert!(matches!(map_net(NetError::NotFound), SourceError::Unavailable(_)));
        assert!(matches!(map_net(NetError::Unavailable), SourceError::Unavailable(_)));
        assert!(matches!(map_net(NetError::Auth), SourceError::Auth(_)));
        assert!(matches!(map_net(NetError::RateLimited), SourceError::Transient(_)));
        assert!(matches!(map_net(NetError::Network("t".into())), SourceError::Transient(_)));
    }
}
