//! A bounded, best-effort Home assembled from SoundCloud metadata. System mixes have
//! string IDs and contain track stubs; hydrate their IDs only when a listener opens one.
use std::collections::HashSet;
use std::time::{Duration, Instant};

use rc_core::{Playlist, Track, User, UserId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{parse_playlist, parse_track, parse_user, NetError, SoundCloudClient, API_BASE};

const SHELVES: usize = 12;
const CARDS: usize = 20;
const ARTISTS: usize = 8;
const MIX_TRACKS: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HomeFeed {
    pub shelves: Vec<HomeShelf>,
    pub new_tracks_artists: Vec<User>,
    pub suggested_artists: Vec<User>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HomeShelf {
    pub title: String,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
    pub mixes: Vec<HomeMix>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HomeMix {
    pub id: String,
    pub title: String,
    pub artwork_url: Option<String>,
    pub track_ids: Vec<u64>,
}

fn collection(v: &Value) -> &[Value] {
    v.as_array().or_else(|| v["collection"].as_array()).map(Vec::as_slice).unwrap_or_default()
}

fn label(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn valid_id(v: &Value) -> bool {
    v["id"].as_u64().is_some_and(|id| id > 0)
}

fn artist(v: &Value) -> Option<User> {
    (valid_id(v) && label(&v["username"]).is_some()).then(|| parse_user(v))
}

fn add_artist(out: &mut Vec<User>, user: User) {
    if out.len() < ARTISTS && user.id.0 != 0 && !out.iter().any(|u| u.id == user.id) {
        out.push(user);
    }
}

fn mix_ids(iter: impl Iterator<Item = u64>) -> Vec<u64> {
    let mut seen = HashSet::new();
    iter.filter(|id| *id > 0 && seen.insert(*id)).take(MIX_TRACKS).collect()
}

fn system_mix(item: &Value) -> Option<HomeMix> {
    let id = label(&item["id"]).or_else(|| label(&item["urn"]))?;
    let title = label(&item["title"])?;
    let track_ids = mix_ids(collection(&item["tracks"]).iter().filter_map(|t| t["id"].as_u64()));
    if track_ids.is_empty() {
        return None;
    }
    Some(HomeMix {
        id: id.into(),
        title: title.into(),
        artwork_url: label(&item["artwork_url"]).or_else(|| label(&item["calculated_artwork_url"])).map(str::to_owned),
        track_ids,
    })
}

fn parse_mixed(v: &Value, feed: &mut HomeFeed, from_selections: &mut Vec<User>) {
    let mut tracks = HashSet::new();
    let mut playlists = HashSet::new();
    let mut mixes = HashSet::new();
    for group in collection(v).iter().take(SHELVES) {
        let Some(title) = label(&group["title"]) else { continue };
        let mut shelf = HomeShelf { title: title.into(), ..Default::default() };
        for item in collection(&group["items"]).iter().take(CARDS) {
            match item["kind"].as_str() {
                Some("track") if valid_id(item) && label(&item["title"]).is_some() => {
                    let t = parse_track(item);
                    if tracks.insert(t.id) {
                        shelf.tracks.push(t);
                    }
                }
                Some("playlist") if valid_id(item) && label(&item["title"]).is_some() => {
                    let mut p = parse_playlist(item);
                    // Numeric playlists are opened via the ordinary playlist endpoint.
                    p.tracks.clear();
                    if playlists.insert(p.id) {
                        shelf.playlists.push(p);
                    }
                }
                Some("system-playlist") => {
                    if let Some(mix) = system_mix(item) {
                        if mixes.insert(mix.id.clone()) {
                            shelf.mixes.push(mix);
                        }
                    }
                }
                Some("user") => {
                    if let Some(user) = artist(item) {
                        add_artist(from_selections, user);
                    }
                }
                _ => {}
            }
        }
        if !shelf.tracks.is_empty() || !shelf.playlists.is_empty() || !shelf.mixes.is_empty() {
            feed.shelves.push(shelf);
        }
    }
}

fn track_doc(entry: &Value) -> Option<&Value> {
    let v = entry.get("track").filter(|t| t.is_object()).unwrap_or(entry);
    (valid_id(v) && label(&v["title"]).is_some() && v["kind"].as_str().is_none_or(|k| k == "track")).then_some(v)
}

fn report_error(warnings: &mut Vec<String>, section: &str, err: NetError) {
    // Never put a request URI (which may include a client ID) or user-supplied data in a DTO.
    let reason = match err {
        NetError::Auth | NetError::TokenRejected => "authorization unavailable",
        NetError::NotFound => "not available",
        NetError::RateLimited => "rate limited",
        NetError::Parse(_) => "unrecognized response",
        _ => "request failed",
    };
    let message = format!("{section}: {reason}");
    if !warnings.contains(&message) {
        warnings.push(message);
    }
}

fn assemble(
    authed: bool,
    profile: Option<UserId>,
    likes: &[Track],
    followed: &[User],
    mut fetch: impl FnMut(&str, bool) -> Result<Value, NetError>,
) -> HomeFeed {
    let mut result = HomeFeed::default();
    let mut selected_artists = Vec::new();
    // A selected public profile is independent of the OAuth account. Prove the token belongs
    // to that exact profile before fetching account-scoped shelves, suggestions or stream.
    // A mismatch is a normal public-profile use case and must not invalidate the OAuth token.
    let personal = match (authed, profile.filter(|id| id.0 != 0)) {
        (true, Some(id)) => match fetch("/me", true) {
            Ok(v) => match v["id"].as_u64().filter(|value| *value != 0) {
                Some(token_id) => token_id == id.0,
                None => {
                    report_error(&mut result.warnings, "Personal account", NetError::Parse("missing account ID".into()));
                    false
                }
            },
            Err(err) => {
                report_error(&mut result.warnings, "Personal account", err);
                false
            }
        },
        _ => false,
    };
    let mut suggested_not_found = false;
    if personal {
        match fetch("/mixed-selections?variant_ids=&limit=10&linked_partitioning=1", true) {
            Ok(v) => parse_mixed(&v, &mut result, &mut selected_artists),
            Err(e) => report_error(&mut result.warnings, "Selections", e),
        }
        match fetch("/me/suggested_users?limit=8", true) {
            Ok(v) => {
                for user in collection(&v).iter().filter_map(|v| artist(v).or_else(|| artist(&v["user"]))) {
                    add_artist(&mut result.suggested_artists, user);
                }
            }
            // This optional endpoint currently returns HTTP 404 even for valid sessions.
            // Suppress only this specific unsupported-endpoint error, and only when the
            // fallback below actually yields artists.
            Err(NetError::NotFound) => suggested_not_found = true,
            Err(e) => report_error(&mut result.warnings, "Suggested artists", e),
        }
        match fetch("/stream?limit=20&linked_partitioning=1", true) {
            Ok(v) => {
                for entry in collection(&v) {
                    if entry["type"].as_str().is_some_and(|k| k.contains("repost")) {
                        continue;
                    }
                    if let Some(u) = track_doc(entry).and_then(|t| artist(&t["user"])) {
                        add_artist(&mut result.new_tracks_artists, u);
                    }
                }
            }
            Err(e) => report_error(&mut result.warnings, "Stream", e),
        }
    }
    // The supplied local/cache context might predate an account or profile switch. If an
    // OAuth session exists but did not match, use fresh public metadata for the selected
    // profile only. Never seed its Home from the unverified account's previous feed.
    let (likes, followed) = if authed && !personal { (&[][..], &[][..]) } else { (likes, followed) };
    let mut follows = Vec::new();
    let mut followed_ids = HashSet::new();
    for user in followed.iter().filter(|u| u.id.0 != 0) {
        followed_ids.insert(user.id);
        add_artist(&mut follows, user.clone());
    }
    if let Some(uid) = profile.filter(|id| id.0 != 0) {
        if follows.is_empty() {
            match fetch(&format!("/users/{}/followings?limit=8&linked_partitioning=1", uid.0), false) {
                Ok(v) => for u in collection(&v).iter().filter_map(artist) {
                    followed_ids.insert(u.id);
                    add_artist(&mut follows, u);
                },
                Err(e) => report_error(&mut result.warnings, "Following", e),
            }
        }
    }
    // This list is explicitly for artists to follow, not artists already followed.
    result.suggested_artists.retain(|u| Some(u.id) != profile && !followed_ids.contains(&u.id));
    let needs_artists = result.suggested_artists.is_empty();
    let needs_related = !result.shelves.iter().any(|s| s.title.to_ascii_lowercase().contains("more of what you like") && !s.tracks.is_empty());
    let mut seeds: Vec<Track> = likes.iter().filter(|t| t.id.0 != 0).take(12).cloned().collect();
    let mut seed_artists = Vec::new();
    if let Some(uid) = profile.filter(|id| id.0 != 0) {
        if seeds.is_empty() && (needs_related || needs_artists) {
            match fetch(&format!("/users/{}/track_likes?limit=12&linked_partitioning=1", uid.0), false) {
                Ok(v) => for t in collection(&v).iter().filter_map(track_doc).take(12) {
                    seeds.push(parse_track(t));
                    if let Some(u) = artist(&t["user"]) { add_artist(&mut seed_artists, u); }
                },
                Err(e) => report_error(&mut result.warnings, "Recent likes", e),
            }
        }
    }

    if result.new_tracks_artists.is_empty() || (seeds.is_empty() && (needs_related || needs_artists)) {
        let mut latest = Vec::new();
        // Real releases, never label every following as having a new track.
        for user in follows.iter().filter(|u| Some(u.id) != profile).take(3) {
            match fetch(&format!("/users/{}/tracks?limit=1&linked_partitioning=1", user.id.0), false) {
                Ok(v) => if let Some(t) = collection(&v).iter().find_map(track_doc) {
                    if let Some(date) = label(&t["created_at"]) {
                        latest.push((date.to_owned(), user.clone(), parse_track(t)));
                    }
                },
                Err(e) => report_error(&mut result.warnings, "Latest releases", e),
            }
        }
        latest.sort_by(|a, b| b.0.cmp(&a.0));
        if result.new_tracks_artists.is_empty() {
            for (_, user, _) in &latest {
                add_artist(&mut result.new_tracks_artists, user.clone());
            }
        }
        // Subscriptions still provide useful context for a user with no liked tracks.
        // Seed public related-track lookups from at most two verified latest-release IDs.
        if seeds.is_empty() && (needs_related || needs_artists) {
            seeds.extend(latest.into_iter().take(2).map(|(_, _, track)| track));
        }
    }

    let mut related_artists = Vec::new();
    if needs_related || needs_artists {
        let mut seen: HashSet<_> = seeds.iter().map(|t| t.id).collect();
        let mut seen_seeds = HashSet::new();
        let mut tracks = Vec::new();
        for seed in seeds.iter().filter(|t| seen_seeds.insert(t.id)).take(2) {
            match fetch(&format!("/tracks/{}/related?limit=12&linked_partitioning=1", seed.id.0), false) {
                Ok(v) => for t in collection(&v).iter().filter_map(track_doc) {
                    let parsed = parse_track(t);
                    if seen.insert(parsed.id) {
                        if needs_artists {
                            if let Some(u) = artist(&t["user"]).filter(|u| Some(u.id) != profile && !followed_ids.contains(&u.id)) {
                                add_artist(&mut related_artists, u);
                            }
                        }
                        if tracks.len() < CARDS {
                            tracks.push(parsed);
                        }
                    }
                },
                Err(e) => report_error(&mut result.warnings, "Related tracks", e),
            }
        }
        if needs_related && !tracks.is_empty() {
            if let Some(shelf) = result.shelves.iter_mut().find(|s| s.title.to_ascii_lowercase().contains("more of what you like")) {
                shelf.tracks = tracks;
            } else {
                result.shelves.insert(0, HomeShelf { title: "More of what you like".into(), tracks, ..Default::default() });
            }
        }
    }

    if needs_artists {
        // Related artists are actual discoveries, and their nested users often carry counts.
        // Never offer self or any known following as a recommendation to follow.
        for user in related_artists.iter().chain(&selected_artists).filter(|u| Some(u.id) != profile && !followed_ids.contains(&u.id)) {
            add_artist(&mut result.suggested_artists, user.clone());
        }
        for t in &seeds {
            let Some(id) = t.artist_id.filter(|id| id.0 > 0) else { continue };
            if Some(id) == profile || followed_ids.contains(&id) || t.artist.trim().is_empty() { continue; }
            let user = seed_artists.iter().chain(&related_artists).find(|u| u.id == id).cloned().unwrap_or_else(|| User {
                id, username: t.artist.clone(), avatar_url: t.avatar_url.clone(), ..Default::default()
            });
            add_artist(&mut result.suggested_artists, user);
        }
    }
    if suggested_not_found && result.suggested_artists.is_empty() {
        report_error(&mut result.warnings, "Suggested artists", NetError::NotFound);
    }
    result
}

impl SoundCloudClient {
    /// Fetch only Home metadata. Optional endpoints may return 403/404 even with a valid
    /// account: keep other sections and do not log out or rotate credentials on that basis.
    pub fn home_feed(&self, profile: Option<UserId>, likes: &[Track], followings: &[User]) -> HomeFeed {
        let deadline = Instant::now() + Duration::from_secs(15);
        // Don't make slow web-client discovery part of loading optional Home sections.
        let cid = self.cached_client_id();
        let token = self.active_token();
        assemble(token.is_some(), profile, likes, followings, |path, needs_auth| {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(NetError::Network("Home deadline reached".into()));
            }
            if needs_auth && token.is_none() { return Err(NetError::Auth); }
            let endpoint = format!("{API_BASE}{path}");
            let uri = Self::with_client_id(super::api_url(&endpoint)?, if cid.is_empty() { super::FALLBACK_CLIENT_ID } else { &cid });
            let mut req = self.agent.get(&uri).header("User-Agent", super::USER_AGENT).header("Accept", "application/json");
            // These endpoints are optional and public fallback requests must still work when
            // the configured token is invalid. Attach it only to the authenticated endpoints.
            if needs_auth {
                if let Some(t) = &token { req = req.header("Authorization", &format!("OAuth {}",t.as_str())); }
            }
            let mut resp = req.config().timeout_global(Some(remaining.min(Duration::from_secs(5)))).build().call()?;
            if !resp.status().is_success() { return Err(NetError::Network(format!("HTTP {}", resp.status()))); }
            let text = resp.body_mut().with_config().limit(super::MAX_META_BODY).read_to_string()
                .map_err(|_| NetError::Network("Could not read Home metadata".into()))?;
            serde_json::from_str(&text).map_err(|_| NetError::Parse("Invalid Home metadata".into()))
        })
    }

    /// Hydrate an opaque system-playlist's ordered stubs only on demand, in a single batch.
    pub fn home_mix_tracks(&self, ids: &[u64]) -> Result<Vec<Track>, NetError> {
        let ids = mix_ids(ids.iter().copied());
        if ids.is_empty() { return Ok(Vec::new()); }
        let mut tracks = self.fetch_tracks_by_ids(&ids)?;
        Ok(ids.iter().filter_map(|id| tracks.remove(id)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(id: u64) -> Value {
        json!({"kind":"user", "id":id, "username":format!("Artist {id}"), "followers_count":40, "track_count":7})
    }

    fn track(id: u64, artist: u64) -> Value {
        json!({"kind":"track","id":id,"title":format!("Track {id}"),"user":user(artist),
            "streamable":true,"created_at":"2026-12-01T00:00:00Z"})
    }

    #[test]
    fn actual_mixed_selections_shape_keeps_opaque_system_mix_and_numeric_playlist() {
        let v = json!({"collection":[
            {"title":"Mixed for example", "items":{"collection":[
                {"kind":"system-playlist","id":"soundcloud:system-playlists:mix-123",
                 "title":"Your mix","calculated_artwork_url":"https://example.invalid/mix.jpg",
                 "tracks":[{"id":2},{"id":1},{"id":2},{"id":0}]},
                {"kind":"playlist","id":42,"title":"A playlist","tracks":[{"id":9}]},
                {"kind":"track","id":0,"title":"Invalid"},
                track(22, 9)]}},
            {"title":"Other","items":{"collection":[track(22,9),user(8)]}},
            {"title":"Bad","items":{"collection":[{"kind":"system-playlist","id":4,"title":"Bad"}]}}
        ]});
        let mut feed = HomeFeed::default();
        let mut artists = Vec::new();
        parse_mixed(&v, &mut feed, &mut artists);
        assert_eq!(feed.shelves.len(), 1);
        let shelf = &feed.shelves[0];
        assert_eq!(shelf.mixes[0].track_ids, vec![2,1]);
        assert_eq!(shelf.mixes[0].id, "soundcloud:system-playlists:mix-123");
        assert!(shelf.mixes[0].artwork_url.is_some());
        assert_eq!(shelf.playlists[0].id.0, 42);
        assert!(shelf.playlists[0].tracks.is_empty());
        assert_eq!(shelf.tracks[0].id.0, 22);
        assert_eq!(artists[0].id.0, 8);
    }

    #[test]
    fn auth_without_suggested_endpoint_uses_related_user_data_now_and_keeps_mixes() {
        let seeds = [parse_track(&track(10, 4))];
        let follows = [parse_user(&user(5))];
        let mut calls = Vec::new();
        let f = assemble(true, Some(UserId(1)), &seeds, &follows, |path, auth| {
            calls.push((path.to_owned(), auth));
            if path == "/me" {
                assert!(auth);
                Ok(user(1))
            } else if path.starts_with("/mixed-selections") {
                Ok(json!({"collection":[{"title":"Mixed for example","items":{"collection":[
                    {"kind":"system-playlist","id":"system:mix-1","title":"Daily mix","tracks":[{"id":15}]}]}}]}))
            } else if path.starts_with("/me/suggested_users") {
                Err(NetError::NotFound)
            } else if path.starts_with("/stream?") {
                Ok(json!({"collection":[{"type":"track","track":track(55,3)},
                    {"type":"track-repost","track":track(56,7)}]}))
            } else if path.starts_with("/tracks/10/related?") {
                Ok(json!({"collection":[track(10,4),track(11,6),track(11,6),track(12,6)]}))
            } else {
                panic!("unexpected metadata call: {path}")
            }
        });
        assert_eq!(f.shelves.len(), 2);
        assert_eq!(f.shelves[0].title, "More of what you like");
        assert_eq!(f.shelves[0].tracks.iter().map(|t| t.id.0).collect::<Vec<_>>(), vec![11,12]);
        assert_eq!(f.shelves[1].mixes.len(), 1);
        assert_eq!(f.new_tracks_artists.iter().map(|u| u.id.0).collect::<Vec<_>>(), vec![3]);
        assert_eq!(f.suggested_artists[0].id.0, 6);
        assert_eq!(f.suggested_artists[0].followers_count, Some(40));
        assert!(f.warnings.is_empty(), "expected 404 is recovered by the real fallback");
        assert!(calls.iter().any(|(p, auth)| p.starts_with("/tracks/10/related?") && !auth));
    }

    #[test]
    fn public_home_uses_public_likes_and_followings_not_generic_search() {
        let f = assemble(false, Some(UserId(1)), &[], &[], |path, auth| {
            assert!(!auth, "anonymous Home must not require OAuth");
            if path.starts_with("/users/1/track_likes") {
                Ok(json!({"collection":[{"track":track(10,4)}]}))
            } else if path.starts_with("/tracks/10/related?") {
                Ok(json!({"collection":[track(10,4),track(11,6)]}))
            } else if path.starts_with("/users/1/followings?") {
                Ok(json!({"collection":[user(5),user(5),user(8)]}))
            } else if path.starts_with("/users/5/tracks?") {
                Ok(json!({"collection":[track(60,5)]}))
            } else if path.starts_with("/users/8/tracks?") {
                Ok(json!({"collection":[]}))
            } else {
                panic!("unexpected request: {path}")
            }
        });
        assert_eq!(f.shelves[0].tracks[0].id.0, 11);
        assert_eq!(f.suggested_artists.iter().map(|u| u.id.0).collect::<Vec<_>>(), vec![6,4]);
        assert!(f.suggested_artists.iter().all(|u| u.track_count == Some(7)));
        assert_eq!(f.new_tracks_artists[0].id.0, 5);
        assert_eq!(f.new_tracks_artists.len(), 1);
        assert!(f.warnings.is_empty());
    }

    #[test]
    fn empty_or_partial_responses_do_not_fabricate_tracks_or_error_warnings_with_credentials() {
        let cold = assemble(false, None, &[], &[], |_, _| panic!("no seed or account"));
        assert_eq!(cold, HomeFeed::default());
        let f = assemble(true, Some(UserId(1)), &[], &[], |path, _| {
            if path == "/me" {
                Ok(user(1))
            } else if path.starts_with("/mixed-selections") {
                Ok(json!({"collection":[{"title":"Unknown","items":{"collection":[{"kind":"user","id":0}]}}]}))
            } else if path.starts_with("/users/1/") {
                Ok(json!({"collection":[]}))
            } else {
                Err(NetError::Network("https://host.invalid/?token=SECRET".into()))
            }
        });
        assert!(f.shelves.is_empty());
        assert!(f.new_tracks_artists.is_empty());
        assert!(f.suggested_artists.is_empty());
        assert!(f.warnings.iter().all(|w| !w.contains("SECRET") && !w.contains("https://")));
        assert_eq!(f.warnings.len(), 2);
    }

    #[test]
    fn oauth_account_a_selected_public_profile_b_never_gets_a_private_home() {
        // Even supplied state may belong to A. None of these seeds may be used for B.
        let stale_likes = [parse_track(&track(99, 98))];
        let stale_followings = [parse_user(&user(97))];
        let f = assemble(true, Some(UserId(2)), &stale_likes, &stale_followings, |path, auth| {
            if path == "/me" {
                assert!(auth);
                return Ok(user(1));
            }
            assert!(!auth, "no OAuth on public B's Home requests");
            if path.starts_with("/users/2/track_likes") {
                Ok(json!({"collection":[{"track":track(20,4)}]}))
            } else if path.starts_with("/tracks/20/related?") {
                Ok(json!({"collection":[track(21,6)]}))
            } else if path.starts_with("/users/2/followings?") {
                Ok(json!({"collection":[]}))
            } else {
                panic!("unexpected account or private metadata request: {path}")
            }
        });
        assert_eq!(f.shelves.len(), 1);
        assert_eq!(f.shelves[0].title, "More of what you like");
        assert_eq!(f.shelves[0].tracks[0].id.0, 21);
        assert_eq!(f.suggested_artists[0].id.0, 6);
        assert!(f.warnings.is_empty());
    }

    #[test]
    fn unverified_oauth_id_missing_or_unavailable_only_uses_public_metadata() {
        for answer in [Ok(json!({"username":"without id"})), Err(NetError::Auth)] {
            // Even supplied state may belong to A. None of these seeds may be used for B.
        let stale_likes = [parse_track(&track(99, 98))];
        let stale_followings = [parse_user(&user(97))];
        let f = assemble(true, Some(UserId(2)), &stale_likes, &stale_followings, |path, auth| {
                if path == "/me" {
                    assert!(auth);
                    return answer.clone();
                }
                assert!(!auth && path.starts_with("/users/2/"));
                Ok(json!({"collection":[]}))
            });
            assert!(f.shelves.is_empty());
            assert!(f.suggested_artists.is_empty());
            assert!(f.new_tracks_artists.is_empty());
            assert_eq!(f.warnings.len(), 1);
            assert!(f.warnings[0].starts_with("Personal account:"));
        }
        // No selected profile: do not request a private feed merely because a token exists.
        assert_eq!(assemble(true, None, &[], &[], |_, _| panic!("no profile")), HomeFeed::default());
    }

    #[test]
    fn missing_suggested_endpoint_without_real_fallback_remains_diagnostic() {
        let f = assemble(true, Some(UserId(1)), &[], &[], |path, _| {
            if path == "/me" {
                Ok(user(1))
            } else if path.starts_with("/me/suggested_users") {
                Err(ureq::Error::StatusCode(404).into())
            } else {
                Ok(json!({"collection":[]}))
            }
        });
        assert!(f.suggested_artists.is_empty());
        assert_eq!(f.warnings, vec!["Suggested artists: not available"]);
    }

    #[test]
    fn other_suggested_errors_remain_diagnostic_even_with_fallback() {
        let seeds = [parse_track(&track(10, 4))];
        let f = assemble(true, Some(UserId(1)), &seeds, &[], |path, _| {
            if path == "/me" {
                Ok(user(1))
            } else if path.starts_with("/me/suggested_users") {
                Err(ureq::Error::StatusCode(429).into())
            } else if path.starts_with("/tracks/10/related") {
                Ok(json!({"collection":[track(11,6)]}))
            } else {
                Ok(json!({"collection":[]}))
            }
        });
        assert_eq!(f.suggested_artists[0].id.0, 6);
        assert_eq!(f.warnings, vec!["Suggested artists: rate limited"]);
    }

    #[test]
    fn subscriptions_without_likes_find_similar_artists_without_recommending_self_or_follows() {
        let follows = [parse_user(&user(5)), parse_user(&user(8))];
        let f = assemble(false, Some(UserId(1)), &[], &follows, |path, auth| {
            assert!(!auth);
            if path.starts_with("/users/1/track_likes") {
                Ok(json!({"collection":[]}))
            } else if path.starts_with("/users/5/tracks") {
                Ok(json!({"collection":[track(50,5)]}))
            } else if path.starts_with("/users/8/tracks") {
                Ok(json!({"collection":[]}))
            } else if path.starts_with("/tracks/50/related") {
                Ok(json!({"collection":[track(51,1),track(52,5),track(53,8),track(54,6)]}))
            } else {
                panic!("unexpected metadata request: {path}")
            }
        });
        assert_eq!(f.new_tracks_artists.iter().map(|u| u.id.0).collect::<Vec<_>>(), vec![5]);
        assert_eq!(f.suggested_artists.iter().map(|u| u.id.0).collect::<Vec<_>>(), vec![6]);
        assert_eq!(f.shelves[0].tracks.len(), 4);
        assert!(f.warnings.is_empty());
    }

    #[test]
    fn provider_suggestions_also_exclude_known_followings_and_self() {
        let follows = [parse_user(&user(5))];
        let f = assemble(true, Some(UserId(1)), &[], &follows, |path, _| {
            if path == "/me" {
                Ok(user(1))
            } else if path.starts_with("/mixed-selections") {
                Ok(json!({"collection":[{"title":"More of what you like","items":{"collection":[track(21,7)]}}]}))
            } else if path.starts_with("/me/suggested_users") {
                Ok(json!({"collection":[user(1),user(5),user(6)]}))
            } else if path.starts_with("/stream") {
                Ok(json!({"collection":[{"track":track(50,5)}]}))
            } else {
                panic!("unexpected request: {path}")
            }
        });
        assert_eq!(f.suggested_artists.iter().map(|u| u.id.0).collect::<Vec<_>>(), vec![6]);
        assert!(f.warnings.is_empty());
    }

    #[test]
    fn mix_hydration_ids_are_bounded_unique_ordered() {
        let ids = mix_ids([0, 2, 1, 2].into_iter().chain(3..1000));
        assert_eq!(ids.len(), MIX_TRACKS);
        assert_eq!(&ids[..3], &[2, 1, 3]);
    }
}
