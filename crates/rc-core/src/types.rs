use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord, Default)]
#[serde(transparent)]
pub struct TrackId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord, Default)]
#[serde(transparent)]
pub struct PlaylistId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord, Default)]
#[serde(transparent)]
pub struct UserId(pub u64);

/// What kind of audio the client may legally obtain from the public API for this track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrackAccess {
    /// Full-length stream available without DRM.
    #[default]
    Full,
    /// Only a `snipped` preview transcoding is offered to this session (Go+ / region gating).
    PreviewOnly,
    /// All offered transcodings are DRM-encrypted (`cbc-encrypted-hls`, `ctr-encrypted-hls`, ...).
    DrmProtected,
    /// Track is blocked, removed, or not streamable.
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct User {
    pub id: UserId,
    pub username: String,
    pub full_name: Option<String>,
    pub city: Option<String>,
    pub avatar_url: Option<String>,
    pub permalink_url: Option<String>,
    pub followers_count: Option<u64>,
    pub track_count: Option<u64>,
}

pub fn upgrade_avatar_url(url: &str) -> String {
    // SoundCloud serves `-large.jpg`; the 500px variant is usually present.
    url.replacen("-large.", "-t500x500.", 1)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Track {
    pub id: TrackId,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<UserId>,
    pub artwork_url: Option<String>,
    pub avatar_url: Option<String>,
    pub duration_ms: u64,
    pub permalink_url: String,
    pub genre: Option<String>,
    pub description: Option<String>,
    pub playback_count: Option<u64>,
    pub likes_count: Option<u64>,
    pub created_at: Option<String>,
    pub streamable: bool,
    pub access: TrackAccess,
    pub waveform_url: Option<String>,
    pub comment_count: Option<u64>,
    pub reposts_count: Option<u64>,
    pub artist_avatar: Option<String>,
    pub artist_city: Option<String>,
    pub artist_followers: Option<u64>,
    pub artist_tracks_count: Option<u64>,
    pub label_name: Option<String>,
    pub explicit: bool,
}

impl Track {
    pub fn artwork_hd(&self) -> Option<String> {
        self.artwork_url.as_deref().map(upgrade_avatar_url)
    }
    pub fn duration_text(&self) -> String {
        format_duration(self.duration_ms)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Playlist {
    pub id: PlaylistId,
    pub title: String,
    pub artist: String,
    pub artwork_url: Option<String>,
    pub track_count: u32,
    pub duration_ms: u64,
    pub permalink_url: String,
    pub is_album: bool,
    pub created_at: Option<String>,
    /// Set by the library merge: `"own"`, `"liked"` or `"album"`.
    #[serde(default)]
    pub source: Option<String>,
    pub tracks: Vec<Track>,
}

/// A SoundCloud track comment (threaded timestamps are milliseconds from the track start).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Comment {
    pub id: u64,
    pub body: String,
    pub timestamp_ms: u64,
    pub created_at: Option<String>,
    pub username: String,
    pub avatar_url: Option<String>,
    /// SoundCloud user id of the comment author (`user.id` / top-level `user_id`).
    pub user_id: Option<u64>,
    /// True when the comment author is the track owner.
    pub is_track_author: bool,
    /// Parent comment id when the API provides one (`parent_id` / `reply_to.id`).
    pub parent_id: Option<u64>,
    /// True for replies, either explicit (`parent_id`) or inferred from a leading `@handle`.
    pub is_reply: bool,
    /// Username or `@handle` this comment replies to, when known.
    pub reply_to: Option<String>,
}

/// One page of track comments; `next_href` is the cursor URL for the next page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct CommentsPage {
    pub comments: Vec<Comment>,
    pub next_href: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

pub fn format_duration(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct HistoryEntry {
    pub track: Track,
    pub played_at_unix: u64,
    pub position_ms: u64,
}

/// One HLS media segment with its wall-clock offset from the start of the track.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HlsSegment {
    pub url: String,
    pub duration_ms: u64,
    pub start_ms: u64,
}

/// How the audio bytes for a track are delivered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamKind {
    /// fMP4/TS HLS playlist. `init` is the `EXT-X-MAP` initialisation segment, if present.
    Hls { init: Option<String>, segments: Vec<HlsSegment> },
    /// One progressive HTTP response (MP3).
    Progressive { url: String },
}

/// A fully resolved, playable stream for a track.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPlan {
    pub track: TrackId,
    pub kind: StreamKind,
    pub preset: String,
    pub mime: String,
    /// Full track duration in milliseconds (used for the progress bar).
    pub total_ms: u64,
}

impl StreamPlan {
    /// For seeking into HLS, playback restarts at the segment containing `target_ms` and the
    /// decoder discards the leading `target_ms - base_ms` of audio. Progressive streams restart
    /// at byte 0 and also discard the leading audio.
    ///
    /// Returns `(base_ms, skip_ms, segment_index)`.
    pub fn seek_point(&self, target_ms: u64) -> (u64, u64, usize) {
        match &self.kind {
            StreamKind::Progressive { .. } => {
                let target = target_ms.min(self.total_ms);
                (0, target, 0)
            }
            StreamKind::Hls { segments, .. } => {
                if segments.is_empty() {
                    return (0, 0, 0);
                }
                let target = target_ms.min(self.total_ms.saturating_sub(1));
                let idx = segments
                    .iter()
                    .rposition(|s| s.start_ms <= target)
                    .unwrap_or(0);
                let base = segments[idx].start_ms;
                (base, target.saturating_sub(base), idx)
            }
        }
    }

    pub fn segment_count(&self) -> usize {
        match &self.kind {
            StreamKind::Hls { segments, .. } => segments.len(),
            StreamKind::Progressive { .. } => 1,
        }
    }

    /// Estimated total encoded bytes to fetch from a given segment index onward (for progress UI).
    pub fn is_seekable(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_formatting() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(61_000), "1:01");
        assert_eq!(format_duration(3_723_000), "1:02:03");
    }

    #[test]
    fn artwork_upgrade_is_idempotent_for_large() {
        assert_eq!(
            upgrade_avatar_url("https://i1.sndcdn.com/artworks-1-large.jpg"),
            "https://i1.sndcdn.com/artworks-1-t500x500.jpg"
        );
        assert_eq!(
            upgrade_avatar_url("https://i1.sndcdn.com/artworks-1-t500x500.jpg"),
            "https://i1.sndcdn.com/artworks-1-t500x500.jpg"
        );
    }
}
