//! Playback queue: ordering, shuffle and repeat.
//!
//! Every entry carries a **stable monotonic id** assigned at insertion. That id is what the FSM
//! and the UI use to refer to a track ([`TrackId`]); queue indices shift on remove/reorder, ids
//! never do. Without this, deleting the track above the playing one would silently retarget the
//! FSM at a different track.

use std::sync::Arc;

use rc_core::TrackId;

use crate::source::StreamSource;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RepeatMode {
    /// Stop at the end of the queue.
    #[default]
    Off,
    /// Wrap back to the first track.
    All,
    /// Repeat the current track forever.
    One,
}

impl RepeatMode {
    pub fn as_str(self) -> &'static str {
        match self {
            RepeatMode::Off => "off",
            RepeatMode::All => "all",
            RepeatMode::One => "one",
        }
    }

    /// Cycle `off -> all -> one -> off`, the order the UI button walks through.
    pub fn next(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
}

/// One queue slot: a stable id plus the source it plays.
#[derive(Clone)]
struct Entry {
    id: u64,
    source: Arc<dyn StreamSource>,
}

/// Tiny xorshift64 generator. A full RNG dependency is not worth it: shuffle only needs a
/// reproducible permutation and the seed is controllable for tests.
#[derive(Clone, Debug)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

/// An ordered list of playable sources with a cursor.
pub struct Queue {
    entries: Vec<Entry>,
    current: Option<usize>,
    shuffle: bool,
    repeat: RepeatMode,
    /// Permutation of `0..entries.len()` walked when shuffle is on.
    order: Vec<usize>,
    rng: Rng,
    next_id: u64,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            current: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            order: Vec::new(),
            rng: Rng::new(0x5EED_1234_ABCD_9876),
            next_id: 1,
        }
    }

    /// Queue with a fixed shuffle seed, for deterministic tests.
    pub fn with_seed(seed: u64) -> Self {
        let mut q = Self::new();
        q.rng = Rng::new(seed);
        q
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Source at a queue position.
    pub fn get(&self, index: usize) -> Option<Arc<dyn StreamSource>> {
        self.entries.get(index).map(|e| e.source.clone())
    }

    /// Paths/labels of every entry, in queue order. Cheap clone for the UI snapshot.
    pub fn labels(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.source.label()).collect()
    }

    /// Catalog track ids in queue order; repeated tracks retain their separate positions.
    pub(crate) fn catalog_track_ids(&self) -> Vec<u64> {
        self.entries.iter().map(|e| e.source.catalog_track_id()).collect()
    }

    /// Stable ids of every entry, in queue order.
    pub fn entry_ids(&self) -> Vec<u64> {
        self.entries.iter().map(|e| e.id).collect()
    }

    /// Stable id at a queue position.
    pub fn entry_id(&self, index: usize) -> Option<u64> {
        self.entries.get(index).map(|e| e.id)
    }

    /// FSM-facing track id for a queue position.
    pub fn track_id_at(&self, index: usize) -> Option<TrackId> {
        self.entry_id(index).map(TrackId)
    }

    /// Reverse lookup: which queue position currently holds this stable id.
    pub fn index_of_track(&self, id: TrackId) -> Option<usize> {
        if id.0 == 0 {
            return None;
        }
        self.entries.iter().position(|e| e.id == id.0)
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current_track(&self) -> Option<TrackId> {
        self.current.and_then(|i| self.track_id_at(i))
    }

    pub fn current(&self) -> Option<Arc<dyn StreamSource>> {
        self.current.and_then(|i| self.get(i))
    }

    pub fn set_current(&mut self, index: Option<usize>) {
        let next = match index {
            Some(i) if i < self.entries.len() => Some(i),
            _ => None,
        };
        let changed = self.current != next;
        self.current = next;
        // Keep the shuffle permutation anchored on the selected track, so walking forward with
        // shuffle on visits every entry exactly once instead of skipping what is behind the cursor.
        // Rebuilding when the cursor did not move would reshuffle the tail after every track start.
        if self.shuffle && changed {
            self.rebuild_order();
        }
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    pub fn set_repeat(&mut self, mode: RepeatMode) {
        self.repeat = mode;
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        if on {
            self.rebuild_order();
        }
    }

    /// Append a source and return its stable id.
    pub fn push(&mut self, source: Arc<dyn StreamSource>) -> u64 {
        self.insert_at(self.entries.len(), source)
    }

    /// Insert after the current track, which is what "play next" does in the UI.
    ///
    /// With shuffle on, rebuild_order() re-randomises the whole tail, so the inserted entry has
    /// to be pinned directly behind the current track in the permutation — "play next" must mean
    /// next regardless of shuffle.
    pub fn insert_next(&mut self, source: Arc<dyn StreamSource>) -> u64 {
        let at = self.current.map(|i| i + 1).unwrap_or(0);
        let id = self.next_id;
        self.next_id += 1;
        self.entries.insert(at, Entry { id, source });
        if self.shuffle {
            self.rebuild_order();
            if let Some(pos) = self.order.iter().position(|&i| i == at) {
                self.order.remove(pos);
                let target = if self.current.is_some() { 1.min(self.order.len()) } else { 0 };
                self.order.insert(target, at);
            }
        }
        id
    }

    fn insert_at(&mut self, at: usize, source: Arc<dyn StreamSource>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.entries.insert(at, Entry { id, source });
        if self.shuffle {
            self.rebuild_order();
        }
        id
    }

    pub fn remove(&mut self, index: usize) -> Option<Arc<dyn StreamSource>> {
        if index >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(index).source;
        self.current = match self.current {
            Some(c) if c == index => {
                if self.entries.is_empty() {
                    None
                } else {
                    Some(c.min(self.entries.len() - 1))
                }
            }
            Some(c) if c > index => Some(c - 1),
            other => other,
        };
        if self.shuffle {
            self.rebuild_order();
        }
        Some(removed)
    }

    /// Move an entry (`from` -> `to`) keeping the cursor on the same *track*.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return false;
        }
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        self.current = match self.current {
            Some(c) if c == from => Some(to),
            Some(c) if from < c && to >= c => Some(c - 1),
            Some(c) if from > c && to <= c => Some(c + 1),
            other => other,
        };
        if self.shuffle {
            self.rebuild_order();
        }
        true
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current = None;
        self.order.clear();
    }

    /// Replace the whole queue with `sources` and select `start`.
    ///
    /// With shuffle on, the selected entry is anchored at the front of the shuffle order and
    /// the remaining entries follow in shuffled order. Returns `None` when the list is empty or
    /// `start` is out of range (the queue is still replaced, with no current entry).
    pub fn play_context(&mut self, sources: Vec<Arc<dyn StreamSource>>, start: usize) -> Option<usize> {
        self.entries.clear();
        self.order.clear();
        self.current = None;
        let n = sources.len();
        for source in sources {
            let id = self.next_id;
            self.next_id += 1;
            self.entries.push(Entry { id, source });
        }
        if n == 0 || start >= n {
            return None;
        }
        self.current = Some(start);
        if self.shuffle {
            self.rebuild_order();
        }
        Some(start)
    }

    fn rebuild_order(&mut self) {
        let n = self.entries.len();
        let mut order: Vec<usize> = (0..n).collect();
        // Fisher-Yates.
        for i in (1..n).rev() {
            let j = self.rng.below(i + 1);
            order.swap(i, j);
        }
        // Keep the playing track at the front so the whole permutation is still ahead of it.
        // Without this rotation, turning shuffle on mid-album would replay tracks that already
        // played and skip the tail.
        if let Some(pos) = self.current.and_then(|c| order.iter().position(|&i| i == c)) {
            order.rotate_left(pos);
        }
        self.order = order;
    }

    /// Position of `index` inside the shuffle order.
    fn order_position(&self, index: usize) -> Option<usize> {
        self.order.iter().position(|&i| i == index)
    }

    /// Next index to play without moving the cursor.
    ///
    /// With `auto`, `RepeatMode::One` returns the current index and `RepeatMode::Off` returns
    /// `None` at the end of the queue. User-initiated "next" always wraps.
    pub fn peek_next(&self, auto: bool) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        if auto && self.repeat == RepeatMode::One {
            return self.current.or(Some(0));
        }
        let len = self.entries.len();
        match self.current {
            None => Some(0),
            Some(c) => {
                if self.shuffle {
                    match self.order_position(c) {
                        Some(p) if p + 1 < self.order.len() => Some(self.order[p + 1]),
                        _ if auto && self.repeat == RepeatMode::Off => None,
                        _ => Some(self.order.first().copied().unwrap_or(0)),
                    }
                } else if c + 1 < len {
                    Some(c + 1)
                } else if auto && self.repeat == RepeatMode::Off {
                    None
                } else {
                    Some(0)
                }
            }
        }
    }

    /// Next index to play. `auto` = reached the end of a track, `false` = user pressed "next".
    ///
    /// With `auto`, `RepeatMode::One` returns the current index and `RepeatMode::Off` returns
    /// `None` at the end of the queue. User-initiated "next" always wraps.
    pub fn advance(&mut self, auto: bool) -> Option<usize> {
        let next = self.peek_next(auto);
        if let Some(i) = next {
            self.current = Some(i);
        }
        next
    }

    /// Previous index. Always wraps; there is no "stop at the beginning" mode.
    pub fn retreat(&mut self) -> Option<usize> {
        if self.entries.is_empty() {
            return None;
        }
        let len = self.entries.len();
        let prev = match self.current {
            None => Some(0),
            Some(c) => {
                if self.shuffle {
                    match self.order_position(c) {
                        Some(0) => Some(self.order.last().copied().unwrap_or(0)),
                        Some(p) => Some(self.order[p - 1]),
                        None => Some(self.order.first().copied().unwrap_or(0)),
                    }
                } else if c == 0 {
                    Some(len - 1)
                } else {
                    Some(c - 1)
                }
            }
        };
        if let Some(i) = prev {
            self.current = Some(i);
        }
        prev
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::LocalFileSource;

    fn src(name: &str) -> Arc<dyn StreamSource> {
        Arc::new(LocalFileSource::new(format!("C:/tmp/{name}.wav")))
    }

    fn labels(q: &Queue) -> Vec<String> {
        q.labels()
    }

    #[test]
    fn push_keeps_insertion_order_and_ids_are_unique() {
        let mut q = Queue::new();
        let a = q.push(src("a"));
        let b = q.push(src("b"));
        assert_ne!(a, b);
        assert_eq!(q.len(), 2);
        assert_eq!(labels(&q), vec!["a.wav", "b.wav"]);
    }

    #[test]
    fn insert_next_places_item_after_current() {
        let mut q = Queue::new();
        q.push(src("a"));
        q.push(src("b"));
        q.set_current(Some(0));
        q.insert_next(src("c"));
        assert_eq!(labels(&q), vec!["a.wav", "c.wav", "b.wav"]);
    }

    #[test]
    fn insert_next_plays_immediately_after_current_with_shuffle_on() {
        let mut q = Queue::with_seed(0x5EED);
        for n in ["a", "b", "c", "d", "e"] {
            q.push(src(n));
        }
        q.set_shuffle(true);
        q.set_current(Some(2));
        let id = q.insert_next(src("x"));
        let inserted = q.index_of_track(TrackId(id)).expect("inserted entry exists");
        assert_eq!(inserted, 3, "inserted directly after current in storage");
        assert_eq!(q.peek_next(false), Some(inserted), "shuffle must respect play-next");
        assert_eq!(q.peek_next(true), Some(inserted), "auto-advance must pick play-next too");
        let start = q.current_index().unwrap();
        let mut seen = vec![start];
        for _ in 0..5 {
            seen.push(q.advance(false).unwrap());
        }
        assert_eq!(q.advance(false), Some(start), "cycle wraps back to the original anchor");
        seen.sort_unstable();
        let mut expected: Vec<usize> = (0..6).collect();
        expected.sort_unstable();
        assert_eq!(seen, expected, "shuffle still visits every entry exactly once");
    }

    #[test]
    fn remove_keeps_cursor_on_the_same_track() {
        let mut q = Queue::new();
        for n in ["a", "b", "c", "d"] {
            q.push(src(n));
        }
        q.set_current(Some(2)); // "c"
        let id_c = q.current_track().unwrap();
        q.remove(0); // drop "a", "c" slides to index 1
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current_track(), Some(id_c));
        assert_eq!(q.current().unwrap().label(), "c.wav");
        // Removing the current track clamps the cursor into range.
        q.remove(1);
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current().unwrap().label(), "d.wav");
    }

    #[test]
    fn track_ids_are_stable_across_reorder_and_removal() {
        let mut q = Queue::new();
        for n in ["a", "b", "c", "d"] {
            q.push(src(n));
        }
        let ids = q.entry_ids();
        // The id of "c" must resolve to a position holding "c" after every mutation.
        let id_c = ids[2];
        q.remove(0);
        let idx = q.index_of_track(TrackId(id_c)).unwrap();
        assert_eq!(q.get(idx).unwrap().label(), "c.wav");
        q.move_item(0, 2);
        let idx = q.index_of_track(TrackId(id_c)).unwrap();
        assert_eq!(q.get(idx).unwrap().label(), "c.wav");
        // Unknown and zero ids resolve to nothing.
        assert_eq!(q.index_of_track(TrackId(0)), None);
        assert_eq!(q.index_of_track(TrackId(9_999)), None);
    }

    #[test]
    fn move_item_follows_the_current_track() {
        let mut q = Queue::new();
        for n in ["a", "b", "c"] {
            q.push(src(n));
        }
        q.set_current(Some(0)); // "a"
        assert!(q.move_item(0, 2));
        assert_eq!(labels(&q), vec!["b.wav", "c.wav", "a.wav"]);
        assert_eq!(q.current_index(), Some(2));
        assert_eq!(q.current().unwrap().label(), "a.wav");
        assert!(!q.move_item(5, 0));
    }

    #[test]
    fn advance_stops_at_the_end_when_repeat_is_off() {
        let mut q = Queue::new();
        for n in ["a", "b"] {
            q.push(src(n));
        }
        q.set_current(Some(0));
        assert_eq!(q.advance(true), Some(1));
        assert_eq!(q.advance(true), None, "auto advance must stop at the end");
        // A user-pressed "next" wraps instead of stopping.
        q.set_current(Some(1));
        assert_eq!(q.advance(false), Some(0));
    }

    #[test]
    fn repeat_all_wraps_and_repeat_one_sticks() {
        let mut q = Queue::new();
        for n in ["a", "b"] {
            q.push(src(n));
        }
        q.set_repeat(RepeatMode::All);
        q.set_current(Some(1));
        assert_eq!(q.advance(true), Some(0));

        q.set_repeat(RepeatMode::One);
        assert_eq!(q.advance(true), Some(0), "repeat one replays the current track");
        assert_eq!(q.current_index(), Some(0));
    }

    #[test]
    fn shuffle_visits_every_track_exactly_once_before_wrapping() {
        let mut q = Queue::with_seed(7);
        for n in ["a", "b", "c", "d", "e"] {
            q.push(src(n));
        }
        q.set_shuffle(true);
        q.set_current(Some(0));
        let mut seen = vec![0usize];
        while let Some(i) = q.advance(true) {
            assert!(!seen.contains(&i), "shuffle repeated index {i} before the end");
            seen.push(i);
        }
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn retreat_wraps_backwards() {
        let mut q = Queue::new();
        for n in ["a", "b", "c"] {
            q.push(src(n));
        }
        q.set_current(Some(0));
        assert_eq!(q.retreat(), Some(2));
        assert_eq!(q.retreat(), Some(1));
    }

    #[test]
    fn repeat_mode_cycles() {
        assert_eq!(RepeatMode::Off.next(), RepeatMode::All);
        assert_eq!(RepeatMode::All.next(), RepeatMode::One);
        assert_eq!(RepeatMode::One.next(), RepeatMode::Off);
    }

    #[test]
    fn play_context_replaces_queue_and_starts_at_selected_index() {
        let mut q = Queue::new();
        q.push(src("old"));
        q.set_current(Some(0));
        let picked = q.play_context(vec![src("a"), src("b"), src("c")], 1).unwrap();
        assert_eq!(picked, 1);
        assert_eq!(labels(&q), vec!["a.wav", "b.wav", "c.wav"]);
        assert_eq!(q.current_index(), Some(1));
        assert_eq!(q.current().unwrap().label(), "b.wav");
        assert_eq!(q.peek_next(true), Some(2));
        // Out-of-range start still replaces the queue but has no current entry.
        assert_eq!(q.play_context(vec![src("x")], 4), None);
        assert_eq!(labels(&q), vec!["x.wav"]);
        assert_eq!(q.current_index(), None);
    }

    #[test]
    fn play_context_with_shuffle_keeps_selected_first_then_visits_everything() {
        let mut q = Queue::with_seed(11);
        q.set_shuffle(true);
        let sources = (0..6).map(|i| src(&format!("t{i}"))).collect();
        assert_eq!(q.play_context(sources, 3), Some(3));
        assert_eq!(q.current_index(), Some(3), "selected track plays first");
        let mut seen = vec![3usize];
        while let Some(next) = q.advance(true) {
            assert!(!seen.contains(&next), "shuffle repeated index {next} before the end");
            seen.push(next);
        }
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1, 2, 3, 4, 5]);
        // Re-selecting the same index must not reshuffle the remaining order.
        let mut q2 = Queue::with_seed(5);
        q2.set_shuffle(true);
        let sources = (0..5).map(|i| src(&format!("s{i}"))).collect();
        q2.play_context(sources, 0);
        let order: Vec<usize> = std::iter::from_fn(|| q2.advance(false)).take(4).collect();
        let mut q3 = Queue::with_seed(5);
        q3.set_shuffle(true);
        let sources = (0..5).map(|i| src(&format!("s{i}"))).collect();
        q3.play_context(sources, 0);
        q3.set_current(Some(0));
        let order2: Vec<usize> = std::iter::from_fn(|| q3.advance(false)).take(4).collect();
        assert_eq!(order, order2);
    }

    #[test]
    fn peek_next_matches_advance_without_moving_cursor() {
        let mut q = Queue::new();
        for n in ["a", "b", "c"] {
            q.push(src(n));
        }
        q.set_current(Some(1));
        assert_eq!(q.peek_next(true), Some(2));
        assert_eq!(q.current_index(), Some(1), "peek must not move the cursor");
        assert_eq!(q.advance(true), Some(2));
        assert_eq!(q.peek_next(true), None);
        q.set_repeat(RepeatMode::All);
        assert_eq!(q.peek_next(true), Some(0));
    }
}
