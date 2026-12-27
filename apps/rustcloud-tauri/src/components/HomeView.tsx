import type { Track } from '../types';
import { CoverCard } from './CoverCard';
import { MusicNoteIcon } from './Icons';

interface HomeViewProps {
  discover: Track[];
  discoverLoading: boolean;
  results: Track[] | null;
  label: string | null;
  loading: boolean;
  error: string | null;
  activeTrackId: number | null;
  playing: boolean;
  onSelect: (query: string | null, label: string | null) => void;
  onPlay: (track: Track) => void;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
}

const GENRES = ['Electronic', 'Lo-Fi', 'Hip-Hop', 'Synthwave', 'Ambient', 'Rock', 'Phonk', 'Jazz'];

const MOODS: { label: string; query: string }[] = [
  { label: 'Для работы', query: 'focus' },
  { label: 'Вечерний драйв', query: 'phonk' },
  { label: 'Расслабление', query: 'chill' },
  { label: 'Танцы', query: 'house' },
  { label: 'Ночная поездка', query: 'night drive' },
];

export function HomeView({
  discover,
  discoverLoading,
  results,
  label,
  loading,
  error,
  activeTrackId,
  playing,
  onSelect,
  onPlay,
  onTogglePause,
  onEnqueue,
  onOpenTrack,
}: HomeViewProps) {
  const tracks = results ?? discover;
  const busy = loading || (results === null && discoverLoading);

  return (
    <div className="view home-view">
      <div className="home-filters">
        <div className="chip-row" aria-label="Жанры">
          <button
            type="button"
            className={`chip${label === null ? ' active' : ''}`}
            onClick={() => onSelect(null, null)}
          >
            Популярное
          </button>
          {GENRES.map((genre) => (
            <button
              key={genre}
              type="button"
              className={`chip${label === genre ? ' active' : ''}`}
              onClick={() => onSelect(genre, genre)}
            >
              {genre}
            </button>
          ))}
        </div>
        <div className="chip-row moods" aria-label="Настроение">
          {MOODS.map((mood) => (
            <button
              key={mood.label}
              type="button"
              className={`chip mood${label === mood.label ? ' active' : ''}`}
              onClick={() => onSelect(mood.query, mood.label)}
            >
              {mood.label}
            </button>
          ))}
        </div>
      </div>

      <div className="block-head">
        <h2 className="block-title">{label ? `Подборка · ${label}` : 'Популярное на SoundCloud'}</h2>
        {!busy && !error && <span className="block-sub">{tracks.length} треков</span>}
      </div>

      {busy && (
        <div className="loading-row">
          <span className="spinner" />
          <span>{label ? `Подбираем треки «${label}»…` : 'Загружаем популярные треки…'}</span>
        </div>
      )}

      {!busy && error && (
        <div className="message-box">
          <span className="strong">Не удалось загрузить подборку</span>
          <span>{error}</span>
        </div>
      )}

      {!busy && !error && tracks.length === 0 && (
        <div className="message-box">
          <span className="empty-big">
            <MusicNoteIcon size={30} />
          </span>
          <span className="strong">Треков пока нет</span>
          <span>Попробуйте другой жанр или настроение.</span>
        </div>
      )}

      {!busy && !error && tracks.length > 0 && (
        <div className="cover-grid">
          {tracks.map((track) => (
            <CoverCard
              key={track.id}
              track={track}
              active={activeTrackId === track.id}
              playing={playing}
              onPlay={onPlay}
              onTogglePause={onTogglePause}
              onEnqueue={onEnqueue}
              onOpenTrack={onOpenTrack}
            />
          ))}
        </div>
      )}
    </div>
  );
}
