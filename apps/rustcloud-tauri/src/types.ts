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

export type Tab = 'search' | 'history' | 'themes';

export interface ToastItem {
  id: number;
  kind: 'error' | 'info';
  text: string;
}
