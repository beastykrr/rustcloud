//! Symphonia-backed stream decoder.
//!
//! [`StreamDecoder`] takes any Symphonia [`MediaSource`] — a [`GrowingBuffer`](crate::buffer::GrowingBuffer)
//! fed by the HLS/progressive downloader, or a `Cursor` over cached bytes — probes the container,
//! and yields interleaved stereo `f32` frames. It always normalises to stereo: mono is duplicated
//! to both channels and multichannel layouts are downmixed by taking the front L/R pair.
//!
//! Seeking is intentionally not supported here. The player resolves a seek target against the
//! [`rc_core::StreamPlan`], restarts the downloader at the target segment, and skips the offset
//! frames at the decoder's native sample rate. That keeps seek semantics identical for HLS and
//! progressive streams and avoids relying on demuxer seek tables that fragmented MP4 doesn't have.

use std::fmt;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;

#[derive(Debug)]
pub enum DecodeError {
    /// Container probe failed.
    Probe(String),
    /// No audio track in the container.
    NoTrack,
    /// Decoder could not be created for the track's codec.
    Decoder(String),
    /// Underlying stream I/O error (including cancellation of a [`GrowingBuffer`](crate::buffer::GrowingBuffer)).
    Io(String),
    /// Demuxer or decoder failure that could not be recovered by skipping packets.
    Decode(String),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecodeError::Probe(e) => write!(f, "probe failed: {e}"),
            DecodeError::NoTrack => write!(f, "no audio track in container"),
            DecodeError::Decoder(e) => write!(f, "decoder init failed: {e}"),
            DecodeError::Io(e) => write!(f, "stream i/o: {e}"),
            DecodeError::Decode(e) => write!(f, "decode failed: {e}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Maximum consecutive packet decode errors tolerated before giving up on the stream.
const MAX_CONSECUTIVE_DECODE_ERRORS: u32 = 32;

/// Native rates supported by the playback and resampling pipeline.
fn validate_sample_rate(hz: u32) -> Result<u32, DecodeError> {
    if (8_000..=192_000).contains(&hz) {
        Ok(hz)
    } else {
        Err(DecodeError::Decoder(format!("unsupported sample rate: {hz} Hz")))
    }
}

/// Stereo interleaved decoder over any Symphonia `MediaSource`.
pub struct StreamDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    sample_rate: u32,
    source_channels: usize,
    /// Frames to drop from the start (HLS seek offset inside the start segment).
    skip_frames: u64,
    /// Total frames declared by the container, when it declares them at all.
    declared_frames: Option<u64>,
    scratch: Vec<f32>,
    out: Vec<f32>,
    packets: u64,
    packets_decoded: u64,
    frames_out: u64,
    consecutive_errors: u32,
    eof: bool,
}

impl StreamDecoder {
    /// Probe `source` and build a decoder for its default audio track.
    /// `extension_hint` is e.g. `Some("mp4")` or `Some("mp3")` for streams served with a
    /// generic content type.
    pub fn open(source: Box<dyn MediaSource>, extension_hint: Option<&str>) -> Result<Self, DecodeError> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = extension_hint {
            let ext = ext.trim_start_matches('.');
            if !ext.is_empty() {
                hint.with_extension(ext);
            }
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(|e| match e {
                SymphoniaError::IoError(io) => DecodeError::Io(io.to_string()),
                other => DecodeError::Probe(other.to_string()),
            })?;
        let track = match format.default_track(TrackType::Audio).or_else(|| format.first_track(TrackType::Audio)) {
            Some(t) => t.clone(),
            None => return Err(DecodeError::NoTrack),
        };
        let codec_params = track.codec_params.as_ref().ok_or(DecodeError::NoTrack)?;
        let audio_params = codec_params.audio().ok_or(DecodeError::NoTrack)?;
        if let Some(hz) = audio_params.sample_rate {
            validate_sample_rate(hz)?;
        }
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(audio_params, &AudioDecoderOptions::default())
            .map_err(|e| DecodeError::Decoder(e.to_string()))?;
        let sample_rate = validate_sample_rate(decoder
            .codec_params()
            .sample_rate
            .or_else(|| codec_params.audio().and_then(|a| a.sample_rate))
            .unwrap_or(44_100))?;
        let source_channels = decoder
            .codec_params()
            .channels
            .as_ref()
            .map(|c| c.count())
            .filter(|c| *c > 0)
            .unwrap_or(2);

        // Declared length, in frames at the source rate. `num_frames` counts playable frames and
        // is exact when the container provides it; otherwise the track duration is converted
        // through the track timebase. Fragmented MP4 and live streams report neither, and the
        // caller then falls back to metadata from the streaming plan.
        let declared_frames = track.num_frames.or_else(|| {
            let duration = track.duration?;
            let ms = match track.time_base {
                Some(time_base) => {
                    let time = time_base.calc_duration(duration)?;
                    time.as_millis()
                }
                // No timebase: the duration is assumed to be already in milliseconds.
                None => i128::from(duration.get()),
            };
            if ms <= 0 {
                return None;
            }
            let frames = (ms as u128 * sample_rate as u128) / 1000;
            u64::try_from(frames).ok()
        });

        Ok(Self {
            format,
            decoder,
            sample_rate,
            source_channels,
            skip_frames: 0,
            declared_frames,
            scratch: Vec::new(),
            out: Vec::new(),
            packets: 0,
            packets_decoded: 0,
            frames_out: 0,
            consecutive_errors: 0,
            eof: false,
        })
    }

    /// Native sample rate of the decoded stream.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Channel count of the source stream (output is always stereo).
    pub fn source_channels(&self) -> usize {
        self.source_channels
    }

    /// Request that the first `frames` decoded frames be dropped (seek offset inside the
    /// starting HLS segment). Frames already emitted are unaffected.
    pub fn skip_frames(&mut self, frames: u64) {
        self.skip_frames = frames;
    }

    /// Total frames declared by the container, when it declares them at all.
    ///
    /// Used by seek-aware sources to answer "how long is this media" before the first packet is
    /// decoded; fragmented MP4 and live streams usually report `None` here, in which case the
    /// caller falls back to metadata from the streaming plan.
    pub fn declared_duration_frames(&self) -> Option<u64> {
        self.declared_frames
    }

    pub fn packets_seen(&self) -> u64 {
        self.packets
    }

    pub fn packets_decoded(&self) -> u64 {
        self.packets_decoded
    }

    pub fn frames_yielded(&self) -> u64 {
        self.frames_out
    }

    /// Decode the next chunk of audio. Returns `Ok(None)` at clean end-of-stream.
    /// The returned slice is interleaved stereo (`[l, r, l, r, ...]`) and stays valid until
    /// the next call.
    pub fn next_chunk(&mut self) -> Result<Option<&[f32]>, DecodeError> {
        Ok(self.next_chunk_with_rate()?.map(|(_, pcm)| pcm))
    }

    /// Each packet carries its own validated rate, including the first packet after a change.
    pub fn next_chunk_with_rate(&mut self) -> Result<Option<(u32, &[f32])>, DecodeError> {
        if self.eof {
            return Ok(None);
        }
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.eof = true;
                    return Ok(None);
                }
                Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.eof = true;
                    return Ok(None);
                }
                Err(SymphoniaError::IoError(e)) => {
                    self.eof = true;
                    return Err(DecodeError::Io(e.to_string()));
                }
                Err(SymphoniaError::ResetRequired) => {
                    // Stream parameters changed mid-stream (rare for HLS segments). Treat as EOF;
                    // the player will resolve a fresh stream if needed.
                    self.eof = true;
                    return Ok(None);
                }
                Err(other) => {
                    self.eof = true;
                    return Err(DecodeError::Decode(other.to_string()));
                }
            };
            self.packets += 1;
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::DecodeError(_)) => {
                    self.consecutive_errors += 1;
                    if self.consecutive_errors >= MAX_CONSECUTIVE_DECODE_ERRORS {
                        self.eof = true;
                        return Err(DecodeError::Decode(format!(
                            "{} consecutive corrupt packets",
                            self.consecutive_errors
                        )));
                    }
                    continue;
                }
                Err(SymphoniaError::IoError(e)) => {
                    self.eof = true;
                    return Err(DecodeError::Io(e.to_string()));
                }
                Err(other) => {
                    self.eof = true;
                    return Err(DecodeError::Decode(other.to_string()));
                }
            };
            self.consecutive_errors = 0;
            self.packets_decoded += 1;

            self.sample_rate = match validate_sample_rate(decoded.spec().rate()) {
                Ok(rate) => rate,
                Err(error) => {
                    self.eof = true;
                    return Err(error);
                }
            };
            let frames = decoded.frames();
            if frames == 0 {
                continue;
            }
            let ch = decoded.spec().channels().count().max(1);
            // Keep the spec in sync if the container lied in codec params.
            if self.source_channels != ch {
                self.source_channels = ch;
            }

            // Skip frames for mid-segment seek.
            let skip = (self.skip_frames.min(frames as u64)) as usize;
            self.skip_frames -= skip as u64;
            let frames = frames - skip;

            self.scratch.clear();
            decoded.copy_to_vec_interleaved::<f32>(&mut self.scratch);
            self.out.clear();
            if self.out.capacity() < frames * 2 {
                self.out.reserve(frames * 2 - self.out.capacity());
            }
            if ch == 2 {
                let start = skip * 2;
                let end = (start + frames * 2).min(self.scratch.len());
                self.out.extend_from_slice(&self.scratch[start..end]);
            } else if ch == 1 {
                for &s in self.scratch.iter().skip(skip).take(frames) {
                    self.out.push(s);
                    self.out.push(s);
                }
            } else {
                // Downmix multichannel: take front L and R, folded with the centre channel at
                // -3 dB if present. Good enough for AAC 5.1 sources without a full ITU matrix.
                let stride = ch;
                for f in skip..skip + frames {
                    let base = f * stride;
                    if base + 1 >= self.scratch.len() {
                        break;
                    }
                    let mut l = self.scratch[base];
                    let mut r = self.scratch[base + 1];
                    if stride >= 3 {
                        let c = self.scratch[base + 2] * std::f32::consts::FRAC_1_SQRT_2;
                        l += c;
                        r += c;
                    }
                    self.out.push(l);
                    self.out.push(r);
                }
            }
            // Keep the output an exact number of stereo frames.
            if self.out.len() % 2 == 1 {
                self.out.pop();
            }
            self.frames_out += (self.out.len() / 2) as u64;
            if self.out.is_empty() {
                continue;
            }
            return Ok(Some((self.sample_rate, &self.out)));
        }
    }

    /// Decode the entire stream into an interleaved stereo buffer. For tests and small files.
    pub fn decode_all(mut self) -> Result<(Vec<f32>, u32), DecodeError> {
        let mut all = Vec::new();
        while let Some(chunk) = self.next_chunk()? {
            all.extend_from_slice(chunk);
        }
        Ok((all, self.sample_rate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// Minimal 16-bit PCM WAV writer so tests do not depend on binary fixtures.
    pub(crate) fn wav_bytes(sample_rate: u32, channels: u16, frames: &[(f32, f32)]) -> Vec<u8> {
        let data_len = frames.len() * channels as usize * 2;
        let mut out = Vec::with_capacity(44 + data_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_len as u32).to_le_bytes());
        for &(l, r) in frames {
            let li = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
            out.extend_from_slice(&li.to_le_bytes());
            if channels == 2 {
                let ri = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
                out.extend_from_slice(&ri.to_le_bytes());
            }
        }
        out
    }

    fn tone(rate: u32, freq: f32, frames: usize, amp: f32) -> Vec<(f32, f32)> {
        (0..frames)
            .map(|i| {
                let s = amp * (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin();
                (s, -s * 0.5)
            })
            .collect()
    }

    #[test]
    fn rate_bounds_are_checked_at_open_and_for_decoded_specs() {
        assert!(matches!(
            StreamDecoder::open(Box::new(Cursor::new(wav_bytes(1, 1, &[(0.0, 0.0)]))), Some("wav")),
            Err(DecodeError::Decoder(_))
        ));
        for hz in [0, 7_999, 192_001, u32::MAX] {
            assert!(matches!(validate_sample_rate(hz), Err(DecodeError::Decoder(_))));
        }
        for hz in [8_000, 44_100, 192_000] {
            assert_eq!(validate_sample_rate(hz).unwrap(), hz);
        }
    }

    #[test]
    fn decodes_pcm_wav_to_stereo_f32() {
        let rate = 22_050;
        let frames = tone(rate, 330.0, 4410, 0.5);
        let bytes = wav_bytes(rate, 2, &frames);
        let dec = StreamDecoder::open(Box::new(Cursor::new(bytes)), Some("wav")).unwrap();
        assert_eq!(dec.sample_rate(), rate);
        assert_eq!(dec.source_channels(), 2);
        let (all, sr) = dec.decode_all().unwrap();
        assert_eq!(sr, rate);
        assert_eq!(all.len(), frames.len() * 2);
        // Compare a few frames (16-bit quantisation tolerance).
        for (i, &(l, r)) in frames.iter().enumerate().step_by(97) {
            assert!((all[i * 2] - l).abs() < 1e-3, "frame {i}: {} vs {l}", all[i * 2]);
            assert!((all[i * 2 + 1] - r).abs() < 1e-3, "frame {i}: {} vs {r}", all[i * 2 + 1]);
        }
    }

    #[test]
    fn mono_wav_is_duplicated_to_stereo() {
        let rate = 16_000;
        let frames = tone(rate, 220.0, 1600, 0.4);
        let bytes = wav_bytes(rate, 1, &frames);
        let dec = StreamDecoder::open(Box::new(Cursor::new(bytes)), None).unwrap();
        assert_eq!(dec.source_channels(), 1);
        let (all, _) = dec.decode_all().unwrap();
        assert_eq!(all.len() % 2, 0);
        assert_eq!(all.len() / 2, frames.len());
        for i in 0..frames.len() {
            assert!((all[i * 2] - all[i * 2 + 1]).abs() < 1e-6);
            assert!((all[i * 2] - frames[i].0).abs() < 1e-3);
        }
    }

    #[test]
    fn skip_frames_drops_leading_audio() {
        let rate = 16_000;
        let frames = tone(16_000, 500.0, 8000, 0.5);
        let bytes = wav_bytes(rate, 2, &frames);
        let mut dec = StreamDecoder::open(Box::new(Cursor::new(bytes)), Some("wav")).unwrap();
        dec.skip_frames(3000);
        let (all, _) = dec.decode_all().unwrap();
        assert_eq!(all.len() / 2, frames.len() - 3000);
        // First output frame corresponds to input frame 3000.
        assert!((all[0] - frames[3000].0).abs() < 1e-3);
        assert!((all[1] - frames[3000].1).abs() < 1e-3);
    }

    #[test]
    fn skip_beyond_stream_yields_empty_output() {
        let bytes = wav_bytes(16_000, 2, &tone(16_000, 440.0, 1000, 0.3));
        let mut dec = StreamDecoder::open(Box::new(Cursor::new(bytes)), Some("wav")).unwrap();
        dec.skip_frames(50_000);
        let (all, _) = dec.decode_all().unwrap();
        assert!(all.is_empty());
    }

    #[test]
    fn garbage_input_fails_cleanly() {
        let garbage = vec![0x55u8; 4096];
        let res = StreamDecoder::open(Box::new(Cursor::new(garbage)), Some("mp4"));
        assert!(matches!(res, Err(DecodeError::Probe(_))));
    }

    #[test]
    fn truncation_mid_stream_does_not_panic() {
        let rate = 16_000;
        let full = wav_bytes(rate, 2, &tone(rate, 300.0, 8000, 0.5));
        let truncated = full[..full.len() / 2 + 7].to_vec();
        let dec = StreamDecoder::open(Box::new(Cursor::new(truncated)), Some("wav")).unwrap();
        // Either clean EOF or an error is acceptable; it must not panic and must stay finite.
        match dec.decode_all() {
            Ok((all, _)) => assert!(all.iter().all(|s| s.is_finite())),
            Err(DecodeError::Io(_)) | Err(DecodeError::Decode(_)) => {}
            Err(other) => panic!("unexpected error kind: {other:?}"),
        }
    }
}
