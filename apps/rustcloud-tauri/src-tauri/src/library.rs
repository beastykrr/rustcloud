//! Tauri commands for the public SoundCloud profile library, playlist pages,
//! discover feed and artwork colour extraction.

use rc_core::{Playlist, PlaylistId, Track, TrackAccess, UserId};
use rc_net::{NetError, SoundCloudClient};
use serde::Serialize;
use std::sync::Arc;
use tauri::State;

use crate::state::{save_settings, ProfileRef};
use crate::{color, AppState};

const LIKES_LIMIT: usize = 48;
const PLAYLISTS_LIMIT: usize = 24;
const FOLLOWINGS_LIMIT: usize = 24;
const DISCOVER_LIMIT: usize = 48;

#[derive(Clone, Debug, Serialize)]
pub struct ProfileDto {
    pub id: u64,
    pub username: String,
    pub avatar_url: Option<String>,
    pub followers_count: Option<u64>,
    pub track_count: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProfileLibraryDto {
    pub likes: Vec<Track>,
    pub playlists: Vec<Playlist>,
    pub followings: Vec<ProfileDto>,
    pub errors: Vec<String>,
}

fn net_error(context: &str, err: NetError) -> String {
    match err {
        NetError::NotFound => format!("{context}: профиль или трек не найден в SoundCloud"),
        NetError::RateLimited => format!("{context}: SoundCloud временно ограничил запросы, попробуйте позже"),
        NetError::Auth => format!("{context}: SoundCloud отклонил ключ доступа, попробуйте ещё раз"),
        NetError::Network(message) => format!("{context}: сетевая ошибка ({message})"),
        NetError::Parse(message) => format!("{context}: не удалось разобрать ответ SoundCloud ({message})"),
        other => format!("{context}: {other}"),
    }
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

fn profile_dto(user: rc_core::User) -> ProfileDto {
    ProfileDto {
        id: user.id.0,
        username: user.username,
        avatar_url: user.avatar_url.as_deref().map(rc_core::upgrade_avatar_url),
        followers_count: user.followers_count,
        track_count: user.track_count,
    }
}

fn allowed_artwork_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && (lower.contains(".sndcdn.com/") || lower.contains("soundcloud.com/"))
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

    let snapshot = {
        let mut settings = state.settings.lock();
        settings.profile = Some(ProfileRef {
            username: dto.username.clone(),
            user_id: dto.id,
            avatar_url: dto.avatar_url.clone(),
        });
        settings.clone()
    };
    save_settings(&state.paths, &snapshot)?;
    Ok(dto)
}

/// Public profile library: up to 48 likes, 24 playlists and 24 followed artists.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_profile_library(
    state: State<'_, AppState>,
    user_id: u64,
) -> Result<ProfileLibraryDto, String> {
    if user_id == 0 {
        return Err("Некорректный идентификатор профиля".into());
    }
    let client: Arc<SoundCloudClient> = state.client.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let uid = UserId(user_id);
        let mut errors: Vec<String> = Vec::new();

        let mut likes = match client.user_likes(uid, None) {
            Ok(page) => page.items,
            Err(err) => {
                errors.push(net_error("Не удалось загрузить Likes", err));
                Vec::new()
            }
        };
        likes.truncate(LIKES_LIMIT);
        for track in &mut likes {
            upgrade_track(track);
        }

        let mut playlists = match client.user_playlists(uid, None) {
            Ok(page) => page.items,
            Err(err) => {
                errors.push(net_error("Не удалось загрузить Playlists", err));
                Vec::new()
            }
        };
        playlists.retain(|p| p.id.0 != 0);
        playlists.truncate(PLAYLISTS_LIMIT);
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
                errors.push(net_error("Не удалось загрузить Following", err));
                Vec::new()
            }
        };

        if likes.is_empty() && playlists.is_empty() && followings.is_empty() && !errors.is_empty() {
            return Err(errors.join("; "));
        }
        Ok(ProfileLibraryDto {
            likes,
            playlists,
            followings,
            errors,
        })
    })
    .await
    .map_err(|e| format!("Не удалось загрузить библиотеку профиля: {e}"))?
}

/// Full playlist with its complete track list.
#[tauri::command(rename_all = "snake_case")]
pub async fn get_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: u64,
) -> Result<Playlist, String> {
    if playlist_id == 0 {
        return Err("Некорректный идентификатор плейлиста".into());
    }
    let client = state.client.clone();
    let mut playlist = tauri::async_runtime::spawn_blocking(move || client.playlist(PlaylistId(playlist_id)))
        .await
        .map_err(|e| format!("Не удалось загрузить плейлист: {e}"))?
        .map_err(|e| net_error("Не удалось загрузить плейлист", e))?;
    upgrade_playlist(&mut playlist);
    Ok(playlist)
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

        match client.chart_trending(DISCOVER_LIMIT as u32) {
            Ok(chart) => push_unique(&mut out, chart),
            Err(_) => {}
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

/// Download the artwork (cached per URL in memory), decode JPEG/PNG 24×24 and return its
/// most expressive dominant colour.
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
        return Ok(*cached);
    }

    let client = state.client.clone();
    let key = trimmed.clone();
    let rgb = tauri::async_runtime::spawn_blocking(move || {
        let bytes = client
            .get_bytes(&key)
            .map_err(|e| net_error("Не удалось скачать обложку", e))?;
        color::dominant_color_from_image(&bytes)
    })
    .await
    .map_err(|e| format!("Не удалось извлечь цвет обложки: {e}"))??;

    let mut cache = state.color_cache.lock();
    if cache.len() >= 512 {
        cache.clear();
    }
    cache.insert(trimmed, rgb);
    Ok(rgb)
}
