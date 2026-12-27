//! Local file source: the reference implementation of [`StreamSource`].
//!
//! It exists so that seek, abort and decoder-reopen behave exactly the way they will once the
//! SoundCloud HLS source is wired in. There is no byte-level seek: like HLS, the file is opened
//! from the beginning of the container and the decoder discards `skip_frames` of leading audio.
//! That keeps one code path for "position the stream" across every source.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rc_core::{StreamKind, StreamPlan, TrackId};

use crate::source::{AbortHandle, CursorSource, OpenedStream, SourceError, StreamSource};

/// A track read from a local file.
pub struct LocalFileSource {
    track: TrackId,
    path: PathBuf,
    /// Wall-clock duration harvested from the container at construction, if it could be read.
    total_ms: Option<u64>,
    /// Container extension derived from the file name.
    extension: Option<&'static str>,
    plan: StreamPlan,
}

impl LocalFileSource {
    /// Build a source for `path`. The container is *not* opened here; duration is filled in
    /// lazily by [`StreamSource::open`] when the decoder finds it.
    pub fn new(track: TrackId, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let extension = extension_for(&path);
        let plan = StreamPlan {
            track,
            kind: StreamKind::Progressive { url: format!("file://{}", path.display()) },
            preset: "local".into(),
            mime: mime_for(extension).into(),
            total_ms: 0,
        };
        Self { track, path, total_ms: None, extension, plan }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Duration in milliseconds, if known.
    pub fn total_ms(&self) -> Option<u64> {
        self.total_ms
    }

    /// Record a duration measured elsewhere (for example by the UI after a first decode).
    pub fn set_total_ms(&mut self, ms: u64) {
        self.total_ms = Some(ms);
        self.plan.total_ms = ms;
    }
}

fn extension_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp3" => "mp3",
        "m4a" | "mp4" | "aac" => "m4a",
        "flac" => "flac",
        "wav" => "wav",
        "ogg" | "oga" => "ogg",
        "opus" => "opus",
        "aiff" | "aif" => "aiff",
        _ => return None,
    })
}

fn mime_for(ext: Option<&'static str>) -> &'static str {
    match ext {
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg") | Some("opus") => "audio/ogg",
        Some("aiff") => "audio/aiff",
        _ => "application/octet-stream",
    }
}

impl StreamSource for LocalFileSource {
    fn open(&self, _start_ms: u64, abort: &AbortHandle) -> Result<OpenedStream, SourceError> {
        abort.check()?;
        let data = std::fs::read(&self.path).map_err(|e| SourceError::Io(format!("{}: {e}", self.path.display())))?;
        abort.check()?;
        let len = data.len() as u64;
        if len == 0 {
            return Err(SourceError::Io(format!("{} is empty", self.path.display())));
        }
        Ok(OpenedStream {
            source: Box::new(CursorSource::new(data)),
            // Same contract as HLS: the demuxer starts at the container's first sample and the
            // pump throws away the leading audio. `LocalFileSource` does not know the sample rate
            // before the demuxer reports it, so the pump converts `start_ms` into frames once it
            // has opened the decoder — see `Player::start_decode`.
            skip_frames: 0,
            sample_rate: 0,
            total_ms: self.total_ms,
            extension: self.extension,
            base_ms: 0,
            description: format!("file {}", self.path.display()),
        })
    }

    fn cached_plan(&self) -> Option<StreamPlan> {
        Some(self.plan.clone())
    }

    fn track_id(&self) -> TrackId {
        self.track
    }

    fn kind(&self) -> &'static str {
        "file"
    }
}

/// Decode a small WAV stream to measure the sample rate; used to keep the local source's
/// reported duration honest without pulling the demuxer into this module.
pub fn probe_wav_duration_ms(bytes: &[u8]) -> Option<u64> {
    let hdr = bytes.get(..44)?;
    if &hdr[0..4] != b"RIFF" || &hdr[8..12] != b"WAVE" {
        return None;
    }
    let channels = u16::from_le_bytes([hdr[22], hdr[23]]) as u64;
    let rate = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]) as u64;
    let bits = u16::from_le_bytes([hdr[34], hdr[35]]) as u64;
    let data_len = u32::from_le_bytes([hdr[40], hdr[41], hdr[42], hdr[43]]) as u64;
    let block = channels * bits / 8;
    if rate == 0 || block == 0 {
        return None;
    }
    Some(data_len / block * 1000 / rate)
}

/// Convenience alias so the UI can hold a file source behind `Arc`.
pub type SharedFileSource = Arc<LocalFileSource>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::StreamSource;
    use std::io::Write;

    fn temp_wav(frames: usize, rate: u32, channels: u16) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        let data_len = frames * channels as usize * 2;
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&((36 + data_len) as u32).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&channels.to_le_bytes()).unwrap();
        f.write_all(&rate.to_le_bytes()).unwrap();
        f.write_all(&(rate * channels as u32 * 2).to_le_bytes()).unwrap();
        f.write_all(&(channels * 2).to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&(data_len as u32).to_le_bytes()).unwrap();
        f.write_all(&vec![0u8; data_len]).unwrap();
        f.flush().unwrap();
        (dir, path)
    }

    #[test]
    fn opens_file_and_returns_readable_bytes() {
        let (_dir, path) = temp_wav(1000, 44_100, 2);
        let src = LocalFileSource::new(TrackId(7), path.clone());
        let abort = AbortHandle::new();
        let mut opened = src.open(0, &abort).unwrap();
        assert_eq!(opened.extension, Some("wav"));
        assert_eq!(opened.base_ms, 0);
        assert_eq!(opened.skip_frames, 0);
        let mut buf = [0u8; 4];
        use std::io::Read;
        opened.source.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"RIFF");
        assert!(opened.description.contains("tone.wav"));
    }

    #[test]
    fn missing_file_is_a_clean_io_error() {
        let src = LocalFileSource::new(TrackId(1), PathBuf::from("definitely/not/here.mp3"));
        let err = src.open(0, &AbortHandle::new()).unwrap_err();
        assert!(matches!(err, SourceError::Io(_)));
    }

    #[test]
    fn cancelled_before_open_returns_aborted() {
        let (_dir, path) = temp_wav(10, 8_000, 1);
        let src = LocalFileSource::new(TrackId(1), path);
        let abort = AbortHandle::new();
        abort.cancel();
        assert_eq!(src.open(0, &abort).unwrap_err(), SourceError::Aborted);
    }

    #[test]
    fn empty_file_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.mp3");
        std::fs::write(&path, b"").unwrap();
        let src = LocalFileSource::new(TrackId(1), path);
        let err = src.open(0, &AbortHandle::new()).unwrap_err();
        assert!(matches!(err, SourceError::Io(_)));
    }

    #[test]
    fn extension_and_mime_are_derived_from_the_name() {
        let s = LocalFileSource::new(TrackId(1), PathBuf::from("a/b/song.FLAC"));
        assert_eq!(s.cached_plan().unwrap().mime, "audio/flac");
        let s = LocalFileSource::new(TrackId(1), PathBuf::from("x.mp3"));
        assert_eq!(s.cached_plan().unwrap().mime, "audio/mpeg");
        let s = LocalFileSource::new(TrackId(1), PathBuf::from("noext"));
        assert_eq!(s.cached_plan().unwrap().mime, "application/octet-stream");
    }

    #[test]
    fn wav_duration_probe() {
        let (_dir, path) = temp_wav(44_100, 44_100, 2);
        let bytes = std::fs::read(&path).unwrap();
        let ms = probe_wav_duration_ms(&bytes).unwrap();
        assert!((999..=1001).contains(&ms), "got {ms}");
        assert!(probe_wav_duration_ms(b"not a wav file at all").is_none());
    }

    #[test]
    fn kind_and_track_identity() {
        let s = LocalFileSource::new(TrackId(42), PathBuf::from("x.wav"));
        assert_eq!(s.track_id(), TrackId(42));
        assert_eq!(s.kind(), "file");
        assert_eq!(s.cached_plan().unwrap().track, TrackId(42));
    }
}
