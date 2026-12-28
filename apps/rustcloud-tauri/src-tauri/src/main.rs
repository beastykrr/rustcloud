#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::{Condvar, Mutex};
use rc_audio::{SharedAudio, SpectrumAnalyzer};
use rc_cache::Cache;
use rc_core::{AppPaths, Track, TrackAccess, TrackId};
use rc_net::SoundCloudClient;
use rc_player::{
    Command, Player, PlayerConfig, PlayerEventOut, RepeatMode, SoundCloudStreamSource, StreamSource,
    UnavailableSource,
};
use serde::Serialize;
use tauri::{Emitter, Manager, State};

mod cache_admin;
mod credentials;
mod color;
mod tray_lifecycle;
mod library;
mod state;

use state::{load_settings, save_settings, AppStateDto, HISTORY_MAX, LOCAL_LIKES_MAX};

const CACHE_BUDGET_BYTES: u64 = 2u64 << 30;
const FFT_SIZE: usize = 2048;
const VIS_BANDS: usize = 32;
const EXAMPLE_THEME: &str = r#"/* Example custom RustCloud theme.
   Copy this file, rename it and drop it into the themes folder,
   then pick it on the "Themes" tab. Every variable below can be
   overridden; values not set here fall back to the active preset. */

:root {
  --sc-bg: #0e1014;
  --sc-surface: #161a22;
  --sc-surface-hover: #1e2430;
  --sc-topbar: #12151c;
  --sc-border: #232936;
  --sc-accent: #ff6a2b;
  --sc-accent-hover: #ff8b52;
  --sc-text: #eef2f8;
  --sc-text-muted: #8d98ab;
  --sc-text-dim: #5c6678;
}

/* Optional: round the artwork a little more, or tint the top bar. */
.title-bar {
  letter-spacing: 0.01em;
}
"#;

struct SpectrumState {
    analyzer: SpectrumAnalyzer,
    buf: Vec<f32>,
}

/// Wakes the player observer early so command-driven state changes are emitted without waiting
/// for the 250 ms tick.
struct Wake {
    seq: Mutex<u64>,
    cv: Condvar,
}

impl Wake {
    fn new() -> Self {
        Self {
            seq: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn notify(&self) {
        let mut seq = self.seq.lock();
        *seq += 1;
        self.cv.notify_all();
    }

    fn wait(&self, timeout: Duration, seen: &mut u64) {
        let mut seq = self.seq.lock();
        if *seq == *seen {
            self.cv.wait_for(&mut seq, timeout);
        }
        *seen = *seq;
    }
}

struct AppState {
    client: Arc<SoundCloudClient>,
    cache: Option<Cache>,
    paths: AppPaths,
    player: Mutex<Player>,
    spectrum: Mutex<SpectrumState>,
    queue_tracks: Mutex<Vec<Track>>,
    queue_edit: Mutex<()>,
    private_cache_epoch: Mutex<u64>,
    cache_namespace: Mutex<Option<uuid::Uuid>>,
    settings: Mutex<AppStateDto>,
    color_cache: Mutex<library::ColorCache>,
    like_changes: Mutex<library::LikeChanges>,
    discover: Mutex<Option<Vec<Track>>>,
    home: Mutex<Option<library::HomeDataDto>>,
    home_epoch: AtomicU64,
    tray: tray_lifecycle::Lifecycle,
    selected_device: Mutex<Option<String>>,
    queue_rev: AtomicU64,
    wake: Wake,
}

impl AppState {
    fn invalidate_home(&self) {
        let mut home = self.home.lock();
        self.home_epoch.fetch_add(1, Ordering::AcqRel);
        *home = None;
    }

    /// Always save live state, not a clone taken before a different command finished.
    fn persist_settings(&self) -> Result<(), String> {
        save_settings(&self.paths, &self.settings.lock())
    }

    /// Monotonic revision of the queue contents (not of the playhead). The queue drawer uses it
    /// to invalidate its paginated window when entries are added, removed or replaced.
    fn bump_queue(&self) -> u64 {
        self.queue_rev.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn queue_rev(&self) -> u64 {
        self.queue_rev.load(Ordering::Relaxed)
    }
}

#[derive(Serialize)]
struct SnapshotDto {
    position_ms: u64,
    duration_ms: u64,
    playing: bool,
    phase: String,
    queue_index: Option<usize>,
    queue_len: usize,
    queue_rev: u64,
    current_track: Option<Track>,
    next_track: Option<Track>,
    error: Option<String>,
    volume: f32,
    shuffle: bool,
    repeat: String,
    eq_gains: [f32; 10],
    eq_enabled: bool,
    device: Option<String>,
    spectrum: Vec<f32>,
    errors: Vec<String>,
}

#[derive(Serialize)]
struct QueuePageDto {
    offset: usize,
    limit: usize,
    total: usize,
    current_index: Option<usize>,
    items: Vec<Track>,
}

fn themes_dir_for(paths: &AppPaths) -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    if exe_dir.join("portable.txt").exists() {
        exe_dir.join("themes")
    } else if let Some(appdata) = std::env::var_os("APPDATA") {
        PathBuf::from(appdata).join("rustcloud").join("themes")
    } else {
        paths.themes_dir.clone()
    }
}

fn ensure_example_theme(dir: &Path) {
    let _ = fs::create_dir_all(dir);
    let path = dir.join("example-custom.css");
    if let Ok(mut file) = fs::OpenOptions::new().write(true).create_new(true).open(path) {
        let _ = std::io::Write::write_all(&mut file, EXAMPLE_THEME.as_bytes());
    }
}

fn record_started(state: &AppState, index: usize) {
    let track = match state.queue_tracks.lock().get(index) {
        Some(t) => t.clone(),
        None => return,
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    {
        let mut settings = state.settings.lock();
        let history = &mut settings.history;
        history.retain(|entry| entry.track.id != track.id);
        history.insert(
            0,
            rc_core::HistoryEntry {
                track,
                played_at_unix: now,
                position_ms: 0,
            },
        );
        history.truncate(HISTORY_MAX);
    }
    let _ = state.persist_settings();
}

fn capture_spectrum(audio: &SharedAudio, spectrum: &Mutex<SpectrumState>) -> Vec<f32> {
    let rate = audio.sample_rate();
    let mut guard = spectrum.lock();
    if guard.analyzer.sample_rate() != rate {
        guard.analyzer.set_sample_rate(rate);
    }
    guard.buf.clear();
    audio.tap.drain(&mut guard.buf);
    let SpectrumState { analyzer, buf } = &mut *guard;
    if buf.is_empty() {
        analyzer.decay();
    } else {
        analyzer.push(buf);
    }
    analyzer.levels().to_vec()
}

fn make_source(state: &AppState, track: &Track) -> Result<Arc<dyn StreamSource>, String> {
    if !track.streamable {
        return Err(format!("«{}» недоступен для воспроизведения", track.title));
    }
    match track.access {
        TrackAccess::Unavailable => {
            return Err(format!("«{}» недоступен или удалён", track.title));
        }
        TrackAccess::DrmProtected => {
            return Err(format!(
                "«{}» защищён DRM (SoundCloud Go+) и не может быть воспроизведён",
                track.title
            ));
        }
        TrackAccess::Full | TrackAccess::PreviewOnly => {}
    }
    let source = SoundCloudStreamSource::new(track, state.client.clone(), state.cache.clone());
    Ok(Arc::new(source) as Arc<dyn StreamSource>)
}

/// Like [`make_source`], but unplayable tracks become placeholder sources so queue indices stay
/// aligned with the UI list and the coordinator can auto-skip with a toast and a fuse.
fn make_queue_source(state: &AppState, track: &Track) -> Arc<dyn StreamSource> {
    if !track.streamable {
        return Arc::new(UnavailableSource::new(
            track.title.clone(),
            "not streamable",
            track.duration_ms,
        ).with_track_id(track.id.0)) as Arc<dyn StreamSource>;
    }
    match track.access {
        TrackAccess::Unavailable => Arc::new(UnavailableSource::new(
            track.title.clone(),
            "unavailable",
            track.duration_ms,
        ).with_track_id(track.id.0)) as Arc<dyn StreamSource>,
        TrackAccess::DrmProtected => Arc::new(UnavailableSource::new(
            track.title.clone(),
            "drm-protected",
            track.duration_ms,
        ).with_track_id(track.id.0)) as Arc<dyn StreamSource>,
        TrackAccess::Full | TrackAccess::PreviewOnly => Arc::new(SoundCloudStreamSource::new(
            track,
            state.client.clone(),
            state.cache.clone(),
        )) as Arc<dyn StreamSource>,
    }
}

/// Read the current player state without draining player events — the observer thread owns
/// `try_recv` so `record_started` runs exactly once per transition.
fn snapshot_inner(state: &AppState) -> SnapshotDto {
    let handle = state.player.lock().handle().clone();
    let _edit = state.queue_edit.lock();
    let snap = handle.snapshot();
    let spectrum = if state.settings.lock().show_visualizer { capture_spectrum(&handle.audio(), &state.spectrum) } else { Vec::new() };
    let queue_rev = state.queue_rev();
    let (current_track, next_track) = {
        let queue = state.queue_tracks.lock();
        (
            snap.current.and_then(|i| queue.get(i)).cloned(),
            snap.next.and_then(|i| queue.get(i)).cloned(),
        )
    };

    SnapshotDto {
        position_ms: snap.position_ms,
        duration_ms: snap.duration_ms,
        playing: snap.playing,
        phase: snap.phase.to_string(),
        queue_index: snap.current,
        queue_len: snap.queue_len,
        queue_rev,
        current_track,
        next_track,
        error: snap.error.clone(),

        volume: snap.volume,
        shuffle: snap.shuffle,
        repeat: snap.repeat.as_str().to_string(),
        eq_gains: snap.eq_gains,
        eq_enabled: snap.eq_enabled,
        device: snap.device.clone(),
        spectrum,
        errors: Vec::new(),
    }
}

fn refresh_snapshot(state: &AppState) -> Result<SnapshotDto, String> {
    Ok(snapshot_inner(state))
}

/// Payload emitted on the `player-state` event whenever playback state changes, plus one
/// position tick per second while playing.
#[derive(Clone, Serialize, PartialEq)]
struct PlayerStateDto {
    position_ms: u64,
    duration_ms: u64,
    playing: bool,
    phase: String,
    queue_index: Option<usize>,
    queue_len: usize,
    queue_rev: u64,
    current_track: Option<Track>,
    next_track: Option<Track>,
    error: Option<String>,
    volume: f32,
    shuffle: bool,
    repeat: String,
    eq_gains: [f32; 10],
    eq_enabled: bool,
    device: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    errors: Vec<String>,
}

fn player_state_from(
    snap: rc_player::PlayerSnapshot,
    queue_rev: u64,
    current_track: Option<Track>,
    next_track: Option<Track>,
    errors: Vec<String>,
) -> PlayerStateDto {
    PlayerStateDto {
        position_ms: snap.position_ms,
        duration_ms: snap.duration_ms,
        playing: snap.playing,
        phase: snap.phase.to_string(),
        queue_index: snap.current,
        queue_len: snap.queue_len,
        queue_rev,
        current_track,
        next_track,
        error: snap.error,
        volume: snap.volume,
        shuffle: snap.shuffle,
        repeat: snap.repeat.as_str().to_string(),
        eq_gains: snap.eq_gains,
        eq_enabled: snap.eq_enabled,
        device: snap.device,
        errors,
    }
}

/// Compare everything except the playhead position and transient error list.
fn same_playback_state(a: &PlayerStateDto, b: &PlayerStateDto) -> bool {
    a.duration_ms == b.duration_ms
        && a.playing == b.playing
        && a.phase == b.phase
        && a.queue_index == b.queue_index
        && a.queue_len == b.queue_len
        && a.queue_rev == b.queue_rev
        && a.current_track == b.current_track
        && a.next_track == b.next_track
        && a.error == b.error
        && a.volume == b.volume
        && a.shuffle == b.shuffle
        && a.repeat == b.repeat
        && a.eq_gains == b.eq_gains
        && a.eq_enabled == b.eq_enabled
        && a.device == b.device
}

const OBSERVER_TICK: Duration = Duration::from_millis(250);
const POSITION_TICK: Duration = Duration::from_secs(1);
const PLAY_HISTORY_AFTER: Duration = Duration::from_secs(30);

/// Background observer: drains player events, records started tracks, sends the best-effort
/// 30-second play-history ping and emits `player-state` only on change (or a 1 s tick while
/// playing). Emits nothing while the main window is hidden.
fn spawn_player_observer(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let mut last_sent: Option<PlayerStateDto> = None;
        let mut last_tick = Instant::now();
        let mut pending_errors: Vec<String> = Vec::new();
        let mut play_target: Option<(u64, Instant)> = None;
        let mut history_sent: HashSet<u64> = HashSet::new();
        let mut wake_seen = 0u64;
        let mut was_visible = true;

        loop {
            let state = app.state::<AppState>();
            state.wake.wait(OBSERVER_TICK, &mut wake_seen);
            let handle = state.player.lock().handle().clone();

            let mut started = Vec::new();
            while let Some(ev) = handle.try_recv() {
                match ev {
                    PlayerEventOut::Failed { message, .. } if pending_errors.len() < 32 => pending_errors.push(message),
                    PlayerEventOut::TrackStarted { index } => started.push(index),
                    _ => {}
                }
            }
            for index in started {
                record_started(&state, index);
            }

            let edit = state.queue_edit.lock();
            let snap = handle.snapshot();
            let (current_track, next_track, current_track_id) = {
                let queue = state.queue_tracks.lock();
                let current = snap.current.and_then(|i| queue.get(i)).cloned();
                let next = snap.next.and_then(|i| queue.get(i)).cloned();
                let id = current.as_ref().map(|t| t.id.0).filter(|id| *id != 0);
                (current, next, id)
            };

            drop(edit);
            // Best-effort play-history ping once ~30 s of actual playback have elapsed.
            let sync_history = state.settings.lock().sync_play_history && state.client.has_token();
            if let Some(tid) = current_track_id.filter(|_| sync_history) {
                if snap.playing && snap.phase == "playing" {
                    match &mut play_target {
                        Some((id, since)) if *id == tid => {
                            if !history_sent.contains(&tid) && since.elapsed() >= PLAY_HISTORY_AFTER {
                                history_sent.insert(tid);
                                let client = state.client.clone();
                                let ping_app = app.clone();
                                std::thread::spawn(move || {
                                    if let Err(err) = client.record_play(TrackId(tid)) {
                                        if matches!(err, rc_net::NetError::TokenRejected) {
                                            let ping_state = ping_app.state::<AppState>();
                                            library::expire_oauth(&ping_state, &ping_app);
                                        } else {
                                            eprintln!("rustcloud: play-history ping failed: {err}");
                                        }
                                    }
                                });
                            }
                        }
                        _ => play_target = Some((tid, Instant::now())),
                    }
                } else {
                    match &mut play_target {
                        Some((id, since)) if *id == tid => *since = Instant::now(),
                        _ => play_target = None,
                    }
                }
            } else {
                play_target = None;
            }

            // Hidden in the tray: keep draining events and history, but send no UI events.
            let visible = app
                .get_webview_window("main")
                .is_some_and(|w| w.is_visible().unwrap_or(false));
            if !visible {
                was_visible = false;
                continue;
            }
            if !was_visible {
                was_visible = true;
                // Force a full state emit as soon as the window is shown again.
                last_sent = None;
            }

            let queue_rev = state.queue_rev();
            let dto = player_state_from(snap, queue_rev, current_track, next_track, Vec::new());
            let structural = match &last_sent {
                None => true,
                Some(prev) => !same_playback_state(prev, &dto),
            };
            let errors_due = !pending_errors.is_empty();
            let now = Instant::now();
            let tick_due = dto.playing && now.duration_since(last_tick) >= POSITION_TICK;
            if !(structural || errors_due || tick_due) {
                continue;
            }
            let mut payload = dto.clone();
            payload.errors = std::mem::take(&mut pending_errors);
            if app.emit("player-state", &payload).is_ok() {
                last_sent = Some(dto);
                last_tick = now;
            }
        }
    });
}

#[tauri::command]
async fn search_tracks(state: State<'_, AppState>, query: String) -> Result<Vec<Track>, String> {
    let q = query.trim().to_string();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    let client = state.client.clone();
    let page = tauri::async_runtime::spawn_blocking(move || client.search_tracks(&q, 30, None))
        .await
        .map_err(|e| format!("Ошибка поиска: {e}"))?
        .map_err(|e| format!("Поиск не удался: {e}"))?;
    let tracks = page
        .items
        .into_iter()
        .map(|mut track| {
            if let Some(hd) = track.artwork_hd() {
                track.artwork_url = Some(hd);
            }
            track
        })
        .collect();
    Ok(tracks)
}

#[tauri::command]
fn play_track(state: State<'_, AppState>, track: Track) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    let source = make_source(&state, &track)?;
    state.queue_tracks.lock().push(track);
    {
        let player = state.player.lock();
        player.handle().enqueue_and_play(source);
    }
    state.bump_queue();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn play_track_at(state: State<'_, AppState>, track: Track, start_ms: u64) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    let source = make_source(&state, &track)?;
    state.queue_tracks.lock().push(track);
    state
        .player
        .lock()
        .handle()
        .enqueue_and_play_at(source, start_ms);
    state.bump_queue();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn play_context(
    state: State<'_, AppState>,
    tracks: Vec<Track>,
    start_index: usize,
) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    if tracks.is_empty() {
        return Err("Список треков пуст".into());
    }
    if start_index >= tracks.len() {
        return Err("Индекс трека вне очереди".into());
    }
    let sources: Vec<Arc<dyn StreamSource>> = tracks
        .iter()
        .map(|track| make_queue_source(&state, track))
        .collect();
    *state.queue_tracks.lock() = tracks;
    state
        .player
        .lock()
        .handle()
        .play_context(sources, start_index);
    state.bump_queue();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn enqueue_track(state: State<'_, AppState>, track: Track) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    let source = make_source(&state, &track)?;
    state.queue_tracks.lock().push(track);
    {
        let player = state.player.lock();
        player.handle().enqueue(source);
    }
    state.bump_queue();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn play_next(state: State<'_, AppState>, track: Track) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    let source = make_source(&state, &track)?;
    // Ask the coordinator where the entry actually landed: an auto-advance racing between a
    // snapshot read and the insert would otherwise put the mirror and the player out of sync.
    let handle = state.player.lock().handle().clone();
    let at = handle
        .play_next_sync(source)
        .ok_or_else(|| "Плеер недоступен".to_string())?;
    let mut queue = state.queue_tracks.lock();
    let at = at.min(queue.len());
    queue.insert(at, track);
    drop(queue);
    state.bump_queue();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_toggle_pause(state: State<'_, AppState>) -> Result<(), String> {
    state.player.lock().handle().toggle_pause();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_next(state: State<'_, AppState>) -> Result<(), String> {
    state.player.lock().handle().next();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_prev(state: State<'_, AppState>) -> Result<(), String> {
    state.player.lock().handle().previous();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_seek(state: State<'_, AppState>, ms: u64) -> Result<(), String> {
    state.player.lock().handle().seek_ms(ms);
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_set_volume(state: State<'_, AppState>, v: f32) -> Result<(), String> {
    let clamped = v.clamp(0.0, 2.0);
    state.player.lock().handle().set_volume(clamped);
    state.settings.lock().volume = clamped;
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_set_shuffle(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    state.player.lock().handle().set_shuffle(on);
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn player_set_repeat(state: State<'_, AppState>, mode: String) -> Result<(), String> {
    let parsed = match mode.as_str() {
        "all" => RepeatMode::All,
        "one" => RepeatMode::One,
        _ => RepeatMode::Off,
    };
    state.player.lock().handle().set_repeat(parsed);
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn queue_remove(state: State<'_, AppState>, index: usize) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    let mut mirror = state.queue_tracks.lock();
    let expected = mirror.get(index).ok_or("Queue index out of range")?.id.0;
    let ack = state.player.lock().handle().remove_at_sync(index, expected).ok_or("Player unavailable")?;
    // Preserve distinct metadata of repeated entries; never guess using a stale current index.
    if ack.removed { mirror.remove(index); }
    let mut by_id = std::collections::HashMap::<u64, std::collections::VecDeque<Track>>::new();
    for item in mirror.iter().cloned() { by_id.entry(item.id.0).or_default().push_back(item); }
    let updated = ack.track_ids.iter().map(|id| by_id.get_mut(id).and_then(|q| q.pop_front()).ok_or("Unknown coordinator track")).collect::<Result<Vec<_>, _>>()?;
    if ack.current.is_some_and(|i| i >= updated.len()) { return Err("Invalid coordinator cursor".into()); }
    *mirror = updated;
    state.bump_queue();
    state.wake.notify();
    if !ack.removed { return Err("Queue changed; refresh and retry".into()); }
    Ok(())
}

#[tauri::command]
fn queue_jump(state: State<'_, AppState>, index: usize) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    let len = state.queue_tracks.lock().len();
    if index >= len {
        return Err("Элемент очереди не найден".into());
    }
    state.player.lock().handle().play_index(index);
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn queue_clear(state: State<'_, AppState>) -> Result<(), String> {
    let _edit = state.queue_edit.lock();
    {
        let player = state.player.lock();
        player.handle().send(Command::ClearQueue);
    }
    state.queue_tracks.lock().clear();
    state.bump_queue();
    state.wake.notify();
    Ok(())
}

#[tauri::command]
fn get_queue(
    state: State<'_, AppState>,
    offset: usize,
    limit: usize,
) -> Result<QueuePageDto, String> {
    let _edit = state.queue_edit.lock();
    let current_index = state.player.lock().handle().snapshot().current;
    let queue = state.queue_tracks.lock();
    let total = queue.len();
    let limit = limit.clamp(1, 200);
    let offset = offset.min(total);
    let end = (offset + limit).min(total);
    let items = queue[offset..end].to_vec();
    Ok(QueuePageDto {
        offset,
        limit,
        total,
        current_index,
        items,
    })
}

#[derive(serde::Serialize)]
struct EqSettingsDto {
    #[serde(flatten)]
    eq: state::EqState,
    custom_eq_presets: Vec<state::CustomEqPreset>,
}

#[tauri::command]
fn get_eq_settings(state: State<'_, AppState>) -> EqSettingsDto {
    let s = state.settings.lock();
    EqSettingsDto { eq: s.eq.clone(), custom_eq_presets: s.custom_eq_presets.clone() }
}

#[tauri::command]
fn eq_set_enabled(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    let handle = state.player.lock().handle().clone();
    let mut s = state.settings.lock();
    s.eq.enabled = on;
    handle.set_eq_enabled(on);
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn eq_set_band(state: State<'_, AppState>, index: usize, gain: f32) -> Result<(), String> {
    if index >= 10 || !gain.is_finite() { return Err("Некорректная полоса эквалайзера".into()); }
    let gain = gain.clamp(-24.0, 24.0);
    let handle = state.player.lock().handle().clone();
    let mut s = state.settings.lock();
    s.eq.gains[index] = gain;
    s.eq.preset = "custom".into();
    handle.set_eq_band(index, gain);
    // The existing UI checkpoint flushes live slider edits rather than fsync on every frame.
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
fn eq_set_preamp(state: State<'_, AppState>, preamp_db: f32) -> Result<(), String> {
    if !preamp_db.is_finite() { return Err("Некорректное усиление".into()); }
    let gain = preamp_db.clamp(-12.0, 12.0);
    let handle = state.player.lock().handle().clone();
    let mut s = state.settings.lock();
    s.eq.preamp_db = gain;
    s.eq.preset = "custom".into();
    handle.send(Command::SetEqPreamp(gain));
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn eq_apply_preset(state: State<'_, AppState>, key: String) -> Result<(), String> {
    let normalized = key.trim().to_ascii_lowercase().replace('-', "_");
    let (_, preset_key, gains) = rc_core::EQ_PRESETS.iter().find(|(_, k, _)| *k == normalized)
        .ok_or_else(|| format!("Неизвестный пресет эквалайзера: {key}"))?;
    let handle = state.player.lock().handle().clone();
    let mut s = state.settings.lock();
    s.eq.gains = *gains;
    s.eq.preset = (*preset_key).into();
    s.eq.preamp_db = 0.0;
    handle.set_eq_preset(*preset_key);
    handle.send(Command::SetEqPreamp(0.0));
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn eq_reset(state: State<'_, AppState>) -> Result<(), String> {
    let handle = state.player.lock().handle().clone();
    let mut s = state.settings.lock();
    s.eq.gains = [0.0; 10];
    s.eq.preamp_db = 0.0;
    s.eq.preset = "flat".into();
    handle.send(Command::SetEqGains(s.eq.gains));
    handle.send(Command::SetEqPreamp(0.0));
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn save_eq_preset(state: State<'_, AppState>, name: String) -> Result<(), String> {
    let name = state::preset_name(&name)?.to_string();
    let mut s = state.settings.lock();
    let item = state::CustomEqPreset { name: name.clone(), gains: s.eq.gains, preamp_db: s.eq.preamp_db };
    if let Some(existing) = s.custom_eq_presets.iter_mut().find(|p| p.name == name) { *existing = item; }
    else if s.custom_eq_presets.len() < 64 { s.custom_eq_presets.push(item); }
    else { return Err("Можно сохранить не более 64 пресетов".into()); }
    s.eq.preset = name;
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn apply_custom_eq_preset(state: State<'_, AppState>, name: String) -> Result<(), String> {
    let handle = state.player.lock().handle().clone();
    let mut s = state.settings.lock();
    let p = s.custom_eq_presets.iter().find(|p| p.name == name).cloned()
        .ok_or_else(|| "Пресет не найден".to_string())?;
    s.eq.gains = p.gains;
    s.eq.preamp_db = p.preamp_db;
    s.eq.preset = p.name;
    handle.send(Command::SetEqGains(p.gains));
    handle.send(Command::SetEqPreamp(p.preamp_db));
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn delete_eq_preset(state: State<'_, AppState>, name: String) -> Result<(), String> {
    let mut s = state.settings.lock();
    s.custom_eq_presets.retain(|p| p.name != name);
    if s.eq.preset == name { s.eq.preset = "custom".into(); }
    save_settings(&state.paths, &s)
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<SnapshotDto, String> {
    refresh_snapshot(&state)
}

#[tauri::command]
fn get_spectrum(state: State<'_, AppState>) -> Result<Vec<f32>, String> {
    if !state.settings.lock().show_visualizer { return Ok(Vec::new()); }
    let audio = { state.player.lock().audio() };
    Ok(capture_spectrum(&audio, &state.spectrum))
}

/// Light FFT bar query for the visualiser loop (called ~24 FPS while playing and visible).
#[tauri::command]
fn get_fft_bars(state: State<'_, AppState>) -> Result<Vec<f32>, String> {
    // Both renderers already suppress requests when hidden or paused. The compact
    // player's visibility preference does not disable an explicit Equalizer query.
    let audio = { state.player.lock().audio() };
    Ok(capture_spectrum(&audio, &state.spectrum))
}

#[tauri::command]
fn list_themes(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let dir = themes_dir_for(&state.paths);
    ensure_example_theme(&dir);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map_err(|e| format!("Не удалось открыть папку тем: {e}"))?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.to_ascii_lowercase().ends_with(".css"))
        .collect();
    names.sort_by_key(|a| a.to_ascii_lowercase());
    Ok(names)
}

#[tauri::command(async)]
fn read_custom_css(state: State<'_, AppState>, name: String) -> Result<String, String> {
    let dir = themes_dir_for(&state.paths);
    ensure_example_theme(&dir);
    read_theme(&dir, &name)
}

const MAX_THEME_BYTES: u64 = 256 * 1024;
fn read_theme(dir: &Path, name: &str) -> Result<String, String> {
    use std::io::Read;
    let trimmed = name.trim();
    let file_name = Path::new(trimmed)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if file_name.is_empty()
        || file_name != trimmed
        || !file_name.to_ascii_lowercase().ends_with(".css")
    {
        return Err("Недопустимое имя файла темы".into());
    }
    let path = dir.join(file_name);
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_THEME_BYTES { return Err("Not a regular CSS file within 256 KiB".into()); }
    let mut options = fs::OpenOptions::new(); options.read(true);
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)] {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_THEME_BYTES { return Err("Invalid theme file".into()); }
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0 { return Err("Theme links are not allowed".into()); }
    }
    let mut bytes = Vec::new();
    file.take(MAX_THEME_BYTES + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_THEME_BYTES { return Err("Theme exceeds 256 KiB".into()); }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

#[tauri::command]
fn themes_folder_path(state: State<'_, AppState>) -> Result<String, String> {
    let dir = themes_dir_for(&state.paths);
    ensure_example_theme(&dir);
    Ok(dir.to_string_lossy().to_string())
}

#[tauri::command]
fn open_themes_folder(state: State<'_, AppState>) -> Result<String, String> {
    let dir = themes_dir_for(&state.paths);
    ensure_example_theme(&dir);
    let path_str = dir.to_string_lossy().to_string();

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку тем: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку тем: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| format!("Не удалось открыть папку тем: {e}"))?;
    }
    Ok(path_str)
}

#[tauri::command]
fn list_history(state: State<'_, AppState>) -> Result<Vec<rc_core::HistoryEntry>, String> {
    Ok(state.settings.lock().history.clone())
}

#[tauri::command]
fn clear_history(state: State<'_, AppState>) -> Result<(), String> {
    state.settings.lock().history.clear();
    state.persist_settings()
}

#[tauri::command]
fn load_app_state(state: State<'_, AppState>) -> Result<AppStateDto, String> {
    let mut view = state.settings.lock().clone();
    // The native client owns OAuth; restoring a WebView must never expose its credential.
    zeroize::Zeroize::zeroize(&mut view.oauth_token);
    Ok(view)
}

#[tauri::command]
fn save_app_state(state: State<'_, AppState>, data: AppStateDto) -> Result<(), String> {
    state::save_ui_checkpoint(&state.paths, &state.settings.lock(), data)
}

#[tauri::command]
fn set_theme_settings(state: State<'_, AppState>, mut theme: state::ThemeSettings) -> Result<state::ThemeSettings, String> {
    theme.sanitize();
    let mut live = state.settings.lock();
    let mut next = live.clone();
    next.theme = theme.clone();
    save_settings(&state.paths, &next)?;
    *live = next;
    Ok(theme)
}

#[tauri::command]
fn toggle_local_like(state: State<'_, AppState>, track: Track) -> Result<bool, String> {
    if track.id.0 == 0 {
        return Err("Некорректный трек".into());
    }
    let liked = {
        let mut settings = state.settings.lock();
        if let Some(pos) = settings.local_likes.iter().position(|t| t.id == track.id) {
            settings.local_likes.remove(pos);
            false
        } else {
            let mut saved = track;
            if let Some(hd) = saved.artwork_hd() {
                saved.artwork_url = Some(hd);
            }
            settings.local_likes.insert(0, saved);
            settings.local_likes.truncate(LOCAL_LIKES_MAX);
            true
        }
    };
    state.invalidate_home();
    state.persist_settings()?;
    Ok(liked)
}

fn allow_app_navigation(url: &url::Url) -> bool {
    if !url.username().is_empty() || url.password().is_some() { return false; }
    matches!((url.scheme(), url.host_str(), url.port()),
        ("tauri", Some("localhost"), None) | ("http" | "https", Some("tauri.localhost"), None))
        || (cfg!(debug_assertions) && url.scheme() == "http" && url.host_str() == Some("localhost") && url.port() == Some(1420))
}

fn main() {
    let paths = AppPaths::detect(false);
    let _ = paths.ensure();
    let themes_dir = themes_dir_for(&paths);
    ensure_example_theme(&themes_dir);

    let settings = load_settings(&paths).unwrap_or_else(|e| { eprintln!("rustcloud: {e}"); std::process::exit(1); });
    // Set engine flags once at startup; rebuilt windows read the very same config.
    let mut context = tauri::generate_context!();
    context.config_mut().app.windows[0].additional_browser_args =
        Some(tray_lifecycle::browser_args(settings.hardware_acceleration));
    let client = Arc::new(SoundCloudClient::new(Some(&paths.cache_dir)));
    if let Some(token) = settings.oauth_token.clone() {
        client.set_token(Some(token));
    }
    let cache = Cache::open(&paths.cache_dir, CACHE_BUDGET_BYTES).ok();

    let config = PlayerConfig {
        volume: settings.volume.clamp(0.0, 2.0),
        ..PlayerConfig::default()
    };
    let player = Player::start(config.clone()).or_else(|_| {
        Player::start(PlayerConfig {
            open_audio: false,
            ..config
        })
    });
    let player = match player {
        Ok(player) => player,
        Err(err) => {
            eprintln!("rustcloud: failed to start playback coordinator: {err}");
            std::process::exit(1);
        }
    };
    {
        let handle = player.handle();
        handle.send(Command::SetEqPreamp(settings.eq.preamp_db));
        handle.set_eq_enabled(settings.eq.enabled);
        handle.send(Command::SetEqGains(settings.eq.gains));
        handle.send(Command::SetAutoSkipUnavailable(settings.auto_skip_unavailable));
    }
    let rate = player.audio().sample_rate();
    let spectrum = SpectrumState {
        analyzer: SpectrumAnalyzer::new(FFT_SIZE, VIS_BANDS, rate),
        buf: Vec::with_capacity(8192),
    };

    let state = AppState {
        client,
        cache,
        paths,
        player: Mutex::new(player),
        spectrum: Mutex::new(spectrum),
        queue_tracks: Mutex::new(Vec::new()),
        queue_edit: Mutex::new(()),
        private_cache_epoch: Mutex::new(0),
        cache_namespace: Mutex::new(settings.account_cache_scope),
        settings: Mutex::new(settings),
        color_cache: Mutex::new(library::ColorCache::default()),
        like_changes: Mutex::new(library::LikeChanges::default()),
        discover: Mutex::new(None),
        home: Mutex::new(None),
        home_epoch: AtomicU64::new(0),
        tray: tray_lifecycle::Lifecycle::default(),
        selected_device: Mutex::new(None),
        queue_rev: AtomicU64::new(0),
        wake: Wake::new(),
    };

    tauri::Builder::default()
        .manage(state)
        .setup(|app| {
            tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                .on_navigation(allow_app_navigation).build()?;
            tray_lifecycle::build_tray(app)?;
            spawn_player_observer(app.handle().clone());
            Ok(())
        })
        .on_window_event(tray_lifecycle::on_window_event)
        .invoke_handler(tauri::generate_handler![
            search_tracks,
            play_track,
            play_track_at,
            play_context,
            enqueue_track,
            play_next,
            get_queue,
            player_toggle_pause,
            player_next,
            player_prev,
            player_seek,
            player_set_volume,
            player_set_shuffle,
            player_set_repeat,
            queue_remove,
            queue_jump,
            queue_clear,
            get_eq_settings,
            eq_set_preamp,
            save_eq_preset,
            delete_eq_preset,
            apply_custom_eq_preset,
            eq_set_enabled,
            eq_set_band,
            eq_apply_preset,
            eq_reset,
            get_snapshot,
            get_spectrum,
            get_fft_bars,
            list_themes,
            read_custom_css,
            themes_folder_path,
            open_themes_folder,
            list_history,
            clear_history,
            library::connect_profile,
            library::get_profile_library,
            library::refresh_profile_library,
            library::get_playlist_tracks,
            library::get_track_comments,
            library::post_track_comment,
            library::get_track_waveform,
            library::get_feed,
            library::get_play_history,
            library::set_track_like,
            library::toggle_like,
            library::set_track_repost,
            library::get_track_repost,
            library::get_artist_profile,
            library::get_artist_summary,
            library::toggle_follow_artist,
            library::get_related_tracks,
            library::search_collections,
            library::get_track_stream_info,
            library::get_account_status,
            library::login_oauth,
            library::logout_oauth,
            library::set_minimize_to_tray,
            library::open_soundcloud_url,
            library::open_sc_settings,
            library::get_home_data,
            library::get_home_mix_tracks,
            library::get_artist_tracks,
            cache_admin::get_cache_stats,
            cache_admin::clear_audio_cache,
            cache_admin::clear_library_cache,
            cache_admin::open_data_folder,
            cache_admin::set_playback_preferences,
            cache_admin::list_audio_devices,
            cache_admin::set_audio_device,
            cache_admin::reconnect_audio_output,
            library::get_discover_tracks,
            library::extract_artwork_color,
            load_app_state,
            save_app_state,
            set_theme_settings,
            toggle_local_like
        ])
        .build(context)
        .expect("error while building RustCloud")
        .run(tray_lifecycle::run_event);
}

#[cfg(test)]
mod spectrum_demand_tests {
    use super::*;
    #[test]
    fn explicit_fft_demand_reads_real_pcm_from_headless_output() {
        let audio = Arc::new(SharedAudio::new(4096, 8192));
        let rate = 48_000;
        audio.set_sample_rate(rate);
        audio.params.set_playing(true);
        let spec = Mutex::new(SpectrumState { analyzer: SpectrumAnalyzer::new(FFT_SIZE, VIS_BANDS, rate), buf: Vec::new() });
        let mut render = rc_audio::output::output_renderer::<f32>(audio.clone(), 2, rate);
        let epoch = audio.ring.epoch();
        for i in 0..4096 {
            let a = (std::f32::consts::TAU * 1000.0 * i as f32 / rate as f32).sin() * 0.5;
            assert!(audio.ring.push(a, a, epoch));
        }
        render(&mut vec![0.0; 8192]);
        let bars = capture_spectrum(&audio, &spec);
        assert_eq!(bars.len(), VIS_BANDS);
        assert!(bars.iter().copied().fold(0.0_f32, f32::max) > 0.01);
    }
}

#[cfg(test)]
mod policy_tests {
    use super::*;
    #[test]
    fn navigation_stays_within_app_origin() {
        for origin in ["tauri://localhost/", "https://tauri.localhost/", "http://tauri.localhost/page"] {
            assert!(allow_app_navigation(&url::Url::parse(origin).unwrap()));
        }
        for other in ["https://example.invalid/", "https://tauri.localhost:1420/", "file:///index.html"] {
            assert!(!allow_app_navigation(&url::Url::parse(other).unwrap()));
        }
        assert_eq!(allow_app_navigation(&url::Url::parse("http://localhost:1420/").unwrap()), cfg!(debug_assertions));
    }

    #[test]
    fn css_requires_regular_bounded_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("ok.css"), "body{}").unwrap();
        assert_eq!(read_theme(dir.path(), "ok.css").unwrap(), "body{}");
        let over = fs::File::create(dir.path().join("large.css")).unwrap();
        over.set_len(MAX_THEME_BYTES + 1).unwrap();
        assert!(read_theme(dir.path(), "large.css").is_err());
        let bad = dir.path().join("link.css");
        #[cfg(unix)] std::os::unix::fs::symlink(dir.path().join("ok.css"), &bad).unwrap();
        #[cfg(windows)] std::os::windows::fs::symlink_file(dir.path().join("ok.css"), &bad).unwrap();
        assert!(read_theme(dir.path(), "link.css").is_err());
    }
}
