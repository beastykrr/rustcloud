//! SoundCloud API v2 client for RustCloud.
//!
//! # What is guaranteed and what is an assumption
//!
//! Guaranteed by the code in this crate (covered by unit tests):
//! - HLS `EXT-X-MAP`/`EXTINF` playlist parsing, relative URL resolution and segment timing;
//! - `client_id` extraction from SoundCloud's public JavaScript bundles (pure string scan);
//! - DRM / Go+ preview / unavailable classification from transcoding metadata;
//! - single-flight `client_id` refresh and retry on 401/403.
//!
//! Unofficial SoundCloud API assumptions (observed live in Dec 2026, may change upstream):
//! - `api-v2.soundcloud.com/search/tracks`, `/tracks/{id}`, `/resolve`, `/users/...`, `/me/feed`;
//! - the public `client_id` lives in a bundle under `https://a-v2.sndcdn.com/assets/*.js` as
//!   `client_id:"<32 alphanumerics>"`;
//! - `media.transcodings[].url` + `?client_id=...&track_authorization=...` returns `{"url": ...}`;
//! - HLS media playlists carry `EXT-X-MAP` (init.mp4) followed by `dataNNN.m4s` segments;
//! - `snipped: true` marks a 30-second preview; `format.protocol == "*-encrypted-hls"` marks DRM.

mod home;
mod policy;
pub use policy::validate_api_v2_url;
use policy::{media_reference, parse_media_url, small_cdn_url};
use zeroize::Zeroizing;
pub use home::{HomeFeed, HomeMix, HomeShelf};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::{Mutex, RwLock};
use serde::de::DeserializeOwned;
use serde_json::Value;
use thiserror::Error;

use rc_core::{
    Comment, CommentsPage, HlsSegment, Page, Playlist, PlaylistId, StreamKind, StreamPlan, Track, TrackAccess, TrackId,
    User, UserId,
};

pub const API_BASE: &str = "https://api-v2.soundcloud.com";
/// Hard limits for `next_href` pagination (40 pages / 5000 items).
pub const MAX_PAGES: usize = 40;
pub const MAX_ITEMS: usize = 5000;
/// Politeness pause between consecutive pages, as required by the SoundCloud API.
pub const PAGE_DELAY: Duration = Duration::from_millis(120);
/// Playlist hydration batches `GET /tracks?ids=` in chunks of this size.
pub const HYDRATE_BATCH: usize = 50;
/// Number of bars produced by `track_waveform`.
pub const WAVEFORM_BARS: usize = 120;
pub const MAX_META_BODY: u64 = 4 * 1024 * 1024;
pub const MAX_CDN_SMALL_BODY: u64 = 8 * 1024 * 1024;
pub const MAX_MEDIA_BODY: u64 = 64 * 1024 * 1024;
const HOME: &str = "https://soundcloud.com/";
const ASSET_PREFIX: &str = "https://a-v2.sndcdn.com/assets/";
/// Last-resort public client id observed in the wild; discovery is attempted first.
const FALLBACK_CLIENT_ID: &str = "wWpjnJprPZHR7iMxKjkXiVEcOEGPrC6t";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const CLIENT_ID_FILE: &str = "client_id.txt";

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum NetError {
    #[error("authentication required (OAuth token missing)")]
    Auth,
    #[error("OAuth token rejected by SoundCloud (HTTP 401)")]
    TokenRejected,
    #[error("SoundCloud API refused the request: {0}")]
    Api(String),
    #[error("rate limited by SoundCloud")]
    RateLimited,
    #[error("not found")]
    NotFound,
    #[error("DRM-protected stream")]
    DrmProtected,
    #[error("only a Go+ preview is offered")]
    PreviewOnly,
    #[error("track is not streamable")]
    Unavailable,
    #[error("network error: {0}")]
    Network(String),
    #[error("parse error: {0}")]
    Parse(String),
}

impl NetError {
    pub fn is_auth(&self) -> bool {
        matches!(self, NetError::Auth | NetError::TokenRejected)
    }
    pub fn is_retryable(&self) -> bool {
        matches!(self, NetError::RateLimited | NetError::Network(_))
    }
}

impl From<ureq::Error> for NetError {
    fn from(e: ureq::Error) -> Self {
        match e {
            ureq::Error::StatusCode(code) => match code {
                401 | 403 => NetError::Auth,
                404 => NetError::NotFound,
                429 => NetError::RateLimited,
                other => NetError::Network(format!("HTTP {other}")),
            },
            other => NetError::Network(other.to_string()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pure parsers / extractors
// ---------------------------------------------------------------------------------------------

/// Extract the first `client_id: "<32 alnum>"` / `client_id=<32 alnum>` literal from JS source.
pub fn extract_client_id_from_js(js: &str) -> Option<String> {
    let bytes = js.as_bytes();
    const NEEDLE: &[u8] = b"client_id";
    let mut search_from = 0usize;
    while let Some(rel) = find_subslice(&bytes[search_from..], NEEDLE) {
        let mut i = search_from + rel + NEEDLE.len();
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i < bytes.len() && (bytes[i] == b':' || bytes[i] == b'=') {
            i += 1;
            while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                i += 1;
            }
            if i + 32 <= bytes.len() {
                let candidate = &bytes[i..i + 32];
                if candidate.iter().all(|b| b.is_ascii_alphanumeric()) {
                    // Require the next byte not to be alphanumeric so we matched the whole token.
                    if i + 32 == bytes.len() || !bytes[i + 32].is_ascii_alphanumeric() {
                        return std::str::from_utf8(candidate).ok().map(|s| s.to_string());
                    }
                }
            }
        }
        search_from = search_from + rel + NEEDLE.len();
    }
    None
}

/// Extract `https://a-v2.sndcdn.com/assets/*.js` script URLs from the SoundCloud HTML shell.
pub fn extract_script_urls(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = html[from..].find(ASSET_PREFIX) {
        let start = from + rel;
        let rest = &html[start..];
        if let Some(len) = rest.find(".js") {
            let end = start + len + 3;
            let url = &html[start..end];
            if url.len() <= 160 && !url.contains('"') && !url.contains('\'') && !url.contains(char::is_whitespace) {
                let s = url.to_string();
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            from = end;
        } else {
            break;
        }
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A parsed HLS media playlist.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ParsedPlaylist {
    pub init: Option<String>,
    pub segments: Vec<HlsSegment>,
    pub total_ms: u64,
    /// `EXT-X-KEY` with a method other than NONE was present.
    pub encrypted: bool,
}

fn parse_extinf_duration(line: &str) -> Option<f64> {
    let rest = line.strip_prefix("#EXTINF:")?;
    let dur = rest.split(',').next()?.trim();
    dur.parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0)
}

fn api_url(raw: &str) -> Result<&str, NetError> {
    validate_api_v2_url(raw).then_some(raw).ok_or_else(|| NetError::Parse("invalid API origin".into()))
}

fn next_href(v: &Value) -> Option<String> {
    v["next_href"].as_str().filter(|url| validate_api_v2_url(url)).map(str::to_owned)
}

/// Parse an HLS media playlist (the format SoundCloud serves for `aac_*` renditions).
pub fn parse_m3u8(base_url: &str, text: &str) -> Result<ParsedPlaylist, NetError> {
    let origin = parse_media_url(base_url)?;
    let mut out = ParsedPlaylist::default();
    let mut pending_duration_ms: Option<u64> = None;
    let mut cursor_ms = 0u64;
    let mut saw_header = false;
    for raw_line in text.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXTM3U") {
            saw_header = true;
            continue;
        }
        if line.starts_with("#EXT-X-MAP:") {
            if let Some(uri) = attribute_uri(line) {
                out.init = Some(media_reference(&origin, &uri, &origin)?.into());
            }
            continue;
        }
        if line.starts_with("#EXT-X-KEY:") {
            let method = attribute_value(line, "METHOD").unwrap_or_default();
            if !method.eq_ignore_ascii_case("NONE") && !method.is_empty() {
                out.encrypted = true;
            }
            continue;
        }
        if line.starts_with("#EXT-X-STREAM-INF") {
            return Err(NetError::Parse("master playlists are not supported".into()));
        }
        if line.starts_with("#EXTINF:") {
            let dur = parse_extinf_duration(line).ok_or_else(|| NetError::Parse(format!("bad EXTINF: {line}")))?;
            pending_duration_ms = Some((dur.min(86_400.0) * 1000.0).round() as u64);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let dur = pending_duration_ms.take().unwrap_or(0);
        let url = media_reference(&origin, line, &origin)?.into();
        out.segments.push(HlsSegment { url, duration_ms: dur, start_ms: cursor_ms });
        cursor_ms = cursor_ms.saturating_add(dur);
    }
    if !saw_header {
        return Err(NetError::Parse("missing #EXTM3U header".into()));
    }
    if out.segments.is_empty() {
        return Err(NetError::Parse("playlist has no media segments".into()));
    }
    out.total_ms = cursor_ms;
    Ok(out)
}

fn attribute_value(line: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let idx = line.find(&needle)?;
    let rest = &line[idx + needle.len()..];
    let value = if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next()?
    } else {
        rest.split(',').next()?.trim()
    };
    Some(value.to_string())
}

fn attribute_uri(line: &str) -> Option<String> {
    attribute_value(line, "URI")
}

/// Classify what the public API is willing to serve for this track.
pub fn classify_access(track: &Value) -> TrackAccess {
    let policy = track["policy"].as_str().unwrap_or("ALLOW");
    let state = track["state"].as_str().unwrap_or("finished");
    let streamable = track["streamable"].as_bool().unwrap_or(false);
    if !streamable || policy == "BLOCK" || policy == "SNIP" && track["access"].as_str() == Some("blocked") || state == "failed" {
        if policy == "SNIP" && track["access"].as_str() == Some("blocked") {
            return TrackAccess::Unavailable;
        }
        if !streamable || policy == "BLOCK" || state == "failed" {
            return TrackAccess::Unavailable;
        }
    }
    let Some(transcodings) = track["media"]["transcodings"].as_array() else {
        return TrackAccess::Unavailable;
    };
    let mut usable_full = false;
    let mut usable_preview = false;
    let mut encrypted = false;
    for tr in transcodings {
        let protocol = tr["format"]["protocol"].as_str().unwrap_or("").to_ascii_lowercase();
        let snipped = tr["snipped"].as_bool().unwrap_or(false);
        if protocol.contains("encrypted") {
            encrypted = true;
            continue;
        }
        if protocol == "hls" || protocol == "progressive" {
            if snipped {
                usable_preview = true;
            } else {
                usable_full = true;
            }
        }
    }
    if usable_full {
        TrackAccess::Full
    } else if usable_preview {
        TrackAccess::PreviewOnly
    } else if encrypted {
        TrackAccess::DrmProtected
    } else {
        TrackAccess::Unavailable
    }
}

pub fn parse_user(v: &Value) -> User {
    User {
        id: UserId(v["id"].as_u64().unwrap_or(0)),
        username: v["username"].as_str().unwrap_or("Unknown artist").to_string(),
        city: v["city"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        full_name: v["full_name"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        avatar_url: v["avatar_url"].as_str().map(str::to_string),
        permalink_url: v["permalink_url"].as_str().map(str::to_string),
        followers_count: v["followers_count"].as_u64(),
        track_count: v["track_count"].as_u64(),
    }
}

pub fn parse_track(v: &Value) -> Track {
    let user = &v["user"];
    let artwork = v["artwork_url"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| user["avatar_url"].as_str().filter(|s| !s.is_empty()))
        .map(str::to_string);
    let explicit = v["publisher_metadata"]["explicit"].as_bool().or_else(|| v["explicit"].as_bool()).unwrap_or(false);
    Track {
        id: TrackId(v["id"].as_u64().unwrap_or(0)),
        title: v["title"].as_str().unwrap_or("Untitled").to_string(),
        artist: user["username"].as_str().unwrap_or("Unknown artist").to_string(),
        artist_id: user["id"].as_u64().map(UserId),
        artwork_url: artwork,
        avatar_url: user["avatar_url"].as_str().map(str::to_string),
        duration_ms: v["full_duration"].as_u64().or_else(|| v["duration"].as_u64()).unwrap_or(0),
        permalink_url: v["permalink_url"].as_str().unwrap_or("").to_string(),
        genre: v["genre"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        description: v["description"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        playback_count: v["playback_count"].as_u64(),
        likes_count: v["likes_count"].as_u64().or_else(|| v["favoritings_count"].as_u64()),
        created_at: v["created_at"].as_str().map(str::to_string),
        streamable: v["streamable"].as_bool().unwrap_or(false),
        access: classify_access(v),
        waveform_url: v["waveform_url"].as_str().map(str::to_string),
        comment_count: v["comment_count"].as_u64(),
        reposts_count: v["reposts_count"].as_u64(),
        artist_avatar: user["avatar_url"].as_str().map(str::to_owned),
        artist_city: user["city"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        artist_followers: user["followers_count"].as_u64(),
        artist_tracks_count: user["track_count"].as_u64(),
        label_name: v["label_name"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        explicit,
    }
}

/// Normalise a username / vanity path / profile URL into a URL suitable for `/resolve`.
pub fn profile_url(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_start_matches('@').trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(trimmed.to_string());
    }
    if let Some(idx) = lower.find("soundcloud.com") {
        let rest = trimmed[idx..].trim_start_matches("soundcloud.com").trim_matches('/');
        if rest.is_empty() {
            return None;
        }
        return Some(format!("https://soundcloud.com/{rest}"));
    }
    let name = trimmed.split(['?', '#', '/']).next().unwrap_or("").trim();
    if name.is_empty() {
        None
    } else {
        Some(format!("https://soundcloud.com/{name}"))
    }
}

/// Chart responses wrap each entry as `{ "track": {...}, "score": N }`; tolerate bare tracks too.
pub fn parse_chart_tracks(v: &Value) -> Vec<Track> {
    v["collection"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|item| {
                    let t = if item.get("track").is_some() { &item["track"] } else { item };
                    if t["id"].as_u64().unwrap_or(0) == 0 {
                        return None;
                    }
                    Some(parse_track(t))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_playlist(v: &Value) -> Playlist {
    let tracks: Vec<Track> = v["tracks"].as_array().map(|a| a.iter().filter(|t| t["id"].is_u64()).map(parse_track).collect()).unwrap_or_default();
    let duration = v["duration"].as_u64().unwrap_or_else(|| tracks.iter().map(|t| t.duration_ms).sum());
    Playlist {
        id: PlaylistId(v["id"].as_u64().unwrap_or(0)),
        title: v["title"].as_str().unwrap_or("Untitled playlist").to_string(),
        artist: v["user"]["username"].as_str().unwrap_or("Unknown artist").to_string(),
        artwork_url: v["artwork_url"].as_str().filter(|s| !s.is_empty()).or_else(|| tracks.first().and_then(|t| t.artwork_url.as_deref())).map(str::to_string),
        track_count: v["track_count"].as_u64().unwrap_or(tracks.len() as u64) as u32,
        duration_ms: duration,
        permalink_url: v["permalink_url"].as_str().unwrap_or("").to_string(),
        created_at: v["release_date"].as_str().or_else(|| v["created_at"].as_str()).map(str::to_owned),
        is_album: v["is_album"].as_bool().unwrap_or(false),
        source: None,
        tracks,
    }
}

/// Parse a page of raw playlists (`collection` of playlist objects).
pub fn parse_playlist_page(v: &Value) -> Page<Playlist> {
    let items = v["collection"]
        .as_array()
        .map(|a| a.iter().filter(|p| p["id"].is_u64()).map(parse_playlist).collect())
        .unwrap_or_default();
    Page { items, next: next_href(v) }
}

/// Parse `/users/{id}/playlist_likes`: items are `{"kind":"playlist_like","playlist":{...}}` (bare playlists tolerated).
pub fn parse_playlist_likes_page(v: &Value) -> Page<Playlist> {
    let items = v["collection"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|item| {
                    let p = if item.get("playlist").map(|p| p.is_object()).unwrap_or(false) {
                        &item["playlist"]
                    } else if item["id"].is_u64() {
                        item
                    } else {
                        return None;
                    };
                    (p["id"].as_u64().unwrap_or(0) != 0).then(|| parse_playlist(p))
                })
                .collect()
        })
        .unwrap_or_default();
    Page { items, next: next_href(v) }
}

/// Tag playlists by their source and deduplicate by id (first occurrence wins: own > liked > album).
pub fn merge_library_playlists(own: Vec<Playlist>, liked: Vec<Playlist>, albums: Vec<Playlist>) -> Vec<Playlist> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (source, list) in [("own", own), ("liked", liked), ("album", albums)] {
        for mut playlist in list {
            if playlist.id.0 == 0 || !seen.insert(playlist.id.0) {
                continue;
            }
            playlist.source = Some(source.to_string());
            out.push(playlist);
        }
    }
    out
}

/// A track object inside a playlist is a stub when it has no title or no `media` object
/// (SoundCloud replaces tracks past the first ~10 with `{"id": ...}` or metadata-only stubs).
pub fn needs_hydration(v: &Value) -> bool {
    let missing_title = v["title"].as_str().map(|s| s.trim().is_empty()).unwrap_or(true);
    let missing_media = v.get("media").map(|m| m.is_null()).unwrap_or(true);
    missing_title || missing_media
}

/// Merge raw playlist track entries with tracks fetched via `GET /tracks?ids=...`, preserving order.
pub fn merge_playlist_tracks(
    raw_tracks: &[Value],
    fetched: &std::collections::HashMap<u64, Track>,
) -> Vec<Track> {
    let mut out = Vec::with_capacity(raw_tracks.len());
    for raw in raw_tracks {
        let Some(id) = raw["id"].as_u64() else { continue };
        if id == 0 {
            continue;
        }
        if needs_hydration(raw) {
            if let Some(track) = fetched.get(&id) {
                out.push(track.clone());
            }
            // Unhydrated stubs are dropped instead of surfacing "Untitled / Unavailable" rows.
        } else {
            let track = parse_track(raw);
            if track.id.0 != 0 {
                out.push(track);
            }
        }
    }
    out
}

/// Extract a leading `@handle` from a SoundCloud comment body (`@nick: text`, `@nick text`).
///
/// SoundCloud's API v2 `/comments` endpoint currently returns flat `collection` items with no
/// `parent_id`/`replies` fields; replies are encoded as a leading `@handle` mention in `body`.
pub fn extract_reply_handle(body: &str) -> Option<String> {
    let rest = body.trim_start().strip_prefix('@')?;
    let end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, ':' | ',' | ';'))
        .unwrap_or(rest.len());
    let handle = &rest[..end];
    let first = handle.chars().next()?;
    if !(first.is_alphanumeric() || first == '_') {
        return None;
    }
    Some(handle.to_string())
}

/// Parse one SoundCloud comment object, marking `is_track_author` against the track owner id.
pub fn parse_comment_for_track(v: &Value, track_author_id: Option<u64>) -> Comment {
    let body = v["body"].as_str().unwrap_or("").to_string();
    let reply_obj = v.get("reply_to").filter(|r| !r.is_null());
    let reply_to_parent = reply_obj
        .and_then(|r| r["id"].as_u64().or_else(|| r.as_u64()));
    let reply_to_name = reply_obj.and_then(|r| {
        r["username"]
            .as_str()
            .or_else(|| r.as_str().filter(|s| !s.starts_with("http")))
            .map(str::to_string)
    });
    let parent_id = reply_to_parent.or_else(|| v["parent_id"].as_u64());
    let mention = extract_reply_handle(&body);
    let reply_to = reply_to_name.or(mention);
    let is_reply = parent_id.is_some()
        || reply_to.is_some()
        || reply_obj.is_some()
        || v["self_reply"].as_bool().unwrap_or(false);
    let user_id = v["user"]["id"].as_u64().or_else(|| v["user_id"].as_u64());
    Comment {
        id: v["id"].as_u64().unwrap_or(0),
        body,
        timestamp_ms: v["timestamp"].as_u64().unwrap_or(0),
        created_at: v["created_at"].as_str().map(str::to_string),
        username: v["user"]["username"].as_str().unwrap_or("Unknown").to_string(),
        avatar_url: v["user"]["avatar_url"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
        user_id,
        is_track_author: matches!((user_id, track_author_id), (Some(uid), Some(author)) if uid == author),
        parent_id,
        is_reply,
        reply_to,
    }
}

/// Parse one SoundCloud comment object.
pub fn parse_comment(v: &Value) -> Comment {
    parse_comment_for_track(v, None)
}

/// Parse a `/tracks/{id}/comments` page (`threaded=1&filter_replies=0`).
pub fn parse_comments_page_for_track(v: &Value, track_author_id: Option<u64>) -> CommentsPage {
    // A single page-wide work/output budget, including malformed nodes. The stack holds
    // iterators rather than cloning every pending sibling (and its parent's name).
    let mut comments: Vec<Comment> = Vec::new();
    if let Some(items) = v["collection"].as_array() {
        let mut stack = vec![(items.iter(), None::<usize>)];
        let mut remaining = MAX_ITEMS;
        while remaining > 0 {
            let Some((it, parent)) = stack.last_mut() else { break; };
            let Some(node) = it.next() else { stack.pop(); continue; };
            remaining -= 1;
            let mut comment = parse_comment_for_track(node, track_author_id);
            if comment.id == 0 { continue; }
            if let Some(i) = *parent {
                let p = &comments[i];
                if comment.id == p.id { continue; }
                comment.parent_id.get_or_insert(p.id);
                comment.reply_to.get_or_insert_with(|| p.username.clone());
                comment.is_reply = true;
            }
            let index = comments.len();
            comments.push(comment);
            if let Some(replies) = node.get("replies").and_then(Value::as_array) {
                stack.push((replies.iter(), Some(index)));
            }
        }
    }
    CommentsPage {
        comments,
        next_href: next_href(v),
    }
}

/// Parse a `/tracks/{id}/comments` page without track-owner context.
pub fn parse_comments_page(v: &Value) -> CommentsPage {
    parse_comments_page_for_track(v, None)
}

/// Downsample raw SoundCloud waveform samples (an array of 1800+ amplitudes) into `bars`
/// integer values `0..=100`, normalised against the loudest peak. Buckets keep the peak
/// amplitude so short transients survive the reduction.
pub fn downsample_waveform(samples: &[f64], bars: usize) -> Vec<u8> {
    if bars == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0; bars];
    }
    let n = samples.len();
    let mut peaks = Vec::with_capacity(bars);
    for i in 0..bars {
        let start = i * n / bars;
        let end = ((i + 1) * n / bars).max(start + 1).min(n);
        let mut peak = 0.0f64;
        for s in &samples[start.min(n - 1)..end] {
            let a = s.abs();
            if a.is_finite() && a > peak {
                peak = a;
            }
        }
        peaks.push(peak);
    }
    let max = peaks.iter().cloned().fold(0.0f64, f64::max);
    if max <= 0.0 {
        return vec![0; bars];
    }
    peaks
        .into_iter()
        .map(|p| ((p / max) * 100.0).round().clamp(0.0, 100.0) as u8)
        .collect()
}

fn waveform_samples(v: &Value) -> Vec<f64> {
    v["samples"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_f64().or_else(|| x.as_i64().map(|i| i as f64))).collect())
        .unwrap_or_default()
}

/// Collect every item of a `linked_partitioning` collection.
///
/// `fetch` is called with `None` for the first page and with the previous page's `next_href`
/// afterwards. Stops on a missing/empty/repeated `next_href`, after `max_pages` pages or once
/// `max_items` items have been collected. Sleeps `page_delay` between pages.
pub fn collect_pages<T, F>(
    mut fetch: F,
    page_delay: Duration,
    max_pages: usize,
    max_items: usize,
) -> Result<Vec<T>, NetError>
where
    F: FnMut(Option<&str>) -> Result<Page<T>, NetError>,
{
    let mut out: Vec<T> = Vec::new();
    let mut next: Option<String> = None;
    let max_pages = max_pages.max(1);
    for _ in 0..max_pages {
        let page = fetch(next.as_deref())?;
        let had_items = !page.items.is_empty();
        out.extend(page.items);
        if out.len() >= max_items {
            out.truncate(max_items);
            break;
        }
        match page.next {
            Some(n) if !n.is_empty() && had_items && next.as_deref() != Some(n.as_str()) => {
                if !page_delay.is_zero() {
                    std::thread::sleep(page_delay);
                }
                next = Some(n);
            }
            _ => break,
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------------------------

pub struct SoundCloudClient {
    agent: ureq::Agent,
    media_agent: ureq::Agent,
    // A loopback transport for unit tests; public API validation still precedes rewriting.
    #[cfg(test)]
    test_api: Option<String>,
    client_id: RwLock<String>,
    refresh_lock: Mutex<()>,
    // Token, generation and rejection state share a lock so a late response can never
    // invalidate a subsequently installed credential (even if its text is unchanged).
    oauth: RwLock<OAuthState>,
    cache_path: Option<PathBuf>,
    last_discovery_failed: AtomicBool,
}

#[derive(Default)]
struct OAuthState {
    token: Option<Zeroizing<String>>,
    generation: u64,
    rejected: bool,
}

struct OAuthSnapshot {
    token: Zeroizing<String>,
    generation: u64,
}

impl OAuthSnapshot {
    fn as_str(&self) -> &str {
        self.token.as_str()
    }
}

impl OAuthState {
    fn active(&self) -> Option<OAuthSnapshot> {
        if self.rejected { return None; }
        Some(OAuthSnapshot { token: self.token.as_ref()?.clone(), generation: self.generation })
    }

    fn replace(&mut self, token: Option<Zeroizing<String>>) {
        self.generation = self.generation.wrapping_add(1);
        self.token = token;
        self.rejected = false;
    }
}

#[derive(Copy, Clone)]
enum SocialTarget {
    Like(UserId, TrackId),
    Repost(TrackId),
    Follow(UserId),
}

impl SocialTarget {
    fn path(self) -> String {
        match self {
            Self::Like(u, t) => format!("/users/{}/track_likes/{}", u.0, t.0),
            Self::Repost(t) => format!("/me/track_reposts/{}", t.0),
            Self::Follow(u) => format!("/me/followings/{}", u.0),
        }
    }
}

impl SoundCloudClient {
    /// `cache_dir` is where the discovered `client_id` is cached between launches.
    pub fn new(cache_dir: Option<&Path>) -> Self {
        use ureq::tls::{TlsConfig, TlsProvider};
        // The workspace builds `ureq` without its default rustls feature and with `native-tls`;
        // the agent must explicitly select that provider or every https:// call fails.
        let config = || ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(30)))
            .timeout_connect(Some(Duration::from_secs(10)));
        // Resolve media ourselves and connect only to the exact checked public addresses.
        // An implicit HTTP proxy would resolve the target separately and defeat that invariant.
        let media_config = config().proxy(None).build();
        let media_agent = ureq::Agent::with_parts(media_config,
            ureq::unversioned::transport::DefaultConnector::default(), policy::PublicResolver::default());
        let agent = ureq::Agent::new_with_config(config().build());
        let cache_path = cache_dir.map(|d| d.join(CLIENT_ID_FILE));
        let cached = cache_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_alphanumeric()));
        Self {
            agent,
            media_agent,
            #[cfg(test)] test_api: None,
            client_id: RwLock::new(cached.unwrap_or_default()),
            refresh_lock: Mutex::new(()),
            oauth: RwLock::new(OAuthState::default()),
            cache_path,
            last_discovery_failed: AtomicBool::new(false),
        }
    }

    pub fn set_token(&self, token: Option<String>) {
        // Both the incoming buffer (if trimmed) and the replaced stored token are wiped on drop.
        let token = token.map(Zeroizing::new).and_then(|t| {
            let trimmed = t.trim();
            if trimmed.is_empty() { None } else if trimmed.len() == t.len() { Some(t) }
            else { Some(Zeroizing::new(trimmed.to_owned())) }
        });
        self.oauth.write().replace(token);
    }

    /// Token snapshot that is eligible to authenticate exactly this request.
    fn active_token(&self) -> Option<OAuthSnapshot> {
        self.oauth.read().active()
    }

    /// A delayed response must not reject a new login, including a new login using the same token.
    fn reject_token(&self, expected: &OAuthSnapshot) -> NetError {
        let mut state = self.oauth.write();
        if state.generation == expected.generation && state.token.is_some() {
            state.rejected = true;
            NetError::TokenRejected
        } else {
            NetError::Auth
        }
    }

    /// One atomic credential snapshot for account-scoped caches (generation, active, rejected).
    pub fn credential_state(&self) -> (u64, bool, bool) {
        let state = self.oauth.read();
        (state.generation, state.token.is_some() && !state.rejected, state.token.is_some() && state.rejected)
    }

    pub fn token_rejected(&self) -> bool {
        self.rejected_token_generation().is_some()
    }

    /// Generation of the currently rejected credential, not of a past request/account.
    pub fn rejected_token_generation(&self) -> Option<u64> {
        let state = self.oauth.read();
        (state.rejected && state.token.is_some()).then_some(state.generation)
    }

    /// Atomically remove only the rejected credential the caller observed.
    pub fn clear_if_rejected(&self, generation: u64) -> bool {
        let mut state = self.oauth.write();
        if state.generation != generation || !state.rejected || state.token.is_none() {
            return false;
        }
        state.replace(None);
        true
    }

    pub fn has_token(&self) -> bool {
        self.credential_state().1
    }

    pub fn oauth_token(&self) -> Option<String> {
        self.oauth.read().token.as_ref().map(|t| t.as_str().to_owned())
    }

    fn require_token(&self) -> Result<OAuthSnapshot, NetError> {
        let state = self.oauth.read();
        state.active().ok_or(if state.rejected { NetError::TokenRejected } else { NetError::Auth })
    }

    pub fn cached_client_id(&self) -> String {
        self.client_id.read().clone()
    }

    /// Return a usable client id, discovering one if the cache is empty.
    pub fn client_id(&self) -> Result<String, NetError> {
        let current = self.client_id.read().clone();
        if !current.is_empty() {
            return Ok(current);
        }
        self.refresh_client_id()
    }

    /// Force re-discovery of the client id (single-flight: concurrent callers wait and reuse
    /// the value produced by the first caller).
    pub fn refresh_client_id(&self) -> Result<String, NetError> {
        let _guard = self.refresh_lock.lock();
        let current = self.client_id.read().clone();
        if !current.is_empty() {
            return Ok(current);
        }
        let found = self.discover_client_id().unwrap_or_else(|_| FALLBACK_CLIENT_ID.to_string());
        *self.client_id.write() = found.clone();
        if let Some(path) = &self.cache_path {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(path, &found);
        }
        Ok(found)
    }

    fn discover_client_id(&self) -> Result<String, NetError> {
        let html = self.get_text_raw(HOME)?;
        let scripts = extract_script_urls(&html);
        if scripts.is_empty() {
            return Err(NetError::Parse("no SoundCloud asset scripts found in HTML".into()));
        }
        for script in scripts.into_iter().take(40) {
            if let Ok(js) = self.get_text_raw(&script) {
                if let Some(id) = extract_client_id_from_js(&js) {
                    return Ok(id);
                }
            }
        }
        Err(NetError::Parse("client_id literal not found in SoundCloud scripts".into()))
    }

    fn get_text_raw(&self, url: &str) -> Result<String, NetError> {
        let mut resp = self.agent.get(url).header("User-Agent", USER_AGENT).call()?;
        let status = resp.status().as_u16();
        if status == 429 {
            return Err(NetError::RateLimited);
        }
        if !resp.status().is_success() {
            return Err(NetError::Network(format!("HTTP {status}")));
        }
        resp.body_mut().with_config().limit(MAX_META_BODY).read_to_string().map_err(|e| NetError::Network(e.to_string()))
    }

    fn with_client_id(url: &str, cid: &str) -> String {
        if url.contains("client_id=") {
            return url.to_string();
        }
        let sep = if url.contains('?') { '&' } else { '?' };
        format!("{url}{sep}client_id={cid}")
    }

    fn api_transport<'a>(&self, url: &'a str) -> Result<std::borrow::Cow<'a, str>, NetError> {
        api_url(url)?;
        #[cfg(test)]
        if let Some(base) = &self.test_api {
            return Ok(url.replacen(API_BASE, base, 1).into());
        }
        Ok(url.into())
    }

    #[cfg(test)]
    fn route_test_api(&mut self, addr: std::net::SocketAddr) {
        assert!(addr.ip().is_loopback());
        self.test_api = Some(format!("http://{addr}"));
        self.agent = ureq::Agent::new_with_config(ureq::Agent::config_builder().proxy(None).max_redirects(0).build());
    }

    /// Public JSON is anonymous. Required-auth requests may send a token only to the API.
    pub fn get_json(&self, url: &str, oauth: bool) -> Result<Value, NetError> {
        self.get_api_json(url, oauth, oauth)
    }

    /// Private libraries and track metadata optionally include viewer-specific information.
    fn get_viewer_json(&self, url: &str) -> Result<Value, NetError> {
        self.get_api_json(url, false, true)
    }

    fn get_api_json(&self, url: &str, oauth: bool, allow_token: bool) -> Result<Value, NetError> {
        let url = self.api_transport(url)?;
        let mut attempted_refresh = false;
        // Take the snapshot once. Retrying an operation must never silently adopt a new account.
        let mut token = if oauth { Some(self.require_token()?) }
            else if allow_token { self.active_token() } else { None };
        loop {
            let cid = self.client_id()?;
            let full = Self::with_client_id(&url, &cid);
            let mut req = self.agent.get(&full).header("User-Agent", USER_AGENT).header("Accept", "application/json");
            if let Some(token) = &token {
                req = req.header("Authorization", &format!("OAuth {}", token.as_str()));
            }
            let result = req.call();
            match result {
                Ok(mut resp) => {
                    if !resp.status().is_success() { return Err(NetError::Network(format!("HTTP {}", resp.status()))); }
                    let text = resp.body_mut().with_config().limit(MAX_META_BODY).read_to_string().map_err(|e| NetError::Network(e.to_string()))?;
                    return serde_json::from_str(&text).map_err(|e| NetError::Parse(format!("bad JSON: {e}")));
                }
                Err(ureq::Error::StatusCode(401)) => {
                    if let Some(snapshot) = token.take() {
                        let err = self.reject_token(&snapshot);
                        if oauth || err != NetError::TokenRejected { return Err(err); }
                        // Retry strictly without a token; a concurrently installed one is
                        // never used by an already-started request.
                        continue;
                    }
                    if attempted_refresh {
                        return Err(NetError::Auth);
                    }
                    attempted_refresh = true;
                    self.invalidate_client_id();
                }
                Err(ureq::Error::StatusCode(403)) => {
                    if token.is_some() || attempted_refresh {
                        return Err(NetError::Auth);
                    }
                    attempted_refresh = true;
                    self.invalidate_client_id();
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// POST a JSON body (OAuth token attached when present). Reads a JSON response, tolerating
    /// an empty body. Non-2xx responses become typed errors.
    fn post_json(&self, url: &str, body: &Value, require_auth: bool) -> Result<Value, NetError> {
        let url = self.api_transport(url)?;
        let token = if require_auth { Some(self.require_token()?) } else { self.active_token() };
        let cid = self.client_id()?;
        let full = Self::with_client_id(&url, &cid);
        let mut req = self
            .agent
            .post(&full)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json");
        if let Some(token) = &token {
            req = req.header("Authorization", &format!("OAuth {}", token.as_str()));
        }
        match req.send_json(body) {
            Ok(mut resp) => {
                if !resp.status().is_success() { return Err(NetError::Network(format!("HTTP {}", resp.status()))); }
                let text = resp.body_mut().with_config().limit(MAX_META_BODY).read_to_string().map_err(|e| NetError::Network(e.to_string()))?;
                if text.trim().is_empty() {
                    return Ok(Value::Null);
                }
                serde_json::from_str(&text).map_err(|e| NetError::Parse(format!("bad JSON: {e}")))
            }
            Err(ureq::Error::StatusCode(401)) => {
                Err(token.as_ref().map_or(NetError::Auth, |t| self.reject_token(t)))
            }
            Err(ureq::Error::StatusCode(403)) => Err(NetError::Auth),
            Err(ureq::Error::StatusCode(code @ (400 | 422))) => {
                Err(NetError::Api(format!("SoundCloud отклонил запрос (HTTP {code})")))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// PUT / DELETE an authenticated endpoint without a body (likes).
    fn send_auth_method(&self, method: &str, url: &str) -> Result<(), NetError> {
        let url = self.api_transport(url)?;
        let token = self.require_token()?;
        let cid = self.client_id()?;
        let full = Self::with_client_id(&url, &cid);
        let auth = format!("OAuth {}", token.as_str());
        let result = match method {
            "PUT" => self
                .agent
                .put(&full)
                .header("User-Agent", USER_AGENT)
                .header("Accept", "application/json")
                .header("Authorization", &auth)
                .send_empty(),
            "DELETE" => self
                .agent
                .delete(&full)
                .header("User-Agent", USER_AGENT)
                .header("Accept", "application/json")
                .header("Authorization", &auth)
                .call(),
            _ => return Err(NetError::Parse(format!("unsupported HTTP method {method}"))),
        };
        match result {
            Ok(resp) if resp.status().is_success() => Ok(()),
            Ok(resp) => Err(NetError::Network(format!("HTTP {}", resp.status()))),
            Err(ureq::Error::StatusCode(401)) => {
                Err(self.reject_token(&token))
            }
            Err(ureq::Error::StatusCode(403)) => Err(NetError::Auth),
            Err(e) => Err(e.into()),
        }
    }

    pub fn invalidate_client_id(&self) {
        let _guard = self.refresh_lock.lock();
        *self.client_id.write() = String::new();
        if let Some(path) = &self.cache_path {
            let _ = std::fs::remove_file(path);
        }
        let found = self.discover_client_id().unwrap_or_else(|_| FALLBACK_CLIENT_ID.to_string());
        *self.client_id.write() = found.clone();
        if let Some(path) = &self.cache_path {
            let _ = std::fs::write(path, &found);
        }
        self.last_discovery_failed.store(false, Ordering::Relaxed);
    }

    // ---- API surface ----

    pub fn search_tracks(&self, query: &str, limit: u32, next: Option<&str>) -> Result<Page<Track>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!(
                "{API_BASE}/search/tracks?q={}&limit={}&linked_partitioning=1",
                urlencode(query),
                limit.clamp(1, 200)
            ),
        };
        let v = self.get_json(&url, false)?;
        Ok(parse_track_page(&v))
    }

    pub fn search_playlists(&self, query: &str, limit: u32) -> Result<Page<Playlist>, NetError> {
        let url = format!(
            "{API_BASE}/search/playlists?q={}&limit={}&linked_partitioning=1",
            urlencode(query),
            limit.clamp(1, 100)
        );
        let v = self.get_json(&url, false)?;
        let items = v["collection"].as_array().map(|a| a.iter().map(parse_playlist).collect()).unwrap_or_default();
        Ok(Page { items, next: next_href(&v) })
    }

    pub fn search_users(&self, query: &str, limit: u32) -> Result<Page<User>, NetError> {
        let url = format!(
            "{API_BASE}/search/users?q={}&limit={}&linked_partitioning=1",
            urlencode(query),
            limit.clamp(1, 100)
        );
        let v = self.get_json(&url, false)?;
        let items = v["collection"].as_array().map(|a| a.iter().map(parse_user).collect()).unwrap_or_default();
        Ok(Page { items, next: next_href(&v) })
    }

    pub fn track(&self, id: TrackId) -> Result<Track, NetError> {
        let v = self.get_viewer_json(&format!("{API_BASE}/tracks/{}", id.0))?;
        Ok(parse_track(&v))
    }

    pub fn playlist(&self, id: PlaylistId) -> Result<Playlist, NetError> {
        let v = self.get_viewer_json(&format!("{API_BASE}/playlists/{}", id.0))?;
        Ok(parse_playlist(&v))
    }

    pub fn resolve(&self, soundcloud_url: &str) -> Result<Value, NetError> {
        let url = format!("{API_BASE}/resolve?url={}", urlencode(soundcloud_url));
        self.get_json(&url, false)
    }

    fn user_collection(&self, user_id: UserId, kind: &str, next: Option<&str>) -> Result<Page<Track>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/users/{}/{kind}?limit=50&linked_partitioning=1", user_id.0),
        };
        let v = self.get_viewer_json(&url)?;
        Ok(parse_track_page(&v))
    }

    pub fn user_tracks(&self, user_id: UserId, next: Option<&str>) -> Result<Page<Track>, NetError> {
        self.user_collection(user_id, "tracks", next)
    }

    pub fn artist_all_tracks(&self, user_id: UserId) -> Result<Vec<Track>, NetError> {
        collect_pages(|next| self.user_tracks(user_id, next), PAGE_DELAY, MAX_PAGES, MAX_ITEMS)
    }

    pub fn user_likes(&self, user_id: UserId, next: Option<&str>) -> Result<Page<Track>, NetError> {
        self.user_collection(user_id, "likes", next)
    }

    pub fn user_reposts(&self, user_id: UserId, next: Option<&str>) -> Result<Page<Track>, NetError> {
        self.user_collection(user_id, "reposts", next)
    }

    pub fn user_playlists(&self, user_id: UserId, next: Option<&str>) -> Result<Page<Playlist>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/users/{}/playlists?limit=50&linked_partitioning=1", user_id.0),
        };
        let v = self.get_viewer_json(&url)?;
        Ok(parse_playlist_page(&v))
    }

    fn user_likes_page(&self, user_id: UserId, next: Option<&str>) -> Result<Page<Track>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/users/{}/track_likes?limit=200&linked_partitioning=1", user_id.0),
        };
        let v = self.get_viewer_json(&url)?;
        Ok(parse_track_page(&v))
    }

    /// Every liked track of `user_id`, following `next_href` (up to 40 pages / 5000 tracks).
    pub fn all_track_likes(&self, user_id: UserId) -> Result<Vec<Track>, NetError> {
        let mut items = collect_pages(
            |next| self.user_likes_page(user_id, next),
            PAGE_DELAY,
            MAX_PAGES,
            MAX_ITEMS,
        )?;
        let mut seen = std::collections::HashSet::new();
        items.retain(|t| t.id.0 != 0 && seen.insert(t.id.0));
        Ok(items)
    }

    fn playlist_page(&self, path: &str, next: Option<&str>) -> Result<Page<Playlist>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}{path}"),
        };
        let v = self.get_viewer_json(&url)?;
        Ok(parse_playlist_page(&v))
    }

    pub fn all_playlists_without_albums(&self, user_id: UserId) -> Result<Vec<Playlist>, NetError> {
        let path = format!("/users/{}/playlists_without_albums?limit=50&linked_partitioning=1", user_id.0);
        collect_pages(|next| self.playlist_page(&path, next), PAGE_DELAY, MAX_PAGES, MAX_ITEMS)
    }

    pub fn all_album_playlists(&self, user_id: UserId) -> Result<Vec<Playlist>, NetError> {
        let path = format!("/users/{}/albums?limit=50&linked_partitioning=1", user_id.0);
        collect_pages(|next| self.playlist_page(&path, next), PAGE_DELAY, MAX_PAGES, MAX_ITEMS)
    }

    fn playlist_likes_page(&self, user_id: UserId, next: Option<&str>) -> Result<Page<Playlist>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/users/{}/playlist_likes?limit=50&linked_partitioning=1", user_id.0),
        };
        let v = self.get_viewer_json(&url)?;
        Ok(parse_playlist_likes_page(&v))
    }

    /// Playlists liked by `user_id` (`/users/{id}/playlist_likes`, items wrap `playlist`).
    pub fn all_liked_playlists(&self, user_id: UserId) -> Result<Vec<Playlist>, NetError> {
        collect_pages(
            |next| self.playlist_likes_page(user_id, next),
            PAGE_DELAY,
            MAX_PAGES,
            MAX_ITEMS,
        )
    }

    /// Playlists of the authenticated account including private ones (`/users/{me}/playlists`).
    pub fn all_my_playlists(&self) -> Result<Vec<Playlist>, NetError> {
        let me = self.get_me()?;
        let path = format!("/users/{}/playlists?limit=50&linked_partitioning=1", me.id.0);
        collect_pages(|next| self.playlist_page(&path, next), PAGE_DELAY, MAX_PAGES, MAX_ITEMS)
    }

    fn fetch_tracks_by_ids(&self, ids: &[u64]) -> Result<std::collections::HashMap<u64, Track>, NetError> {
        let mut map = std::collections::HashMap::new();
        let mut last_err: Option<NetError> = None;
        for chunk in ids.chunks(HYDRATE_BATCH) {
            let joined = chunk.iter().map(|id| id.to_string()).collect::<Vec<_>>().join(",");
            let url = format!("{API_BASE}/tracks?ids={joined}");
            match self.get_viewer_json(&url) {
                Ok(v) => {
                    if let Some(arr) = v.as_array() {
                        for item in arr {
                            let track = parse_track(item);
                            if track.id.0 != 0 {
                                map.insert(track.id.0, track);
                            }
                        }
                    }
                }
                Err(err) => last_err = Some(err),
            }
        }
        if map.is_empty() {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(map)
    }

    /// Playlist with stub tracks hydrated through batched `GET /tracks?ids=...`, order preserved.
    pub fn playlist_hydrated(&self, id: PlaylistId) -> Result<Playlist, NetError> {
        let v = self.get_viewer_json(&format!("{API_BASE}/playlists/{}", id.0))?;
        let mut playlist = parse_playlist(&v);
        let raw_tracks = v["tracks"].as_array().cloned().unwrap_or_default();
        let stub_ids: Vec<u64> = raw_tracks
            .iter()
            .filter(|t| needs_hydration(t))
            .filter_map(|t| t["id"].as_u64())
            .filter(|id| *id != 0)
            .collect();
        if stub_ids.is_empty() {
            return Ok(playlist);
        }
        let fetched = self.fetch_tracks_by_ids(&stub_ids)?;
        playlist.tracks = merge_playlist_tracks(&raw_tracks, &fetched);
        if playlist.artwork_url.is_none() {
            playlist.artwork_url = playlist.tracks.first().and_then(|t| t.artwork_url.clone());
        }
        Ok(playlist)
    }

    /// Resolve a SoundCloud profile from a username, vanity path or full profile URL.
    /// Falls back to user search when a bare username cannot be resolved directly.
    pub fn resolve_user(&self, input: &str) -> Result<User, NetError> {
        let Some(url) = profile_url(input) else {
            return Err(NetError::NotFound);
        };
        let trimmed = input.trim().trim_start_matches('@').trim();
        let lower = trimmed.to_ascii_lowercase();
        let looks_like_url =
            lower.starts_with("http://") || lower.starts_with("https://") || lower.contains("soundcloud.com");
        let resolve_result = self.resolve(&url);
        if let Ok(v) = &resolve_result {
            let kind = v["kind"].as_str().unwrap_or("");
            if kind == "user" || (kind.is_empty() && v["username"].is_string()) {
                let user = parse_user(v);
                if user.id.0 != 0 {
                    return Ok(user);
                }
            }
        }
        if !looks_like_url {
            let query = trimmed.split(['?', '#', '/']).next().unwrap_or(trimmed).trim();
            if !query.is_empty() {
                let page = self.search_users(query, 10)?;
                if let Some(user) = page
                    .items
                    .iter()
                    .find(|u| u.id.0 != 0 && u.username.eq_ignore_ascii_case(query))
                    .cloned()
                {
                    return Ok(user);
                }
                if let Some(user) = page.items.into_iter().find(|u| u.id.0 != 0) {
                    return Ok(user);
                }
            }
        }
        match resolve_result {
            Err(e) => Err(e),
            Ok(_) => Err(NetError::Parse("ссылка не указывает на профиль SoundCloud".into())),
        }
    }

    /// Users followed by `user_id` (public endpoint).
    pub fn user_followings(&self, user_id: UserId, limit: u32) -> Result<Page<User>, NetError> {
        let url = format!(
            "{API_BASE}/users/{}/followings?limit={}&linked_partitioning=1",
            user_id.0,
            limit.clamp(1, 100)
        );
        let v = self.get_json(&url, false)?;
        let items = v["collection"]
            .as_array()
            .map(|a| a.iter().map(parse_user).filter(|u| u.id.0 != 0).collect())
            .unwrap_or_default();
        Ok(Page { items, next: next_href(&v) })
    }

    /// Public trending charts (`kind=trending`, all-music genre).
    pub fn chart_trending(&self, limit: u32) -> Result<Vec<Track>, NetError> {
        let url = format!(
            "{API_BASE}/charts?kind=trending&genre=soundcloud:genres:all-music&limit={}&linked_partitioning=1",
            limit.clamp(1, 100)
        );
        let v = self.get_json(&url, false)?;
        Ok(parse_chart_tracks(&v))
    }

    pub fn user(&self, user_id: UserId) -> Result<User, NetError> {
        let v = self.get_json(&format!("{API_BASE}/users/{}", user_id.0), false)?;
        Ok(parse_user(&v))
    }

    pub fn me(&self) -> Result<User, NetError> {
        let v = self.get_json(&format!("{API_BASE}/me"), true)?;
        Ok(parse_user(&v))
    }

    /// `GET /me` — the authenticated account (OAuth required).
    pub fn get_me(&self) -> Result<User, NetError> {
        self.me()
    }

    /// `GET /stream?limit=50&linked_partitioning=1` — the authenticated user's feed.
    pub fn stream_feed(&self, next: Option<&str>) -> Result<Page<Track>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/stream?limit=50&linked_partitioning=1"),
        };
        let v = self.get_json(&url, true)?;
        Ok(parse_track_page(&v))
    }

    /// First page of the authenticated user's `/stream` feed.
    pub fn get_feed(&self) -> Result<Vec<Track>, NetError> {
        Ok(self.stream_feed(None)?.items)
    }

    /// Recently played tracks from `/me/play-history/tracks`.
    pub fn get_play_history(&self) -> Result<Vec<Track>, NetError> {
        let v = self.get_json(&format!("{API_BASE}/me/play-history/tracks?limit=50"), true)?;
        Ok(parse_track_page(&v).items)
    }

    /// Best-effort play-history ping sent once ~30 s into playback (errors are logged by callers).
    pub fn record_play(&self, track_id: TrackId) -> Result<(), NetError> {
        let body = serde_json::json!({ "track_id": track_id.0 });
        self.post_json(&format!("{API_BASE}/me/play-history/tracks"), &body, true)?;
        Ok(())
    }

    /// Like (`PUT`) or unlike (`DELETE`) a track as the authenticated user.
    pub fn set_track_like(&self, user_id: UserId, track_id: TrackId, liked: bool) -> Result<(), NetError> {
        self.set_social_at(API_BASE, SocialTarget::Like(user_id, track_id), liked)
    }

    fn set_social_at(&self, base: &str, target: SocialTarget, on: bool) -> Result<(), NetError> {
        self.send_auth_method(if on { "PUT" } else { "DELETE" }, &format!("{base}{}", target.path()))
    }

    pub fn set_track_repost(&self, track: TrackId, reposted: bool) -> Result<(), NetError> {
        self.set_social_at(API_BASE, SocialTarget::Repost(track), reposted)
    }

    pub fn track_reposted(&self, track: TrackId) -> Result<bool, NetError> {
        // Prefer the viewer-specific flag. Not all API-v2 track objects include it.
        let detail = self.get_json(&format!("{API_BASE}/tracks/{}", track.0), true)?;
        if let Some(flag) = detail["user_reposted"].as_bool().or_else(|| detail["user_repost"].as_bool()) {
            return Ok(flag);
        }
        let mut url = format!("{API_BASE}/me/track_reposts?limit=200&linked_partitioning=1");
        let mut seen = std::collections::HashSet::new();
        for _ in 0..MAX_PAGES {
            if !seen.insert(url.clone()) { break; }
            let page = self.get_json(&url, true)?;
            let rows = page["collection"].as_array().or_else(|| page.as_array()).ok_or_else(|| NetError::Parse("invalid repost list".into()))?;
            if rows.iter().any(|r| r["track"]["id"].as_u64().or_else(|| r["track_id"].as_u64()).or_else(|| r["id"].as_u64()) == Some(track.0)) { return Ok(true); }
            let Some(next) = page["next_href"].as_str() else { return Ok(false); };
            if !validate_api_v2_url(next) { return Err(NetError::Parse("invalid repost cursor".into())); }
            url = next.to_owned();
            std::thread::sleep(PAGE_DELAY);
        }
        Err(NetError::Api("repost list exceeded pagination limit".into()))
    }

    pub fn set_following(&self, artist: UserId, on: bool) -> Result<(), NetError> {
        self.set_social_at(API_BASE, SocialTarget::Follow(artist), on)
    }

    pub fn is_following(&self, artist: UserId) -> Result<bool, NetError> {
        match self.get_json(&format!("{API_BASE}/me/followings/{}", artist.0), true) {
            Ok(_) => Ok(true),
            Err(NetError::NotFound) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn related_tracks(&self, track: TrackId) -> Result<Vec<Track>, NetError> {
        let v = self.get_json(&format!("{API_BASE}/tracks/{}/related?limit=5&linked_partitioning=1", track.0), false)?;
        let mut tracks = if let Some(items) = v.as_array() {
            items.iter().map(parse_track).collect()
        } else {
            parse_track_page(&v).items
        };
        tracks.retain(|t| t.id.0 != 0 && t.id != track);
        tracks.truncate(5);
        Ok(tracks)
    }

    /// One page (50) of track comments, threaded with replies, cursor = previous `next_href`.
    pub fn track_comments(&self, track_id: TrackId, cursor: Option<&str>) -> Result<CommentsPage, NetError> {
        let url = match cursor.map(str::trim).filter(|c| !c.is_empty()) {
            Some(c) if validate_api_v2_url(c) => c.to_string(),
            Some(c) if c.contains("://") => return Err(NetError::Parse("invalid comment cursor".into())),
            Some(c) => format!(
                "{API_BASE}/tracks/{}/comments?limit=50&threaded=1&filter_replies=0&linked_partitioning=1&cursor={}",
                track_id.0,
                urlencode(c)
            ),
            None => format!(
                "{API_BASE}/tracks/{}/comments?limit=50&threaded=1&filter_replies=0&linked_partitioning=1",
                track_id.0
            ),
        };
        let v = self.get_json(&url, false)?;
        // The comments payload does not carry the track owner; fetch the track for the author badge.
        let author_id = self.track(track_id).ok().and_then(|t| t.artist_id.map(|u| u.0));
        Ok(parse_comments_page_for_track(&v, author_id))
    }

    /// Post a timestamped comment as the authenticated user.
    pub fn post_track_comment(&self, track_id: TrackId, body: &str, timestamp_ms: u64) -> Result<Comment, NetError> {
        self.post_track_comment_reply(track_id, body, timestamp_ms, None)
    }

    /// Post a timestamped comment, optionally as a reply to `parent_id`.
    pub fn post_track_comment_reply(
        &self,
        track_id: TrackId,
        body: &str,
        timestamp_ms: u64,
        parent_id: Option<u64>,
    ) -> Result<Comment, NetError> {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return Err(NetError::Api("комментарий не может быть пустым".into()));
        }
        let mut comment = serde_json::json!({ "body": trimmed, "timestamp": timestamp_ms });
        if let Some(pid) = parent_id {
            comment["parent_id"] = serde_json::json!(pid);
        }
        let payload = serde_json::json!({ "comment": comment });
        let v = self.post_json(&format!("{API_BASE}/tracks/{}/comments", track_id.0), &payload, true)?;
        let mut created = parse_comment(&v);
        if let Some(pid) = parent_id {
            created.parent_id = created.parent_id.or(Some(pid));
            created.is_reply = true;
        }
        Ok(created)
    }

    /// Download the waveform JSON and reduce its `samples` to `bars` values `0..=100`.
    pub fn track_waveform(&self, waveform_url: &str, bars: usize) -> Result<Vec<u8>, NetError> {
        let url = small_cdn_url(waveform_url, false)?;
        let (_, mut resp) = self.get_media(&url, false)?;
        let text = resp.body_mut().with_config().limit(MAX_CDN_SMALL_BODY).read_to_string()
            .map_err(|e| NetError::Network(e.to_string()))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| NetError::Parse(format!("bad waveform JSON: {e}")))?;
        let samples = waveform_samples(&v);
        if samples.is_empty() {
            return Err(NetError::Parse("waveform json has no samples".into()));
        }
        Ok(downsample_waveform(&samples, bars))
    }

    pub fn my_feed(&self, next: Option<&str>) -> Result<Page<Track>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/me/feed?limit=50&linked_partitioning=1"),
        };
        let v = self.get_json(&url, true)?;
        Ok(parse_track_page(&v))
    }

    pub fn my_likes(&self, next: Option<&str>) -> Result<Page<Track>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/me/likes?limit=50&linked_partitioning=1"),
        };
        let v = self.get_json(&url, true)?;
        Ok(parse_track_page(&v))
    }

    pub fn my_playlists(&self, next: Option<&str>) -> Result<Page<Playlist>, NetError> {
        let url = match next {
            Some(n) => api_url(n)?.to_owned(),
            None => format!("{API_BASE}/me/playlists?limit=50&linked_partitioning=1"),
        };
        let v = self.get_json(&url, true)?;
        Ok(parse_playlist_page(&v))
    }

    /// Resolve a playable stream plan for a track. DRM-protected, preview-only and unstreamable
    /// tracks return typed errors instead of fake success.
    pub fn resolve_stream(&self, track_id: TrackId) -> Result<StreamPlan, NetError> {
        let v = self.get_viewer_json(&format!("{API_BASE}/tracks/{}", track_id.0))?;
        let access = classify_access(&v);
        match access {
            TrackAccess::Full => {}
            TrackAccess::DrmProtected => return Err(NetError::DrmProtected),
            TrackAccess::PreviewOnly => return Err(NetError::PreviewOnly),
            TrackAccess::Unavailable => return Err(NetError::Unavailable),
        }
        let total_ms = v["full_duration"].as_u64().or_else(|| v["duration"].as_u64()).unwrap_or(0);
        let auth = v["track_authorization"].as_str().unwrap_or("").to_string();
        let Some(transcodings) = v["media"]["transcodings"].as_array() else {
            return Err(NetError::Unavailable);
        };
        let cid = self.client_id()?;

        // Rank transcodings: non-snipped, non-encrypted, AAC HLS 160k > AAC HLS 96k > other HLS
        // > progressive. `abr_*` playlists are not self-contained and are skipped.
        let mut candidates: Vec<(u8, &Value)> = Vec::new();
        for tr in transcodings {
            let protocol = tr["format"]["protocol"].as_str().unwrap_or("").to_ascii_lowercase();
            let preset = tr["preset"].as_str().unwrap_or("");
            if protocol.contains("encrypted") || tr["snipped"].as_bool().unwrap_or(false) {
                continue;
            }
            let rank = if protocol == "hls" && preset.starts_with("aac_160") {
                0
            } else if protocol == "hls" && preset.starts_with("aac_96") {
                1
            } else if protocol == "hls" && !preset.starts_with("abr_") {
                2
            } else if protocol == "progressive" {
                3
            } else {
                continue;
            };
            candidates.push((rank, tr));
        }
        candidates.sort_by_key(|(rank, _)| *rank);

        let mut last_err: Option<NetError> = None;
        for (_, tr) in candidates {
            let Some(tr_url) = tr["url"].as_str() else { continue };
            let preset = tr["preset"].as_str().unwrap_or("").to_string();
            let mime = tr["format"]["mime_type"].as_str().unwrap_or("").to_string();
            let protocol = tr["format"]["protocol"].as_str().unwrap_or("").to_ascii_lowercase();
            if !validate_api_v2_url(tr_url) {
                last_err = Some(NetError::Parse("invalid transcoding API origin".into()));
                continue;
            }
            let mut signed = url::Url::parse(tr_url).expect("validated transcoding URL");
            signed.query_pairs_mut().append_pair("client_id", &cid).append_pair("track_authorization", &auth);
            let resolved = match self.get_json(signed.as_str(), false) {
                Ok(r) => r,
                Err(NetError::NotFound) => {
                    last_err = Some(NetError::Unavailable);
                    continue;
                }
                Err(e) => {
                    last_err = Some(e);
                    continue;
                }
            };
            let Some(media_url) = resolved["url"].as_str() else {
                last_err = Some(NetError::Parse("transcoding response has no url".into()));
                continue;
            };
            let media_url = match parse_media_url(media_url) {
                Ok(u) => u,
                Err(e) => { last_err = Some(e); continue; }
            };
            if protocol == "hls" {
                let (final_url, mut resp) = match self.get_media(&media_url, true) {
                    Ok(r) => r,
                    Err(e) => { last_err = Some(e); continue; }
                };
                let text = match resp.body_mut().with_config().limit(MAX_META_BODY).read_to_string() {
                    Ok(t) => t,
                    Err(e) => {
                        last_err = Some(NetError::Network(e.to_string()));
                        continue;
                    }
                };
                match parse_m3u8(final_url.as_str(), &text) {
                    Ok(pl) if pl.encrypted => return Err(NetError::DrmProtected),
                    Ok(pl) => {
                        return Ok(StreamPlan {
                            track: track_id,
                            kind: StreamKind::Hls { init: pl.init, segments: pl.segments },
                            preset,
                            mime,
                            total_ms: if total_ms > 0 { total_ms } else { pl.total_ms },
                        });
                    }
                    Err(e) => {
                        last_err = Some(e);
                        continue;
                    }
                }
            } else {
                return Ok(StreamPlan {
                    track: track_id,
                    kind: StreamKind::Progressive { url: media_url.to_string() },
                    preset,
                    mime,
                    total_ms,
                });
            }
        }
        Err(last_err.unwrap_or(NetError::Unavailable))
    }

    /// Manually follow only validated HTTPS media redirects; never attach API credentials.
    fn get_media(&self, origin: &url::Url, redirects: bool)
        -> Result<(url::Url, ureq::http::Response<ureq::Body>), NetError>
    {
        let mut current = origin.clone();
        for hop in 0..=5 {
            let resp = self.media_agent.get(current.as_str()).header("User-Agent", USER_AGENT).call()?;
            if resp.status().is_success() { return Ok((current, resp)); }
            if redirects && hop < 5 && matches!(resp.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                let location = resp.headers().get("location").and_then(|h| h.to_str().ok())
                    .ok_or_else(|| NetError::Parse("missing media redirect location".into()))?;
                current = media_reference(&current, location, origin)?;
            } else { return Err(NetError::Network(format!("HTTP {}", resp.status()))); }
        }
        Err(NetError::Network("media redirect limit".into()))
    }

    /// Download bytes of an API-resolved media segment or progressive rendition.
    pub fn get_bytes(&self, raw: &str) -> Result<Vec<u8>, NetError> {
        let (_, mut resp) = self.get_media(&parse_media_url(raw)?, true)?;
        read_bytes(resp.body_mut(), MAX_MEDIA_BODY)
    }

    pub fn get_artwork_bytes(&self, raw: &str) -> Result<Vec<u8>, NetError> {
        let (_, mut resp) = self.get_media(&small_cdn_url(raw, true)?, false)?;
        read_bytes(resp.body_mut(), MAX_CDN_SMALL_BODY)
    }

    pub fn get_text(&self, raw: &str) -> Result<String, NetError> {
        let (_, mut resp) = self.get_media(&parse_media_url(raw)?, true)?;
        resp.body_mut().with_config().limit(MAX_META_BODY).read_to_string()
            .map_err(|e| NetError::Network(e.to_string()))
    }

}

fn read_bytes(body: &mut ureq::Body, limit: u64) -> Result<Vec<u8>, NetError> {
    body.with_config().limit(limit).read_to_vec().map_err(|e| NetError::Network(e.to_string()))
}

fn parse_track_page(v: &Value) -> Page<Track> {
    let items = v["collection"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    // Likes / feed entries wrap the track: `{kind: "like", track: {...}}`.
                    let t = if x.get("track").map(|t| t.is_object()).unwrap_or(false) {
                        &x["track"]
                    } else if x["kind"].as_str().map(|k| k == "track").unwrap_or(true) {
                        x
                    } else {
                        return None;
                    };
                    let track = parse_track(t);
                    (track.id.0 != 0).then_some(track)
                })
                .collect()
        })
        .unwrap_or_default();
    Page { items, next: next_href(v) }
}

/// Percent-encode a query component (RFC 3986 unreserved set kept as-is).
pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Convenience: parse any JSON value into a typed page for tests/callers.
pub fn parse_json<T: DeserializeOwned>(text: &str) -> Result<T, NetError> {
    serde_json::from_str(text).map_err(|e| NetError::Parse(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const M3U8: &str = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:10\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MAP:URI=\"https://cdn.example/aac_96k/init.mp4?expires=1\"\n#EXTINF:10.007800,\nhttps://cdn.example/aac_96k/data000.m4s?x=1\n#EXTINF:10.0,\ndata001.m4s\n#EXTINF:9.5,\n/abs/data002.m4s\n#EXT-X-ENDLIST\n";

    #[test]
    fn api_origin_is_exact_and_checked_before_transport_or_discovery() {
        let good = "https://api-v2.soundcloud.com/tracks?limit=2";
        assert!(validate_api_v2_url(good));
        let c = SoundCloudClient::new(None);
        for bad in ["http://api-v2.soundcloud.com/", "https://api-v2.soundcloud.com:443/",
                    "https://api-v2.soundcloud.com./", "https://api-v2.soundcloud.com.example/",
                    "https://guest@api-v2.soundcloud.com/", "https://@api-v2.soundcloud.com/"] {
            assert!(!validate_api_v2_url(bad));
            assert!(matches!(c.get_json(bad, true), Err(NetError::Parse(_))));
            assert!(matches!(c.my_feed(Some(bad)), Err(NetError::Parse(_))));
            assert!(parse_track_page(&serde_json::json!({"next_href": bad})).next.is_none());
        }
    }

    #[test]
    fn anonymous_api_never_sends_stored_token_and_redirects_are_not_followed() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CLIENT_ID_FILE), "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345").unwrap();
        let mut c = SoundCloudClient::new(Some(dir.path()));
        c.route_test_api(addr);
        c.set_token(Some("fixture-only".into()));
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&socket);
            let mut request = String::new();
            loop {
                if reader.read_line(&mut request).unwrap() == 0 || request.ends_with("\r\n\r\n") { break; }
            }
            assert!(!request.to_ascii_lowercase().contains("authorization:"));
            socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: /ignored\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        assert!(matches!(c.get_json(&format!("{API_BASE}/anonymous"), false),
            Err(NetError::Network(ref status)) if status.starts_with("HTTP 302")));
        server.join().unwrap();
        assert!(c.has_token());
    }

    #[test]
    fn media_references_include_init_and_preserve_signed_origin() {
        let base = "https://media.example/dir/list.m3u8";
        let origin = parse_media_url(base).unwrap();
        for good in ["part.m4s", "../other/part.m4s", "https://a.sndcdn.com/s.m4s",
                     "https://edge.soundcloud.cloud/s.m4s"] {
            assert!(media_reference(&origin,good,&origin).is_ok());
        }
        for bad in ["http://media.example/part", "//unrelated.example/part", "https://user@media.example/part",
                    "//localhost/part", "//127.0.0.1/part", "//[::1]/part",
                    "//[::ffff:127.0.0.1]/part", "//10.0.0.1/part",
                    "//192.168.0.1/part", "//172.20.0.1/part", "//169.254.0.1/part",
                    "//0.0.0.0/part", "//[::]/part", "//[fc00::1]/part", "//[fe80::1]/part"] {
            assert!(media_reference(&origin,bad,&origin).is_err());
            let with_init = format!("#EXTM3U\n#EXT-X-MAP:URI=\"{bad}\"\n#EXTINF:1,\nok.m4s");
            assert!(parse_m3u8(base,&with_init).is_err());
        }
        assert!(small_cdn_url("https://i1.sndcdn.com/image.jpg",true).is_ok());
        assert!(small_cdn_url("https://a.soundcloud.com/image.jpg",true).is_ok());
        assert!(small_cdn_url("https://a.soundcloud.com/wave.json",false).is_err());
        assert!(small_cdn_url("https://sndcdn.com:443/wave.json",false).is_err());
    }

    #[test]
    fn timeline_caps_duration_before_adding() {
        let p = parse_m3u8("https://cdn.example/pl", "#EXTM3U\n#EXTINF:1e308,\na\n#EXTINF:1,\nb").unwrap();
        assert_eq!(p.segments[0].duration_ms, 86_400_000);
        assert_eq!(p.segments[1].start_ms, 86_400_000);
        assert_eq!(p.total_ms, 86_401_000);
    }

    #[test]
    fn reply_budget_is_shared_across_the_entire_page() {
        use serde_json::json;
        let page = json!({"collection": (1..=101u64).map(|i| json!({
            "id": i, "replies": (1..=50).map(|j| json!({"id":i*100+j})).collect::<Vec<_>>()
        })).collect::<Vec<_>>()});
        assert_eq!(parse_comments_page(&page).comments.len(), MAX_ITEMS);
    }

    #[test]
    fn http_body_limit_is_applied_to_decoded_bytes() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        // Both fixtures are small; the gzip fixture expands to 64 harmless text bytes.
        let gzip: &[u8] = &[31, 139, 8, 0, 0, 0, 0, 0, 2, 10, 139, 136, 160, 12, 0, 0, 123, 171, 42, 242, 64, 0, 0, 0];
        for (payload, encoding, limit) in [(&b"12345"[..],"",4u64), (gzip,"Content-Encoding: gzip\r\n",32)] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut s,_) = listener.accept().unwrap();
                let mut incoming = [0; 1024];
                let _ = s.read(&mut incoming).unwrap();
                write!(s, "HTTP/1.1 200 OK\r\n{encoding}Content-Length: {}\r\nConnection: close\r\n\r\n",payload.len()).unwrap();
                s.write_all(payload).unwrap();
            });
            let agent = ureq::Agent::new_with_config(ureq::Agent::config_builder().proxy(None).build());
            let mut resp = agent.get(format!("http://{addr}/fixture")).call().unwrap();
            assert!(read_bytes(resp.body_mut(),limit).is_err());
            server.join().unwrap();
        }
    }

    #[test]
    fn m3u8_parses_init_segments_and_timeline() {
        let pl = parse_m3u8("https://cdn.example/aac_96k/playlist.m3u8?token=a", M3U8).unwrap();
        assert_eq!(pl.init.as_deref(), Some("https://cdn.example/aac_96k/init.mp4?expires=1"));
        assert_eq!(pl.segments.len(), 3);
        assert_eq!(pl.segments[0].url, "https://cdn.example/aac_96k/data000.m4s?x=1");
        assert_eq!(pl.segments[0].duration_ms, 10_008);
        assert_eq!(pl.segments[0].start_ms, 0);
        assert_eq!(pl.segments[1].url, "https://cdn.example/aac_96k/data001.m4s");
        assert_eq!(pl.segments[1].start_ms, 10_008);
        assert_eq!(pl.segments[2].url, "https://cdn.example/abs/data002.m4s");
        assert_eq!(pl.segments[2].start_ms, 20_008);
        assert_eq!(pl.total_ms, 29_508);
        assert!(!pl.encrypted);
    }

    #[test]
    fn m3u8_detects_encryption_and_rejects_garbage() {
        let enc = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\na.m4s\n";
        assert!(parse_m3u8("https://x/p.m3u8", enc).unwrap().encrypted);
        let clear = "#EXTM3U\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:4,\na.m4s\n";
        assert!(!parse_m3u8("https://x/p.m3u8", clear).unwrap().encrypted);
        assert!(parse_m3u8("https://x/p.m3u8", "not a playlist").is_err());
        assert!(parse_m3u8("https://x/p.m3u8", "#EXTM3U\n#EXT-X-ENDLIST\n").is_err());
        assert!(parse_m3u8("https://x/p.m3u8", "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\na.m3u8\n").is_err());
        assert!(parse_m3u8("not a url", "#EXTM3U\n#EXTINF:1,\na.m4s\n").is_err());
    }

    #[test]
    fn seek_point_maps_to_segment_start() {
        let plan = StreamPlan {
            track: TrackId(1),
            kind: StreamKind::Hls {
                init: None,
                segments: vec![
                    HlsSegment { url: "0".into(), duration_ms: 10_000, start_ms: 0 },
                    HlsSegment { url: "1".into(), duration_ms: 10_000, start_ms: 10_000 },
                    HlsSegment { url: "2".into(), duration_ms: 10_000, start_ms: 20_000 },
                ],
            },
            preset: "aac_96k".into(),
            mime: "audio/mp4".into(),
            total_ms: 30_000,
        };
        assert_eq!(plan.seek_point(0), (0, 0, 0));
        assert_eq!(plan.seek_point(9_999), (0, 9_999, 0));
        assert_eq!(plan.seek_point(10_000), (10_000, 0, 1));
        assert_eq!(plan.seek_point(12_345), (10_000, 2_345, 1));
        assert_eq!(plan.seek_point(25_000), (20_000, 5_000, 2));
        assert_eq!(plan.seek_point(99_999), (20_000, 9_999, 2));
        let prog = StreamPlan { track: TrackId(2), kind: StreamKind::Progressive { url: "u".into() }, preset: "mp3".into(), mime: "audio/mpeg".into(), total_ms: 30_000 };
        assert_eq!(prog.seek_point(12_345), (0, 12_345, 0));
        assert_eq!(prog.seek_point(99_999), (0, 30_000, 0));
    }

    #[test]
    fn client_id_extraction_finds_exact_32_char_literal() {
        let js = r#"function x(){return {client_id:"wWpjnJprPZHR7iMxKjkXiVEcOEGPrC6t",foo:1}}"#;
        assert_eq!(extract_client_id_from_js(js).as_deref(), Some("wWpjnJprPZHR7iMxKjkXiVEcOEGPrC6t"));
        let js2 = r#"a.get("client_id"); var q = {client_id: 'ABCDEFGHIJKLMNOPQRSTUVWXYZ012345'};"#;
        assert_eq!(extract_client_id_from_js(js2).as_deref(), Some("ABCDEFGHIJKLMNOPQRSTUVWXYZ012345"));
        assert_eq!(extract_client_id_from_js("client_id: \"short\""), None);
        assert_eq!(extract_client_id_from_js("client_id: n(4).get(\"client_id\")"), None);
        let mut too_long = String::from("client_id:\"");
        too_long.push_str(&"A".repeat(33));
        too_long.push('"');
        assert_eq!(extract_client_id_from_js(&too_long), None);
    }

    #[test]
    fn script_urls_are_extracted_without_duplicates() {
        let html = r#"<script src="https://a-v2.sndcdn.com/assets/0-abc.js"></script><script src='https://a-v2.sndcdn.com/assets/1-def.js'></script><script src="https://a-v2.sndcdn.com/assets/0-abc.js"></script>"#;
        let urls = extract_script_urls(html);
        assert_eq!(urls, vec!["https://a-v2.sndcdn.com/assets/0-abc.js", "https://a-v2.sndcdn.com/assets/1-def.js"]);
        assert!(extract_script_urls("nothing here").is_empty());
    }

    #[test]
    fn access_classification_covers_full_preview_drm_and_unavailable() {
        let full = json!({"streamable": true, "policy": "ALLOW", "media": {"transcodings": [
            {"preset": "aac_160k", "snipped": false, "format": {"protocol": "hls", "mime_type": "audio/mp4"}},
            {"preset": "abr_sq", "snipped": false, "format": {"protocol": "hls", "mime_type": "audio/mpegurl"}}
        ]}});
        assert_eq!(classify_access(&full), TrackAccess::Full);

        let preview = json!({"streamable": true, "policy": "SNIP", "media": {"transcodings": [
            {"preset": "mp3_1_0", "snipped": true, "format": {"protocol": "hls", "mime_type": "audio/mpeg"}},
            {"preset": "mp3_1_0", "snipped": true, "format": {"protocol": "progressive", "mime_type": "audio/mpeg"}}
        ]}});
        assert_eq!(classify_access(&preview), TrackAccess::PreviewOnly);

        let drm = json!({"streamable": true, "policy": "ALLOW", "media": {"transcodings": [
            {"preset": "aac_160k", "snipped": false, "format": {"protocol": "cbc-encrypted-hls", "mime_type": "audio/mp4"}}
        ]}});
        assert_eq!(classify_access(&drm), TrackAccess::DrmProtected);

        let blocked = json!({"streamable": false, "policy": "BLOCK", "media": {"transcodings": []}});
        assert_eq!(classify_access(&blocked), TrackAccess::Unavailable);
        let failed = json!({"streamable": true, "state": "failed", "media": {"transcodings": []}});
        assert_eq!(classify_access(&failed), TrackAccess::Unavailable);
        let mixed = json!({"streamable": true, "policy": "ALLOW", "media": {"transcodings": [
            {"preset": "aac_160k", "snipped": false, "format": {"protocol": "cbc-encrypted-hls"}},
            {"preset": "mp3_1_0", "snipped": true, "format": {"protocol": "progressive"}}
        ]}});
        assert_eq!(classify_access(&mixed), TrackAccess::PreviewOnly);
    }

    #[test]
    fn track_parsing_handles_real_shape_and_missing_fields() {
        let v = json!({
            "id": 88335161,
            "title": "Get Lucky [Original Version] - Daft Punk",
            "user": {"id": 42, "username": "DJ KB", "avatar_url": "https://i1.sndcdn.com/avatars-1-large.jpg"},
            "artwork_url": null,
            "full_duration": 246381,
            "duration": 246381,
            "permalink_url": "https://soundcloud.com/x/get-lucky",
            "genre": "Disco",
            "description": null,
            "playback_count": 12345,
            "likes_count": 600,
            "created_at": "2013-04-19T00:00:00Z",
            "streamable": true,
            "policy": "ALLOW",
            "waveform_url": "https://wave.sndcdn.com/x_m.json",
            "media": {"transcodings": [{"preset": "aac_96k", "snipped": false, "format": {"protocol": "hls", "mime_type": "audio/mp4; codecs=\"mp4a.40.2\""}}]}
        });
        let t = parse_track(&v);
        assert_eq!(t.id, TrackId(88335161));
        assert_eq!(t.title, "Get Lucky [Original Version] - Daft Punk");
        assert_eq!(t.artist, "DJ KB");
        assert_eq!(t.duration_ms, 246381);
        assert_eq!(t.artwork_url.as_deref(), Some("https://i1.sndcdn.com/avatars-1-large.jpg"));
        assert_eq!(t.artwork_hd().as_deref(), Some("https://i1.sndcdn.com/avatars-1-t500x500.jpg"));
        assert_eq!(t.access, TrackAccess::Full);
        assert_eq!(t.genre.as_deref(), Some("Disco"));
        assert_eq!(t.likes_count, Some(600));

        let bare = parse_track(&json!({"id": 1}));
        assert_eq!(bare.title, "Untitled");
        assert_eq!(bare.artist, "Unknown artist");
        assert_eq!(bare.access, TrackAccess::Unavailable);
        assert_eq!(bare.duration_ms, 0);
    }

    #[test]
    fn playlist_and_user_parsing() {
        let pl = parse_playlist(&json!({
            "id": 5, "title": "Mix", "user": {"username": "lo"}, "track_count": 2,
            "permalink_url": "https://soundcloud.com/lo/sets/mix", "is_album": false,
            "tracks": [
                {"id": 1, "title": "A", "duration": 1000, "user": {"username": "x"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}},
                {"id": 2, "title": "B", "duration": 2000, "user": {"username": "y"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}},
                {}
            ]
        }));
        assert_eq!(pl.id, PlaylistId(5));
        assert_eq!(pl.title, "Mix");
        assert_eq!(pl.track_count, 2);
        assert_eq!(pl.tracks.len(), 2);
        assert_eq!(pl.duration_ms, 3000);
        assert_eq!(pl.artist, "lo");
        let u = parse_user(&json!({"id": 9, "username": "lo", "full_name": "", "followers_count": 10}));
        assert_eq!(u.id, UserId(9));
        assert_eq!(u.full_name, None);
        assert_eq!(u.followers_count, Some(10));
    }

    #[test]
    fn track_page_keeps_next_href_and_filters_non_tracks() {
        let page_json = json!({
            "collection": [
                {"kind": "track", "id": 1, "title": "A", "duration": 10, "user": {"username": "u"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}},
                {"kind": "playlist", "id": 2, "title": "not a track"}
            ],
            "next_href": "https://api-v2.soundcloud.com/search/tracks?offset=1"
        });
        let page = parse_track_page(&page_json);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.next.as_deref(), Some("https://api-v2.soundcloud.com/search/tracks?offset=1"));

        let likes_json = json!({
            "collection": [
                {"kind": "like", "created_at": "2024-01-01T00:00:00Z", "track": {"id": 3, "title": "Liked", "duration": 500, "user": {"username": "u"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}}},
                {"kind": "like", "track": null},
                {"kind": "playlist", "id": 4, "title": "not a track"}
            ]
        });
        let likes = parse_track_page(&likes_json);
        assert_eq!(likes.items.len(), 1);
        assert_eq!(likes.items[0].id, TrackId(3));
        assert_eq!(likes.items[0].title, "Liked");
    }

    #[test]
    fn urlencode_and_client_id_injection() {
        assert_eq!(urlencode("daft punk & more"), "daft%20punk%20%26%20more");
        assert_eq!(SoundCloudClient::with_client_id("https://a/b?x=1", "CID"), "https://a/b?x=1&client_id=CID");
        assert_eq!(SoundCloudClient::with_client_id("https://a/b", "CID"), "https://a/b?client_id=CID");
        assert_eq!(SoundCloudClient::with_client_id("https://a/b?client_id=OLD", "CID"), "https://a/b?client_id=OLD");
    }

    #[test]
    fn profile_url_normalises_usernames_and_links() {
        assert_eq!(profile_url("daftpunk").as_deref(), Some("https://soundcloud.com/daftpunk"));
        assert_eq!(profile_url(" @lo-fi ").as_deref(), Some("https://soundcloud.com/lo-fi"));
        assert_eq!(profile_url("soundcloud.com/artist").as_deref(), Some("https://soundcloud.com/artist"));
        assert_eq!(
            profile_url("https://soundcloud.com/artist?si=abc").as_deref(),
            Some("https://soundcloud.com/artist?si=abc")
        );
        assert_eq!(profile_url("   "), None);
        assert_eq!(profile_url("two words"), None);
        assert_eq!(profile_url("soundcloud.com"), None);
    }

    #[test]
    fn chart_and_following_parsers_handle_real_shapes() {
        let chart = json!({
            "collection": [
                {"track": {"id": 11, "title": "Hit", "duration": 1000, "user": {"username": "a"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}}, "score": 99},
                {"id": 12, "title": "Bare", "duration": 2000, "user": {"username": "b"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}},
                {"track": {"id": 0, "title": "broken"}}
            ]
        });
        let tracks = parse_chart_tracks(&chart);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].id, TrackId(11));
        assert_eq!(tracks[0].title, "Hit");
        assert_eq!(tracks[1].id, TrackId(12));
        assert!(parse_chart_tracks(&json!({"collection": null})).is_empty());
    }

    #[test]
    fn http_error_mapping() {
        assert_eq!(NetError::from(ureq::Error::StatusCode(401)), NetError::Auth);
        assert_eq!(NetError::from(ureq::Error::StatusCode(403)), NetError::Auth);
        assert_eq!(NetError::from(ureq::Error::StatusCode(404)), NetError::NotFound);
        assert_eq!(NetError::from(ureq::Error::StatusCode(429)), NetError::RateLimited);
        assert!(matches!(NetError::from(ureq::Error::StatusCode(500)), NetError::Network(_)));
    }

    #[test]
    fn client_starts_from_cached_id_when_present() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CLIENT_ID_FILE), "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345").unwrap();
        let c = SoundCloudClient::new(Some(dir.path()));
        assert_eq!(c.client_id().unwrap(), "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345");
        assert!(!c.has_token());
        c.set_token(Some("tok".into()));
        assert!(c.has_token());
        c.set_token(Some("   ".into()));
        assert!(!c.has_token());
    }

    #[test]
    fn social_writes_require_oauth_and_metadata_populates_page_fields() {
        let c = SoundCloudClient::new(None);
        assert_eq!(c.set_track_repost(TrackId(1), true), Err(NetError::Auth));
        assert_eq!(c.set_track_like(UserId(2), TrackId(1), false), Err(NetError::Auth));
        assert_eq!(c.set_following(UserId(2), true), Err(NetError::Auth));
        let t = parse_track(&serde_json::json!({
            "id": 3, "user": {"id": 7, "avatar_url": "avatar", "city": "Kyiv",
            "followers_count": 11, "track_count": 2}, "reposts_count": 5, "comment_count": 8
        }));
        assert_eq!((t.artist_followers, t.artist_tracks_count, t.reposts_count, t.comment_count), (Some(11), Some(2), Some(5), Some(8)));
        assert_eq!((t.artist_avatar.as_deref(), t.artist_city.as_deref()), (Some("avatar"), Some("Kyiv")));
        assert_eq!(parse_playlist(&serde_json::json!({"release_date":"2020-08-11"})).created_at.as_deref(), Some("2020-08-11"));
    }

    #[test]
    fn rejected_token_is_marked_and_reset_by_set_token() {
        let c = SoundCloudClient::new(None);
        c.set_token(Some("tok".into()));
        assert!(c.has_token());
        assert_eq!(c.reject_token(&c.require_token().unwrap()), NetError::TokenRejected);
        assert!(!c.has_token());
        assert!(matches!(c.require_token(), Err(NetError::TokenRejected)));
        c.set_token(Some("new".into()));
        assert!(c.has_token());
        assert_eq!(c.require_token().unwrap().as_str(), "new");
        c.set_token(None);
        assert!(!c.has_token());
        assert!(matches!(c.require_token(), Err(NetError::Auth)));
    }

    #[test]
    fn stale_rejection_and_clear_cannot_affect_new_generation() {
        let c = SoundCloudClient::new(None);
        c.set_token(Some("fixture-a".into()));
        let a = c.require_token().unwrap();
        c.set_token(Some("fixture-b".into()));
        assert_eq!(c.reject_token(&a), NetError::Auth);
        assert!(!c.token_rejected());
        assert_eq!(c.credential_state(), (a.generation + 1, true, false));
        let b = c.require_token().unwrap();
        assert_eq!(b.as_str(), "fixture-b");
        assert_eq!(c.reject_token(&b), NetError::TokenRejected);
        let rejected = c.rejected_token_generation().unwrap();
        assert_eq!(c.credential_state(), (rejected, false, true));
        // Re-login using the same token also starts a distinct generation.
        c.set_token(Some("fixture-b".into()));
        assert_eq!(c.reject_token(&b), NetError::Auth);
        assert!(!c.clear_if_rejected(rejected));
        assert!(c.has_token());
        let current = c.require_token().unwrap();
        assert_eq!(c.reject_token(&current), NetError::TokenRejected);
        let generation = c.rejected_token_generation().unwrap();
        assert!(c.clear_if_rejected(generation));
        assert!(!c.token_rejected());
        assert!(!c.has_token());
        assert!(c.oauth_token().is_none());
    }

    #[test]
    fn social_put_delete_send_authenticated_requests_to_exact_resources() {
        use std::io::{BufRead, BufReader, Write};
        use std::net::TcpListener;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CLIENT_ID_FILE), "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345").unwrap();
        let mut c = SoundCloudClient::new(Some(dir.path()));
        c.set_token(Some("fixture-only".into()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        c.route_test_api(listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..6 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let mut parts = line.split_whitespace();
                let method = parts.next().unwrap().to_string();
                let path = parts.next().unwrap().split('?').next().unwrap().to_string();
                let mut auth = false;
                loop {
                    line.clear();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                    if line.trim().eq_ignore_ascii_case("Authorization: OAuth fixture-only") { auth = true; }
                }
                seen.push((method, path, auth));
                stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
            }
            seen
        });
        let targets = [(SocialTarget::Like(UserId(11), TrackId(7)), "/users/11/track_likes/7"),
                       (SocialTarget::Repost(TrackId(7)), "/me/track_reposts/7"),
                       (SocialTarget::Follow(UserId(11)), "/me/followings/11")];
        let mut expected = Vec::new();
        for (target, path) in targets {
            for (on, method) in [(true, "PUT"), (false, "DELETE")] {
                c.set_social_at(API_BASE, target, on).unwrap();
                expected.push((method.to_owned(), path.to_owned(), true));
            }
        }
        assert_eq!(server.join().unwrap(), expected);
    }

    #[test]
    fn public_request_retries_anonymously_after_rejected_token() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CLIENT_ID_FILE), "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen_server = seen.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap();
                let request = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let has_auth = request.contains("authorization:");
                seen_server.lock().unwrap().push(has_auth);
                let response = if has_auth {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
                };
                stream.write_all(response.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        let mut c = SoundCloudClient::new(Some(dir.path()));
        c.set_token(Some("expired".into()));
        c.route_test_api(addr);
        let v = c.get_viewer_json(&format!("{API_BASE}/public")).unwrap();
        assert_eq!(v["ok"], true);
        assert!(!c.has_token());
        let headers = seen.lock().unwrap().clone();
        assert_eq!(headers, vec![true, false]);
        server.join().unwrap();

        // Authenticated requests surface TokenRejected instead of retrying anonymously.
        c.set_token(Some("expired-again".into()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            stream
                .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        });
        c.route_test_api(addr);
        let err = c.get_json(&format!("{API_BASE}/me"), true).unwrap_err();
        assert_eq!(err, NetError::TokenRejected);
        assert!(!c.has_token());
        server.join().unwrap();
    }

    #[test]
    fn pagination_follows_next_href_for_three_pages() {
        let calls = std::cell::RefCell::new(Vec::<Option<String>>::new());
        let items = collect_pages::<u32, _>(
            |next| {
                calls.borrow_mut().push(next.map(str::to_string));
                let start = match next {
                    None => 0,
                    Some("page2") => 2,
                    Some("page3") => 4,
                    Some(other) => return Err(NetError::Parse(format!("unexpected next {other}"))),
                };
                let page = Page {
                    items: (start..start + 2).collect(),
                    next: match start {
                        0 => Some("page2".into()),
                        2 => Some("page3".into()),
                        _ => None,
                    },
                };
                Ok(page)
            },
            Duration::ZERO,
            10,
            100,
        )
        .unwrap();
        assert_eq!(items, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(*calls.borrow(), vec![None, Some("page2".into()), Some("page3".into())]);
    }

    #[test]
    fn pagination_respects_page_and_item_limits() {
        let mut page = 0;
        let items = collect_pages::<u32, _>(
            |_| {
                page += 1;
                Ok(Page { items: vec![page; 2], next: Some(format!("p{page}")) })
            },
            Duration::ZERO,
            3,
            100,
        )
        .unwrap();
        assert_eq!(items.len(), 6);
        assert_eq!(page, 3);

        let items = collect_pages::<u32, _>(
            |_| Ok(Page { items: vec![7, 8, 9], next: Some("same".into()) }),
            Duration::ZERO,
            10,
            2,
        )
        .unwrap();
        assert_eq!(items, vec![7, 8]);

        // A repeated next_href must not loop.
        let calls = std::cell::RefCell::new(0);
        let items = collect_pages::<u32, _>(
            |_| {
                *calls.borrow_mut() += 1;
                Ok(Page { items: vec![1], next: Some("loop".into()) })
            },
            Duration::ZERO,
            10,
            100,
        )
        .unwrap();
        assert_eq!(items, vec![1, 1]);
        assert_eq!(*calls.borrow(), 2);
    }

    #[test]
    fn playlist_likes_parse_and_library_dedupe() {
        let likes_json = json!({
            "collection": [
                {"kind": "playlist_like", "playlist": {"id": 10, "title": "Liked 1", "user": {"username": "x"}, "tracks": []}},
                {"kind": "playlist_like", "playlist": null},
                {"kind": "playlist_like", "playlist": {"id": 11, "title": "Liked 2", "tracks": []}},
                {"id": 12, "title": "Bare"}
            ],
            "next_href": "https://api-v2.soundcloud.com/users/1/playlist_likes?offset=3"
        });
        let page = parse_playlist_likes_page(&likes_json);
        assert_eq!(page.items.len(), 3);
        assert_eq!(page.items[0].id, PlaylistId(10));
        assert_eq!(page.items[2].id, PlaylistId(12));
        assert_eq!(page.next.as_deref(), Some("https://api-v2.soundcloud.com/users/1/playlist_likes?offset=3"));

        let mk = |id: u64, title: &str| Playlist {
            id: PlaylistId(id),
            title: title.into(),
            ..Playlist::default()
        };
        let merged = merge_library_playlists(
            vec![mk(1, "Own"), mk(2, "Shared")],
            vec![mk(2, "Liked dup"), mk(3, "Liked"), mk(0, "Broken")],
            vec![mk(1, "Album dup"), mk(4, "Album")],
        );
        let summary: Vec<(u64, &str, Option<&str>)> = merged
            .iter()
            .map(|p| (p.id.0, p.title.as_str(), p.source.as_deref()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (1, "Own", Some("own")),
                (2, "Shared", Some("own")),
                (3, "Liked", Some("liked")),
                (4, "Album", Some("album")),
            ]
        );
    }

    #[test]
    fn playlist_stub_tracks_are_hydrated_in_order() {
        let raw = vec![
            json!({"id": 1, "title": "Full track", "duration": 1000, "user": {"username": "a"}, "streamable": true, "policy": "ALLOW", "media": {"transcodings": []}}),
            json!({"id": 2}),
            json!({"id": 3, "title": "Metadata only, no media"}),
            json!({"id": 4, "title": "Hydration missing"}),
        ];
        assert!(!needs_hydration(&raw[0]));
        assert!(needs_hydration(&raw[1]));
        assert!(needs_hydration(&raw[2]));
        let mut fetched = std::collections::HashMap::new();
        fetched.insert(
            2,
            Track { id: TrackId(2), title: "Hydrated two".into(), duration_ms: 2000, streamable: true, access: TrackAccess::Full, ..Track::default() },
        );
        fetched.insert(
            3,
            Track { id: TrackId(3), title: "Hydrated three".into(), duration_ms: 3000, streamable: true, access: TrackAccess::Full, ..Track::default() },
        );
        let merged = merge_playlist_tracks(&raw, &fetched);
        let titles: Vec<&str> = merged.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, vec!["Full track", "Hydrated two", "Hydrated three"]);
        assert_eq!(merged[1].duration_ms, 2000);
    }

    #[test]
    fn comments_page_parses_threaded_replies() {
        let v = json!({
            "collection": [
                {"id": 100, "body": "First!", "timestamp": 12500, "created_at": "2026-12-01T10:00:00Z",
                 "user": {"username": "alice", "avatar_url": "https://i1.sndcdn.com/avatars-1-large.jpg"}},
                {"id": 101, "body": "Reply", "timestamp": 43000, "created_at": "2026-12-01T10:01:00Z",
                 "user": {"username": "bob", "avatar_url": null}, "reply_to": {"id": 100}},
                {"id": 102, "body": "Top level", "timestamp": 99000, "user": {"username": "carol"}, "parent_id": 55}
            ],
            "next_href": "https://api-v2.soundcloud.com/tracks/9/comments?cursor=abc"
        });
        let page = parse_comments_page(&v);
        assert_eq!(page.comments.len(), 3);
        assert_eq!(page.comments[0].id, 100);
        assert_eq!(page.comments[0].username, "alice");
        assert_eq!(page.comments[0].timestamp_ms, 12_500);
        assert_eq!(page.comments[0].avatar_url.as_deref(), Some("https://i1.sndcdn.com/avatars-1-large.jpg"));
        assert_eq!(page.comments[0].parent_id, None);
        assert_eq!(page.comments[1].parent_id, Some(100));
        assert_eq!(page.comments[2].parent_id, Some(55));
        assert_eq!(page.next_href.as_deref(), Some("https://api-v2.soundcloud.com/tracks/9/comments?cursor=abc"));
        assert!(parse_comments_page(&json!({"collection": []})).next_href.is_none());
    }

    #[test]
    fn comment_reply_mentions_and_track_author_are_parsed() {
        // Shape observed live from api-v2 `/tracks/{id}/comments?threaded=1&filter_replies=0`:
        // flat items with `user_id` and no `parent_id`/`replies`; replies carry `@handle: ...`.
        let v = json!({
            "collection": [
                {"id": 201, "body": "root by owner", "timestamp": 1000, "user_id": 4000,
                 "user": {"id": 4000, "username": "trackowner", "avatar_url": ""}},
                {"id": 202, "body": "@trackowner: nice drop", "timestamp": 1300, "user_id": 5000,
                 "user": {"id": 5000, "username": "listener"}},
                {"id": 203, "body": "@someone-else no colon", "timestamp": 2500,
                 "user": {"id": 5001, "username": "other"}},
                {"id": 204, "body": "Self reply", "timestamp": 3000,
                 "user": {"id": 4000, "username": "trackowner"}, "self_reply": true}
            ]
        });
        let page = parse_comments_page_for_track(&v, Some(4000));
        assert_eq!(page.comments.len(), 4);
        assert_eq!(page.comments[0].user_id, Some(4000));
        assert!(page.comments[0].is_track_author);
        assert!(!page.comments[0].is_reply);
        assert_eq!(page.comments[1].user_id, Some(5000));
        assert!(!page.comments[1].is_track_author);
        assert!(page.comments[1].is_reply);
        assert_eq!(page.comments[1].reply_to.as_deref(), Some("trackowner"));
        assert_eq!(page.comments[1].parent_id, None);
        assert_eq!(page.comments[2].reply_to.as_deref(), Some("someone-else"));
        assert!(page.comments[2].is_reply);
        assert!(page.comments[3].is_reply);
        assert!(page.comments[3].is_track_author);
        assert_eq!(page.comments[0].avatar_url, None);

        assert_eq!(extract_reply_handle("@alice hello"), Some("alice".into()));
        assert_eq!(extract_reply_handle("  @bob-1: hi"), Some("bob-1".into()));
        assert_eq!(extract_reply_handle("@"), None);
        assert_eq!(extract_reply_handle("no mention @alice"), None);
    }

    #[test]
    fn nested_comment_replies_get_parent_id_and_reply_to() {
        let v = json!({
            "collection": [
                {"id": 300, "body": "parent", "timestamp": 500,
                 "user": {"id": 1, "username": "alice"},
                 "replies": [
                    {"id": 301, "body": "child", "timestamp": 900,
                     "user": {"id": 2, "username": "bob"},
                     "replies": [{"id": 302, "body": "grandchild", "timestamp": 1200,
                                  "user": {"id": 3, "username": "carol"}}]}
                 ]}
            ]
        });
        let page = parse_comments_page_for_track(&v, Some(1));
        assert_eq!(page.comments.len(), 3);
        assert_eq!(page.comments[0].id, 300);
        assert!(page.comments[0].is_track_author);
        assert_eq!(page.comments[1].id, 301);
        assert_eq!(page.comments[1].parent_id, Some(300));
        assert_eq!(page.comments[1].reply_to.as_deref(), Some("alice"));
        assert!(page.comments[1].is_reply);
        assert_eq!(page.comments[2].id, 302);
        assert_eq!(page.comments[2].parent_id, Some(301));
        assert_eq!(page.comments[2].reply_to.as_deref(), Some("bob"));
    }

    #[test]
    fn waveform_downsample_produces_120_canonical_bars() {
        // 1800 samples, peak 30000 in the middle, negative amplitudes included.
        let mut samples = vec![0.0f64; 1800];
        for (i, s) in samples.iter_mut().enumerate() {
            *s = ((i as f64) * 0.05).sin() * 5000.0;
        }
        samples[900] = -30_000.0;
        let bars = downsample_waveform(&samples, WAVEFORM_BARS);
        assert_eq!(bars.len(), 120);
        assert!(bars.iter().all(|b| *b <= 100));
        assert_eq!(*bars.iter().max().unwrap(), 100);
        // The peak bucket sits in the middle of the array.
        assert_eq!(bars[60], 100);
        // Quiet edges stay low.
        assert!(bars[0] < 40);

        assert_eq!(downsample_waveform(&[], 120), vec![0u8; 120]);
        assert_eq!(downsample_waveform(&[0.0; 1800], 120), vec![0u8; 120]);
        assert!(downsample_waveform(&[1.0, 2.0], 0).is_empty());
        // Fewer samples than bars still yields exactly 120 bars.
        assert_eq!(downsample_waveform(&[1.0, 2.0, 3.0], 120).len(), 120);
    }

    #[test]
    fn waveform_samples_extraction_accepts_ints_and_floats() {
        let v = json!({"samples": [0, 12.5, -400, "skip"]});
        assert_eq!(waveform_samples(&v), vec![0.0, 12.5, -400.0]);
        assert!(waveform_samples(&json!({})).is_empty());
    }
}
