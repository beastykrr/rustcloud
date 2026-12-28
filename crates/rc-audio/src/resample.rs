//! Streaming stereo sample-rate converter.
//!
//! 4-point, 3rd-order Hermite interpolation. This is deliberately small and allocation-free on
//! the steady-state path: a sized history window, a fractional phase accumulator, and an output
//! push into a caller-owned `Vec`. Quality is well above linear interpolation for music material
//! and the CPU cost is a handful of multiplies per output frame — cheap enough to run in the
//! decode pump thread for 96 kHz -> 48 kHz downsampling (scenario 2: device sample-rate changes
//! mid-track) without the latency or buffering of a block-based resampler crate.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub l: f32,
    pub r: f32,
}

impl Frame {
    #[inline]
    pub fn new(l: f32, r: f32) -> Self {
        Self { l, r }
    }

    #[inline]
    fn lerp_sanitize(self) -> Self {
        Self {
            l: if self.l.is_finite() { self.l } else { 0.0 },
            r: if self.r.is_finite() { self.r } else { 0.0 },
        }
    }
}

/// 4-point Hermite interpolation between `p1` and `p2` at fraction `t` in `[0, 1)`.
#[inline]
fn hermite(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let c0 = p1;
    let c1 = 0.5 * (p2 - p0);
    let c2 = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c3 = 0.5 * (p3 - p0) + 1.5 * (p1 - p2);
    ((c3 * t + c2) * t + c1) * t + c0
}

// The highest supported rate ratio is 192 kHz / 8 kHz. Keep a separate
// resampler limit: standalone callers do not necessarily use StreamDecoder.
const MAX_OUTPUT_PER_FRAME: usize = 24;

fn bounded_step(in_rate: u32, out_rate: u32) -> f64 {
    (in_rate as f64 / out_rate as f64).max(1.0 / MAX_OUTPUT_PER_FRAME as f64)
}

/// Stateful resampler converting a stream of stereo frames from `in_rate` to `out_rate`.
pub struct StereoResampler {
    in_rate: u32,
    out_rate: u32,
    step: f64,
    /// Absolute index (in input frames) of the next output sample.
    next_time: f64,
    /// Rolling window of the most recent input frames; `hist[0]` has absolute index `base`.
    hist: Vec<Frame>,
    base: i64,
    /// Total input frames accepted so far.
    in_frames: u64,
    /// Total output frames produced so far.
    out_frames: u64,
}

impl StereoResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        let in_rate = in_rate.max(1);
        let out_rate = out_rate.max(1);
        Self {
            in_rate,
            out_rate,
            step: bounded_step(in_rate, out_rate),
            next_time: 0.0,
            hist: Vec::with_capacity(8),
            base: 0,
            in_frames: 0,
            out_frames: 0,
        }
    }

    pub fn in_rate(&self) -> u32 {
        self.in_rate
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate
    }

    pub fn bypass(&self) -> bool {
        self.in_rate == self.out_rate
    }

    pub fn in_frames(&self) -> u64 {
        self.in_frames
    }

    pub fn out_frames(&self) -> u64 {
        self.out_frames
    }

    /// Reset phase and history. Call when the input stream restarts (seek / track change).
    pub fn reset(&mut self, in_rate: u32, out_rate: u32) {
        self.in_rate = in_rate.max(1);
        self.out_rate = out_rate.max(1);
        self.step = bounded_step(self.in_rate, self.out_rate);
        self.next_time = 0.0;
        self.hist.clear();
        self.base = 0;
        self.in_frames = 0;
        self.out_frames = 0;
    }

    /// Number of input frames the resampler needs buffered before it can emit the next output
    /// frame. Exposed for tests.
    pub fn pending_input_frames(&self) -> usize {
        self.hist.len()
    }

    #[inline]
    fn frame_at(&self, idx: i64) -> Frame {
        let clamped = idx.clamp(self.base, self.base + self.hist.len() as i64 - 1);
        self.hist[(clamped - self.base) as usize]
    }

    /// Feed interleaved stereo input (`l, r, l, r, ...`). Appends produced frames to `out`.
    /// Non-finite input samples are zeroed.
    pub fn process_interleaved(&mut self, input: &[f32], out: &mut Vec<Frame>) {
        self.process_interleaved_bounded(input, out, usize::MAX);
    }

    /// Like process_interleaved, but never grows the destination past max_len.
    /// False means the packet did not fit and its partial output must be discarded.
    pub fn process_interleaved_bounded(&mut self, input: &[f32], out: &mut Vec<Frame>, max_len: usize) -> bool {
        out.len() <= max_len && input.as_chunks::<2>().0.iter().all(|lr| {
            self.push_frame_bounded(Frame::new(lr[0], lr[1]), out, max_len)
        })
    }

    /// Feed a single input frame and emit any output frames that became available.
    #[inline]
    pub fn push_frame(&mut self, frame: Frame, out: &mut Vec<Frame>) {
        self.push_frame_bounded(frame, out, usize::MAX);
    }

    #[inline]
    fn push_frame_bounded(&mut self, frame: Frame, out: &mut Vec<Frame>, max_len: usize) -> bool {
        let frame = frame.lerp_sanitize();
        let frame = if self.bypass() {
            if out.len() == max_len {
                return false;
            }
            self.in_frames += 1;
            self.out_frames += 1;
            out.push(frame);
            return true;
        } else {
            frame
        };
        self.hist.push(frame);
        let last = self.base + self.hist.len() as i64 - 1;
        self.in_frames += 1;
        for _ in 0..MAX_OUTPUT_PER_FRAME {
            if (self.next_time.floor() as i64) + 2 > last {
                break;
            }
            if out.len() == max_len {
                return false;
            }
            let i = self.next_time.floor() as i64;
            let t = (self.next_time - i as f64) as f32;
            let p0 = self.frame_at(i - 1);
            let p1 = self.frame_at(i);
            let p2 = self.frame_at(i + 1);
            let p3 = self.frame_at(i + 2);
            let l = hermite(p0.l, p1.l, p2.l, p3.l, t);
            let r = hermite(p0.r, p1.r, p2.r, p3.r, t);
            out.push(Frame::new(
                if l.is_finite() { l } else { 0.0 },
                if r.is_finite() { r } else { 0.0 },
            ));
            self.out_frames += 1;
            self.next_time += self.step;
        }
        // Keep only the four most recent frames (the interpolation window needs i-1 .. i+2).
        while self.hist.len() > 4 {
            self.hist.remove(0);
            self.base += 1;
        }
        true
    }

    /// Drain tail output by repeating the final input frame. Call at end of stream.
    pub fn flush(&mut self, out: &mut Vec<Frame>) {
        if self.bypass() || self.hist.is_empty() {
            return;
        }
        let last = self.base + self.hist.len() as i64 - 1;
        let guard = 16usize;
        for _ in 0..guard {
            if (self.next_time.floor() as i64) + 2 > last {
                break;
            }
            self.push_padding_and_emit(out);
        }
    }

    fn push_padding_and_emit(&mut self, out: &mut Vec<Frame>) {
        let last = self.frame_at(self.base + self.hist.len() as i64 - 1);
        self.hist.push(last);
        while self.hist.len() > 4 {
            self.hist.remove(0);
            self.base += 1;
        }
        let last_idx = self.base + self.hist.len() as i64 - 1;
        for _ in 0..MAX_OUTPUT_PER_FRAME {
            if (self.next_time.floor() as i64) + 2 > last_idx {
                break;
            }
            let i = self.next_time.floor() as i64;
            let t = (self.next_time - i as f64) as f32;
            let p0 = self.frame_at(i - 1);
            let p1 = self.frame_at(i);
            let p2 = self.frame_at(i + 1);
            let p3 = self.frame_at(i + 2);
            let l = hermite(p0.l, p1.l, p2.l, p3.l, t);
            let r = hermite(p0.r, p1.r, p2.r, p3.r, t);
            out.push(Frame::new(l, r));
            self.out_frames += 1;
            self.next_time += self.step;
        }
    }
}

/// Convenience one-shot helper for tests and small buffers. Returns interleaved stereo.
pub fn resample_interleaved(input: &[f32], in_rate: u32, out_rate: u32) -> Vec<f32> {
    let mut rs = StereoResampler::new(in_rate, out_rate);
    let mut out = Vec::new(); // Never preallocate from unchecked caller-provided rates.
    rs.process_interleaved(input, &mut out);
    rs.flush(&mut out);
    let mut inter = Vec::with_capacity(out.len() * 2);
    for f in out {
        inter.push(f.l);
        inter.push(f.r);
    }
    inter
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    #[test]
    fn upsampling_is_bounded_per_frame_and_per_packet() {
        let mut resampler = StereoResampler::new(1, 48_000);
        let mut out = Vec::new();
        for reset in [false, true] {
            if reset { resampler.reset(1, u32::MAX); }
            for _ in 0..16 {
                let before = out.len();
                resampler.push_frame(Frame::new(0.0, 0.0), &mut out);
                assert!(out.len() - before <= MAX_OUTPUT_PER_FRAME);
            }
        }
        for (src, dst) in [(8_000, 192_000), (44_100, 44_100)] {
            resampler.reset(src, dst);
            out.clear();
            assert!(!resampler.process_interleaved_bounded(&[0.0; 128], &mut out, 8));
            assert_eq!(out.len(), 8);
        }
    }

    fn sine_interleaved(rate: u32, freq: f32, seconds: f32, amp: f32) -> Vec<f32> {
        let n = (rate as f32 * seconds) as usize;
        let mut v = Vec::with_capacity(n * 2);
        for i in 0..n {
            let s = amp * (TAU * freq * i as f32 / rate as f32).sin();
            v.push(s);
            v.push(s * 0.5);
        }
        v
    }

    /// RMS of a steady-state window after skipping the transient.
    fn rms(samples: &[f32], skip: usize) -> f32 {
        let tail = &samples[skip..];
        (tail.iter().map(|v| v * v).sum::<f32>() / tail.len().max(1) as f32).sqrt()
    }

    /// Zero-crossing frequency estimate on one channel of interleaved stereo.
    fn estimate_freq(interleaved: &[f32], rate: u32) -> f32 {
        let mono: Vec<f32> = interleaved.iter().step_by(2).copied().collect();
        let mut crossings = Vec::new();
        for i in 1..mono.len() {
            if mono[i - 1] < 0.0 && mono[i] >= 0.0 {
                let t = -mono[i - 1] / (mono[i] - mono[i - 1]);
                crossings.push(i as f64 - 1.0 + t as f64);
            }
        }
        if crossings.len() < 3 {
            return 0.0;
        }
        let span = crossings.last().unwrap() - crossings.first().unwrap();
        let cycles = (crossings.len() - 1) as f64;
        (cycles * rate as f64 / span) as f32
    }

    #[test]
    fn equal_rates_bypass_exactly() {
        let mut rs = StereoResampler::new(48_000, 48_000);
        assert!(rs.bypass());
        let input: Vec<f32> = (0..200).map(|i| i as f32 * 0.001).collect();
        let mut out = Vec::new();
        rs.process_interleaved(&input, &mut out);
        assert_eq!(out.len(), 100);
        for i in 0..100 {
            assert_eq!(out[i].l, input[i * 2]);
            assert_eq!(out[i].r, input[i * 2 + 1]);
        }
    }

    #[test]
    fn upsample_44k1_to_48k_preserves_frequency_and_amplitude() {
        let src = sine_interleaved(44_100, 440.0, 1.0, 0.8);
        let out = resample_interleaved(&src, 44_100, 48_000);
        // ~1 s at 48 kHz output.
        let frames = out.len() / 2;
        assert!(frames > 47_000 && frames < 49_000, "unexpected output length {frames}");
        let f = estimate_freq(&out, 48_000);
        assert!((f - 440.0).abs() < 3.0, "frequency drifted: {f}");
        // Left channel RMS of a 0.8 sine is 0.8/sqrt(2) ≈ 0.566.
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let r = rms(&left, 4_800);
        assert!((r - 0.566).abs() < 0.03, "amplitude drifted: rms {r}");
        // Right channel was scaled to half.
        let right: Vec<f32> = out.iter().skip(1).step_by(2).copied().collect();
        let rr = rms(&right, 4_800);
        assert!((rr - 0.283).abs() < 0.02, "right channel drifted: rms {rr}");
    }

    #[test]
    fn downsample_96k_to_48k_is_clean_in_band() {
        let src = sine_interleaved(96_000, 1_000.0, 0.5, 0.6);
        let out = resample_interleaved(&src, 96_000, 48_000);
        let frames = out.len() / 2;
        assert!(frames > 23_000 && frames < 25_000, "unexpected output length {frames}");
        let f = estimate_freq(&out, 48_000);
        assert!((f - 1_000.0).abs() < 6.0, "frequency drifted: {f}");
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        let r = rms(&left, 2_400);
        assert!((r - 0.6 / 2f32.sqrt()).abs() < 0.03, "amplitude drifted: rms {r}");
    }

    #[test]
    fn streaming_in_small_chunks_matches_one_shot() {
        let src = sine_interleaved(44_100, 880.0, 0.25, 0.5);
        let one_shot = resample_interleaved(&src, 44_100, 48_000);
        let mut rs = StereoResampler::new(44_100, 48_000);
        let mut chunked = Vec::new();
        for chunk in src.chunks(2 * 37) {
            let mut tmp = Vec::new();
            rs.process_interleaved(chunk, &mut tmp);
            chunked.extend(tmp);
        }
        rs.flush(&mut chunked);
        assert_eq!(one_shot.len(), chunked.len() * 2);
        for (i, f) in chunked.iter().enumerate() {
            assert!((f.l - one_shot[i * 2]).abs() < 1e-6);
            assert!((f.r - one_shot[i * 2 + 1]).abs() < 1e-6);
        }
    }

    #[test]
    fn reset_restarts_phase_and_history() {
        let mut rs = StereoResampler::new(96_000, 48_000);
        let mut out = Vec::new();
        rs.process_interleaved(&[0.5; 200], &mut out);
        assert!(rs.out_frames() > 0);
        rs.reset(44_100, 48_000);
        assert_eq!(rs.out_frames(), 0);
        assert_eq!(rs.in_frames(), 0);
        assert_eq!(rs.pending_input_frames(), 0);
        let mut out = Vec::new();
        for i in 0..1000 {
            rs.push_frame(Frame::new(i as f32 * 0.001, 0.0), &mut out);
        }
        assert!(!out.is_empty());
        assert!(rs.out_frames() > 1000);
    }

    #[test]
    fn non_finite_inputs_do_not_leak_into_output() {
        let mut rs = StereoResampler::new(44_100, 48_000);
        let mut out = Vec::new();
        for i in 0..2000 {
            let v = match i % 5 {
                0 => f32::NAN,
                1 => f32::INFINITY,
                2 => f32::NEG_INFINITY,
                _ => 0.25,
            };
            rs.push_frame(Frame::new(v, -v), &mut out);
        }
        assert!(!out.is_empty());
        assert!(out.iter().all(|f| f.l.is_finite() && f.r.is_finite()));
    }

    #[test]
    fn high_ratio_resample_produces_expected_counts() {
        // 8 kHz -> 192 kHz (24x) and back.
        let mut up = StereoResampler::new(8_000, 192_000);
        let mut mid = Vec::new();
        for i in 0..800 {
            up.push_frame(Frame::new((i as f32 / 800.0 * TAU).sin(), 0.0), &mut mid);
        }
        up.flush(&mut mid);
        assert!(mid.len() > 800 * 20, "upsampled frames: {}", mid.len());
        let mut down = StereoResampler::new(192_000, 8_000);
        let mut back = Vec::new();
        for f in &mid {
            down.push_frame(*f, &mut back);
        }
        assert!(back.len() > 700 && back.len() < 900, "downsampled frames: {}", back.len());
    }
}
