import type { PlayContext, Playlist, Track } from '../types';
import { clamp, formatDuration } from '../format';
import { Artwork } from './Artwork';
import { TrackRow } from './SearchView';
import { PlayIcon, RefreshIcon } from './Icons';

interface PlaylistViewProps {
  playlist: Playlist | null;
  loading: boolean;
  error: string | null;
  activeTrackId: number | null;
  playing: boolean;
  positionMs: number;
  durationMs: number;
  onRetry: () => void;
  onPlayAll: (tracks: Track[]) => void;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onSeek: (ms: number) => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
}

export function PlaylistView({
  playlist,
  loading,
  error,
  activeTrackId,
  playing,
  positionMs,
  durationMs,
  onRetry,
  onPlayAll,
  onPlayContext,
  onTogglePause,
  onSeek,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: PlaylistViewProps) {
  if (loading && !playlist) {
    return (
      <div className="view playlist-view">
        <div className="loading-row">
          <span className="spinner" />
          <span>Загружаем плейлист…</span>
        </div>
      </div>
    );
  }

  if (error && !playlist) {
    return (
      <div className="view playlist-view">
        <div className="message-box">
          <span className="strong">Не удалось загрузить плейлист</span>
          <span>{error}</span>
          <div style={{ marginTop: 10 }}>
            <button type="button" className="btn" onClick={onRetry}>
              <RefreshIcon size={14} />
              Повторить
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (!playlist) return <div className="view playlist-view" />;

  const tracks = playlist.tracks;
  const totalMs = tracks.reduce((sum, track) => sum + (track.duration_ms || 0), 0) || playlist.duration_ms;
  const activeDuration = activeTrackId !== null ? durationMs || 0 : 0;
  const progress = activeTrackId !== null && activeDuration > 0 ? clamp(positionMs / activeDuration, 0, 1) : 0;
  const cover = playlist.artwork_url ?? tracks.find((track) => track.artwork_url)?.artwork_url ?? null;

  return (
    <div className="view playlist-view">
      <header className="playlist-hero">
        <Artwork url={cover} className="playlist-hero-art" iconSize={54} size="full" />
        <div className="playlist-hero-info">
          <div className="playlist-kicker">Плейлист</div>
          <h1 className="playlist-hero-title">{playlist.title}</h1>
          <div className="playlist-hero-meta">
            <span>{playlist.artist || 'SoundCloud'}</span>
            <span>·</span>
            <span>{playlist.track_count || tracks.length} треков</span>
            {totalMs > 0 && (
              <>
                <span>·</span>
                <span>{formatDuration(totalMs)}</span>
              </>
            )}
          </div>
          <div className="playlist-hero-actions">
            <button
              type="button"
              className="btn primary play-all-btn"
              disabled={tracks.length === 0}
              onClick={() => onPlayAll(tracks)}
            >
              <PlayIcon size={14} />
              Играть всё
            </button>
          </div>
        </div>
      </header>

      {tracks.length === 0 ? (
        <div className="message-box">
          <span className="strong">В плейлисте пока нет доступных треков</span>
          <span>SoundCloud не вернул треки для этого плейлиста.</span>
        </div>
      ) : (
        <div className="track-list">
          {tracks.map((track, index) => {
            const active = activeTrackId === track.id;
            return (
              <TrackRow
                key={track.id}
                track={track}
                list={tracks}
                index={index}
                active={active}
                playing={playing}
                progress={active ? progress : 0}
                durationMs={active && activeDuration > 0 ? activeDuration : track.duration_ms}
                onPlayContext={onPlayContext}
                onTogglePause={onTogglePause}
                onSeek={onSeek}
                onEnqueue={onEnqueue}
                onPlayNext={onPlayNext}
                onOpenTrack={onOpenTrack}
              />
            );
          })}
        </div>
      )}
    </div>
  );
}
