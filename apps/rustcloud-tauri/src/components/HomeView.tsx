import type { HomeData, PlayContext, Playlist, Track } from '../types';
import { Artwork } from './Artwork';
import { CoverCard } from './CoverCard';
import { MusicNoteIcon, PlayIcon } from './Icons';

interface HomeViewProps {
  home: HomeData | null;
  homeLoading: boolean;
  homeError: string | null;
  results: Track[] | null;
  label: string | null;
  loading: boolean;
  error: string | null;
  activeTrackId: number | null;
  playing: boolean;
  onSelect: (query: string | null, label: string | null) => void;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
  onOpenPlaylist: (id: number) => void;
}

const GENRES = ['Electronic', 'Lo-Fi', 'Hip-Hop', 'Synthwave', 'Ambient', 'Rock', 'Phonk', 'Jazz'];

const MOODS: { label: string; query: string }[] = [
  { label: 'Для работы', query: 'focus' },
  { label: 'Вечерний драйв', query: 'phonk' },
  { label: 'Расслабление', query: 'chill' },
  { label: 'Танцы', query: 'house' },
  { label: 'Ночная поездка', query: 'night drive' },
];

function TrackSection({
  title,
  tracks,
  activeTrackId,
  playing,
  onPlayContext,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: {
  title: string;
  tracks: Track[];
  activeTrackId: number | null;
  playing: boolean;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
}) {
  if (tracks.length === 0) return null;
  return (
    <section className="home-section">
      <div className="block-head">
        <h2 className="block-title">{title}</h2>
        <span className="block-sub">{tracks.length} треков</span>
      </div>
      <div className="cover-grid">
        {tracks.map((track, index) => (
          <CoverCard
            key={track.id}
            track={track}
            active={activeTrackId === track.id}
            playing={playing}
            onPlay={() => onPlayContext(tracks, index)}
            onTogglePause={onTogglePause}
            onEnqueue={onEnqueue}
            onPlayNext={onPlayNext}
            onOpenTrack={onOpenTrack}
          />
        ))}
      </div>
    </section>
  );
}

function PlaylistSection({
  title,
  playlists,
  onOpenPlaylist,
}: {
  title: string;
  playlists: Playlist[];
  onOpenPlaylist: (id: number) => void;
}) {
  if (playlists.length === 0) return null;
  return (
    <section className="home-section">
      <div className="block-head">
        <h2 className="block-title">{title}</h2>
        <span className="block-sub">{playlists.length} подборок</span>
      </div>
      <div className="cover-grid">
        {playlists.map((playlist) => {
          const cover =
            playlist.artwork_url ?? playlist.tracks.find((track) => track.artwork_url)?.artwork_url ?? null;
          return (
            <article className="cover-card playlist-card" key={playlist.id}>
              <button
                type="button"
                className="cover-card-art playlist-cover-btn"
                title={`Открыть плейлист «${playlist.title}»`}
                aria-label={`Открыть плейлист ${playlist.title}`}
                onClick={() => onOpenPlaylist(playlist.id)}
              >
                <Artwork url={cover} className="cover-art" iconSize={34} size="small" />
                <span className="cover-play playlist-open-hint">
                  <PlayIcon size={17} />
                </span>
                <span className="playlist-count-badge">{playlist.track_count} треков</span>
              </button>
              <div className="cover-title" title={playlist.title}>
                {playlist.title}
              </div>
              <div className="cover-artist" title={playlist.artist}>
                {playlist.artist || 'SoundCloud'}
              </div>
            </article>
          );
        })}
      </div>
    </section>
  );
}

export function HomeView({
  home,
  homeLoading,
  homeError,
  results,
  label,
  loading,
  error,
  activeTrackId,
  playing,
  onSelect,
  onPlayContext,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
  onOpenPlaylist,
}: HomeViewProps) {
  const showingFiltered = label !== null || results !== null;
  const filtered = results ?? [];
  const busy = loading || (showingFiltered && results === null);
  const trending = (home?.trending ?? []).slice(0, 24);
  const recommendations = (home?.recommendations ?? []).slice(0, 24);
  const mixes = (home?.mixes ?? []).slice(0, 12);
  const playlists = (home?.playlists ?? []).slice(0, 12);
  const homeEmpty =
    !homeLoading &&
    !homeError &&
    home !== null &&
    trending.length === 0 &&
    recommendations.length === 0 &&
    mixes.length === 0 &&
    playlists.length === 0;

  return (
    <div className="view home-view">
      <div className="home-filters">
        <div className="home-station-label">Станции</div>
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
        <div className="home-station-label" style={{ marginTop: 12 }}>
          Настроения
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

      {showingFiltered && (
        <>
          <div className="block-head">
            <h2 className="block-title">{label ? `Подборка · ${label}` : 'Подборка'}</h2>
            {!busy && !error && <span className="block-sub">{filtered.length} треков</span>}
          </div>

          {busy && (
            <div className="loading-row">
              <span className="spinner" />
              <span>Подбираем треки «{label ?? ''}»…</span>
            </div>
          )}

          {!busy && error && (
            <div className="message-box">
              <span className="strong">Не удалось загрузить подборку</span>
              <span>{error}</span>
            </div>
          )}

          {!busy && !error && filtered.length === 0 && (
            <div className="message-box">
              <span className="empty-big">
                <MusicNoteIcon size={30} />
              </span>
              <span className="strong">Треков пока нет</span>
              <span>Попробуйте другой жанр или настроение.</span>
            </div>
          )}

          {!busy && !error && filtered.length > 0 && (
            <div className="cover-grid">
              {filtered.map((track, index) => (
                <CoverCard
                  key={track.id}
                  track={track}
                  active={activeTrackId === track.id}
                  playing={playing}
                  onPlay={() => onPlayContext(filtered, index)}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                  onPlayNext={onPlayNext}
                  onOpenTrack={onOpenTrack}
                />
              ))}
            </div>
          )}
        </>
      )}

      {!showingFiltered && (
        <>
          {homeLoading && !home && (
            <div className="loading-row">
              <span className="spinner" />
              <span>Загружаем потоки, миксы и рекомендации…</span>
            </div>
          )}

          {!homeLoading && homeError && !home && (
            <div className="message-box">
              <span className="strong">Не удалось загрузить главную</span>
              <span>{homeError}</span>
            </div>
          )}

          {home && (
            <>
              <TrackSection
                title="Популярное на SoundCloud"
                tracks={trending}
                activeTrackId={activeTrackId}
                playing={playing}
                onPlayContext={onPlayContext}
                onTogglePause={onTogglePause}
                onEnqueue={onEnqueue}
                onPlayNext={onPlayNext}
                onOpenTrack={onOpenTrack}
              />
              <TrackSection
                title="Рекомендации"
                tracks={recommendations}
                activeTrackId={activeTrackId}
                playing={playing}
                onPlayContext={onPlayContext}
                onTogglePause={onTogglePause}
                onEnqueue={onEnqueue}
                onPlayNext={onPlayNext}
                onOpenTrack={onOpenTrack}
              />
              <PlaylistSection title="Миксы" playlists={mixes} onOpenPlaylist={onOpenPlaylist} />
              <PlaylistSection title="Плейлисты" playlists={playlists} onOpenPlaylist={onOpenPlaylist} />
            </>
          )}

          {homeEmpty && (
            <div className="message-box">
              <span className="empty-big">
                <MusicNoteIcon size={30} />
              </span>
              <span className="strong">Треков пока нет</span>
              <span>Попробуйте другой жанр или настроение.</span>
            </div>
          )}
        </>
      )}
    </div>
  );
}
