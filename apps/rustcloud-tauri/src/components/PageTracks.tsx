import { memo, useRef, useState } from 'react';
import type { PlayContext, Track } from '../types';
import { formatDuration } from '../format';
import { Artwork } from './Artwork';
import { HeartIcon, PauseIcon, PlayIcon, PlusIcon } from './Icons';

export type Notice = (kind: 'info' | 'error', text: string) => void;

export interface TrackListActions {
  activeTrackId: number | null;
  playing: boolean;
  onTogglePause: () => void;
  onPlayContext: PlayContext;
  onTrack: (track: Track) => void;
  onArtist?: (id: number) => void;
  onEnqueue: (track: Track) => void;
  onLike: (track: Track) => void;
  isLiked: (track: Track) => boolean;
}

const PAGE_SIZE = 80;
export const PageTracks = memo(function PageTracks({ tracks, ...a }: { tracks: Track[] } & TrackListActions) {
  const [page, setPage] = useState(0);
  const list = useRef<HTMLOListElement>(null);
  const pages = Math.max(1, Math.ceil(tracks.length / PAGE_SIZE));
  const currentPage = Math.min(page, pages - 1);
  const start = currentPage * PAGE_SIZE;
  const change = (next:number) => {
    setPage(Math.max(0, Math.min(pages - 1, next)));
    list.current?.scrollIntoView({ block:'start' });
  };
  return <><ol ref={list} start={start+1} className="rp-list">{tracks.slice(start,start+PAGE_SIZE).map((t, offset) => {
    const i = start + offset;
    const active = t.id === a.activeTrackId;
    const paused = active && a.playing;
    const liked = a.isLiked(t);
    return <li key={String(t.id) + '-' + i} className={'rp-track-row' + (active ? ' is-current' : '')} aria-current={active ? 'true' : undefined}>
      <span className="rp-index">{i+1}</span>
      <button className="rp-mini-cover" type="button" aria-label={(paused ? 'Пауза: ' : 'Слушать: ') + t.title}
        onClick={() => active ? a.onTogglePause() : a.onPlayContext(tracks, i)}>
        <Artwork url={t.artwork_url ?? t.avatar_url} className="rp-mini-art" iconSize={14} />
        <span className="rp-mini-play">{paused ? <PauseIcon size={15} /> : <PlayIcon size={14} />}</span>
      </button>
      <div className="rp-row-name">
        <button className="rp-title-link" onClick={() => a.onTrack(t)}>{t.title}</button>
        {t.artist_id != null && a.onArtist ? <button className="rp-artist-link" onClick={() => a.onArtist?.(t.artist_id!)}>{t.artist}</button> : <span className="rp-muted">{t.artist}</span>}
      </div>
      <span className="rp-duration">{formatDuration(t.duration_ms)}</span>
      <button className={'rp-icon' + (liked ? ' is-on' : '')} aria-label={liked ? 'Убрать из лайков' : 'Нравится'} aria-pressed={liked} title={liked ? 'Убрать из лайков' : 'Нравится'} onClick={() => a.onLike(t)}><HeartIcon size={16} filled={liked} /></button>
      <button className="rp-icon" aria-label="Добавить в очередь" title="Добавить в очередь" onClick={() => a.onEnqueue(t)}><PlusIcon size={16} /></button>
    </li>;
  })}</ol>
    {pages > 1 && <nav className="rp-actions" aria-label="Страницы списка треков">
      <button type="button" className="btn" disabled={currentPage === 0} onClick={() => change(currentPage-1)}>Предыдущая</button>
      <span className="rp-muted" aria-live="polite">{start+1}–{Math.min(start+PAGE_SIZE,tracks.length)} из {tracks.length}</span>
      <button type="button" className="btn" disabled={currentPage+1 >= pages} onClick={() => change(currentPage+1)}>Следующая</button>
    </nav>}
  </>;
});

export const shortCount = (value: number | null | undefined) => value == null ? '—' :
  new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 2 }).format(value);
export const dateLabel = (value?: string | null) => {
  const time = value ? Date.parse(value) : NaN;
  if (!Number.isFinite(time)) return '';
  const days = Math.round((time - Date.now()) / 86400000);
  const formatter = new Intl.RelativeTimeFormat('ru', {numeric: 'auto'});
  if (Math.abs(days) < 30) return formatter.format(days, 'day');
  if (Math.abs(days) < 365) return formatter.format(Math.round(days / 30.4375), 'month');
  return formatter.format(Math.round(days / 365.25), 'year');
};
