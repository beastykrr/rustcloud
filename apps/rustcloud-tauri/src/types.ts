export type RepeatMode = 'off' | 'all' | 'one';

export type TrackAccess = 'full' | 'preview_only' | 'drm_protected' | 'unavailable';

export interface Track {
  id: number;
  title: string;
  artist: string;
  artist_id: number | null;
  artwork_url: string | null;
  avatar_url: string | null;
  duration_ms: number;
  permalink_url: string;
  genre: string | null;
  description: string | null;
  playback_count: number | null;
  likes_count: number | null;
  created_at: string | null;
  streamable: boolean;
  access: TrackAccess;
  waveform_url: string | null;
  label_name: string | null;
  explicit: boolean;
}

export interface Playlist {
  id: number;
  title: string;
  artist: string;
  artwork_url: string | null;
  track_count: number;
  duration_ms: number;
  permalink_url: string;
  is_album: boolean;
  tracks: Track[];
}

export interface ProfileInfo {
  id: number;
  username: string;
  avatar_url: string | null;
  followers_count: number | null;
  track_count: number | null;
}

export interface ProfileLibrary {
  likes: Track[];
  playlists: Playlist[];
  followings: ProfileInfo[];
  errors: string[];
}

export interface PersistedProfile {
  username: string;
  user_id: number;
  avatar_url?: string | null;
}

export type BaseMode = 'material-dark' | 'amoled' | 'light';

export interface ThemeSettings {
  baseMode: BaseMode;
  dynamicCover: boolean;
  seedColor: string;
  tintStrength: number;
  customCssName: string;
}

export interface EqState {
  enabled: boolean;
  gains: number[];
}

export interface AppState {
  profile: PersistedProfile | null;
  history: HistoryEntry[];
  local_likes: Track[];
  theme: ThemeSettings;
  volume: number;
  eq: EqState;
}

export interface HistoryEntry {
  track: Track;
  played_at_unix: number;
  position_ms: number;
}

export interface Snapshot {
  position_ms: number;
  duration_ms: number;
  playing: boolean;
  phase: string;
  current: number | null;
  queue: string[];
  queue_tracks: Track[];
  error: string | null;
  volume: number;
  shuffle: boolean;
  repeat: RepeatMode;
  eq_gains: number[];
  eq_enabled: boolean;
  device: string | null;
  spectrum: number[];
  errors: string[];
}

export type NavTab = 'home' | 'library' | 'themes';

export type LibrarySub = 'overview' | 'likes' | 'playlists' | 'following' | 'history';

export type AppView =
  | { name: 'home' }
  | { name: 'library' }
  | { name: 'themes' }
  | { name: 'search'; query: string }
  | { name: 'playlist'; id: number };

export interface ToastItem {
  id: number;
  kind: 'error' | 'info';
  text: string;
}
