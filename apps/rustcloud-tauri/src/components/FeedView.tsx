import type { PlayContext, Track } from '../types';
import { clamp } from '../format';
import { TrackRow } from './SearchView';
import { RefreshIcon, UserIcon } from './Icons';

interface FeedViewProps {
  connected: boolean;
  tracks: Track[];
  loading: boolean;
  error: string | null;
  activeTrackId: number | null;
  playing: boolean;
  positionMs: number;
  durationMs: number;
  onRefresh: () => void;
  onConnect: () => void;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onSeek: (ms: number) => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack: (track: Track) => void;
}

export function FeedView({
  connected,
  tracks,
  loading,
  error,
  activeTrackId,
  playing,
  positionMs,
  durationMs,
  onRefresh,
  onConnect,
  onPlayContext,
  onTogglePause,
  onSeek,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: FeedViewProps) {
  if (!connected) {
    return (
      <div className="view feed-view">
        <div className="feed-connect-card">
          <span className="feed-connect-icon">
            <UserIcon size={24} />
          </span>
          <h2 className="block-title">Лента SoundCloud</h2>
          <p className="feed-connect-desc">
            Лента <code>/stream</code> доступна после входа по OAuth-токену: треки тех, кого вы слушаете, и
            ваши репосты. Публичный профиль по нику ленту не открывает.
          </p>
          <button type="button" className="btn primary" onClick={onConnect}>
            Войти по OAuth-токену
          </button>
        </div>
      </div>
    );
  }

  const activeDuration = activeTrackId !== null ? durationMs || 0 : 0;
  const progress = activeTrackId !== null && activeDuration > 0 ? clamp(positionMs / activeDuration, 0, 1) : 0;

  return (
    <div className="view feed-view">
      <div className="block-head feed-head">
        <div>
          <h2 className="block-title">Лента SoundCloud</h2>
          <span className="block-sub">Треки из вашего /stream</span>
        </div>
        <div className="feed-head-actions">
          {!loading && !error && <span className="block-sub">{tracks.length} треков</span>}
          <button type="button" className="btn feed-refresh-btn" onClick={onRefresh} disabled={loading}>
            <RefreshIcon size={14} />
            {loading ? 'Загружаем…' : 'Обновить'}
          </button>
        </div>
      </div>

      {loading && tracks.length === 0 && (
        <div className="loading-row">
          <span className="spinner" />
          <span>Загружаем ленту SoundCloud…</span>
        </div>
      )}

      {!loading && error && (
        <div className="message-box">
          <span className="strong">Не удалось загрузить ленту</span>
          <span>{error}</span>
        </div>
      )}

      {!loading && !error && tracks.length === 0 && (
        <div className="message-box">
          <span className="strong">Лента пока пуста</span>
          <span>Подпишитесь на артистов в SoundCloud и обновите ленту позже.</span>
        </div>
      )}

      {tracks.length > 0 && (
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
