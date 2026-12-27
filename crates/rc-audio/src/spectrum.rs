//! GPU-upload-friendly spectrum analyser for the visualiser.
//!
//! The audio callback writes mono samples into an [`AudioTap`](crate::ring::AudioTap); the UI
//! thread drains them, feeds them here, and renders the resulting log-spaced band levels as
//! egui shapes (the triangles are drawn by egui's GPU renderer — no CPU pixel work).
//!
//! The analyser is deliberately allocation-free after construction: a preallocated Hann window,
//! a preallocated complex scratch buffer and a band table computed once.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// Maximum number of visualiser bands.
pub const MAX_BANDS: usize = 64;
/// Lowest displayed band centre in Hz.
pub const MIN_FREQ_HZ: f32 = 30.0;
/// Highest displayed band centre in Hz.
pub const MAX_FREQ_HZ: f32 = 18_000.0;

/// Log-spaced FFT-bin ranges for each band.
fn band_edges(fft_size: usize, sample_rate: u32, bands: usize) -> Vec<(usize, usize)> {
    let nyquist_bin = fft_size / 2;
    let max_bin = ((MAX_FREQ_HZ / (sample_rate.max(1) as f32 / 2.0)) * nyquist_bin as f32)
        .floor()
        .clamp(1.0, nyquist_bin as f32) as usize;
    let bin_hz = sample_rate.max(1) as f32 / fft_size as f32;
    let min_bin = ((MIN_FREQ_HZ / bin_hz).floor() as usize).clamp(1, max_bin.saturating_sub(1).max(1));
    let mut edges = Vec::with_capacity(bands);
    let log_lo = (min_bin as f32).ln();
    let log_hi = (max_bin.max(min_bin + 1) as f32).ln();
    for b in 0..bands {
        let lo = (log_lo + (log_hi - log_lo) * (b as f32 / bands as f32)).exp();
        let hi = (log_lo + (log_hi - log_lo) * ((b + 1) as f32 / bands as f32)).exp();
        let lo_i = (lo.floor() as usize).clamp(min_bin, max_bin.saturating_sub(1));
        let mut hi_i = (hi.ceil() as usize).clamp(lo_i + 1, nyquist_bin);
        if hi_i <= lo_i {
            hi_i = (lo_i + 1).min(nyquist_bin);
        }
        edges.push((lo_i, hi_i));
    }
    edges
}

/// Streaming FFT analyser producing smoothed, normalised band levels in `[0, 1]`.
pub struct SpectrumAnalyzer {
    fft_size: usize,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    pending: Vec<f32>,
    buf: Vec<Complex32>,
    edges: Vec<(usize, usize)>,
    levels: Vec<f32>,
    sample_rate: u32,
    /// Per-block decay applied to levels when no new FFT block has been computed.
    falloff: f32,
    /// Dynamic range mapped to 0..1 (dB below full scale).
    floor_db: f32,
    blocks: u64,
}

impl SpectrumAnalyzer {
    /// `fft_size` is rounded up to a power of two (512..=8192). `band_count` is clamped to
    /// `1..=MAX_BANDS`.
    pub fn new(fft_size: usize, band_count: usize, sample_rate: u32) -> Self {
        let fft_size = fft_size.max(64).next_power_of_two().min(16_384);
        let band_count = band_count.clamp(1, MAX_BANDS);
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(fft_size);
        let window: Vec<f32> = (0..fft_size)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (fft_size - 1) as f32).cos())
            .collect();
        let sample_rate = sample_rate.max(8_000);
        let edges = band_edges(fft_size, sample_rate, band_count);
        Self {
            fft_size,
            fft,
            window,
            pending: Vec::with_capacity(fft_size * 2),
            buf: vec![Complex32::new(0.0, 0.0); fft_size],
            edges,
            levels: vec![0.0; band_count],
            sample_rate,
            falloff: 0.86,
            floor_db: -66.0,
            blocks: 0,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn band_count(&self) -> usize {
        self.edges.len()
    }

    pub fn fft_size(&self) -> usize {
        self.fft_size
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Rebuild the band table after an output-device sample-rate change.
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        let sr = sample_rate.max(8_000);
        if sr == self.sample_rate {
            return;
        }
        self.sample_rate = sr;
        self.edges = band_edges(self.fft_size, sr, self.levels.len());
        self.pending.clear();
    }

    /// Current smoothed band levels (length = `band_count`), values in `[0, 1]`.
    pub fn levels(&self) -> &[f32] {
        &self.levels
    }

    /// Clear all state (e.g. when playback stops).
    pub fn reset(&mut self) {
        self.pending.clear();
        for v in &mut self.levels {
            *v = 0.0;
        }
    }

    /// Feed time-domain mono samples. Computes one FFT per full window of accumulated input;
    /// leftover samples carry over to the next call. Returns `true` if at least one block was
    /// processed.
    pub fn push(&mut self, samples: &[f32]) -> bool {
        let mut processed = false;
        self.pending.extend(samples.iter().map(|s| if s.is_finite() { *s } else { 0.0 }));
        // Allow 50% overlap for smoother visuals: step by fft_size/2.
        let hop = self.fft_size / 2;
        let mut offset = 0usize;
        while self.pending.len() - offset >= self.fft_size {
            self.process_window(offset);
            processed = true;
            offset += hop;
        }
        if offset > 0 {
            self.pending.drain(..offset);
        }
        if !processed {
            // Decay levels when no new FFT block is available this frame.
            self.decay();
        }
        processed
    }

    /// Decay the levels by one visualiser frame.
    pub fn decay(&mut self) {
        for l in &mut self.levels {
            *l *= self.falloff;
            if *l < 1e-4 {
                *l = 0.0;
            }
        }
    }

    fn process_window(&mut self, offset: usize) {
        let n = self.fft_size;
        for i in 0..n {
            // Hann coherent gain is 0.5; scaling a full-scale sine to 2.0 before log10 puts
            // 0 dBFS at the top of the visual range.
            self.buf[i] = Complex32::new(self.pending[offset + i] * self.window[i], 0.0);
        }
        self.fft.process(&mut self.buf);
        let scale = 4.0 / n as f32;
        let floor = self.floor_db;
        let range = -floor;
        let half = self.buf.len() / 2;
        for b in 0..self.levels.len() {
            let (lo, hi) = self.edges[b];
            let mut peak = 0.0f32;
            for bin in lo..hi.min(half) {
                let m = self.buf[bin].norm_sqr();
                if m > peak {
                    peak = m;
                }
            }
            let amp = peak.sqrt() * scale;
            let db = if amp > 1e-9 { 20.0 * amp.log10() } else { floor };
            let norm = ((db - floor) / range).clamp(0.0, 1.0);
            // Fast attack, slow release: levels pop up immediately and decay at `falloff`.
            let prev = self.levels[b];
            self.levels[b] = norm.max(prev * self.falloff);
        }
        self.blocks += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn sine(rate: u32, freq: f32, n: usize, amp: f32) -> Vec<f32> {
        (0..n).map(|i| amp * (TAU * freq * i as f32 / rate as f32).sin()).collect()
    }

    #[test]
    fn edges_cover_all_bands_within_limits() {
        for &sr in &[8_000u32, 44_100, 48_000, 96_000, 192_000] {
            let edges = band_edges(1024, sr, 32);
            assert_eq!(edges.len(), 32);
            let nyq = 512;
            for (i, &(lo, hi)) in edges.iter().enumerate() {
                assert!(lo >= 1, "band {i} lo={lo}");
                assert!(hi > lo, "band {i} empty range {lo}..{hi}");
                assert!(hi <= nyq, "band {i} hi={hi} above nyquist for sr={sr}");
            }
            assert!(edges.windows(2).all(|w| w[0].0 <= w[1].0 && w[0].1 <= w[1].1), "edges must be monotonic");
        }
    }

    #[test]
    fn constructor_clamps_fft_size_and_bands() {
        let a = SpectrumAnalyzer::new(500, 0, 48_000);
        assert_eq!(a.fft_size(), 512);
        assert_eq!(a.band_count(), 1);
        let b = SpectrumAnalyzer::new(1 << 30, 999, 48_000);
        assert_eq!(b.fft_size(), 16_384);
        assert_eq!(b.band_count(), MAX_BANDS);
    }

    #[test]
    fn sine_peaks_in_the_expected_band_and_others_stay_low() {
        let rate = 48_000u32;
        let mut a = SpectrumAnalyzer::new(2048, 32, rate);
        let block = sine(rate, 1_000.0, 4096, 0.8);
        a.push(&block);
        let levels: Vec<f32> = a.levels().to_vec();
        let (peak_band, peak) = levels
            .iter()
            .copied()
            .enumerate()
            .max_by(|x, y| x.1.partial_cmp(&y.1).unwrap())
            .unwrap();
        assert!(peak > 0.75, "1 kHz sine should produce a strong band, got {peak}");
        // Expected band for 1 kHz: bands are log spaced 30 Hz..18 kHz over 32 bands.
        let frac = (1000f32 / 30.0).ln() / (18000f32 / 30.0).ln();
        let expected = (frac * 32.0) as usize;
        assert!(
            peak_band.abs_diff(expected) <= 2,
            "peak band {peak_band} too far from expected {expected}"
        );
        // Bands far from the tone remain quiet.
        let low = levels[0..peak_band.saturating_sub(3)].iter().copied().fold(0.0f32, f32::max);
        let high = levels[(peak_band + 4).min(levels.len())..].iter().copied().fold(0.0f32, f32::max);
        assert!(low < 0.3, "low bands should be quiet, got {low}");
        assert!(high < peak * 0.5, "high bands should be quiet, got {high} vs {peak}");
    }

    #[test]
    fn silence_decays_to_zero() {
        let mut a = SpectrumAnalyzer::new(1024, 16, 48_000);
        a.push(&sine(48_000, 500.0, 2048, 0.9));
        assert!(a.levels().iter().any(|&v| v > 0.5));
        for _ in 0..80 {
            a.push(&[0.0; 256]);
        }
        assert!(a.levels().iter().all(|&v| v < 0.02), "levels did not decay: {:?}", a.levels());
    }

    #[test]
    fn nan_and_inf_inputs_never_produce_non_finite_levels() {
        let mut a = SpectrumAnalyzer::new(1024, 24, 48_000);
        let mut samples = vec![0.5f32; 1024];
        samples[10] = f32::NAN;
        samples[20] = f32::INFINITY;
        samples[30] = f32::NEG_INFINITY;
        for _ in 0..5 {
            a.push(&samples);
        }
        assert!(a.levels().iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)));
    }

    #[test]
    fn sample_rate_change_rebuilds_edges_and_keeps_levels_length() {
        let mut a = SpectrumAnalyzer::new(1024, 24, 48_000);
        a.push(&sine(48_000, 2_000.0, 2048, 0.8));
        a.set_sample_rate(96_000);
        assert_eq!(a.sample_rate(), 96_000);
        assert_eq!(a.band_count(), 24);
        assert_eq!(a.levels().len(), 24);
        a.push(&sine(96_000, 2_000.0, 2048, 0.8));
        assert!(a.levels().iter().any(|&v| v > 0.6));
    }

    #[test]
    fn reset_clears_state() {
        let mut a = SpectrumAnalyzer::new(1024, 16, 44_100);
        a.push(&sine(44_100, 1_000.0, 4096, 0.9));
        assert!(a.levels().iter().any(|&v| v > 0.3));
        a.reset();
        assert!(a.levels().iter().all(|&v| v == 0.0));
    }
}
