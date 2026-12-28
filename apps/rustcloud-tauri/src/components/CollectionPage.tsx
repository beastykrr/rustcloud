import { useRef, useState } from 'react';
import { api, errText } from '../api';
import { formatDuration } from '../format';
import type { Playlist } from '../types';
import { Artwork } from './Artwork';
import { PlayIcon, QueueIcon, ShuffleIcon } from './Icons';
import { PageTracks, type Notice, type TrackListActions } from './PageTracks';
import '../pages.css';

export interface CollectionPageProps extends TrackListActions {
  playlist: Playlist | null;
  loading: boolean;
  error: string | null;
  onRetry: () => void;
  onToast: Notice;
}

export function CollectionPage({ playlist, loading, error, onRetry, onToast, ...actions }: CollectionPageProps) {
  const adding = useRef(false);
  const [busy, setBusy] = useState(false);
  if (!playlist) return <section className="view rp-page"><div className="message-box" role="status">
    {loading ? 'Загружаем коллекцию…' : error || 'Коллекция недоступна'}
    {!loading && <button className="btn" onClick={onRetry}>Повторить</button>}
  </div></section>;
  const tracks = playlist.tracks;
  const duration = playlist.duration_ms || tracks.reduce((n,t) => n + t.duration_ms,0);
  const date = playlist.created_at ? new Date(playlist.created_at) : null;
  const cover = playlist.artwork_url ?? tracks.find(t => t.artwork_url)?.artwork_url;
  const playAll = (shuffle: boolean) => {
    if (!tracks.length) return;
    const list = [...tracks];
    if (shuffle) for(let i=list.length-1; i>0; i--) {
      const j = Math.floor(Math.random()*(i+1));
      [list[j],list[i]]=[list[i],list[j]];
    }
    actions.onPlayContext(list,0);
  };
  const enqueueAll = async () => {
    if (adding.current) return;
    adding.current = true; setBusy(true);
    let added = 0;
    try {
      // Sequential IPC preserves collection order. Report exactly where a partial enqueue stopped.
      for (const t of tracks) { await api.enqueueTrack(t); added++; }
      onToast('info','Добавлено в очередь: ' + added);
    } catch (e) { onToast('error','Добавлено в очередь: ' + added + '. ' + errText(e)); }
    finally { adding.current=false; setBusy(false); }
  };
  return <section className="view rp-page">
    <header className="rc-page-hero rp-hero rp-collection-hero">
      <div className="rp-hero-data">
        <span className="rp-kicker">{playlist.is_album ? 'Альбом' : 'Плейлист'}</span>
        <h1>{playlist.title}</h1>
        <div className="rp-byline">{playlist.artist && <strong>{playlist.artist}</strong>}{date && Number.isFinite(date.getTime()) && <span>{date.getFullYear()}</span>}</div>
        <p className="rp-summary">Треков: {playlist.track_count || tracks.length}{duration > 0 && ' · ' + formatDuration(duration)}</p>
        <div className="rp-actions">
          <button className="btn primary" disabled={loading || !tracks.length} onClick={()=>playAll(false)}><PlayIcon size={14}/> Играть всё</button>
          <button className="btn" disabled={loading || !tracks.length} onClick={()=>playAll(true)}><ShuffleIcon size={15}/> Перемешать</button>
          <button className="btn" disabled={loading || busy || !tracks.length} onClick={()=>void enqueueAll()}><QueueIcon size={15}/> {busy ? 'Добавляем…' : 'Добавить в очередь'}</button>
        </div>
      </div>
      <Artwork url={cover} className="rp-hero-cover" size="full" iconSize={64}/>
    </header>
    {loading && <div className="rp-state" role="status">Загружаем треки…</div>}
    {error && <div className="rp-state" role="alert">{error} <button className="rp-link" onClick={onRetry}>Повторить</button></div>}
    {tracks.length > 0 ? <PageTracks tracks={tracks} {...actions}/> : !loading && !error && <p className="rp-state">В коллекции нет доступных треков.</p>}
  </section>;
}
