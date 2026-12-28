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
  comment_count?: number | null;
  artist_avatar?: string | null;
  artist_city?: string | null;
  artist_followers?: number | null;
  artist_tracks_count?: number | null;
  reposts_count?: number | null;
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
  created_at?: string | null;
  tracks: Track[];
  source?: 'own' | 'liked' | 'album' | string | null;
}

export interface Comment {
  id: number;
  body: string;
  timestamp_ms: number;
  created_at: string | null;
  username: string;
  avatar_url: string | null;
  user_id: number | null;
  is_track_author: boolean;
  parent_id: number | null;
  is_reply: boolean;
  reply_to: string | null;
}

export interface CommentsPage {
  comments: Comment[];
  next_href: string | null;
}

export interface AccountStatus {
  connected: boolean;
  username: string | null;
  user_id: number | null;
  avatar_url: string | null;
  minimize_to_tray: boolean;
}

export interface ProfileInfo {
  id: number;
  username: string;
  avatar_url: string | null;
  followers_count: number | null;
  track_count: number | null;
  city?: string | null;
}

export interface ArtistSummary {
  profile: ProfileInfo;
  following: boolean | null;
}

export interface ArtistProfile extends ArtistSummary {
  tracks: Track[];
  playlists: Playlist[];
}

export interface TrackStreamInfo {
  cached: boolean;
  format: string | null;
  bitrate_kbps: number | null;
}

export interface ProfileLibrary {
  likes: Track[];
  playlists: Playlist[];
  followings: ProfileInfo[];
  errors: string[];
  from_cache?: boolean;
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
  /** Omitted by older settings files. Defaults: flat surfaces and animations on. */
  surfaceStyle?: 'flat' | 'glass';
  animations_enabled?: boolean;
}

export interface EqState {
  enabled: boolean;
  gains: number[];
}

export interface CustomEqPreset {
  name: string;
  gains: number[];
  preamp_db: number;
}

export interface EqSettings extends EqState {
  preamp_db: number;
  preset: string | null;
  custom_eq_presets: CustomEqPreset[];
}

export interface PlaybackPreferences {
  minimize_to_tray: boolean;
  unload_webview_in_tray: boolean;
  hardware_acceleration: boolean;
  auto_skip_unavailable: boolean;
  sync_play_history: boolean;
  show_visualizer: boolean;
}

export interface CacheStats {
  audio_bytes: number;
  library_bytes: number;
  database_bytes: number;
  data_path: string;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
}

export interface AppState extends Partial<PlaybackPreferences> {
  profile: PersistedProfile | null;
  history: HistoryEntry[];
  local_likes: Track[];
  theme: ThemeSettings;
  volume: number;
  eq: EqState & { preamp_db?: number; preset?: string | null };
  custom_eq_presets?: CustomEqPreset[];
  oauth_token?: string | null;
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
  queue_index: number | null;
  queue_len: number;
  queue_rev: number;
  current_track: Track | null;
  next_track: Track | null;
  error: string | null;
  volume: number;
  shuffle: boolean;
  repeat: RepeatMode;
  eq_gains: number[];
  eq_enabled: boolean;
  device: string | null;
  spectrum: number[];
  errors?: string[];
  /** True when the snapshot came from the `player-state` event (no embedded spectrum). */
  from_event?: boolean;
}

/** Payload of the backend `player-state` event (emitted on change and 1 s while playing). */
export interface PlayerStatePayload {
  position_ms: number;
  duration_ms: number;
  playing: boolean;
  phase: string;
  queue_index: number | null;
  queue_len: number;
  queue_rev: number;
  current_track: Track | null;
  next_track: Track | null;
  error: string | null;
  volume: number;
  shuffle: boolean;
  repeat: RepeatMode;
  eq_gains: number[];
  eq_enabled: boolean;
  device: string | null;
  errors?: string[];
}

/** One page of the backend playback queue (`get_queue`). */
export interface QueuePage {
  offset: number;
  limit: number;
  total: number;
  current_index: number | null;
  items: Track[];
}

export interface Station {
  key: string;
  title: string;
  subtitle: string;
  query: string;
}

export interface HomeMix {
  id: string;
  title: string;
  artwork_url: string | null;
  track_ids: number[];
}

export interface HomeShelf {
  title: string;
  tracks: Track[];
  playlists: Playlist[];
  mixes: HomeMix[];
}
export interface HomeData {
  trending: Track[];
  recommendations: Track[];
  mixes: Playlist[];
  playlists: Playlist[];
  shelves: HomeShelf[];
  new_tracks_artists: ProfileInfo[];
  suggested_artists: ProfileInfo[];
  warnings: string[];
}

/** Play a list of tracks starting at `index` via backend `play_context`. */
export type PlayContext = (tracks: Track[], index: number) => void;

export type NavTab = 'home' | 'feed' | 'library' | 'equalizer' | 'settings';

export type LibrarySub = 'overview' | 'likes' | 'playlists' | 'following' | 'history';

export type AppView =
  | { name: 'home' }
  | { name: 'feed' }
  | { name: 'library' }
  | { name: 'equalizer' }
  | { name: 'track'; track: Track }
  | { name: 'artist'; id: number }
  | { name: 'settings' }
  | { name: 'search'; query: string }
  | { name: 'playlist'; id: number; playlist?: Playlist };

export interface ToastItem {
  id: number;
  kind: 'error' | 'info';
  text: string;
}
