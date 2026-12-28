import { invoke } from '@tauri-apps/api/core';
import type {
  AccountStatus,
  ArtistProfile,
  ArtistSummary,
  EqSettings,
  TrackStreamInfo,
  AudioDeviceInfo,
  CacheStats,
  PlaybackPreferences,
  AppState,
  Comment,
  CommentsPage,
  HistoryEntry,
  HomeData,
  Playlist,
  ProfileInfo,
  ProfileLibrary,
  QueuePage,
  RepeatMode,
  Snapshot,
  Track,
  ThemeSettings,
} from './types';

export const api = {
  searchTracks: (query: string) => invoke<Track[]>('search_tracks', { query }),

  playTrack: (track: Track) => invoke<void>('play_track', { track }),
  playTrackAt: (track: Track, startMs: number) =>
    invoke<void>('play_track_at', { track, startMs: Math.max(0, Math.round(startMs)) }),
  playContext: (tracks: Track[], startIndex: number) =>
    invoke<void>('play_context', { tracks, startIndex: Math.max(0, Math.round(startIndex)) }),
  enqueueTrack: (track: Track) => invoke<void>('enqueue_track', { track }),
  playNext: (track: Track) => invoke<void>('play_next', { track }),
  getQueue: (offset: number, limit: number) => invoke<QueuePage>('get_queue', { offset, limit }),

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
  eqSetPreamp: (preampDb: number) => invoke<void>('eq_set_preamp', { preamp_db: preampDb }),
  getEqSettings: () => invoke<EqSettings>('get_eq_settings'),
  saveEqPreset: (name: string) => invoke<void>('save_eq_preset', { name }),
  deleteEqPreset: (name: string) => invoke<void>('delete_eq_preset', { name }),
  applyCustomEqPreset: (name: string) => invoke<void>('apply_custom_eq_preset', { name }),

  getSnapshot: () => invoke<Snapshot>('get_snapshot'),
  getSpectrum: () => invoke<number[]>('get_spectrum'),
  getFftBars: () => invoke<number[]>('get_fft_bars'),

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
  refreshProfileLibrary: (userId: number) =>
    invoke<ProfileLibrary>('refresh_profile_library', { user_id: userId }),
  getPlaylistTracks: (playlistId: number) =>
    invoke<Playlist>('get_playlist_tracks', { playlist_id: playlistId }),
  getTrackComments: (trackId: number, cursor?: string | null) =>
    invoke<CommentsPage>('get_track_comments', { track_id: trackId, cursor: cursor ?? null }),
  postTrackComment: (
    trackId: number,
    body: string,
    timestampMs: number,
    parentId?: number | null,
  ) =>
    invoke<Comment>('post_track_comment', {
      track_id: trackId,
      body,
      timestamp_ms: Math.max(0, Math.round(timestampMs)),
      parent_id: parentId ?? null,
    }),
  getTrackWaveform: (waveformUrl: string) =>
    invoke<number[]>('get_track_waveform', { waveform_url: waveformUrl }),
  getFeed: () => invoke<Track[]>('get_feed'),
  getPlayHistory: () => invoke<Track[]>('get_play_history'),
  setTrackLike: (userId: number, trackId: number, liked: boolean) =>
    invoke<void>('set_track_like', { user_id: userId, track_id: trackId, liked }),
  toggleLike: (track: Track, liked: boolean) => invoke<boolean>('toggle_like', { track, liked }),
  getRelatedTracks: (trackId: number) => invoke<Track[]>('get_related_tracks', { track_id: trackId }),
  searchCollections: (query: string) => invoke<Playlist[]>('search_collections', { query }),
  setTrackRepost: (trackId: number, reposted: boolean) =>
    invoke<void>('set_track_repost', { track_id: trackId, reposted }),
  getTrackRepost: (trackId: number) => invoke<boolean>('get_track_repost', { track_id: trackId }),
  getArtistSummary: (userId: number) => invoke<ArtistSummary>('get_artist_summary', { user_id: userId }),
  getArtistProfile: (userId: number) => invoke<ArtistProfile>('get_artist_profile', { user_id: userId }),
  toggleFollowArtist: (userId: number, following: boolean) =>
    invoke<void>('toggle_follow_artist', { user_id: userId, following }),
  getTrackStreamInfo: (trackId: number) => invoke<TrackStreamInfo>('get_track_stream_info', { track_id: trackId }),
  getAccountStatus: () => invoke<AccountStatus>('get_account_status'),
  loginOauth: (token: string) => invoke<AccountStatus>('login_oauth', { token }),
  logoutOauth: () => invoke<AccountStatus>('logout_oauth'),
  setMinimizeToTray: (enabled: boolean) => invoke<void>('set_minimize_to_tray', { enabled }),
  openSoundcloudUrl: (url: string) => invoke<void>('open_soundcloud_url', { url }),
  openScSettings: () => invoke<void>('open_sc_settings'),
  setThemeSettings: (theme: ThemeSettings) => invoke<ThemeSettings>('set_theme_settings', { theme }),
  setPlaybackPreferences: (preferences: PlaybackPreferences) =>
    invoke<PlaybackPreferences>('set_playback_preferences', { preferences }),
  getCacheStats: () => invoke<CacheStats>('get_cache_stats'),
  clearAudioCache: () => invoke<void>('clear_audio_cache'),
  clearLibraryCache: () => invoke<void>('clear_library_cache'),
  openDataFolder: () => invoke<void>('open_data_folder'),
  reconnectAudioOutput: () => invoke<void>('reconnect_audio_output'),
  listAudioDevices: () => invoke<AudioDeviceInfo[]>('list_audio_devices'),
  setAudioDevice: (deviceId: string | null) => invoke<void>('set_audio_device', { deviceId }),

  getDiscoverTracks: () => invoke<Track[]>('get_discover_tracks'),
  getHomeData: (force = false) => invoke<HomeData>('get_home_data', { force }),
  getHomeMixTracks: (ids: number[]) => invoke<Track[]>('get_home_mix_tracks', { ids }),
  getArtistTracks: (artistId: number) => invoke<Track[]>('get_artist_tracks', { artistId }),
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
