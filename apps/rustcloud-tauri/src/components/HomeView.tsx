import { DetailLink } from '../detailNavigation';
import { useEffect, useRef, useState } from 'react';
import type { HistoryEntry, HomeData, HomeMix, PlayContext, Playlist, ProfileInfo, Track } from '../types';
import { Artwork } from './Artwork';
import { CoverCard } from './CoverCard';
import { HeartIcon, PauseIcon, PlayIcon, RefreshIcon } from './Icons';
import { formatCount } from '../format';
import '../home-settings.css';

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
  likes: Track[];
  history: HistoryEntry[];
  username: string | null;
  onOpenLikes: () => void;
  onOpenArtist: (artist: ProfileInfo) => void;
  onOpenMix: (mix: HomeMix) => void;
  onRefresh: () => void;
  onSelect: (query: string | null, label: string | null) => void;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack?: (track: Track) => void;
  onOpenPlaylist: (id: number) => void;
}
const GENRES = ['Electronic', 'Lo-Fi', 'Hip-Hop', 'Synthwave', 'Ambient', 'Rock', 'Phonk', 'Jazz'];
const MOODS = [['focus', 'Для работы'], ['phonk', 'Вечерний драйв'], ['chill', 'Расслабление'], ['dance', 'Танцы'], ['night drive', 'Ночная поездка']];
type CollectionTile = { key: string; title: string; detail: string; art: string | null; track?: Track; open: () => void };
function distinct<T>(items: T[], key: (item: T) => string | number) {
  const used = new Set<string | number>();
  return items.filter((x) => { const id = key(x); if (used.has(id)) return false; used.add(id); return true; });
}

function Shelf({ title, count, empty, children }: {
  title: string; count: number; empty: string; children: (n: number) => React.ReactNode;
}) {
  const [expanded, setExpanded] = useState(false);
  return <section className="rc-shelf" aria-label={title}>
    <div className="block-head"><h2 className="block-title">{title}</h2>
      {count > 5 && <button className="rc-link" type="button" aria-expanded={expanded}
        onClick={() => setExpanded(!expanded)}>{expanded ? 'Свернуть' : 'Показать ещё'}</button>}
    </div>
    {count ? <div className="rc-shelf-grid">{children(expanded ? count : 5)}</div> : <p className="rc-hint">{empty}</p>}
  </section>;
}

function CollectionCard({ tile }: { tile: CollectionTile }) {
  return <article className="cover-card">
    <button className="cover-card-art" type="button" title={tile.title} aria-label={tile.title} onClick={tile.open}>
      <Artwork url={tile.art} className="cover-art" iconSize={34} size="small" />
      <span className="cover-play"><PlayIcon size={16} /></span>
    </button>
    {tile.track ? <><DetailLink className="cover-title" track={tile.track}/><DetailLink className="cover-artist" track={tile.track} artist/></>
    : <><button type="button" className="cover-title detail-link" onClick={tile.open} title={tile.title}>{tile.title}</button><div className="cover-artist">{tile.detail}</div></>}
  </article>;
}
function artistMeta(artist: ProfileInfo) {
  return [
    artist.followers_count != null ? `${formatCount(artist.followers_count)} подписчиков` : '',
    artist.track_count != null ? `${formatCount(artist.track_count)} треков` : '',
  ].filter(Boolean).join(' · ');
}

export function HomeView(p: HomeViewProps) {
  const { home, likes, history, username } = p;
  const shelves = home?.shelves ?? [];
  const trending = distinct(home?.trending ?? [], t => t.id);
  const suggested = (home?.suggested_artists ?? []).slice(0, 5);
  const fresh = (home?.new_tracks_artists ?? []).slice(0, 5);
  // Prefer the named recommendation shelf to arbitrary catalog or genre charts.
  const seeds = shelves.find(s => /more of what you like|related|recommend/i.test(s.title) && s.tracks.length);
  const recommendations = distinct([...(seeds?.tracks ?? []), ...shelves.flatMap(s => s.tracks), ...(home?.recommendations ?? [])], t => t.id);
  const namedMixes = shelves.filter(s => /mix(ed)? for|made for|mixes/i.test(s.title));
  const mixShelves = [...namedMixes, ...shelves.filter(s => !namedMixes.includes(s))];
  const mixTile = (m: HomeMix): CollectionTile => ({
    key: 'mix:' + m.id, title: m.title, detail: 'Микс', art: m.artwork_url, open: () => p.onOpenMix(m),
  });
  const playlistTile = (pl: Playlist): CollectionTile => ({
    key: 'list:' + pl.id, title: pl.title, detail: pl.artist || 'Плейлист',
    art: pl.artwork_url ?? pl.tracks.find(t => t.artwork_url)?.artwork_url ?? null,
    open: () => p.onOpenPlaylist(pl.id),
  });
  // Saved playlists are the user's library, not SoundCloud's personalized mixes.
  const mixes = distinct([...mixShelves.flatMap(s => [
    ...s.mixes.map(mixTile), ...(namedMixes.includes(s) ? s.playlists.map(playlistTile) : []),
  ]), ...(home?.mixes ?? []).map(playlistTile)], x => x.key);
  const savedPlaylists = distinct((home?.playlists ?? []).map(playlistTile), x => x.key);
  const mixKeys = new Set(mixes.map(m => m.key));
  const collections = distinct(shelves.flatMap(s => s.playlists.map(playlistTile)), x => x.key)
    .filter(tile => !mixKeys.has(tile.key) && !savedPlaylists.some(saved => saved.key === tile.key));
  const recent = distinct(history.map(h => h.track), t => t.id);
  const trackTile = (t: Track, list: Track[], index: number): CollectionTile => ({
    key: 'track:' + t.id, track: t, title: t.title, detail: t.artist, art: t.artwork_url, open: () => p.onPlayContext(list, index),
  });
  const quick = distinct([...recent.slice(0, 4).map((t, i) => trackTile(t, recent, i)),
    ...likes.slice(0, 4).map((t, i) => trackTile(t, likes, i)), ...savedPlaylists.slice(0,4), ...mixes.slice(0,4),
    ...suggested.map(a => ({key: 'artist:' + a.id, title: a.username, detail: 'Артист', art: a.avatar_url, open: () => p.onOpenArtist(a)}))], x => x.key).slice(0, 4);
  const filtered = p.label !== null || p.results !== null;
  const detailHeading = useRef<HTMLHeadingElement>(null);
  const returnTo = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (filtered) {
      const active = document.activeElement;
      if (active instanceof HTMLElement && active !== detailHeading.current) returnTo.current = active;
      detailHeading.current?.focus();
    } else if (returnTo.current?.isConnected) {
      returnTo.current.focus({ preventScroll: true });
      returnTo.current = null;
    }
  }, [filtered, p.label]);
  const renderTracks = (list: Track[], n: number) => list.slice(0, n).map((track, i) =>
    <CoverCard key={track.id} track={track} active={track.id === p.activeTrackId} playing={p.playing}
      onPlay={() => p.onPlayContext(list, i)} onTogglePause={p.onTogglePause} onEnqueue={p.onEnqueue} onPlayNext={p.onPlayNext} onOpenTrack={p.onOpenTrack} />);
  const warning = p.homeError || home?.warnings?.filter(Boolean).join(' · ');

  return <div className="view rc-home">
    <div className="rc-home-main">
      {filtered ? <section className="rc-selected-tracks">
        <button type="button" className="rc-link" onClick={() => p.onSelect(null,null)}>← На главную</button>
        <h1 className="view-title" ref={detailHeading} tabIndex={-1}>{p.label || 'Подборка'}</h1>
        {p.loading ? <p role="status">Загружаем треки…</p> : p.error ? <p role="alert">{p.error}</p> :
          <Shelf key={p.label} title="Треки" count={p.results?.length ?? 0} empty="В подборке пока нет треков.">
            {n => renderTracks(p.results ?? [],n)}
          </Shelf>}
      </section> : <>
      <section className="rc-likes-banner" aria-label="Your likes">
        <div><span className="rc-overline">Ваша коллекция</span>
          <h1>Your likes</h1><span>{likes.length} треков</span></div>
        <HeartIcon filled size={64} className="rc-hero-heart" />
        <div className="rc-banner-actions"><button className="btn" onClick={p.onOpenLikes}>Открыть</button>
          <button className="btn primary" disabled={!likes.length} onClick={() => p.onPlayContext(likes,0)}><PlayIcon size={15}/> Играть</button></div>
      </section>
      {quick.length > 0 && <nav className="rc-shortcuts" aria-label="Быстрый доступ">{quick.map(t =>
        <button type="button" key={t.key} onClick={t.open} title={t.title}>
          <Artwork className="rc-quick-art" url={t.art} size="small" /><span><strong>{t.title}</strong><small>{t.detail}</small></span>
        </button>)}</nav>}
      {p.homeLoading && <p className="rc-hint" role="status">Загружаем рекомендации…</p>}
      {warning && <p className="rc-hint" role="status">{warning} <button type="button" className="rc-link" disabled={p.homeLoading} onClick={p.onRefresh}>Повторить</button></p>}
      {(trending.length > 0 || (home && !username && !p.homeLoading && !recommendations.length && !mixes.length)) &&
        <Shelf title="Популярное на SoundCloud" count={trending.length}
          empty="Популярные треки сейчас недоступны. Попробуйте обновить главную.">{n => renderTracks(trending, n)}</Shelf>}
      <Shelf title="More of what you like" count={recommendations.length}
        empty={p.homeLoading ? 'Подбираем треки…' : 'Добавьте треки в лайки или подключите профиль для персональных рекомендаций.'}>
        {n => renderTracks(recommendations, n)}
      </Shelf>
      <Shelf title={username ? `Mixed for ${username}` : 'Миксы для вас'} count={mixes.length}
        empty={p.homeLoading ? 'Ищем подборки…' : 'Для этого профиля пока нет доступных миксов.'}>
        {n => mixes.slice(0,n).map(tile => <CollectionCard tile={tile} key={tile.key}/>)}
      </Shelf>
      {savedPlaylists.length > 0 && <Shelf title="Ваши плейлисты" count={savedPlaylists.length} empty="">
        {n => savedPlaylists.slice(0,n).map(tile => <CollectionCard tile={tile} key={tile.key}/>)}
      </Shelf>}
      {collections.length > 0 && <Shelf title="Подборки SoundCloud" count={collections.length} empty="">
        {n => collections.slice(0,n).map(tile => <CollectionCard tile={tile} key={tile.key}/>)}
      </Shelf>}
      </>}
      <details className="rc-genres"><summary>Жанры и настроения</summary>
        <div className="chip-row">{[['', 'Сбросить'], ...GENRES.map(g => [g,g]), ...MOODS].map(([q,label]) =>
          <button type="button" key={label} className={'chip' + (p.label === label ? ' active' : '')}
            aria-pressed={p.label === label} onClick={() => p.onSelect(q || null,q ? label : null)}>{label}</button>)}</div>

      </details>
    </div>
    <aside className="rc-home-aside" aria-label="Артисты и лайки">
      <section><h2>New tracks</h2><div className="rc-faces">{fresh.map(a =>
        <button type="button" key={a.id} onClick={() => p.onOpenArtist(a)} aria-label={`Новые треки: ${a.username}`} title={a.username}>
          <Artwork className="rc-face" url={a.avatar_url} size="small" iconSize={16}/><i aria-hidden="true"/></button>)}</div>
        {!fresh.length && <p className="rc-hint">Новых релизов от подписок пока нет.</p>}
      </section>
      <section><div className="rc-side-head"><h2>Artists you should follow</h2>
        <button type="button" className="rc-link" onClick={p.onRefresh} disabled={p.homeLoading} aria-label="Refresh artists"><RefreshIcon size={13}/> Refresh</button></div>
        {suggested.map(a => <button type="button" className="rc-artist-row" key={a.id} onClick={() => p.onOpenArtist(a)}>
          <Artwork className="rc-avatar" url={a.avatar_url} size="small" iconSize={15}/>
          <span className="rc-row-copy"><strong>{a.username}</strong><small>{artistMeta(a) || 'Артист'}</small></span>
        </button>)}
        {!suggested.length && <p className="rc-hint">Рекомендаций артистов пока нет.</p>}
      </section>
      <section><div className="rc-side-head"><h2>{likes.length} likes</h2><button type="button" className="rc-link" onClick={p.onOpenLikes}>View all</button></div>
        {likes.slice(0,5).map((t,i) => <div className="rc-like-row" key={t.id}>
          <Artwork className="rc-like-art" url={t.artwork_url} size="small" iconSize={14}/>
          <span className="rc-row-copy"><DetailLink className="home-like-artist" track={t} artist/><DetailLink className="home-like-title" track={t}/></span>
          <button className="rc-mini-play" type="button" onClick={() => t.id === p.activeTrackId ? p.onTogglePause() : p.onPlayContext(likes,i)}
            aria-label={t.id === p.activeTrackId && p.playing ? 'Пауза' : `Играть: ${t.title}`}>
            {t.id === p.activeTrackId && p.playing ? <PauseIcon size={14}/> : <PlayIcon size={14}/>}</button></div>)}
        {!likes.length && <p className="rc-hint">Здесь появятся понравившиеся треки.</p>}
      </section>
    </aside>
  </div>;
}
