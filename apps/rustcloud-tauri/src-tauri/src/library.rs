//! Tauri commands for the SoundCloud profile library, playlist pages, comments,
//! waveforms, OAuth account handling, discover feed and artwork colour extraction.

use rc_core::{Comment, CommentsPage, Playlist, PlaylistId, Track, TrackAccess, TrackId, UserId};
use rc_net::{HomeShelf, NetError, SoundCloudClient};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tauri::{Emitter, State};
use zeroize::Zeroize;

use crate::state::{sanitize_oauth_token, ProfileRef};
use crate::{color, AppState};

const FOLLOWINGS_LIMIT: usize = 24;
const DISCOVER_LIMIT: usize = 48;
/// Disk cache TTL for the profile library, playlists and feed data.
pub const LIBRARY_TTL_SECS: u64 = 30 * 60;
/// Upper bound of the in-memory artwork colour cache.
pub const COLOR_CACHE_MAX: usize = 128;
/// Number of bars returned by the waveform command.
pub const WAVEFORM_BARS: usize = rc_net::WAVEFORM_BARS;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileDto {
    pub id: u64,
    pub username: String,
    pub avatar_url: Option<String>,
    pub followers_count: Option<u64>,
    pub city: Option<String>,
    pub track_count: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProfileLibraryDto {
    pub likes: Vec<Track>,
    pub playlists: Vec<Playlist>,
    pub followings: Vec<ProfileDto>,
    #[serde(default)]
    pub errors: Vec<String>,
    /// True when the payload was served from the 30-minute disk cache.
    #[serde(default)]
    pub from_cache: bool,
}

/// SoundCloud-like Home payload: trending stream, recommendations and curated mixes/playlists.
#[derive(Clone, Debug, Serialize)]
pub struct HomeDataDto {
    pub trending: Vec<Track>,
    pub recommendations: Vec<Track>,
    pub mixes: Vec<Playlist>,
    pub playlists: Vec<Playlist>,
    pub shelves: Vec<HomeShelf>,
    pub new_tracks_artists: Vec<ProfileDto>,
    pub suggested_artists: Vec<ProfileDto>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    profile_id: Option<u64>,
    #[serde(skip)]
    authenticated: bool,
    #[serde(skip)]
    fetched_at: std::time::Instant,
}

/// FIFO-capped artwork colour cache (at most [`COLOR_CACHE_MAX`] entries).
#[derive(Default)]
pub struct ColorCache {
    map: HashMap<String, [u8; 3]>,
    order: VecDeque<String>,
}

impl ColorCache {
    pub fn get(&self, key: &str) -> Option<[u8; 3]> {
        self.map.get(key).copied()
    }

    pub fn insert(&mut self, key: String, rgb: [u8; 3]) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = rgb;
            return;
        }
        while self.map.len() >= COLOR_CACHE_MAX {
            let Some(oldest) = self.order.pop_front() else { break };
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, rgb);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AccountStatusDto {
    pub connected: bool,
    pub username: Option<String>,
    pub user_id: Option<u64>,
    pub avatar_url: Option<String>,
    pub minimize_to_tray: bool,
}

/// User-facing explanation when SoundCloud answers 401 to the stored OAuth token.
pub const OAUTH_EXPIRED_MESSAGE: &str =
    "OAuth-токен SoundCloud истёк или отклонён — войдите заново в профиле; поиск и воспроизведение работают без входа";

fn net_error(context: &str, err: NetError) -> String {
    match err {
        NetError::NotFound => format!("{context}: профиль или трек не найден в SoundCloud"),
        NetError::RateLimited => format!("{context}: SoundCloud временно ограничил запросы, попробуйте позже"),
        NetError::Auth => format!("{context}: требуется OAuth-токен SoundCloud"),
        NetError::TokenRejected => format!("{context}: {OAUTH_EXPIRED_MESSAGE}"),
        NetError::Api(message) => format!("{context}: SoundCloud отклонил запрос ({message})"),
        NetError::Network(message) => format!("{context}: сетевая ошибка ({message})"),
        NetError::Parse(message) => format!("{context}: не удалось разобрать ответ SoundCloud ({message})"),
        other => format!("{context}: {other}"),
    }
}

/// Clear an OAuth token rejected with HTTP 401 from memory and `settings.json`, and tell the
/// frontend once so it can show the expiry notice without retrying the dead token in a loop.
pub fn expire_oauth(state: &AppState, app: &tauri::AppHandle) {
    match forget_oauth(state, true) {
        Ok(true) => { let _ = app.emit("oauth-expired", ()); }
        Ok(false) => {} // The request belonged to a superseded account.
        Err(error) => eprintln!("rustcloud: OAuth cleanup: {error}"),
    }
}

fn clear_private_meta(cache: Option<&rc_cache::Cache>) -> Result<(), String> {
    if let Some(cache) = cache { cache.clear_category(false).map_err(|e| e.to_string())?; }
    Ok(())
}

/// Never clear an active/new credential for a delayed error from an old login.
fn clear_session(client: &SoundCloudClient, rejected_only: bool) -> bool {
    if rejected_only {
        client.rejected_token_generation().is_some_and(|generation| client.clear_if_rejected(generation))
    } else {
        client.set_token(None);
        true
    }
}

fn forget_oauth(state: &AppState, rejected_only: bool) -> Result<bool, String> {
    let mut epoch = state.private_cache_epoch.lock();
    if !clear_session(&state.client, rejected_only) { return Ok(false); }
    *epoch = epoch.wrapping_add(1);
    {
        let mut settings = state.settings.lock();
        settings.oauth_token.zeroize();
        settings.account_cache_scope = None;
    }
    *state.cache_namespace.lock() = None;
    state.invalidate_home();
    state.discover.lock().take();
    *state.like_changes.lock() = LikeChanges::default();
    let clean = clear_private_meta(state.cache.as_ref());
    // Do not skip credential persistence even if cache cleanup failed.
    let saved = state.persist_settings();
    clean.and(saved).map(|()| true)
}

fn oauth_net_error(state: &AppState, app: &tauri::AppHandle, context: &str, err: NetError) -> String {
    if matches!(err, NetError::TokenRejected) {
        expire_oauth(state, app);
        return format!("{context}: {OAUTH_EXPIRED_MESSAGE}");
    }
    net_error(context, err)
}

fn note_net_error(
    errors: &mut Vec<String>,
    token_rejected: &mut bool,
    context: &str,
    err: NetError,
) {
    if matches!(err, NetError::TokenRejected) {
        *token_rejected = true;
    }
    errors.push(net_error(context, err));
}

fn upgrade_track(track: &mut Track) {
    if let Some(hd) = track.artwork_hd() {
        track.artwork_url = Some(hd);
    }
}

fn upgrade_playlist(playlist: &mut Playlist) {
    if let Some(art) = &playlist.artwork_url {
        playlist.artwork_url = Some(rc_core::upgrade_avatar_url(art));
    }
    for track in &mut playlist.tracks {
        upgrade_track(track);
    }
}

/// Home cards only need the cover and metadata; drop the embedded track list so the payload and
/// the in-memory Home cache stay small.
fn compact_home_playlist(playlist: &mut Playlist) {
    upgrade_playlist(playlist);
    if playlist.artwork_url.is_none() {
        playlist.artwork_url = playlist
            .tracks
            .iter()
            .find_map(|track| track.artwork_url.clone());
    }
    playlist.tracks.clear();
    playlist.tracks.shrink_to_fit();
}

fn profile_dto(user: rc_core::User) -> ProfileDto {
    ProfileDto {
        id: user.id.0,
        username: user.username,
        avatar_url: user.avatar_url.as_deref().map(rc_core::upgrade_avatar_url),
        followers_count: user.followers_count,
        city: user.city,
        track_count: user.track_count,
    }
}

fn allowed_cdn_url(input: &str, artwork: bool) -> bool {
    // Url normalizes explicit default ports and empty userinfo: reject those in the
    // original authority as well. No normalization of backslashes or control bytes.
    let Some((scheme, after)) = input.split_once("://") else { return false; };
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    if !scheme.eq_ignore_ascii_case("https") || input.contains('\\') ||
        input.chars().any(|c| c.is_control() || c.is_whitespace()) ||
        authority.is_empty() || authority.contains([':', '@', '%']) || !authority.is_ascii() { return false; }
    let Ok(url) = url::Url::parse(input) else { return false; };
    let Some(url::Host::Domain(host)) = url.host() else { return false; };
    let under = |base: &str| host == base || host.strip_suffix(base).is_some_and(|prefix| prefix.ends_with('.'));
    url.scheme() == "https" && url.port().is_none() && url.username().is_empty() && url.password().is_none() &&
        !host.ends_with('.') && (under("sndcdn.com") || (artwork && under("soundcloud.com")))
}

fn allowed_artwork_url(url: &str) -> bool { allowed_cdn_url(url, true) }
fn allowed_waveform_url(url: &str) -> bool { allowed_cdn_url(url, false) }

/// Strict whitelist for the external browser opener: only `https://soundcloud.com/...`.
pub fn validate_soundcloud_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Недопустимая ссылка SoundCloud".into());
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| "Недопустимая ссылка SoundCloud".to_string())?;
    if parsed.scheme() != "https" {
        return Err("Разрешены только ссылки https://soundcloud.com".into());
    }
    if parsed.host_str() != Some("soundcloud.com") || parsed.port().is_some() {
        return Err("Разрешены только ссылки https://soundcloud.com".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Недопустимая ссылка SoundCloud".into());
    }
    if !parsed.path().starts_with('/') {
        return Err("Недопустимая ссылка SoundCloud".into());
    }
    Ok(parsed.to_string())
}

pub fn open_external(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map_err(|e| format!("Не удалось открыть ссылку в браузере: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Не удалось открыть ссылку в браузере: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Не удалось открыть ссылку в браузере: {e}"))?;
    }
    Ok(())
}

fn library_cache_key(user_id: u64) -> String {
    format!("library:{user_id}")
}

fn playlist_cache_key(playlist_id: u64) -> String {
    format!("playlist:{playlist_id}")
}

/// Capture while the account epoch is locked. Never choose a cache namespace
/// again after an asynchronous fetch; a revoked request must not become "public".
#[derive(Clone, Copy, PartialEq, Eq)]
struct CacheSession { epoch: u64, auth: (u64, bool, bool), scope: Option<uuid::Uuid> }

impl CacheSession {
    fn capture(state: &AppState, epoch: u64) -> Self {
        Self { epoch, auth: state.client.credential_state(), scope: *state.cache_namespace.lock() }
    }
    fn usable(self) -> bool { !self.auth.2 && self.auth.1 == self.scope.is_some() }
    fn key(self, base: String) -> String {
        match self.scope {
            Some(id) => format!("{base}:account:{id}"),
            None => format!("{base}:public"),
        }
    }
}

fn scoped_meta_key(state: &AppState, base: String) -> String {
    // Synchronous invalidation; never downgrade to "public" on a rejected token.
    match *state.cache_namespace.lock() {
        Some(scope) => format!("{base}:account:{scope}"),
        None => format!("{base}:public"),
    }
}

fn load_library_cache(state: &AppState, key: &str) -> Option<ProfileLibraryDto> {
    let cache = state.cache.as_ref()?;
    let mut dto: ProfileLibraryDto = cache
        .kv_get_json(key, LIBRARY_TTL_SECS)
        .ok()??;
    dto.from_cache = true;
    dto.errors.clear();
    Some(dto)
}

fn store_library_cache(state: &AppState, key: &str, dto: &ProfileLibraryDto) {
    let Some(cache) = state.cache.as_ref() else { return };
    if !dto.errors.is_empty() {
        return;
    }
    let mut payload = dto.clone();
    payload.from_cache = false;
    let _ = cache.kv_put_json(key, &payload);
}

fn fetch_profile_library(
    client: &SoundCloudClient,
    user_id: u64,
) -> Result<(ProfileLibraryDto, bool), String> {
    let uid = UserId(user_id);
    let mut errors: Vec<String> = Vec::new();
    let mut token_rejected = false;

    let mut likes = match client.all_track_likes(uid) {
        Ok(items) => items,
        Err(err) => {
            note_net_error(&mut errors, &mut token_rejected, "Не удалось загрузить Likes", err);
            Vec::new()
        }
    };
    for track in &mut likes {
        upgrade_track(track);
    }

    let mut own = match client.all_playlists_without_albums(uid) {
        Ok(items) => items,
        Err(err) => {
            note_net_error(&mut errors, &mut token_rejected, "Не удалось загрузить мои плейлисты", err);
            Vec::new()
        }
    };
    if client.has_token() {
        match client.all_my_playlists() {
            Ok(mut private) => own.append(&mut private),
            Err(err) => note_net_error(
                &mut errors,
                &mut token_rejected,
                "Не удалось загрузить приватные плейлисты",
                err,
            ),
        }
    }
    let liked = match client.all_liked_playlists(uid) {
        Ok(items) => items,
        Err(err) => {
            note_net_error(&mut errors, &mut token_rejected, "Не удалось загрузить лайкнутые плейлисты", err);
            Vec::new()
        }
    };
    let albums = match client.all_album_playlists(uid) {
        Ok(items) => items,
        Err(err) => {
            note_net_error(&mut errors, &mut token_rejected, "Не удалось загрузить альбомы", err);
            Vec::new()
        }
    };
    let mut playlists = rc_net::merge_library_playlists(own, liked, albums);
    for playlist in &mut playlists {
        upgrade_playlist(playlist);
    }

    let followings = match client.user_followings(uid, FOLLOWINGS_LIMIT as u32) {
        Ok(page) => page
            .items
            .into_iter()
            .filter(|u| u.id.0 != 0)
            .take(FOLLOWINGS_LIMIT)
            .map(profile_dto)
            .collect(),
        Err(err) => {
            note_net_error(&mut errors, &mut token_rejected, "Не удалось загрузить Following", err);
            Vec::new()
        }
    };

    if likes.is_empty() && playlists.is_empty() && followings.is_empty() && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    Ok((
        ProfileLibraryDto {
            likes,
            playlists,
            followings,
            errors,
            from_cache: false,
        },
        token_rejected,
    ))
}

async fn profile_library_inner(
    state: State<'_, AppState>,
    app: &tauri::AppHandle,
    user_id: u64,
    force: bool,
) -> Result<ProfileLibraryDto, String> {
    if user_id == 0 {
        return Err("Некорректный идентификатор профиля".into());
    }
    let (session, key) = {
        let gate = state.private_cache_epoch.lock();
        let session = CacheSession::capture(&state, *gate);
        if !session.usable() {
            drop(gate); expire_oauth(&state, app); return Err(OAUTH_EXPIRED_MESSAGE.into());
        }
        let key = session.key(library_cache_key(user_id));
        if !force {
            if let Some(cached) = load_library_cache(&state, &key) { return Ok(cached); }
        }
        (session, key)
    };
    let before = state.like_changes.lock().version;
    let client: Arc<SoundCloudClient> = state.client.clone();
    let fetched = tauri::async_runtime::spawn_blocking(move || fetch_profile_library(&client, user_id))
        .await
        .map_err(|e| format!("Не удалось загрузить библиотеку профиля: {e}"))?;
    let (dto, token_rejected) = match fetched {
        Ok(pair) => pair,
        Err(message) => {
            if state.client.token_rejected() {
                expire_oauth(&state, app);
            }
            return Err(message);
        }
    };
    if token_rejected {
        expire_oauth(&state, app);
        return Err(OAUTH_EXPIRED_MESSAGE.into());
    }
    let gate = state.private_cache_epoch.lock();
    if CacheSession::capture(&state, *gate) != session {
        drop(gate);
        expire_oauth(&state, app);
        return Err("Account changed during request".into());
    }
    let changes = state.like_changes.lock();
    let mut dto = dto;
    changes.reconcile(before, user_id, &mut dto.likes);
    store_library_cache(&state, &key, &dto);
    Ok(dto)
}

/// Resolve a SoundCloud nickname or profile URL, remember it in settings and return profile info.
#[tauri::command(rename_all = "snake_case")]
pub async fn connect_profile(
    state: State<'_, AppState>,
    username_or_url: String,
) -> Result<ProfileDto, String> {
    let input = username_or_url.trim().to_string();
    if input.is_empty() {
        return Err("Укажите ник или ссылку на профиль SoundCloud".into());
    }
    let client = state.client.clone();
    let user = tauri::async_runtime::spawn_blocking(move || client.resolve_user(&input))
        .await
        .map_err(|e| format!("Не удалось подключить профиль: {e}"))?
        .map_err(|e| net_error("Не удалось найти профиль SoundCloud", e))?;

    let dto = profile_dto(user);
    if dto.id == 0 {
        return Err("Профиль SoundCloud не найден".into());
    }

    {
        let mut settings = state.settings.lock();
        settings.profile = Some(ProfileRef {
            username: dto.username.clone(),
            user_id: dto.id,
            avatar_url: dto.avatar_url.clone(),
        });
    }
    state.invalidate_home();
    state.persist_settings()?;
    Ok(dto)
}

/// Public profile library: full paginated likes, merged playlists and followed artists.
/// Served from the 30-minute disk cache when fresh.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_profile_library(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    user_id: u64,
) -> Result<ProfileLibraryDto, String> {
    profile_library_inner(state, &app, user_id, false).await
}

/// Same as `get_profile_library` but bypasses the disk cache and refreshes it.
#[tauri::command(rename_all = "snake_case")]
pub async fn refresh_profile_library(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    user_id: u64,
) -> Result<ProfileLibraryDto, String> {
    profile_library_inner(state, &app, user_id, true).await
}

/// Full playlist with stub tracks hydrated through batched `/tracks?ids=`, cached for 30 min.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_playlist_tracks(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    playlist_id: u64,
) -> Result<Playlist, String> {
    if playlist_id == 0 {
        return Err("Некорректный идентификатор плейлиста".into());
    }
    let (session, key) = {
        let gate = state.private_cache_epoch.lock();
        let session = CacheSession::capture(&state, *gate);
        if !session.usable() {
            drop(gate); expire_oauth(&state, &app); return Err(OAUTH_EXPIRED_MESSAGE.into());
        }
        let key = session.key(playlist_cache_key(playlist_id));
        if let Some(cache) = state.cache.as_ref() {
            if let Ok(Some(cached)) = cache.kv_get_json::<Playlist>(&key, LIBRARY_TTL_SECS) { return Ok(cached); }
        }
        (session, key)
    };
    let client = state.client.clone();
    let mut playlist = tauri::async_runtime::spawn_blocking(move || client.playlist_hydrated(PlaylistId(playlist_id)))
        .await
        .map_err(|e| format!("Не удалось загрузить плейлист: {e}"))?
        .map_err(|e| oauth_net_error(&state, &app, "Не удалось загрузить плейлист", e))?;
    upgrade_playlist(&mut playlist);
    let gate = state.private_cache_epoch.lock();
    if CacheSession::capture(&state, *gate) != session {
        drop(gate);
        expire_oauth(&state, &app);
        return Err("Account changed during request".into());
    }
    if let Some(cache) = state.cache.as_ref() {
        let _ = cache.kv_put_json(&key, &playlist);
    }
    Ok(playlist)
}

/// One page (50, threaded) of track comments; pass the previous `next_href` as `cursor`.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_track_comments(
    state: State<'_, AppState>,
    track_id: u64,
    cursor: Option<String>,
) -> Result<CommentsPage, String> {
    if track_id == 0 {
        return Err("Некорректный идентификатор трека".into());
    }
    let client = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || client.track_comments(TrackId(track_id), cursor.as_deref()))
        .await
        .map_err(|e| format!("Не удалось загрузить комментарии: {e}"))?
        .map_err(|e| net_error("Не удалось загрузить комментарии", e))
}

/// Post a timestamped comment as the authenticated (OAuth) user.
#[tauri::command(rename_all = "snake_case")]
pub async fn post_track_comment(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    track_id: u64,
    body: String,
    timestamp_ms: u64,
    parent_id: Option<u64>,
) -> Result<Comment, String> {
    if track_id == 0 {
        return Err("Некорректный идентификатор трека".into());
    }
    if body.trim().is_empty() {
        return Err("Комментарий не может быть пустым".into());
    }
    let client = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || {
        client.post_track_comment_reply(TrackId(track_id), &body, timestamp_ms, parent_id)
    })
        .await
        .map_err(|e| format!("Не удалось отправить комментарий: {e}"))?
        .map_err(|e| oauth_net_error(&state, &app, "Не удалось отправить комментарий", e))
}

/// Download the waveform JSON and return 120 bars in `0..=100`, cached on disk.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_track_waveform(
    state: State<'_, AppState>,
    waveform_url: String,
) -> Result<Vec<u8>, String> {
    let trimmed = waveform_url.trim().to_string();
    if !allowed_waveform_url(&trimmed) {
        return Err("Недопустимая ссылка на waveform".into());
    }
    if let Some(cache) = state.cache.as_ref() {
        if let Some(bytes) = cache.get_blob("waveform", &trimmed) {
            if bytes.len() == WAVEFORM_BARS {
                return Ok(bytes);
            }
        }
    }
    let client = state.client.clone();
    let url = trimmed.clone();
    let bars = tauri::async_runtime::spawn_blocking(move || client.track_waveform(&url, WAVEFORM_BARS))
        .await
        .map_err(|e| format!("Не удалось загрузить waveform: {e}"))?
        .map_err(|e| net_error("Не удалось загрузить waveform", e))?;
    if bars.len() != WAVEFORM_BARS {
        return Err("SoundCloud вернул waveform неожиданной длины".into());
    }
    if let Some(cache) = state.cache.as_ref() {
        let _ = cache.put_blob("waveform", &trimmed, &bars);
    }
    Ok(bars)
}

/// First page of the authenticated user's `/stream` feed.
#[tauri::command]
pub async fn get_feed(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<Vec<Track>, String> {
    let client = state.client.clone();
    let mut tracks = tauri::async_runtime::spawn_blocking(move || client.get_feed())
        .await
        .map_err(|e| format!("Не удалось загрузить ленту: {e}"))?
        .map_err(|e| oauth_net_error(&state, &app, "Не удалось загрузить ленту", e))?;
    tracks.retain(|t| t.id.0 != 0);
    for track in &mut tracks {
        upgrade_track(track);
    }
    Ok(tracks)
}

/// Recently played tracks from `/me/play-history/tracks` (OAuth required).
#[tauri::command]
pub async fn get_play_history(state: State<'_, AppState>, app: tauri::AppHandle) -> Result<Vec<Track>, String> {
    let client = state.client.clone();
    let mut tracks = tauri::async_runtime::spawn_blocking(move || client.get_play_history())
        .await
        .map_err(|e| format!("Не удалось загрузить историю прослушивания: {e}"))?
        .map_err(|e| oauth_net_error(&state, &app, "Не удалось загрузить историю прослушивания", e))?;
    tracks.retain(|t| t.id.0 != 0);
    for track in &mut tracks {
        upgrade_track(track);
    }
    Ok(tracks)
}

/// Like (`liked = true`) or unlike a track as the authenticated user.
#[tauri::command(rename_all = "snake_case")]
pub async fn set_track_like(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    user_id: u64,
    track_id: u64,
    liked: bool,
) -> Result<(), String> {
    if user_id == 0 || track_id == 0 {
        return Err("Некорректный идентификатор профиля или трека".into());
    }
    let client = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || {
        client.set_track_like(UserId(user_id), TrackId(track_id), liked)
    })
    .await
    .map_err(|e| format!("Не удалось изменить лайк: {e}"))?
    .map_err(|e| oauth_net_error(&state, &app, "Не удалось изменить лайк", e))?;
    if let Some(cache) = state.cache.as_ref() {
        let _ = cache.kv_delete(&scoped_meta_key(&state, library_cache_key(user_id)));
    }
    Ok(())
}

fn update_likes(list: &mut Vec<Track>, track: &Track, liked: bool) {
    list.retain(|t| t.id != track.id);
    if liked { list.insert(0, track.clone()); }
}

#[derive(Default)]
pub struct LikeChanges {
    version: u64,
    changes: VecDeque<(u64, u64, Track, bool)>,
}

impl LikeChanges {
    fn push(&mut self, uid: u64, track: &Track, liked: bool) {
        self.version += 1;
        self.changes.push_back((self.version, uid, track.clone(), liked));
        if self.changes.len() > 256 { self.changes.pop_front(); }
    }

    fn reconcile(&self, before: u64, uid: u64, likes: &mut Vec<Track>) {
        for (version, owner, track, liked) in &self.changes {
            if *version > before && *owner == uid { update_likes(likes, track, *liked); }
        }
    }
}

#[tauri::command(rename_all = "snake_case")]
pub async fn toggle_like(state: State<'_, AppState>, app: tauri::AppHandle, mut track: Track, liked: bool) -> Result<bool, String> {
    if track.id.0 == 0 { return Err("Некорректный трек".into()); }
    let session = {
        let gate = state.private_cache_epoch.lock();
        CacheSession::capture(&state, *gate)
    };
    if !session.usable() { expire_oauth(&state, &app); return Err(OAUTH_EXPIRED_MESSAGE.into()); }
    let remote = if session.auth.1 {
        let c = state.client.clone();
        let tid = track.id;
        let owner = tauri::async_runtime::spawn_blocking(move || {
            let owner = c.get_me()?.id;
            c.set_track_like(owner, tid, liked)?;
            Ok::<_, NetError>(owner.0)
        }).await.map_err(|e| e.to_string())?.map_err(|e| oauth_net_error(&state, &app, "Не удалось изменить лайк", e))?;
        Some(owner)
    } else { None };
    let _epoch = state.private_cache_epoch.lock();
    if CacheSession::capture(&state, *_epoch) != session { return Err("Аккаунт изменился; обновите библиотеку".into()); }
    upgrade_track(&mut track);
    {
        let mut changes = state.like_changes.lock();
        if let Some(id) = remote {
            changes.push(id, &track, liked);
            let key = session.key(library_cache_key(id));
            if let Some(mut cached) = load_library_cache(&state, &key) {
                update_likes(&mut cached.likes, &track, liked);
                store_library_cache(&state, &key, &cached);
            }
        }
        let mut s = state.settings.lock();
        update_likes(&mut s.local_likes, &track, liked);
        s.local_likes.truncate(crate::state::LOCAL_LIKES_MAX);
        crate::state::save_settings(&state.paths, &s)?;
    }
    state.invalidate_home();
    Ok(liked)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn set_track_repost(state: State<'_, AppState>, app: tauri::AppHandle, track_id: u64, reposted: bool) -> Result<(), String> {
    if !state.client.has_token() { return Err("Войдите по OAuth, чтобы делать репосты".into()); }
    if track_id == 0 { return Err("Некорректный идентификатор трека".into()); }
    let c = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || c.set_track_repost(TrackId(track_id), reposted)).await
        .map_err(|e| e.to_string())?.map_err(|e| oauth_net_error(&state, &app, "Не удалось изменить репост", e))?;
    state.invalidate_home();
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_track_repost(state: State<'_, AppState>, app: tauri::AppHandle, track_id: u64) -> Result<bool, String> {
    if !state.client.has_token() { return Ok(false); }
    let c = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || c.track_reposted(TrackId(track_id))).await
        .map_err(|e| e.to_string())?.map_err(|e| oauth_net_error(&state, &app, "Не удалось загрузить статус репоста", e))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn toggle_follow_artist(state: State<'_, AppState>, app: tauri::AppHandle, user_id: u64, following: bool) -> Result<(), String> {
    if user_id == 0 { return Err("Некорректный идентификатор артиста".into()); }
    let c = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || c.set_following(UserId(user_id), following)).await
        .map_err(|e| e.to_string())?.map_err(|e| oauth_net_error(&state, &app, "Не удалось изменить подписку", e))?;
    if let Some(profile) = state.settings.lock().profile.as_ref() {
        if let Some(cache) = &state.cache { let _ = cache.kv_delete(&scoped_meta_key(&state, library_cache_key(profile.user_id))); }
    }
    state.invalidate_home();
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct ArtistSummaryDto {
    profile: ProfileDto,
    following: Option<bool>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_artist_summary(state: State<'_, AppState>, app: tauri::AppHandle, user_id: u64) -> Result<ArtistSummaryDto, String> {
    if user_id == 0 { return Err("Некорректный идентификатор артиста".into()); }
    let c = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let uid = UserId(user_id);
        let profile = profile_dto(c.user(uid)?);
        let following = if c.has_token() { c.is_following(uid).ok() } else { None };
        Ok::<_, NetError>(ArtistSummaryDto { profile, following })
    }).await.map_err(|e| e.to_string())?.map_err(|e| oauth_net_error(&state, &app, "Не удалось загрузить карточку артиста", e))
}

#[derive(Debug, Serialize)]
pub struct ArtistProfileDto {
    profile: ProfileDto,
    tracks: Vec<Track>,
    playlists: Vec<Playlist>,
    following: Option<bool>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_artist_profile(state: State<'_, AppState>, app: tauri::AppHandle, user_id: u64) -> Result<ArtistProfileDto, String> {
    if user_id == 0 { return Err("Некорректный идентификатор артиста".into()); }
    let c = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let uid = UserId(user_id);
        let profile = profile_dto(c.user(uid)?);
        let mut tracks = c.artist_all_tracks(uid)?;
        let mut playlists = rc_net::merge_library_playlists(c.all_playlists_without_albums(uid)?, vec![], c.all_album_playlists(uid)?);
        for t in &mut tracks { upgrade_track(t); }
        for p in &mut playlists { compact_home_playlist(p); }
        let following = if c.has_token() { c.is_following(uid).ok() } else { None };
        Ok::<_, NetError>(ArtistProfileDto { profile, tracks, playlists, following })
    }).await.map_err(|e| e.to_string())?.map_err(|e| oauth_net_error(&state, &app, "Не удалось загрузить артиста", e))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_related_tracks(state: State<'_, AppState>, track_id: u64) -> Result<Vec<Track>, String> {
    let c = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || c.related_tracks(TrackId(track_id))).await
        .map_err(|e| e.to_string())?.map_err(|e| net_error("Не удалось загрузить похожие треки", e))
}

#[tauri::command]
pub async fn search_collections(state: State<'_, AppState>, query: String) -> Result<Vec<Playlist>, String> {
    let c = state.client.clone();
    if query.trim().is_empty() { return Ok(Vec::new()); }
    tauri::async_runtime::spawn_blocking(move || c.search_playlists(query.trim(), 36).map(|p| p.items)).await
        .map_err(|e| e.to_string())?.map_err(|e| net_error("Поиск подборок", e))
}

#[derive(Serialize, Default)]
pub struct StreamInfo {
    cached: bool,
    format: Option<String>,
    bitrate_kbps: Option<u32>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_track_stream_info(state: State<'_, AppState>, track_id: u64) -> Result<StreamInfo, String> {
    let Some(cache) = state.cache.clone() else { return Ok(StreamInfo::default()); };
    tauri::async_runtime::spawn_blocking(move || {
        // Metadata only: do not resolve or download audio to paint a badge.
        let Some(plan) = cache.kv_get_json::<rc_core::StreamPlan>(&format!("sc:plan:{track_id}"), u64::MAX)
            .map_err(|e| e.to_string())? else { return Ok(StreamInfo::default()); };
        let cached = match &plan.kind {
            rc_core::StreamKind::Progressive { url } => cache.has_blob("audio", url),
            rc_core::StreamKind::Hls { init, segments } => !segments.is_empty()
                && init.as_ref().is_none_or(|url| cache.has_blob("audio", url))
                && segments.iter().all(|s| cache.has_blob("audio", &s.url)),
        };
        let preset = plan.preset.to_ascii_lowercase();
        let bitrate_kbps = preset.split(|c: char| !c.is_ascii_alphanumeric())
            .find_map(|part| part.strip_suffix('k')?.parse().ok());
        let format = match preset.split('_').next() {
            Some("aac") => Some("AAC".to_owned()), Some("mp3") => Some("MP3".to_owned()), Some("opus") => Some("Opus".to_owned()),
            _ => (!plan.mime.is_empty()).then_some(plan.mime),
        };
        Ok(StreamInfo { cached, format, bitrate_kbps })
    }).await.map_err(|e| e.to_string())?
}

fn account_status(state: &AppState) -> AccountStatusDto {
    let settings = state.settings.lock();
    let profile = settings.profile.clone();
    AccountStatusDto {
        connected: state.client.has_token(),
        username: profile.as_ref().map(|p| p.username.clone()),
        user_id: profile.as_ref().map(|p| p.user_id),
        avatar_url: profile.as_ref().and_then(|p| p.avatar_url.clone()),
        minimize_to_tray: settings.minimize_to_tray,
    }
}

/// Current OAuth connection state plus the stored profile reference.
#[tauri::command]
pub fn get_account_status(state: State<'_, AppState>) -> Result<AccountStatusDto, String> {
    Ok(account_status(&state))
}

/// Validate an OAuth token against `GET /me`, persist it and the account profile.
#[tauri::command]
pub async fn login_oauth(
    state: State<'_, AppState>,
    token: String,
) -> Result<AccountStatusDto, String> {
    let token = zeroize::Zeroizing::new(token);
    let clean = zeroize::Zeroizing::new(sanitize_oauth_token(Some(&token)).ok_or("Invalid OAuth token")?);
    let expected_epoch = *state.private_cache_epoch.lock();
    // Verify in an isolated client. A failed login must not temporarily authenticate
    // concurrent fetches, alter the active account, or leak data into the old cache.
    let probe = SoundCloudClient::new(Some(&state.paths.cache_dir));
    probe.set_token(Some(clean.to_string()));
    let user = tauri::async_runtime::spawn_blocking(move || probe.get_me()).await
        .map_err(|e| e.to_string())?.map_err(|e| net_error("OAuth", e))?;
    let dto = profile_dto(user);
    if dto.id == 0 { return Err("Invalid account profile".into()); }
    let mut epoch = state.private_cache_epoch.lock();
    if *epoch != expected_epoch { return Err("Account changed during login".into()); }
    clear_private_meta(state.cache.as_ref())?;
    let scope = uuid::Uuid::new_v4();
    {
        let mut settings = state.settings.lock();
        let mut next = settings.clone();
        next.oauth_token.zeroize();
        next.oauth_token = Some(clean.to_string());
        next.account_cache_scope = Some(scope);
        next.profile = Some(ProfileRef { username: dto.username, user_id: dto.id, avatar_url: dto.avatar_url });
        if let Err(e) = crate::state::save_settings(&state.paths, &next) { next.oauth_token.zeroize(); return Err(e); }
        settings.oauth_token.zeroize();
        *settings = next;
    }
    *epoch = epoch.wrapping_add(1);
    *state.cache_namespace.lock() = Some(scope);
    state.client.set_token(Some(clean.to_string()));
    *state.like_changes.lock() = LikeChanges::default();
    state.discover.lock().take();
    state.invalidate_home();
    Ok(account_status(&state))
}

/// Forget the OAuth token (public profile reference is kept).
#[tauri::command]
pub fn logout_oauth(state: State<'_, AppState>) -> Result<AccountStatusDto, String> {
    forget_oauth(&state, false)?;
    Ok(account_status(&state))
}

/// Enable/disable hiding into the system tray on window close.
#[tauri::command]
pub fn set_minimize_to_tray(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    state.settings.lock().minimize_to_tray = enabled;
    state.persist_settings()
}

/// Open an `https://soundcloud.com/...` URL in the system browser.
#[tauri::command]
pub fn open_soundcloud_url(url: String) -> Result<(), String> {
    let clean = validate_soundcloud_url(&url)?;
    open_external(&clean)
}

/// Open the SoundCloud account settings page in the system browser.
#[tauri::command]
pub fn open_sc_settings() -> Result<(), String> {
    open_external("https://soundcloud.com/settings")
}

/// Popular public tracks used to keep Home (and the Library cover grid) populated.
#[tauri::command]
pub async fn get_discover_tracks(state: State<'_, AppState>) -> Result<Vec<Track>, String> {
    if let Some(cached) = state.discover.lock().clone() {
        if !cached.is_empty() {
            return Ok(cached);
        }
    }

    let client = state.client.clone();
    let mut tracks = tauri::async_runtime::spawn_blocking(move || {
        let mut out: Vec<Track> = Vec::new();
        let push_unique = |out: &mut Vec<Track>, items: Vec<Track>| {
            for track in items {
                if track.id.0 == 0
                    || track.access == TrackAccess::Unavailable
                    || out.iter().any(|existing| existing.id == track.id)
                {
                    continue;
                }
                out.push(track);
            }
        };

        if let Ok(chart) = client.chart_trending(DISCOVER_LIMIT as u32) {
            push_unique(&mut out, chart);
        }
        for query in ["popular", "electronic", "chill", "lo-fi"] {
            if out.len() >= 24 {
                break;
            }
            if let Ok(page) = client.search_tracks(query, 30, None) {
                push_unique(&mut out, page.items);
            }
        }
        out
    })
    .await
    .map_err(|e| format!("Не удалось загрузить популярные треки: {e}"))?;

    if tracks.is_empty() {
        return Err("Не удалось загрузить популярные треки SoundCloud".into());
    }
    for track in &mut tracks {
        upgrade_track(track);
    }
    tracks.truncate(DISCOVER_LIMIT);
    *state.discover.lock() = Some(tracks.clone());
    Ok(tracks)
}

/// Personalized metadata only: cache successful responses for the current profile briefly.
#[tauri::command]
pub async fn get_home_data(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    force: Option<bool>,
) -> Result<HomeDataDto, String> {
    let (session, profile_id, mut likes, epoch) = {
        let gate = state.private_cache_epoch.lock();
        let session = CacheSession::capture(&state, *gate);
        if !session.usable() { drop(gate); expire_oauth(&state, &app); return Err(OAUTH_EXPIRED_MESSAGE.into()); }
        let (profile_id, likes) = {
            let settings = state.settings.lock();
            (settings.profile.as_ref().map(|profile| profile.user_id), settings.local_likes.clone())
        };
        let epoch = state.home_epoch.load(std::sync::atomic::Ordering::Acquire);
        if !force.unwrap_or(false) {
            if let Some(cached) = state.home.lock().clone() {
                if cached.profile_id == profile_id && cached.authenticated == session.auth.1
                    && cached.fetched_at.elapsed() < std::time::Duration::from_secs(if cached.warnings.is_empty() {120} else {30}) {
                    return Ok(cached);
                }
            }
        }
        (session, profile_id, likes, epoch)
    };
    let authenticated = session.auth.1;
    let mut followings = Vec::new();
    let mut playlists = Vec::new();
    if let Some(cached) = profile_id.and_then(|id| load_library_cache(&state, &session.key(library_cache_key(id)))) {
        let mut seen: HashSet<_> = likes.iter().map(|track| track.id).collect();
        likes.extend(cached.likes.into_iter().filter(|track| seen.insert(track.id)));
        followings = cached.followings.into_iter().map(|user| rc_core::User {
            id: UserId(user.id), username: user.username, avatar_url: user.avatar_url,
            full_name: None, city: user.city, permalink_url: None, followers_count: user.followers_count,
            track_count: user.track_count,
        }).collect();
        playlists = cached.playlists.into_iter().take(12).collect();
    }
    let client = state.client.clone();
    let mut data = tauri::async_runtime::spawn_blocking(move || {
        let feed = client.home_feed(profile_id.map(UserId), &likes, &followings);
        let recommendations = feed.shelves.iter()
            .find(|shelf| shelf.title.to_ascii_lowercase().contains("more of what you like"))
            .map(|shelf| shelf.tracks.clone()).unwrap_or_default();
        let trending = if profile_id.is_none() && !authenticated && feed.shelves.is_empty() {
            client.chart_trending(12).unwrap_or_default()
        } else {
            Vec::new()
        };
        HomeDataDto {
            trending, recommendations, mixes: Vec::new(), playlists,
            shelves: feed.shelves,
            new_tracks_artists: feed.new_tracks_artists.into_iter().map(profile_dto).collect(),
            suggested_artists: feed.suggested_artists.into_iter().map(profile_dto).collect(),
            warnings: feed.warnings,
            profile_id, authenticated, fetched_at: std::time::Instant::now(),
        }
    })
    .await
    .map_err(|e| format!("Не удалось загрузить главную: {e}"))?;
    for playlist in &mut data.playlists {
        compact_home_playlist(playlist);
    }
    for shelf in &mut data.shelves {
        for playlist in &mut shelf.playlists {
            compact_home_playlist(playlist);
        }
    }
    // A slow response from an earlier login must never populate the current account's cache.
    let gate = state.private_cache_epoch.lock();
    let current_profile = state.settings.lock().profile.as_ref().map(|profile| profile.user_id);
    if current_profile != profile_id || CacheSession::capture(&state, *gate) != session {
        drop(gate); expire_oauth(&state, &app);
        return Err("Профиль изменился во время загрузки главной. Обновите страницу.".into());
    }
    let mut cached = state.home.lock();
    if state.home_epoch.load(std::sync::atomic::Ordering::Acquire) != epoch {
        return Err("Данные главной изменились. Обновите страницу.".into());
    }
    if !data.shelves.is_empty() || !data.trending.is_empty() || !data.suggested_artists.is_empty() || !data.new_tracks_artists.is_empty() {
        *cached = Some(data.clone());
    }
    Ok(data)
}

/// Load ordered metadata for a SoundCloud system mix; playback remains an explicit UI action.
#[tauri::command]
pub async fn get_home_mix_tracks(state: State<'_, AppState>, ids: Vec<u64>) -> Result<Vec<Track>, String> {
    if ids.is_empty() || ids.len() > 50 || ids.contains(&0) {
        return Err("Некорректный список треков подборки".into());
    }
    let client = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || client.home_mix_tracks(&ids))
        .await
        .map_err(|e| format!("Не удалось загрузить подборку: {e}"))?
        .map_err(|e| net_error("Не удалось загрузить подборку", e))
}

/// Open an artist by its exact ID rather than an ambiguous search by display name.
#[tauri::command]
pub async fn get_artist_tracks(state: State<'_, AppState>, artist_id: u64) -> Result<Vec<Track>, String> {
    if artist_id == 0 {
        return Err("Некорректный идентификатор артиста".into());
    }
    let client = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || client.user_tracks(UserId(artist_id), None))
        .await
        .map_err(|e| format!("Не удалось загрузить артиста: {e}"))?
        .map(|page| page.items)
        .map_err(|e| net_error("Не удалось загрузить артиста", e))
}

/// Download the artwork (cached per URL in memory, at most 128 entries), decode JPEG/PNG
/// 24×24 and return its most expressive dominant colour.
#[tauri::command]
pub async fn extract_artwork_color(
    state: State<'_, AppState>,
    url: String,
) -> Result<[u8; 3], String> {
    let trimmed = url.trim().to_string();
    if trimmed.is_empty() {
        return Err("Пустая ссылка на обложку".into());
    }
    if !allowed_artwork_url(&trimmed) {
        return Err("Недопустимый адрес обложки".into());
    }
    if let Some(cached) = state.color_cache.lock().get(&trimmed) {
        return Ok(cached);
    }

    let client = state.client.clone();
    let key = trimmed.clone();
    let rgb = tauri::async_runtime::spawn_blocking(move || color::fetch_artwork_color(&client, &key))
    .await
    .map_err(|e| format!("Не удалось извлечь цвет обложки: {e}"))??;

    state.color_cache.lock().insert(trimmed, rgb);
    Ok(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_cache_is_fifo_capped_at_128() {
        let mut cache = ColorCache::default();
        for i in 0..COLOR_CACHE_MAX {
            cache.insert(format!("url-{i}"), [i as u8, 0, 0]);
        }
        assert_eq!(cache.len(), COLOR_CACHE_MAX);
        assert_eq!(cache.get("url-0"), Some([0, 0, 0]));
        cache.insert("overflow".into(), [9, 9, 9]);
        assert_eq!(cache.len(), COLOR_CACHE_MAX);
        assert_eq!(cache.get("url-0"), None, "oldest entry evicted");
        assert_eq!(cache.get("url-1"), Some([1, 0, 0]));
        assert_eq!(cache.get("overflow"), Some([9, 9, 9]));
        // Updating an existing key does not grow the cache or evict anything.
        cache.insert("overflow".into(), [7, 7, 7]);
        assert_eq!(cache.len(), COLOR_CACHE_MAX);
        assert_eq!(cache.get("overflow"), Some([7, 7, 7]));
        assert_eq!(cache.get("url-1"), Some([1, 0, 0]));
    }

    #[test]
    fn likes_reconcile_inflight_refresh_without_duplicates_or_other_users() {
        let t = |n| Track { id: TrackId(n), ..Default::default() };
        let mut c = LikeChanges::default();
        c.push(8, &t(10), false);
        let before = c.version;
        c.push(7, &t(1), true);
        c.push(8, &t(2), false);
        c.push(8, &t(3), true);
        c.push(8, &t(3), true);
        let mut likes = vec![t(2), t(10)];
        c.reconcile(before, 8, &mut likes);
        assert_eq!(likes.iter().map(|t| t.id.0).collect::<Vec<_>>(), vec![3, 10]);
        update_likes(&mut likes, &t(3), false);
        assert_eq!(likes, vec![t(10)]);
    }

    #[test]
    fn soundcloud_url_whitelist_is_strict() {
        assert!(validate_soundcloud_url("https://soundcloud.com/settings").is_ok());
        assert!(validate_soundcloud_url("https://soundcloud.com/artist/track-123?si=abc").is_ok());
        assert!(validate_soundcloud_url("https://soundcloud.com/").is_ok());
        assert!(validate_soundcloud_url("https://soundcloud.com").is_ok());

        for bad in [
            "",
            "http://soundcloud.com/settings",
            "https://soundcloud.com.evil.example/settings",
            "https://evil.example/soundcloud.com/settings",
            "https://soundcloud.com@evil.example/settings",
            "https://user:pass@soundcloud.com/settings",
            "https://soundcloud.com:8443/settings",
            "javascript:alert(1)",
            "file:///C:/windows/system32/calc.exe",
            "https://soundcloud.com/settings\nhttps://evil.example",
            "soundcloud.com/settings",
        ] {
            assert!(validate_soundcloud_url(bad).is_err(), "must reject {bad:?}");
        }
    }

    #[test]
    fn only_valid_asset_origins_are_accepted() {
        assert!(allowed_waveform_url("https://wave.sndcdn.com/abc_m.json"));
        assert!(allowed_waveform_url("https://sndcdn.com/file"));
        assert!(allowed_artwork_url("https://i1.sndcdn.com/file"));
        assert!(allowed_artwork_url("https://soundcloud.com/file"));
        assert!(!allowed_waveform_url("https://soundcloud.com/file"));
        for url in ["http://sndcdn.com/file", "https://i1.sndcdn.com:443/file", "https://sndcdn.com./file",
                    "https://a@i1.sndcdn.com/file", "https://@sndcdn.com/file", "https://cdn.invalid/sndcdn.com/file",
                    "https://localhost/file", "https://[::1]/file", "https://[::ffff:127.0.0.1]/file", "https://evilsndcdn.com/file"] {
            assert!(!allowed_waveform_url(url) && !allowed_artwork_url(url));
        }
    }

    #[test]
    fn cache_keys_do_not_reclassify_rejected_requests_as_public() {
        let scope = uuid::Uuid::new_v4();
        let a = CacheSession { epoch: 0, auth: (1, true, false), scope: Some(scope) };
        let rejected = CacheSession { auth: (1, false, true), ..a };
        let signed_out = CacheSession { epoch: 1, auth: (2, false, false), scope: None };
        assert!(a.usable() && !rejected.usable() && signed_out.usable());
        assert_eq!(a.key("library:1".into()), rejected.key("library:1".into()));
        assert_ne!(a.key("library:1".into()), signed_out.key("library:1".into()));
    }

    #[test]
    fn stale_expiry_leaves_replacement_session_active() {
        let client = SoundCloudClient::new(None);
        client.set_token(Some("synthetic-old".into()));
        client.set_token(Some("synthetic-new".into()));
        assert!(!clear_session(&client, true));
        assert!(client.has_token());
        assert_eq!(client.oauth_token().as_deref(), Some("synthetic-new"));
        assert!(clear_session(&client, false));
        assert!(!client.has_token());
    }

    #[test]
    fn clearing_account_cache_removes_private_playlist_and_library() {
        let dir = tempfile::tempdir().unwrap();
        let cache = rc_cache::Cache::open(dir.path(), 1024 * 1024).unwrap();
        for key in [library_cache_key(1), playlist_cache_key(2)] {
            cache.kv_put_json(&key, &"fixture").unwrap();
        }
        clear_private_meta(Some(&cache)).unwrap();
        for key in [library_cache_key(1), playlist_cache_key(2)] {
            assert_eq!(cache.kv_get_json::<String>(&key, LIBRARY_TTL_SECS).unwrap(), None);
        }
    }
}
