import { invoke } from '@tauri-apps/api/core';
import type {
  AppState,
  HistoryEntry,
  Playlist,
  ProfileInfo,
  ProfileLibrary,
  RepeatMode,
  Snapshot,
  Track,
} from './types';

export const api = {
  searchTracks: (query: string) => invoke<Track[]>('search_tracks', { query }),

  playTrack: (track: Track) => invoke<void>('play_track', { track }),
  enqueueTrack: (track: Track) => invoke<void>('enqueue_track', { track }),
  playNext: (track: Track) => invoke<void>('play_next', { track }),

  togglePause: () => invoke<void>('player_toggle_pause'),
  next: () => invoke<void>('player_next'),
  prev: () => invoke<void>('player_prev'),
  seek: (ms: number) => invoke<void>('player_seek', { ms: Math.max(0, Math.round(ms)) }),
  setVolume: (v: number) => invoke<void>('player_set_volume', { v }),
  setShuffle: (on: boolean) => invoke<void>('player_set_shuffle', { on }),
  setRepeat: (mode: RepeatMode) => invoke<void>('player_set_repeat', { mode }),

  queueRemove: (index: number) => invoke<void>('queue_remove', { index }),
  queueJump: (index: number) => invoke<void>('queue_jump', { index }),
  queueClear: () => invoke<void>('queue_clear'),

  eqSetEnabled: (on: boolean) => invoke<void>('eq_set_enabled', { on }),
  eqSetBand: (index: number, gain: number) => invoke<void>('eq_set_band', { index, gain }),
  eqApplyPreset: (key: string) => invoke<void>('eq_apply_preset', { key }),
  eqReset: () => invoke<void>('eq_reset'),

  getSnapshot: () => invoke<Snapshot>('get_snapshot'),
  getSpectrum: () => invoke<number[]>('get_spectrum'),

  listThemes: () => invoke<string[]>('list_themes'),
  readCustomCss: (name: string) => invoke<string>('read_custom_css', { name }),
  themesFolderPath: () => invoke<string>('themes_folder_path'),
  openThemesFolder: () => invoke<string>('open_themes_folder'),

  listHistory: () => invoke<HistoryEntry[]>('list_history'),
  clearHistory: () => invoke<void>('clear_history'),

  connectProfile: (usernameOrUrl: string) =>
    invoke<ProfileInfo>('connect_profile', { username_or_url: usernameOrUrl }),
  getProfileLibrary: (userId: number) =>
    invoke<ProfileLibrary>('get_profile_library', { user_id: userId }),
  getPlaylistTracks: (playlistId: number) =>
    invoke<Playlist>('get_playlist_tracks', { playlist_id: playlistId }),
  getDiscoverTracks: () => invoke<Track[]>('get_discover_tracks'),
  extractArtworkColor: (url: string) =>
    invoke<[number, number, number]>('extract_artwork_color', { url }),

  loadAppState: () => invoke<AppState>('load_app_state'),
  saveAppState: (data: AppState) => invoke<void>('save_app_state', { data }),
  toggleLocalLike: (track: Track) => invoke<boolean>('toggle_local_like', { track }),
};

export function errText(err: unknown): string {
  if (typeof err === 'string') return err;
  if (err instanceof Error) return err.message;
  if (err && typeof err === 'object' && 'message' in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}
