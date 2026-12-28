//! Narrow administrative operations on application-owned data.
use super::{save_settings, AppState};
use serde::{Deserialize, Serialize};
use tauri::State;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(super) struct PlaybackPreferences {
    minimize_to_tray: bool,
    unload_webview_in_tray: bool,
    hardware_acceleration: bool,
    auto_skip_unavailable: bool,
    sync_play_history: bool,
    show_visualizer: bool,
}

#[tauri::command]
pub(super) fn set_playback_preferences(
    state: State<'_, AppState>,
    preferences: PlaybackPreferences,
) -> Result<PlaybackPreferences, String> {
    // This command owns only preferences: delayed theme/volume saves cannot overwrite them.
    {
        let mut live = state.settings.lock();
        let mut next = live.clone();
        next.minimize_to_tray = preferences.minimize_to_tray;
        next.unload_webview_in_tray = preferences.unload_webview_in_tray;
        next.hardware_acceleration = preferences.hardware_acceleration;
        next.auto_skip_unavailable = preferences.auto_skip_unavailable;
        next.sync_play_history = preferences.sync_play_history;
        next.show_visualizer = preferences.show_visualizer;
        save_settings(&state.paths, &next)?;
        *live = next;
        // Send while this mutation is still ordered against other preference changes.
        state
            .player
            .lock()
            .handle()
            .send(rc_player::Command::SetAutoSkipUnavailable(
                preferences.auto_skip_unavailable,
            ));
    }
    state.wake.notify();
    Ok(preferences)
}

#[derive(Serialize)]
pub(super) struct CacheStats {
    audio_bytes: u64,
    library_bytes: u64,
    database_bytes: u64,
    data_path: String,
}

fn cache(state: &AppState) -> Result<rc_cache::Cache, String> {
    state
        .cache
        .clone()
        .ok_or_else(|| "Кэш недоступен".to_string())
}

#[tauri::command]
pub(super) async fn get_cache_stats(state: State<'_, AppState>) -> Result<CacheStats, String> {
    let data_path = state.paths.root.to_string_lossy().into_owned();
    let cache = cache(&state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let (audio_bytes, library_bytes, database_bytes) =
            cache.category_bytes().map_err(|e| e.to_string())?;
        Ok(CacheStats {
            audio_bytes,
            library_bytes,
            database_bytes,
            data_path,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn clear(cache: rc_cache::Cache, audio: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        cache.clear_category(audio).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(super) async fn clear_audio_cache(state: State<'_, AppState>) -> Result<(), String> {
    clear(cache(&state)?, true).await
}

#[tauri::command]
pub(super) async fn clear_library_cache(state: State<'_, AppState>) -> Result<(), String> {
    clear(cache(&state)?, false).await?;
    *state.discover.lock() = None;
    state.invalidate_home();
    *state.color_cache.lock() = Default::default();
    Ok(())
}

#[tauri::command]
pub(super) fn open_data_folder(state: State<'_, AppState>) -> Result<(), String> {
    let path = &state.paths.root;
    #[cfg(target_os = "windows")]
    const OPENER: &str = "explorer.exe";
    #[cfg(target_os = "macos")]
    const OPENER: &str = "open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    const OPENER: &str = "xdg-open";
    std::process::Command::new(OPENER)
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub(super) struct OutputDevice {
    id: String,
    name: String,
    is_default: bool,
}

#[tauri::command]
pub(super) async fn list_audio_devices() -> Result<Vec<OutputDevice>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        rc_audio::list_output_devices()
            .into_iter()
            .map(|d| OutputDevice {
                id: d.id,
                name: d.name,
                is_default: d.is_default,
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub(super) async fn set_audio_device(
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> Result<(), String> {
    if let Some(ref id) = device_id {
        if id.is_empty()
            || id.len() > 4096
            || !list_audio_devices().await?.iter().any(|d| &d.id == id)
        {
            return Err("Устройство вывода не найдено".into());
        }
    }
    let mut selected = state.selected_device.lock();
    state.player.lock().handle().set_device(device_id.clone());
    *selected = device_id;
    Ok(())
}

#[tauri::command]
pub(super) fn reconnect_audio_output(state: State<'_, AppState>) {
    let selected = state.selected_device.lock();
    state.player.lock().handle().set_device(selected.clone());
}
