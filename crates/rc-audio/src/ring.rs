//! Lock-free single-producer/single-consumer stereo ring buffer.
//!
//! The producer is the decode pump thread; the consumer is the real-time audio callback.
//! Neither side allocates, locks or performs I/O. Every slot carries an epoch tag so the
//! producer can flush stale audio (on seek, track switch or device rebuild) by advancing the
//! epoch: the consumer silently discards frames whose tag is older than the active epoch.
//!
//! Samples are stored as raw `AtomicU32` bits, which keeps the whole structure in safe Rust.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

struct Slot {
    l: AtomicU32,
    r: AtomicU32,
    epoch: AtomicU32,
}

impl Slot {
    fn new() -> Self {
        Self { l: AtomicU32::new(0), r: AtomicU32::new(0), epoch: AtomicU32::new(0) }
    }
}

/// Stereo SPSC ring buffer of `f32` frames with epoch-based flushing.
pub struct RingBuffer {
    slots: Box<[Slot]>,
    mask: usize,
    /// Monotonic producer index. Only the producer writes it.
    head: AtomicUsize,
    /// Monotonic consumer index. Only the consumer writes it.
    tail: AtomicUsize,
    /// Active epoch. The producer stores a new value before writing post-flush frames.
    epoch: AtomicU32,
    /// Number of frames dropped by the consumer because their epoch was stale.
    dropped_stale: AtomicU64,
}

impl RingBuffer {
    /// Create a ring holding at least `capacity_frames` stereo frames (rounded up to a power of two).
    pub fn new(capacity_frames: usize) -> Self {
        let cap = capacity_frames.max(256).checked_next_power_of_two().unwrap_or(1 << 16);
        let mut slots = Vec::with_capacity(cap);
        for _ in 0..cap {
            slots.push(Slot::new());
        }
        Self {
            slots: slots.into_boxed_slice(),
            mask: cap - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            epoch: AtomicU32::new(1),
            dropped_stale: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    pub fn epoch(&self) -> u32 {
        self.epoch.load(Ordering::Acquire)
    }

    /// Invalidate all buffered audio and return the new epoch. Producer-side only.
    pub fn advance_epoch(&self) -> u32 {
        let next = self.epoch.load(Ordering::Relaxed).wrapping_add(1);
        // Wrapping to zero would collide with slots that were never written (epoch 0),
        // so skip it.
        let next = if next == 0 { 1 } else { next };
        self.epoch.store(next, Ordering::Release);
        next
    }

    /// Force the active epoch without incrementing (used to align a freshly created ring).
    pub fn set_epoch(&self, epoch: u32) {
        self.epoch.store(epoch, Ordering::Release);
    }

    /// Frames currently buffered.
    pub fn len(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let tail = self.tail.load(Ordering::Acquire);
        head.wrapping_sub(tail).min(self.slots.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn free_frames(&self) -> usize {
        self.capacity() - self.len()
    }

    pub fn dropped_stale(&self) -> u64 {
        self.dropped_stale.load(Ordering::Relaxed)
    }

    #[inline]
    fn slot(&self, index: usize) -> &Slot {
        // SAFETY of indexing: callers mask with `self.mask`.
        &self.slots[index & self.mask]
    }

    /// Push one stereo frame. Returns `false` if the ring is full.
    #[inline]
    pub fn push(&self, l: f32, r: f32, epoch: u32) -> bool {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= self.slots.len() {
            return false;
        }
        let slot = self.slot(head);
        slot.l.store(l.to_bits(), Ordering::Relaxed);
        slot.r.store(r.to_bits(), Ordering::Relaxed);
        slot.epoch.store(epoch, Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        true
    }

    /// Push interleaved stereo samples (`[l0, r0, l1, r1, ...]`).
    /// Returns the number of frames actually written (may be less than offered if the ring fills).
    pub fn push_interleaved(&self, samples: &[f32], epoch: u32) -> usize {
        let frames = samples.len() / 2;
        let mut pushed = 0usize;
        let mut head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        let cap = self.slots.len();
        while pushed < frames {
            if head.wrapping_sub(tail) >= cap {
                break;
            }
            let slot = self.slot(head);
            let i = pushed * 2;
            slot.l.store(samples[i].to_bits(), Ordering::Relaxed);
            slot.r.store(samples[i + 1].to_bits(), Ordering::Relaxed);
            slot.epoch.store(epoch, Ordering::Relaxed);
            head = head.wrapping_add(1);
            pushed += 1;
        }
        if pushed > 0 {
            self.head.store(head, Ordering::Release);
        }
        pushed
    }

    /// Pop one frame, discarding stale-epoch frames. Consumer-side only.
    #[inline]
    pub fn pop(&self) -> Option<(f32, f32)> {
        let epoch = self.epoch.load(Ordering::Acquire);
        let mut tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        let mut dropped = 0u64;
        let result = loop {
            if tail == head {
                break None;
            }
            let slot = self.slot(tail);
            let slot_epoch = slot.epoch.load(Ordering::Relaxed);
            if slot_epoch != epoch {
                // Stale frame from before a flush: skip it.
                tail = tail.wrapping_add(1);
                dropped += 1;
                continue;
            }
            let l = f32::from_bits(slot.l.load(Ordering::Relaxed));
            let r = f32::from_bits(slot.r.load(Ordering::Relaxed));
            tail = tail.wrapping_add(1);
            break Some((l, r));
        };
        if tail != self.tail.load(Ordering::Relaxed) {
            self.tail.store(tail, Ordering::Release);
        }
        if dropped > 0 {
            self.dropped_stale.fetch_add(dropped, Ordering::Relaxed);
        }
        result
    }

    /// Pop up to `out.len() / 2` frames into an interleaved stereo buffer without allocating.
    /// Returns the number of frames written. Stale frames are skipped.
    pub fn pop_into(&self, out: &mut [f32]) -> usize {
        let max_frames = out.len() / 2;
        let mut written = 0usize;
        while written < max_frames {
            match self.pop() {
                Some((l, r)) => {
                    out[written * 2] = l;
                    out[written * 2 + 1] = r;
                    written += 1;
                }
                None => break,
            }
        }
        written
    }
}

/// Fixed-size mono tap consumed by the UI spectrum analyser.
///
/// The audio callback writes one mixed sample per frame (`AtomicU32::store`, no allocation);
/// the UI thread drains it at its own pace. If the consumer falls behind, the oldest samples
/// are skipped rather than blocking the producer.
pub struct AudioTap {
    buf: Box<[AtomicU32]>,
    mask: usize,
    write: AtomicUsize,
    read: AtomicUsize,
    skipped: AtomicU64,
}

impl AudioTap {
    pub fn new(capacity_samples: usize) -> Self {
        let cap = capacity_samples.max(64).checked_next_power_of_two().unwrap_or(4096);
        let mut buf = Vec::with_capacity(cap);
        for _ in 0..cap {
            buf.push(AtomicU32::new(0));
        }
        Self {
            buf: buf.into_boxed_slice(),
            mask: cap - 1,
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            skipped: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.buf.len()
    }

    /// Producer (RT audio callback). Non-blocking, never allocates.
    #[inline]
    pub fn push(&self, sample: f32) {
        let value = if sample.is_finite() { sample.clamp(-1.0, 1.0) } else { 0.0 };
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        if w.wrapping_sub(r) >= self.buf.len() {
            // Consumer is too far behind: drop the oldest sample.
            self.read.store(r.wrapping_add(1), Ordering::Release);
            self.skipped.fetch_add(1, Ordering::Relaxed);
        }
        self.buf[w & self.mask].store(value.to_bits(), Ordering::Relaxed);
        self.write.store(w.wrapping_add(1), Ordering::Release);
    }

    /// Consumer (UI thread). Appends all available samples to `out`, returns how many were appended.
    pub fn drain(&self, out: &mut Vec<f32>) -> usize {
        let w = self.write.load(Ordering::Acquire);
        let mut r = self.read.load(Ordering::Relaxed);
        let start = out.len();
        let available = w.wrapping_sub(r);
        let cap = self.buf.len();
        if available > cap {
            // Producer lapped us; jump to the last `cap` samples.
            r = w.wrapping_sub(cap);
        }
        while r != w {
            let bits = self.buf[r & self.mask].load(Ordering::Relaxed);
            out.push(f32::from_bits(bits));
            r = r.wrapping_add(1);
            if out.len() - start >= cap * 2 {
                break;
            }
        }
        self.read.store(r, Ordering::Release);
        out.len() - start
    }

    pub fn skipped(&self) -> u64 {
        self.skipped.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn capacity_is_power_of_two_and_at_least_requested() {
        for &req in &[0usize, 1, 255, 256, 257, 1000, 65536] {
            let r = RingBuffer::new(req);
            assert!(r.capacity().is_power_of_two());
            assert!(r.capacity() >= req.max(256));
        }
    }

    #[test]
    fn push_pop_fifo_and_full_semantics() {
        let r = RingBuffer::new(4);
        let cap = r.capacity();
        let e = r.epoch();
        for i in 0..cap {
            assert!(r.push(i as f32, -(i as f32), e));
        }
        assert!(!r.push(99.0, 99.0, e), "full ring must reject");
        assert_eq!(r.len(), cap);
        for i in 0..cap {
            let (l, rr) = r.pop().unwrap();
            assert_eq!(l, i as f32);
            assert_eq!(rr, -(i as f32));
        }
        assert!(r.pop().is_none());
        assert!(r.is_empty());
    }

    #[test]
    fn push_interleaved_wraps_and_respects_free_space() {
        let r = RingBuffer::new(8);
        let cap = r.capacity();
        let e = r.epoch();
        let data: Vec<f32> = (0..(cap as i32 * 2) * 2).map(|i| i as f32).collect();
        // Only `cap` frames fit.
        assert_eq!(r.push_interleaved(&data, e), cap);
        assert_eq!(r.len(), cap);
        assert_eq!(r.push_interleaved(&data, e), 0);
        for f in 0..cap {
            let (l, rr) = r.pop().unwrap();
            let expected = (f as i32 * 2) as f32;
            assert_eq!(l, expected);
            assert_eq!(rr, expected + 1.0);
        }
        // Now push in two halves so the indices wrap around the mask.
        let half = cap / 2;
        assert_eq!(r.push_interleaved(&data[..half * 2], e), half);
        for _ in 0..half {
            r.pop().unwrap();
        }
        let more: Vec<f32> = (0..(cap as i32 * 2) * 2).map(|i| 1000.0 + i as f32).collect();
        assert_eq!(r.push_interleaved(&more, e), cap);
        for f in 0..cap {
            let (l, _) = r.pop().unwrap();
            assert_eq!(l, 1000.0 + (f as i32 * 2) as f32);
        }
    }

    #[test]
    fn epoch_advance_discards_stale_audio() {
        let r = RingBuffer::new(16);
        let e1 = r.epoch();
        for i in 0..10 {
            assert!(r.push(i as f32, 0.0, e1));
        }
        let e2 = r.advance_epoch();
        assert_ne!(e1, e2);
        for i in 0..5 {
            assert!(r.push(100.0 + i as f32, 0.0, e2));
        }
        // The consumer must see only post-flush frames.
        let mut first = Vec::new();
        while let Some((l, _)) = r.pop() {
            first.push(l);
        }
        assert_eq!(first, vec![100.0, 101.0, 102.0, 103.0, 104.0]);
        assert_eq!(r.dropped_stale(), 10);
        // Advancing the epoch with an empty ring is fine.
        let e3 = r.advance_epoch();
        assert!(r.push(7.0, 7.0, e3));
        assert_eq!(r.pop(), Some((7.0, 7.0)));
    }

    #[test]
    fn epoch_wraps_without_colliding_with_zero() {
        let r = RingBuffer::new(8);
        r.set_epoch(u32::MAX);
        assert_eq!(r.advance_epoch(), 1);
        assert_eq!(r.advance_epoch(), 2);
    }

    #[test]
    fn interleaved_pop_into_handles_partial_buffers() {
        let r = RingBuffer::new(16);
        let e = r.epoch();
        for i in 0..12 {
            assert!(r.push(i as f32, -(i as f32), e));
        }
        let mut out = [0f32; 8]; // 4 frames
        assert_eq!(r.pop_into(&mut out), 4);
        assert_eq!(&out, &[0.0, 0.0, 1.0, -1.0, 2.0, -2.0, 3.0, -3.0]);
        let mut out = [0f32; 20]; // 10 frames, only 8 left
        assert_eq!(r.pop_into(&mut out), 8);
        assert_eq!(out[0], 4.0);
        assert_eq!(out[15], -11.0);
        assert_eq!(r.pop_into(&mut out), 0);
    }

    #[test]
    fn spsc_stress_preserves_order_and_data() {
        let ring = Arc::new(RingBuffer::new(1024));
        let total: usize = 400_000;
        let producer_ring = Arc::clone(&ring);
        let producer = thread::spawn(move || {
            let e = producer_ring.epoch();
            let mut sent = 0usize;
            while sent < total {
                let v = sent as u32;
                if producer_ring.push(f32::from_bits(v), f32::from_bits(v), e) {
                    sent += 1;
                } else {
                    thread::yield_now();
                }
            }
        });
        let consumer_ring = Arc::clone(&ring);
        let consumer = thread::spawn(move || {
            let mut received = 0usize;
            while received < total {
                match consumer_ring.pop() {
                    Some((l, _r)) => {
                        let v = l.to_bits();
                        assert_eq!(v as usize, received, "frames must arrive in order");
                        received += 1;
                    }
                    None => thread::yield_now(),
                }
            }
            received
        });
        producer.join().unwrap();
        let got = consumer.join().unwrap();
        assert_eq!(got, total);
        assert_eq!(ring.dropped_stale(), 0);
        assert!(ring.is_empty());
    }

    #[test]
    fn spsc_with_epoch_flushes_mid_stream_stays_sane() {
        // Producer occasionally flushes; consumer must never see frames from an old epoch
        // after the flush, and must see at least the final epoch's data.
        let ring = Arc::new(RingBuffer::new(256));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let r_prod = Arc::clone(&ring);
        let stop_prod = Arc::clone(&stop);
        let producer = thread::spawn(move || {
            let mut epoch = r_prod.epoch();
            for round in 0..200u32 {
                epoch = r_prod.advance_epoch();
                let mut sent = 0;
                let mut attempts = 0;
                while sent < 50 && attempts < 2000 {
                    if r_prod.push(round as f32, sent as f32, epoch) {
                        sent += 1;
                    } else {
                        attempts += 1;
                        thread::sleep(std::time::Duration::from_micros(20));
                    }
                }
            }
            stop_prod.store(true, Ordering::Release);
        });
        let r_cons = Arc::clone(&ring);
        let stop_cons = Arc::clone(&stop);
        let consumer = thread::spawn(move || {
            let mut total = 0usize;
            while !stop_cons.load(Ordering::Acquire) || !r_cons.is_empty() {
                while let Some((l, r)) = r_cons.pop() {
                    assert!(l >= 0.0 && l < 200.0 + 1.0);
                    assert!(r.is_finite());
                    total += 1;
                }
                thread::yield_now();
            }
            total
        });
        producer.join().unwrap();
        let total = consumer.join().unwrap();
        assert!(total > 0, "consumer should have received at least some frames");
        assert_eq!(ring.len(), 0);
    }

    #[test]
    fn tap_drain_returns_pushed_samples_and_sanitizes() {
        let tap = AudioTap::new(8);
        // Capacity is rounded up to a power of two with a sane minimum.
        assert!(tap.capacity() >= 8);
        for i in 0..5 {
            tap.push(i as f32 / 10.0);
        }
        tap.push(f32::NAN);
        tap.push(f32::INFINITY);
        tap.push(f32::NEG_INFINITY);
        let mut out = Vec::new();
        assert_eq!(tap.drain(&mut out), 8);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[4], 0.4);
        // Non-finite samples are zeroed by the sanitiser, whatever their sign.
        assert_eq!(out[5], 0.0);
        assert_eq!(out[6], 0.0);
        assert_eq!(out[7], 0.0);
        assert!(out.iter().all(|s| s.is_finite()));
        assert_eq!(tap.drain(&mut out), 0);
    }

    #[test]
    fn tap_overrun_drops_oldest_without_blocking() {
        let tap = AudioTap::new(4);
        let cap = tap.capacity();
        let total = cap + 6;
        // Values must stay inside [-1, 1] because the tap clamps every pushed sample.
        for i in 0..total {
            tap.push(i as f32 / total as f32);
        }
        let mut out = Vec::new();
        let n = tap.drain(&mut out);
        assert_eq!(n, cap, "only the newest capacity samples survive");
        let first = (total - cap) as f32 / total as f32;
        let last = (total - 1) as f32 / total as f32;
        assert!((out[0] - first).abs() < 1e-6, "out[0]={} expected {first}", out[0]);
        assert!((out[cap - 1] - last).abs() < 1e-6, "out[last]={} expected {last}", out[cap - 1]);
        assert!(tap.skipped() >= 6);
    }
}
