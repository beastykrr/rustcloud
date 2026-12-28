import { DetailLink } from '../detailNavigation';
import { memo, useMemo } from 'react';
import type { MouseEvent } from 'react';
import type { HistoryEntry, PlayContext, Playlist, Track } from '../types';
import { clamp, formatCount, formatDuration } from '../format';
import { Artwork } from './Artwork';
import { CommentIcon, MusicNoteIcon, NextIcon, PauseIcon, PlayCountIcon, PlayIcon, PlusIcon } from './Icons';

interface SearchViewProps {
  searchedQuery: string;
  collections: Playlist[];
  onCollection: (playlist: Playlist) => void;
  results: Track[];
  searching: boolean;
  error: string | null;
  history: HistoryEntry[];
  activeTrackId: number | null;
  playing: boolean;
  positionMs: number;
  durationMs: number;
  onQuickSearch: (tag: string) => void;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onSeek: (ms: number) => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
}

const QUICK_TAGS = ['Phonk', 'Lo-Fi', 'Electronic', 'Hip-Hop', 'Synthwave', 'Ambient', 'Rock'];
const WAVE_BARS = 120;

function waveHeights(id: number): number[] {
  let seed = (id % 2147483647) || 1;
  const out: number[] = [];
  for (let i = 0; i < WAVE_BARS; i += 1) {
    seed = (seed * 48271) % 2147483647;
    const noise = seed / 2147483647;
    const swell = 0.45 + 0.35 * Math.sin((i / WAVE_BARS) * Math.PI * 3 + (id % 10));
    const value = 0.2 + (noise * 0.6 + Math.abs(swell) * 0.45) * 0.85;
    out.push(clamp(value, 0.16, 1));
  }
  return out;
}

export interface TrackRowProps {
  track: Track;
  /** The full list this row belongs to and the row's index in it (for `play_context`). */
  list: Track[];
  index: number;
  active: boolean;
  playing: boolean;
  progress: number;
  durationMs: number;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onSeek: (ms: number) => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
}

export const TrackRow = memo(function TrackRow({
  track,
  list,
  index,
  active,
  playing,
  progress,
  durationMs,
  onPlayContext,
  onTogglePause,
  onSeek,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: TrackRowProps) {
  const heights = useMemo(() => waveHeights(track.id), [track.id]);
  const total = durationMs > 0 ? durationMs : track.duration_ms;

  const handlePlayPause = () => {
    if (active) onTogglePause();
    else onPlayContext(list, index);
  };

  const handleWaveClick = (event: MouseEvent<HTMLDivElement>) => {
    if (!active) {
      onPlayContext(list, index);
      return;
    }
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0 || total <= 0) return;
    const fraction = clamp((event.clientX - rect.left) / rect.width, 0, 1);
    onSeek(fraction * total);
  };

  return (
    <article className={`track-row${active ? ' active' : ''}`}>
      <div className="track-art-wrap">
        <Artwork url={track.artwork_url} className="track-art" iconSize={30} />
        <button
          type="button"
          className="art-overlay"
          title={active && playing ? 'Пауза' : 'Слушать'}
          aria-label={active && playing ? 'Пауза' : `Слушать ${track.title}`}
          onClick={handlePlayPause}
        >
          {active && playing ? <PauseIcon size={20} /> : <PlayIcon size={20} />}
        </button>
      </div>

      <button
        type="button"
        className="play-circle"
        title={active && playing ? 'Пауза' : 'Слушать'}
        aria-label={active && playing ? 'Пауза' : `Слушать ${track.title}`}
        onClick={handlePlayPause}
      >
        {active && playing ? <PauseIcon size={15} /> : <PlayIcon size={14} />}
      </button>

      <div className="track-body">
        <div className="track-head">
          <div className="track-titles">
            <DetailLink className="track-artist" track={track} artist/>
            <DetailLink className="track-title" track={track}/>
          </div>
          <div className="track-meta">
            {track.genre && <span className="genre-tag">{track.genre}</span>}
            <span className="track-duration">{formatDuration(track.duration_ms)}</span>
          </div>
        </div>

        <div
          className="waveform"
          role="presentation"
          title={active ? 'Перейти к позиции' : 'Воспроизвести трек'}
          onClick={handleWaveClick}
        >
          {heights.map((height, index) => {
            const start = index / heights.length;
            const end = (index + 1) / heights.length;
            const fill = clamp((progress - start) / (end - start), 0, 1);
            return (
              <span key={index} className="wave-bar" style={{ height: `${Math.round(height * 100)}%` }}>
                <i style={{ height: `${Math.round(fill * 100)}%` }} />
              </span>
            );
          })}
        </div>

        <div className="track-foot">
          <button
            type="button"
            className="mini-btn"
            onClick={(event) => {
              event.stopPropagation();
              onEnqueue(track);
            }}
          >
            <PlusIcon size={13} />
            В очередь
          </button>
          <button
            type="button"
            className="mini-btn"
            onClick={(event) => {
              event.stopPropagation();
              onPlayNext(track);
            }}
          >
            <NextIcon size={12} />
            Играть следующим
          </button>
          {onOpenTrack && (
            <button
              type="button"
              className="mini-btn"
              title="Трек и комментарии"
              onClick={(event) => {
                event.stopPropagation();
                onOpenTrack(track);
              }}
            >
              <CommentIcon size={12} />
              {track.comment_count != null && track.comment_count > 0
                ? formatCount(track.comment_count)
                : 'Комментарии'}
            </button>
          )}
          <span className="play-count" title="Количество прослушиваний">
            <PlayCountIcon size={10} />
            {formatCount(track.playback_count)}
          </span>
        </div>
      </div>
    </article>
  );
});

function RecentCard({ entry, onPlay }: { entry: HistoryEntry; onPlay: () => void }) {
  const { track } = entry;
  return (
    <article className="recent-card">
      <button type="button" className="collection-result-art" title={'Слушать: ' + track.title} onClick={onPlay}>
        <Artwork url={track.artwork_url} className="recent-art" iconSize={18} />
      </button>
      <div className="recent-text">
        <DetailLink className="recent-title" track={track}/>
        <DetailLink className="recent-artist" track={track} artist/>
      </div>
    </article>
  );
}

export function SearchView({
  searchedQuery,
  collections,
  onCollection,
  results,
  searching,
  error,
  history,
  activeTrackId,
  playing,
  positionMs,
  durationMs,
  onQuickSearch,
  onPlayContext,
  onTogglePause,
  onSeek,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: SearchViewProps) {
  const showStart = !searchedQuery && !searching && results.length === 0;
  const recent = history.slice(0, 6);
  const historyTracks = history.map((entry) => entry.track);

  if (showStart) {
    return (
      <div className="view start-screen">
        <h1 className="start-title">Что послушаем сегодня?</h1>
        <p className="start-sub">
          Найдите трек по названию или исполнителю в строке поиска сверху — или начните с подборки ниже.
        </p>
        <div className="quick-tags">
          {QUICK_TAGS.map((tag) => (
            <button key={tag} type="button" className="quick-tag" onClick={() => onQuickSearch(tag)}>
              {tag}
            </button>
          ))}
        </div>

        <section>
          <div className="section-heading">
            <span>Недавно прослушано</span>
          </div>
          {recent.length === 0 ? (
            <div className="recent-empty">
              <MusicNoteIcon size={22} />
              <span>Здесь появятся треки, которые вы запустите.</span>
            </div>
          ) : (
            <div className="recent-grid">
              {recent.map((entry, index) => (
                <RecentCard
                  key={`${entry.track.id}-${entry.played_at_unix}`}
                  entry={entry}
                  onPlay={() => onPlayContext(historyTracks, index)}
                />
              ))}
            </div>
          )}
        </section>
      </div>
    );
  }

  const activeDuration = activeTrackId !== null ? durationMs || 0 : 0;
  const progress = activeTrackId !== null && activeDuration > 0 ? clamp(positionMs / activeDuration, 0, 1) : 0;

  return (
    <div className="view">
      <div className="search-header">
        <h2>Результаты поиска</h2>
        {searchedQuery && <span className="search-count">{searching ? 'Ищем…' : `«${searchedQuery}» · ${results.length}`}</span>}
      </div>

      {searching && results.length === 0 && (
        <div className="searching-box">
          <span className="spinner" />
          <span>Поиск треков…</span>
        </div>
      )}

      {!searching && error && (
        <div className="message-box">
          <span className="strong">Не удалось выполнить поиск</span>
          <span>{error}</span>
        </div>
      )}

      {!searching && !error && results.length === 0 && collections.length === 0 && searchedQuery && (
        <div className="message-box">
          <span className="strong">Ничего не найдено по запросу «{searchedQuery}»</span>
          <span>Попробуйте изменить запрос или выбрать один из быстрых жанров ниже.</span>
          <div className="quick-tags" style={{ marginTop: 12, marginBottom: 0 }}>
            {QUICK_TAGS.map((tag) => (
              <button key={tag} type="button" className="quick-tag" onClick={() => onQuickSearch(tag)}>
                {tag}
              </button>
            ))}
          </div>
        </div>
      )}

      {collections.length > 0 && <section aria-label="Альбомы и плейлисты" className="search-collections">
        <h3>Альбомы и плейлисты</h3>
        <div className="search-collection-grid">{collections.map(item =>
          <button type="button" className="search-collection" key={item.id} onClick={() => onCollection(item)}>
            <Artwork url={item.artwork_url} className="recent-art" size="small" iconSize={18}/>
            <span><strong>{item.title}</strong><small>{item.is_album ? 'Альбом' : 'Плейлист'} · {item.artist}</small></span>
          </button>
        )}</div>
      </section>}
      {results.length > 0 && (
        <div className="track-list">
          {results.map((track, index) => {
            const active = activeTrackId === track.id;
            return (
              <TrackRow
                key={track.id}
                track={track}
                list={results}
                index={index}
                active={active}
                playing={playing}
                progress={active ? progress : 0}
                durationMs={active ? activeDuration || track.duration_ms : track.duration_ms}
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
