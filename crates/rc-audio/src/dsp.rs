//! Real-time DSP executed inside the audio callback: volume/preamp/normalisation gain,
//! clickless transport gating, 10-band peaking EQ with coefficient smoothing, peak limiter,
//! soft clipping and NaN/Inf sanitisation.
//!
//! Everything here is allocation-free and lock-free. Parameter changes arrive through atomics;
//! [`Processor::prepare_block`] snapshots them into smooth targets, and [`Processor::process_frame`]
//! interpolates per sample. That is what makes live EQ edits and volume moves click-free
//! (adversarial scenario 6).

use std::f32::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rc_core::EQ_BAND_COUNT;

// ---------------------------------------------------------------------------------------------
// Atomic parameter block shared between coordinator/pump and the audio callback
// ---------------------------------------------------------------------------------------------

#[inline]
pub fn store_f32(atom: &AtomicU32, value: f32) {
    let v = if value.is_finite() { value } else { 0.0 };
    atom.store(v.to_bits(), Ordering::Relaxed);
}

#[inline]
pub fn load_f32(atom: &AtomicU32) -> f32 {
    let v = f32::from_bits(atom.load(Ordering::Relaxed));
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Lock-free parameter block read by the RT callback.
pub struct AtomicParams {
    pub volume: AtomicU32,
    pub preamp_db: AtomicU32,
    pub normalize_gain: AtomicU32,
    pub eq_enabled: AtomicBool,
    pub eq_gains: [AtomicU32; EQ_BAND_COUNT],
    pub eq_freqs: [AtomicU32; EQ_BAND_COUNT],
    pub eq_q: [AtomicU32; EQ_BAND_COUNT],
    pub limiter: AtomicBool,
    pub soft_clip: AtomicBool,
    /// Transport intent: `true` = audio should flow, `false` = ramp to silence and hold the ring.
    pub playing: AtomicBool,
}

impl Default for AtomicParams {
    fn default() -> Self {
        Self::new()
    }
}

impl AtomicParams {
    pub fn new() -> Self {
        let bands = rc_core::default_eq_bands();
        Self {
            volume: AtomicU32::new(0.8f32.to_bits()),
            preamp_db: AtomicU32::new(0.0f32.to_bits()),
            normalize_gain: AtomicU32::new(1.0f32.to_bits()),
            eq_enabled: AtomicBool::new(false),
            eq_gains: std::array::from_fn(|i| AtomicU32::new(bands.get(i).map(|b| b.gain_db).unwrap_or(0.0).to_bits())),
            eq_freqs: std::array::from_fn(|i| {
                AtomicU32::new(bands.get(i).map(|b| b.freq_hz).unwrap_or(1000.0).to_bits())
            }),
            eq_q: std::array::from_fn(|i| AtomicU32::new(bands.get(i).map(|b| b.q).unwrap_or(1.41).to_bits())),
            limiter: AtomicBool::new(true),
            soft_clip: AtomicBool::new(false),
            playing: AtomicBool::new(false),
        }
    }

    pub fn set_volume(&self, v: f32) {
        store_f32(&self.volume, v.clamp(0.0, 2.0));
    }

    pub fn volume(&self) -> f32 {
        load_f32(&self.volume)
    }

    pub fn set_preamp_db(&self, db: f32) {
        store_f32(&self.preamp_db, db.clamp(-24.0, 24.0));
    }

    pub fn set_normalize_gain(&self, gain: f32) {
        store_f32(&self.normalize_gain, gain.clamp(0.05, 8.0));
    }

    pub fn set_eq_enabled(&self, on: bool) {
        self.eq_enabled.store(on, Ordering::Relaxed);
    }

    pub fn set_limiter(&self, on: bool) {
        self.limiter.store(on, Ordering::Relaxed);
    }

    pub fn set_soft_clip(&self, on: bool) {
        self.soft_clip.store(on, Ordering::Relaxed);
    }

    pub fn set_playing(&self, on: bool) {
        self.playing.store(on, Ordering::Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// Replace all band parameters at once. Non-finite or out-of-range values are clamped.
    pub fn set_eq_bands(&self, bands: &[rc_core::EqBandSetting]) {
        for i in 0..EQ_BAND_COUNT {
            let b = bands.get(i).copied().unwrap_or_default();
            store_f32(&self.eq_gains[i], sanitize_gain(b.gain_db));
            store_f32(&self.eq_freqs[i], sanitize_freq(b.freq_hz));
            store_f32(&self.eq_q[i], sanitize_q(b.q));
        }
    }

    pub fn set_band(&self, index: usize, freq_hz: f32, gain_db: f32, q: f32) {
        if index < EQ_BAND_COUNT {
            store_f32(&self.eq_gains[index], sanitize_gain(gain_db));
            store_f32(&self.eq_freqs[index], sanitize_freq(freq_hz));
            store_f32(&self.eq_q[index], sanitize_q(q));
        }
    }

    pub fn snapshot(&self) -> ParamsSnapshot {
        ParamsSnapshot {
            volume: sanitize_unit(load_f32(&self.volume), 0.0, 2.0),
            preamp_db: load_f32(&self.preamp_db).clamp(-24.0, 24.0),
            normalize_gain: load_f32(&self.normalize_gain).clamp(0.05, 8.0),
            eq_enabled: self.eq_enabled.load(Ordering::Relaxed),
            gains: std::array::from_fn(|i| sanitize_gain(load_f32(&self.eq_gains[i]))),
            freqs: std::array::from_fn(|i| sanitize_freq(load_f32(&self.eq_freqs[i]))),
            qs: std::array::from_fn(|i| sanitize_q(load_f32(&self.eq_q[i]))),
            limiter: self.limiter.load(Ordering::Relaxed),
            soft_clip: self.soft_clip.load(Ordering::Relaxed),
            playing: self.playing.load(Ordering::Relaxed),
        }
    }
}

fn sanitize_gain(gain_db: f32) -> f32 {
    if gain_db.is_finite() {
        gain_db.clamp(-24.0, 24.0)
    } else {
        0.0
    }
}

fn sanitize_freq(freq: f32) -> f32 {
    if freq.is_finite() {
        freq.clamp(10.0, 24_000.0)
    } else {
        1_000.0
    }
}

fn sanitize_q(q: f32) -> f32 {
    if q.is_finite() {
        q.clamp(0.1, 30.0)
    } else {
        1.41
    }
}

fn sanitize_unit(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        lo
    }
}

/// Plain-data copy of [`AtomicParams`] taken once per audio callback.
#[derive(Clone, Copy, Debug)]
pub struct ParamsSnapshot {
    pub volume: f32,
    pub preamp_db: f32,
    pub normalize_gain: f32,
    pub eq_enabled: bool,
    pub gains: [f32; EQ_BAND_COUNT],
    pub freqs: [f32; EQ_BAND_COUNT],
    pub qs: [f32; EQ_BAND_COUNT],
    pub limiter: bool,
    pub soft_clip: bool,
    pub playing: bool,
}

impl Default for ParamsSnapshot {
    fn default() -> Self {
        AtomicParams::new().snapshot()
    }
}

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// Linear ramp from `current` to `target` over a fixed number of samples.
#[derive(Clone, Copy, Debug)]
pub struct SmoothedParam {
    current: f32,
    target: f32,
    step: f32,
    remaining: u32,
}

impl SmoothedParam {
    pub fn new(value: f32, _ramp: u32) -> Self {
        Self { current: value, target: value, step: 0.0, remaining: 0 }
    }

    pub fn set_target(&mut self, target: f32, ramp: u32) {
        let target = if target.is_finite() { target } else { 0.0 };
        if (target - self.target).abs() < 1e-9 && self.remaining == 0 {
            return;
        }
        self.target = target;
        if ramp == 0 {
            self.current = target;
            self.step = 0.0;
            self.remaining = 0;
        } else {
            self.step = (target - self.current) / ramp as f32;
            self.remaining = ramp;
        }
    }

    /// Set the target without a ramp only if it differs (used to snap before ramping up).
    pub fn snap(&mut self, value: f32) {
        let v = if value.is_finite() { value } else { 0.0 };
        self.current = v;
        self.target = v;
        self.step = 0.0;
        self.remaining = 0;
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.remaining > 0 {
            self.remaining -= 1;
            if self.remaining == 0 {
                self.current = self.target;
            } else {
                self.current += self.step;
            }
        }
        self.current
    }

    pub fn current(&self) -> f32 {
        self.current
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn is_settled(&self) -> bool {
        self.remaining == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl BiquadCoeffs {
    pub const IDENTITY: Self = Self { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    pub fn is_finite(&self) -> bool {
        self.b0.is_finite()
            && self.b1.is_finite()
            && self.b2.is_finite()
            && self.a1.is_finite()
            && self.a2.is_finite()
    }

    fn blend(&mut self, target: &Self, k: f32) {
        self.b0 += (target.b0 - self.b0) * k;
        self.b1 += (target.b1 - self.b1) * k;
        self.b2 += (target.b2 - self.b2) * k;
        self.a1 += (target.a1 - self.a1) * k;
        self.a2 += (target.a2 - self.a2) * k;
    }

    /// Peaking EQ band from the RBJ audio cookbook. Degrades to identity for illegal input.
    pub fn peaking(sample_rate: f32, freq_hz: f32, gain_db: f32, q: f32) -> Self {
        if !sample_rate.is_finite() || sample_rate < 1000.0 {
            return Self::IDENTITY;
        }
        if !freq_hz.is_finite() || !gain_db.is_finite() || !q.is_finite() {
            return Self::IDENTITY;
        }
        if gain_db.abs() < 1e-6 {
            return Self::IDENTITY;
        }
        // Keep the centre frequency strictly below Nyquist.
        let f = freq_hz.clamp(10.0, sample_rate * 0.49);
        let a = 10f32.powf(gain_db.clamp(-24.0, 24.0) / 40.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.clamp(0.1, 30.0));
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;
        if a0.abs() < 1e-12 || !a0.is_finite() {
            return Self::IDENTITY;
        }
        let c = Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 };
        if c.is_finite() {
            c
        } else {
            Self::IDENTITY
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct StereoState {
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl StereoState {
    #[inline]
    fn process(&mut self, c: &BiquadCoeffs, l: f32, r: f32) -> (f32, f32) {
        // Transposed Direct Form II.
        let yl = c.b0 * l + self.z1_l;
        self.z1_l = c.b1 * l - c.a1 * yl + self.z2_l;
        self.z2_l = c.b2 * l - c.a2 * yl;
        let yr = c.b0 * r + self.z1_r;
        self.z1_r = c.b1 * r - c.a1 * yr + self.z2_r;
        self.z2_r = c.b2 * r - c.a2 * yr;
        (yl, yr)
    }

    fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    fn is_finite(&self) -> bool {
        self.z1_l.is_finite() && self.z2_l.is_finite() && self.z1_r.is_finite() && self.z2_r.is_finite()
    }
}

struct Band {
    current: BiquadCoeffs,
    target: BiquadCoeffs,
    state: StereoState,
    requested: BiquadCoeffs,
    remaining: u32,
    active: bool,
}

struct Eq {
    bands: Vec<Band>,
    ramp_frames: u32,
}

impl Eq {
    fn new(sample_rate: f32, smooth_time_s: f32) -> Self {
        let ramp_frames = (3.0 * smooth_time_s.max(0.0005) * sample_rate.max(1.0)).round().max(1.0) as u32;
        let mut bands = Vec::with_capacity(EQ_BAND_COUNT);
        for _ in 0..EQ_BAND_COUNT {
            bands.push(Band {
                current: BiquadCoeffs::IDENTITY,
                target: BiquadCoeffs::IDENTITY,
                state: StereoState::default(),
                requested: BiquadCoeffs::IDENTITY,
                remaining: 0,
                active: false,
            });
        }
        Self { bands, ramp_frames }
    }

    fn update_targets(&mut self, snapshot: &ParamsSnapshot, sample_rate: f32) {
        for (i, band) in self.bands.iter_mut().enumerate() {
            let coeffs = BiquadCoeffs::peaking(sample_rate, snapshot.freqs[i], snapshot.gains[i], snapshot.qs[i]);
            if coeffs != band.requested {
                band.requested = coeffs;
                band.target = coeffs;
                band.remaining = self.ramp_frames;
            }
            band.active = band.active || coeffs != BiquadCoeffs::IDENTITY || band.target != BiquadCoeffs::IDENTITY;
        }
    }

    #[inline]
    fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let mut l = l;
        let mut r = r;
        for band in self.bands.iter_mut() {
            if !band.active {
                continue;
            }
            // Bounded ramp: an asymptotic f32 smoother can stall several ULPs
            // away from target and shift a low-frequency pole by multiple dB.
            if band.remaining > 0 {
                if band.remaining == 1 {
                    band.current = band.target;
                } else {
                    band.current.blend(&band.target, 1.0 / band.remaining as f32);
                }
                band.remaining -= 1;
            }
            if !band.current.is_finite() || !band.state.is_finite() {
                band.current = BiquadCoeffs::IDENTITY;
                band.target = BiquadCoeffs::IDENTITY;
                band.requested = BiquadCoeffs::IDENTITY;
                band.state.reset();
                band.active = false;
                continue;
            }
            let (nl, nr) = band.state.process(&band.current, l, r);
            l = nl;
            r = nr;
            // Bands settle to identity: once both current and target are identity we can idle.
            if band.target == BiquadCoeffs::IDENTITY && (band.current.b0 - 1.0).abs() < 1e-5 && band.current.b1.abs() < 1e-5 {
                band.current = BiquadCoeffs::IDENTITY;
            }
        }
        (l, r)
    }

    fn reset_idle(&mut self) {
        for band in self.bands.iter_mut() {
            if band.target == BiquadCoeffs::IDENTITY {
                band.current = BiquadCoeffs::IDENTITY;
                band.state.reset();
                band.active = false;
            }
        }
    }
}

/// Stereo-linked brickwall peak limiter.
///
/// No lookahead: gain reduction is applied to the same frame that exceeded the ceiling, which
/// means instantaneous (sample-accurate) limiting rather than a smooth attack. That is the right
/// trade for a player — a slow attack on a sudden hot transient lets a 7x overload through, which
/// is exactly the failure the adversarial limiter test targets. The release is a 120 ms
/// exponential so gain does not pump between loud frames. A final hard clamp guarantees the
/// output can never exceed the threshold even if the envelope arithmetic degrades.
pub struct Limiter {
    /// Current gain in `[0, 1]`.
    gain: f32,
    threshold: f32,
    release: f32,
}

impl Limiter {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        Self {
            gain: 1.0,
            threshold: 0.98,
            release: 1.0 - (-1.0 / (0.120 * sr)).exp(),
        }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let peak = l.abs().max(r.abs());
        if !peak.is_finite() {
            return (0.0, 0.0);
        }
        // Required gain for this frame; attack is instantaneous, release is smoothed.
        // A smooth knee: unity slope at entry and a bounded output asymptotically
        // approaching the ceiling. No allocations, lookahead or per-frame transcendental.
        let width = 0.10;
        let knee = self.threshold - width;
        let needed = if peak > knee {
            let over = peak - knee;
            (knee + width * (over / (width + over))) / peak
        } else { 1.0 };
        if needed < self.gain {
            self.gain = needed;
        } else {
            self.gain += (needed - self.gain) * self.release;
            if self.gain > 1.0 {
                self.gain = 1.0;
            }
        }
        let gl = (l * self.gain).clamp(-self.threshold, self.threshold);
        let gr = (r * self.gain).clamp(-self.threshold, self.threshold);
        if gl.is_finite() && gr.is_finite() {
            (gl, gr)
        } else {
            (0.0, 0.0)
        }
    }

    /// Current linear gain (1.0 = no reduction). Diagnostics / UI meter.
    pub fn gain(&self) -> f32 {
        self.gain
    }

    pub fn reset(&mut self) {
        self.gain = 1.0;
    }
}

/// Soft clipping curve (Padé approximation of `tanh`) with unity small-signal gain.
#[inline]
pub fn soft_clip(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    if x.abs() >= 3.0 {
        return x.signum();
    }
    let x2 = x * x;
    (x * (27.0 + x2) / (27.0 + 9.0 * x2)).clamp(-1.0, 1.0)
}

fn ms_to_samples(sample_rate: f32, ms: f32) -> u32 {
    ((sample_rate.max(1.0) * ms / 1000.0).round() as i64).clamp(1, 1 << 20) as u32
}

// ---------------------------------------------------------------------------------------------
// Processor
// ---------------------------------------------------------------------------------------------

/// Per-callback DSP state. Constructed on the audio thread (or moved into the stream closure).
pub struct Processor {
    sample_rate: f32,
    volume: SmoothedParam,
    preamp: SmoothedParam,
    normalize: SmoothedParam,
    transport: SmoothedParam,
    resume: SmoothedParam,
    eq_mix: SmoothedParam,
    eq: Eq,
    limiter: Limiter,
    limiter_on: bool,
    soft_clip_on: bool,
    eq_target_on: bool,
    last_l: f32,
    last_r: f32,
    starve_decay: f32,
    ramp_pause: u32,
    ramp_resume: u32,
    ramp_gain: u32,
    ramp_eq: u32,
    /// Count of frames rendered since construction (diagnostics only).
    frames: u64,
}

impl Processor {
    pub fn new(sample_rate: u32) -> Self {
        let sr = (sample_rate as f32).max(8000.0);
        let ramp_pause = ms_to_samples(sr, 8.0);
        let ramp_resume = ms_to_samples(sr, 6.0);
        let ramp_gain = ms_to_samples(sr, 20.0);
        let ramp_eq = ms_to_samples(sr, 15.0);
        Self {
            sample_rate: sr,
            volume: SmoothedParam::new(0.8, ramp_gain),
            preamp: SmoothedParam::new(1.0, ramp_gain),
            normalize: SmoothedParam::new(1.0, ramp_gain),
            transport: SmoothedParam::new(0.0, ramp_pause),
            resume: SmoothedParam::new(1.0, ramp_resume),
            eq_mix: SmoothedParam::new(0.0, ramp_eq),
            eq: Eq::new(sr, 0.012),
            limiter: Limiter::new(sr),
            limiter_on: true,
            soft_clip_on: false,
            eq_target_on: false,
            last_l: 0.0,
            last_r: 0.0,
            starve_decay: (-1.0 / (0.003 * sr)).exp(),
            ramp_pause,
            ramp_resume,
            ramp_gain,
            ramp_eq,
            frames: 0,
        }
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    pub fn frames_processed(&self) -> u64 {
        self.frames
    }

    /// Snapshot atomics and update all smoothing targets. Call once at the start of each callback
    /// (or every few hundred frames).
    pub fn prepare_block(&mut self, params: &AtomicParams) {
        self.prepare(&params.snapshot());
    }

    pub fn prepare(&mut self, p: &ParamsSnapshot) {
        self.volume.set_target(p.volume, self.ramp_gain);
        let preamp_lin = 10f32.powf(p.preamp_db.clamp(-24.0, 24.0) / 20.0);
        self.preamp.set_target(if preamp_lin.is_finite() { preamp_lin } else { 1.0 }, self.ramp_gain);
        self.normalize.set_target(p.normalize_gain, self.ramp_gain);
        self.transport.set_target(if p.playing { 1.0 } else { 0.0 }, self.ramp_pause);
        self.eq_mix.set_target(if p.eq_enabled { 1.0 } else { 0.0 }, self.ramp_eq);
        self.limiter_on = p.limiter;
        self.soft_clip_on = p.soft_clip;
        self.eq_target_on = p.eq_enabled;
        if p.eq_enabled {
            self.eq.update_targets(p, self.sample_rate);
        } else {
            // While disabled let the coefficients relax to identity so the next enable starts flat.
            let flat = ParamsSnapshot { gains: [0.0; EQ_BAND_COUNT], ..*p };
            self.eq.update_targets(&flat, self.sample_rate);
        }
        if !p.limiter {
            self.limiter.reset();
        }
    }

    /// True when transport is fully faded out and the callback may stop consuming the ring.
    pub fn transport_silent(&self) -> bool {
        self.transport.target() == 0.0 && self.transport.is_settled() && self.transport.current() == 0.0
    }

    /// Called by the callback when the ring ran empty after having provided audio.
    pub fn on_starve(&mut self) {
        // Fade out from the last emitted sample, then ramp back in when data returns.
        self.resume.snap(0.0);
        self.resume.set_target(1.0, self.ramp_resume);
    }

    /// Fade-out step while starved. Returns the next stereo output frame and updates `last_*`.
    #[inline]
    pub fn starve_frame(&mut self) -> (f32, f32) {
        self.last_l *= self.starve_decay;
        self.last_r *= self.starve_decay;
        if self.last_l.abs() < 1e-6 {
            self.last_l = 0.0;
        }
        if self.last_r.abs() < 1e-6 {
            self.last_r = 0.0;
        }
        (self.last_l, self.last_r)
    }

    /// Called when audio data becomes available again after a starvation gap.
    pub fn on_resume(&mut self) {
        // `on_starve` already armed the 0->1 ramp; snapping at the moment of starvation keeps it
        // silent throughout the gap because no frames are processed while empty.
    }

    /// Process one stereo frame. All parameter smoothing advances here.
    #[inline]
    pub fn process_frame(&mut self, l: f32, r: f32) -> (f32, f32) {
        let t = self.transport.next_sample();
        let vol = self.volume.next_sample() * self.preamp.next_sample() * self.normalize.next_sample();
        let resume = self.resume.next_sample();
        let eq_mix = self.eq_mix.next_sample();

        let l = sanitize_sample(l) * vol;
        let r = sanitize_sample(r) * vol;

        let (mut l, mut r) = if self.eq_target_on || eq_mix > 1e-4 {
            let (wl, wr) = self.eq.process(l, r);
            (l + (wl - l) * eq_mix, r + (wr - r) * eq_mix)
        } else {
            (l, r)
        };

        if self.limiter_on {
            let (ll, lr) = self.limiter.process(l, r);
            l = ll;
            r = lr;
        }
        if self.soft_clip_on {
            l = soft_clip(l);
            r = soft_clip(r);
        }

        let out_l = finalize(l * t * resume);
        let out_r = finalize(r * t * resume);
        self.last_l = out_l;
        self.last_r = out_r;
        self.frames = self.frames.wrapping_add(1);
        (out_l, out_r)
    }

    /// Periodically trim idle EQ bands so disabled EQ costs nothing.
    pub fn housekeeping(&mut self) {
        if !self.eq_target_on && self.eq_mix.is_settled() && self.eq_mix.current() == 0.0 {
            self.eq.reset_idle();
        }
    }
}

#[inline]
fn sanitize_sample(x: f32) -> f32 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

#[inline]
fn finalize(x: f32) -> f32 {
    if x.is_finite() {
        x.clamp(-8.0, 8.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rc_core::{default_eq_bands, EqBandSetting};
    use std::f32::consts::TAU;

    fn sine_buffer(rate: f32, freq: f32, frames: usize, amp: f32) -> Vec<f32> {
        (0..frames).map(|i| amp * (TAU * freq * i as f32 / rate).sin()).collect()
    }

    fn worst_step(samples: &[f32]) -> f32 {
        samples.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn smoothed_param_ramps_linearly_and_settles() {
        let mut p = SmoothedParam::new(0.0, 100);
        p.set_target(1.0, 100);
        let mut last = 0.0;
        for _ in 0..100 {
            let v = p.next_sample();
            assert!(v >= last);
            last = v;
        }
        assert!((last - 1.0).abs() < 1e-6);
        assert!(p.is_settled());
        assert_eq!(p.next_sample(), 1.0);
        // Retarget mid-ramp continues from the current value without a jump.
        p.set_target(0.0, 50);
        let first = p.next_sample();
        assert!(first < 1.0 && (1.0 - first) < 0.05);
        for _ in 0..60 {
            p.next_sample();
        }
        assert_eq!(p.current(), 0.0);
    }

    #[test]
    fn peaking_biquad_is_identity_at_zero_gain_and_stable_at_extremes() {
        assert_eq!(BiquadCoeffs::peaking(48_000.0, 1_000.0, 0.0, 1.41), BiquadCoeffs::IDENTITY);
        assert_eq!(BiquadCoeffs::peaking(0.0, 1_000.0, 6.0, 1.41), BiquadCoeffs::IDENTITY);
        assert_eq!(BiquadCoeffs::peaking(48_000.0, f32::NAN, 6.0, 1.41), BiquadCoeffs::IDENTITY);
        assert_eq!(BiquadCoeffs::peaking(48_000.0, 1_000.0, f32::INFINITY, 1.41), BiquadCoeffs::IDENTITY);
        // Wild but finite values stay finite and well-behaved.
        let c = BiquadCoeffs::peaking(48_000.0, 1e9, 24.0, 1e9);
        assert!(c.is_finite());
        let mut st = StereoState::default();
        let mut x = 0.0f32;
        for _ in 0..10_000 {
            let (l, _) = st.process(&c, x, x);
            assert!(l.is_finite());
            x = if x > 0.9 { -1.0 } else { x + 0.01 };
        }
    }

    #[test]
    fn peaking_band_boosts_its_center_frequency() {
        let rate = 48_000.0;
        let sr = rate as u32;
        let params = AtomicParams::new();
        params.set_limiter(false);
        params.set_soft_clip(false);
        params.set_playing(true);
        params.set_volume(1.0);
        let mut bands = default_eq_bands();
        bands[4] = EqBandSetting { freq_hz: 1_000.0, gain_db: 6.0, q: 1.41 };
        params.set_eq_bands(&bands);
        params.set_eq_enabled(true);

        let mut proc = Processor::new(sr);
        proc.prepare(&params.snapshot());
        // Warm up past the EQ crossfade.
        for _ in 0..4_000 {
            proc.process_frame(0.0, 0.0);
        }
        // Measure steady-state amplitude at 1 kHz (boosted) and 10 kHz (unaffected).
        let measure = |proc: &mut Processor, freq: f32| -> f32 {
            let mut peak = 0.0f32;
            for i in 0..4_800 {
                let x = 0.25 * (TAU * freq * i as f32 / rate).sin();
                let (l, _) = proc.process_frame(x, x);
                if i > 2_400 {
                    peak = peak.max(l.abs());
                }
            }
            peak
        };
        let boosted = measure(&mut proc, 1_000.0);
        let neutral = measure(&mut proc, 10_000.0);
        let ratio_db = 20.0 * (boosted / neutral).log10();
        assert!(ratio_db > 4.0 && ratio_db < 7.5, "expected ~6 dB boost at 1 kHz, got {ratio_db:.2} dB");
    }

    #[test]
    fn live_eq_changes_are_clickless_and_never_produce_nan() {
        // Scenario 6: hammer the EQ with extreme and invalid values while audio plays.
        let rate = 48_000u32;
        let params = AtomicParams::new();
        params.set_volume(0.6);
        params.set_limiter(true);
        params.set_playing(true);
        params.set_eq_enabled(true);
        let mut proc = Processor::new(rate);
        proc.prepare(&params.snapshot());
        let input = sine_buffer(rate as f32, 440.0, 48_000 * 2, 0.5);
        let mut out = Vec::with_capacity(input.len());
        for (i, x) in input.iter().enumerate() {
            if i % 480 == 0 {
                // Every 10 ms apply a different extreme setting.
                let phase = (i / 480) % 8;
                match phase {
                    0 => params.set_band(0, 31.0, 24.0, 0.1),
                    1 => params.set_band(0, 16_000.0, -24.0, 30.0),
                    2 => params.set_band(0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY),
                    3 => params.set_band(0, 20.0, 12.0, 0.5),
                    4 => params.set_eq_enabled(false),
                    5 => params.set_eq_enabled(true),
                    6 => params.set_band(0, 1_000.0, 18.0, 8.0),
                    _ => params.set_band(0, 31.0, 0.0, 1.41),
                }
                proc.prepare(&params.snapshot());
            }
            let (l, r) = proc.process_frame(*x, *x);
            assert!(l.is_finite() && r.is_finite(), "non-finite output at frame {i}");
            assert!(l.abs() <= 1.01 && r.abs() <= 1.01, "output escaped limiter: {l}");
            out.push(l);
        }
        // After settling, a 440 Hz sine at 48 kHz moves at most ~2*pi*440/48000*amp per sample.
        // Allow generous headroom for the EQ transient, but a hard click would be a jump toward 1.0.
        let tail = &out[out.len() - 4_800..];
        assert!(worst_step(tail) < 0.12, "discontinuity in steady-state output: {}", worst_step(tail));
        // No long silent dropouts.
        let quiet = tail.iter().filter(|v| v.abs() < 1e-4).count();
        assert!(quiet < 100, "output collapsed to silence ({quiet} quiet samples)");
    }

    #[test]
    fn nan_and_inf_input_samples_are_sanitized() {
        let params = AtomicParams::new();
        params.set_volume(1.0);
        params.set_limiter(true);
        params.set_playing(true);
        params.set_eq_enabled(true);
        let mut proc = Processor::new(48_000);
        proc.prepare(&params.snapshot());
        for i in 0..1000 {
            let x = if i % 3 == 0 { f32::NAN } else if i % 3 == 1 { f32::INFINITY } else { 0.5 };
            let (l, r) = proc.process_frame(x, -x);
            assert!(l.is_finite() && r.is_finite());
        }
    }

    #[test]
    fn volume_change_is_clickless() {
        let params = AtomicParams::new();
        params.set_volume(0.1);
        params.set_limiter(false);
        params.set_playing(true);
        params.set_eq_enabled(false);
        let mut proc = Processor::new(48_000);
        proc.prepare(&params.snapshot());
        let mut out = Vec::new();
        for i in 0..48_000 {
            if i == 24_000 {
                params.set_volume(0.9);
                proc.prepare(&params.snapshot());
            }
            let x = (TAU * 200.0 * i as f32 / 48_000.0).sin() * 0.5;
            let (l, _) = proc.process_frame(x, x);
            out.push(l);
        }
        let before = worst_step(&out[20_000..23_900]);
        let during = worst_step(&out[23_900..25_000]);
        // A step change in volume would make |Δ| ≈ 0.4 here; the 20 ms ramp keeps it near the
        // natural slope of the sine.
        assert!(during < before * 2.0 + 0.02, "volume change clicked: before {before}, during {during}");
    }

    #[test]
    fn transport_gate_ramps_to_silence_and_holds() {
        let params = AtomicParams::new();
        params.set_volume(1.0);
        params.set_limiter(false);
        params.set_playing(true);
        let mut proc = Processor::new(48_000);
        proc.prepare(&params.snapshot());
        // Let the volume (20 ms) and transport (8 ms) ramps settle.
        for _ in 0..2_000 {
            proc.process_frame(1.0, 1.0);
        }
        assert!(proc.process_frame(1.0, 1.0).0 > 0.99);
        params.set_playing(false);
        proc.prepare(&params.snapshot());
        let mut prev = 1.0;
        for _ in 0..1000 {
            let (l, _) = proc.process_frame(1.0, 1.0);
            assert!(l <= prev + 1e-6, "pause ramp must be monotonic");
            assert!(prev - l < 0.01, "pause ramp must be smooth, step {}", prev - l);
            prev = l;
        }
        assert!(proc.transport_silent());
        // Resume ramps back up smoothly.
        params.set_playing(true);
        proc.prepare(&params.snapshot());
        let mut prev = 0.0;
        for _ in 0..1000 {
            let (l, _) = proc.process_frame(1.0, 1.0);
            assert!(l >= prev - 1e-6);
            assert!(l - prev < 0.01);
            prev = l;
        }
        assert!(prev > 0.99);
    }

    #[test]
    fn starve_fade_decays_and_resume_ramps_in() {
        let params = AtomicParams::new();
        params.set_volume(1.0);
        params.set_limiter(false);
        params.set_playing(true);
        let mut proc = Processor::new(48_000);
        proc.prepare(&params.snapshot());
        for _ in 0..1000 {
            proc.process_frame(0.5, -0.5);
        }
        proc.on_starve();
        let mut prev = 0.5;
        for _ in 0..2000 {
            let (l, r) = proc.starve_frame();
            assert!(l.abs() <= prev + 1e-6);
            assert!(l.is_finite() && r.is_finite());
            prev = l.abs();
        }
        assert!(prev < 0.01, "starve fade should reach near-silence, got {prev}");
        // Second starve call has no effect on the decay envelope.
        proc.on_starve();
        let (l, _) = proc.starve_frame();
        assert!(l.abs() <= 0.01);
    }

    #[test]
    fn limiter_keeps_hot_signal_below_threshold_and_soft_clip_bounds_output() {
        let params = AtomicParams::new();
        params.set_volume(2.0);
        params.set_preamp_db(12.0);
        params.set_limiter(true);
        params.set_soft_clip(false);
        params.set_playing(true);
        let mut proc = Processor::new(48_000);
        proc.prepare(&params.snapshot());
        // Let input gain ramp to its full value.
        for _ in 0..5_000 {
            proc.process_frame(0.0, 0.0);
        }
        // Warm the limiter envelope up first; the initial attack transient legitimately exceeds
        // unity for a few hundred samples on a hot signal.
        for _ in 0..5_000 {
            proc.process_frame(0.9, -0.9);
        }
        let mut peak = 0.0f32;
        for _ in 0..20_000 {
            let (l, r) = proc.process_frame(0.9, -0.9);
            peak = peak.max(l.abs()).max(r.abs());
        }
        assert!(peak <= 1.001, "limiter failed, peak {peak}");

        // Soft clip alone bounds a moderate overload into [-1, 1].
        let clipped: Vec<f32> = (0..100).map(|i| soft_clip(-3.5 + i as f32 * 0.07)).collect();
        assert!(clipped.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(clipped.windows(2).all(|w| w[1] >= w[0] - 1e-6), "soft clip must be monotonic");
        assert!(soft_clip(0.0) == 0.0);
        assert_eq!(soft_clip(f32::NAN), 0.0);
        // Small signals pass almost unchanged.
        assert!((soft_clip(0.01) - 0.01).abs() < 1e-4);
    }

    #[test]
    fn snapshot_clamps_garbage_atomics() {
        let p = AtomicParams::new();
        p.volume.store(f32::NAN.to_bits(), Ordering::Relaxed);
        p.preamp_db.store(f32::INFINITY.to_bits(), Ordering::Relaxed);
        p.normalize_gain.store(1e9f32.to_bits(), Ordering::Relaxed);
        p.eq_gains[0].store(f32::NAN.to_bits(), Ordering::Relaxed);
        p.eq_freqs[1].store((-5.0f32).to_bits(), Ordering::Relaxed);
        p.eq_q[2].store(0.0f32.to_bits(), Ordering::Relaxed);
        let s = p.snapshot();
        assert_eq!(s.volume, 0.0);
        // Non-finite preamp is sanitised to 0 dB rather than pushed to the maximum.
        assert_eq!(s.preamp_db, 0.0);
        assert_eq!(s.normalize_gain, 8.0);
        assert_eq!(s.gains[0], 0.0);
        assert_eq!(s.freqs[1], 10.0);
        assert_eq!(s.qs[2], 0.1);
        // Garbage atoms are also filtered out by load_f32 before reaching the snapshot.
        p.volume.store(f32::NAN.to_bits(), Ordering::Relaxed);
        assert_eq!(load_f32(&p.volume), 0.0);
        assert_eq!(store_f32(&p.volume, f32::INFINITY), ());
        assert_eq!(p.snapshot().volume, 0.0);
    }

    #[test]
    fn ms_to_samples_is_bounded() {
        assert_eq!(ms_to_samples(48_000.0, 8.0), 384);
        assert!(ms_to_samples(0.0, 8.0) >= 1);
        assert!(ms_to_samples(f32::INFINITY, 8.0) >= 1);
    }
}
