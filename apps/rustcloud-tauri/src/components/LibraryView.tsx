import { useMemo, useState } from 'react';
import type {
  HistoryEntry,
  LibrarySub,
  PersistedProfile,
  PlayContext,
  Playlist,
  ProfileLibrary,
  Track,
} from '../types';
import { formatCount } from '../format';
import { Artwork } from './Artwork';
import { CoverCard } from './CoverCard';
import { HistoryView } from './HistoryView';
import { VirtualGrid } from './VirtualGrid';
import { MusicNoteIcon, PlayIcon, RefreshIcon, ShuffleIcon, UserIcon } from './Icons';

interface LibraryViewProps {
  sub: LibrarySub;
  onSub: (sub: LibrarySub) => void;
  profile: PersistedProfile | null;
  history: HistoryEntry[];
  localLikes: Track[];
  library: ProfileLibrary | null;
  libraryLoading: boolean;
  discover: Track[];
  discoverLoading: boolean;
  activeTrackId: number | null;
  playing: boolean;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack: (track: Track) => void;
  onOpenPlaylist: (id: number) => void;
  onConnectProfile: () => void;
  onClearHistory: () => void;
  onArtist: (id: number) => void;
  onPlayAll: (tracks: Track[]) => void;
  onShuffle: (tracks: Track[]) => void;
  onRefreshLibrary: () => void;
}

const SUBS: { key: LibrarySub; label: string }[] = [
  { key: 'overview', label: 'Overview' },
  { key: 'likes', label: 'Likes' },
  { key: 'playlists', label: 'Playlists' },
  { key: 'following', label: 'Following' },
  { key: 'history', label: 'History' },
];

const PLAYLIST_FILTERS: { key: 'all' | 'own' | 'liked'; label: string }[] = [
  { key: 'all', label: 'Все' },
  { key: 'own', label: 'Мои' },
  { key: 'liked', label: 'Лайкнутые' },
];

type PlaylistFilter = 'all' | 'own' | 'liked';

export function playlistArtwork(playlist: Playlist): string | null {
  if (playlist.artwork_url) return playlist.artwork_url;
  const withArt = playlist.tracks.find((track) => track.artwork_url);
  return withArt?.artwork_url ?? null;
}

function playlistSource(playlist: Playlist): 'own' | 'liked' | 'album' {
  if (playlist.source === 'own' || playlist.source === 'liked' || playlist.source === 'album') {
    return playlist.source;
  }
  return playlist.is_album ? 'album' : 'own';
}

function TrackGrid({
  tracks,
  activeTrackId,
  playing,
  onPlayContext,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
}: {
  tracks: Track[];
  activeTrackId: number | null;
  playing: boolean;
  onPlayContext: PlayContext;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenTrack: (track: Track) => void;
}) {
  return (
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
  );
}

function ConnectBanner({ onConnectProfile }: { onConnectProfile: () => void }) {
  return (
    <div className="lib-banner">
      <UserIcon size={17} />
      <span>Укажи свой ник SoundCloud, чтобы подтянуть Likes и Playlists</span>
      <button type="button" className="btn primary banner-btn" onClick={onConnectProfile}>
        Подключить профиль
      </button>
    </div>
  );
}

function LoadingRow({ text }: { text: string }) {
  return (
    <div className="loading-row">
      <span className="spinner" />
      <span>{text}</span>
    </div>
  );
}

function EmptyHint({ text }: { text: string }) {
  return (
    <div className="empty-hint">
      <MusicNoteIcon size={22} />
      <span>{text}</span>
    </div>
  );
}

function SyncIndicator({ active }: { active: boolean }) {
  if (!active) return null;
  return (
    <span className="sync-indicator" title="Обновляем библиотеку в фоне">
      <span className="spinner xs" />
      Синхронизация…
    </span>
  );
}

export function LibraryView({
  sub,
  onSub,
  profile,
  history,
  localLikes,
  library,
  libraryLoading,
  discover,
  discoverLoading,
  activeTrackId,
  playing,
  onPlayContext,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenTrack,
  onOpenPlaylist,
  onConnectProfile,
  onClearHistory,
  onArtist,
  onPlayAll,
  onShuffle,
  onRefreshLibrary,
}: LibraryViewProps) {
  const [likesFilter, setLikesFilter] = useState('');
  const [playlistFilter, setPlaylistFilter] = useState<PlaylistFilter>('all');

  const likesTracks = useMemo(() => {
    const out: Track[] = [];
    const seen = new Set<number>();
    for (const track of localLikes) {
      if (!seen.has(track.id)) {
        seen.add(track.id);
        out.push(track);
      }
    }
    for (const track of library?.likes ?? []) {
      if (!seen.has(track.id)) {
        seen.add(track.id);
        out.push(track);
      }
    }
    return out;
  }, [localLikes, library]);

  const filteredLikes = useMemo(() => {
    const query = likesFilter.trim().toLowerCase();
    if (!query) return likesTracks;
    return likesTracks.filter((track) => {
      const title = (track.title || '').toLowerCase();
      const artist = (track.artist || '').toLowerCase();
      return title.includes(query) || artist.includes(query);
    });
  }, [likesTracks, likesFilter]);

  const playlists = library?.playlists ?? [];
  const filteredPlaylists = useMemo(() => {
    if (playlistFilter === 'all') return playlists;
    return playlists.filter((playlist) => playlistSource(playlist) === playlistFilter);
  }, [playlists, playlistFilter]);

  const playlistCounts = useMemo(() => {
    const counts = { all: playlists.length, own: 0, liked: 0 };
    for (const playlist of playlists) {
      const src = playlistSource(playlist);
      if (src === 'own') counts.own += 1;
      else if (src === 'liked') counts.liked += 1;
    }
    return counts;
  }, [playlists]);

  const followings = library?.followings ?? [];
  const recent = history.slice(0, 12);

  return (
    <div className="view library-view">
      <nav className="lib-tabs" aria-label="Разделы библиотеки">
        {SUBS.map((item) => (
          <button
            key={item.key}
            type="button"
            className={`lib-tab${sub === item.key ? ' active' : ''}`}
            onClick={() => onSub(item.key)}
          >
            {item.label}
            {item.key === 'likes' && likesTracks.length > 0 && (
              <span className="lib-tab-count">{likesTracks.length}</span>
            )}
            {item.key === 'playlists' && profile && playlists.length > 0 && (
              <span className="lib-tab-count">{playlists.length}</span>
            )}
          </button>
        ))}
      </nav>

      {sub === 'overview' && (
        <section>
          {!profile && <ConnectBanner onConnectProfile={onConnectProfile} />}
          <div className="block-head">
            <h2 className="block-title">Недавно прослушано</h2>
            {history.length > 0 && <span className="block-sub">{history.length} треков в истории</span>}
          </div>
          {recent.length > 0 ? (
            <TrackGrid
              tracks={recent.map((entry) => entry.track)}
              activeTrackId={activeTrackId}
              playing={playing}
              onPlayContext={onPlayContext}
              onTogglePause={onTogglePause}
              onEnqueue={onEnqueue}
              onPlayNext={onPlayNext}
              onOpenTrack={onOpenTrack}
            />
          ) : (
            <>
              <EmptyHint text="Здесь появятся треки, которые вы запустите. Пока — популярное на SoundCloud." />
              <div className="block-head">
                <h2 className="block-title">Популярное</h2>
              </div>
              {discoverLoading ? (
                <LoadingRow text="Загружаем популярные треки…" />
              ) : (
                <TrackGrid
                  tracks={discover.slice(0, 18)}
                  activeTrackId={activeTrackId}
                  playing={playing}
                  onPlayContext={onPlayContext}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                  onPlayNext={onPlayNext}
                  onOpenTrack={onOpenTrack}
                />
              )}
            </>
          )}
        </section>
      )}

      {sub === 'likes' && (
        <section>
          {!profile && <ConnectBanner onConnectProfile={onConnectProfile} />}
          {!profile && likesTracks.length === 0 ? (
            <>
              <div className="block-head">
                <h2 className="block-title">Популярное на SoundCloud</h2>
              </div>
              {discoverLoading ? (
                <LoadingRow text="Загружаем популярные треки…" />
              ) : (
                <TrackGrid
                  tracks={discover}
                  activeTrackId={activeTrackId}
                  playing={playing}
                  onPlayContext={onPlayContext}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                  onPlayNext={onPlayNext}
                  onOpenTrack={onOpenTrack}
                />
              )}
            </>
          ) : (
            <>
              <div className="lib-section-head">
                <div className="lib-section-title-row">
                  <h2 className="block-title">Likes · {likesTracks.length}</h2>
                  {profile && <>
                  <SyncIndicator active={libraryLoading} />
                  <button
                    type="button"
                    className="icon-btn small-btn lib-refresh-btn"
                    title="Обновить Likes и Playlists"
                    aria-label="Обновить библиотеку"
                    onClick={onRefreshLibrary}
                    disabled={libraryLoading}
                  >
                    <RefreshIcon size={14} />
                  </button>
                  </>}
                  {filteredLikes.length !== likesTracks.length && (
                    <span className="block-sub lib-filter-count">
                      Показано: {filteredLikes.length}
                    </span>
                  )}
                </div>
                <div className="lib-toolbar">
                  <input
                    className="lib-filter"
                    value={likesFilter}
                    onChange={(event) => setLikesFilter(event.target.value)}
                    placeholder="Фильтр по названию или исполнителю"
                    aria-label="Фильтр Likes"
                    autoComplete="off"
                    spellCheck={false}
                  />
                  <div className="lib-actions">
                    <button
                      type="button"
                      className="btn primary lib-play-all"
                      disabled={filteredLikes.length === 0}
                      onClick={() => onPlayAll(filteredLikes)}
                    >
                      <PlayIcon size={13} />
                      Играть всё
                    </button>
                    <button
                      type="button"
                      className="btn lib-shuffle"
                      disabled={filteredLikes.length === 0}
                      onClick={() => onShuffle(filteredLikes)}
                    >
                      <ShuffleIcon size={14} />
                      Перемешать
                    </button>
                  </div>
                </div>
              </div>

              {libraryLoading && likesTracks.length === 0 ? (
                <LoadingRow text="Загружаем Likes из SoundCloud…" />
              ) : likesTracks.length === 0 ? (
                <>
                  <EmptyHint text="В публичных Likes профиля пока нет треков. Смотрите популярное на SoundCloud." />
                  <TrackGrid
                    tracks={discover.slice(0, 18)}
                    activeTrackId={activeTrackId}
                    playing={playing}
                    onPlayContext={onPlayContext}
                    onTogglePause={onTogglePause}
                    onEnqueue={onEnqueue}
                    onPlayNext={onPlayNext}
                    onOpenTrack={onOpenTrack}
                  />
                </>
              ) : filteredLikes.length === 0 ? (
                <EmptyHint text={`Ничего не найдено по фильтру «${likesFilter}».`} />
              ) : (
                <VirtualGrid
                  items={filteredLikes}
                  columns={6}
                  getKey={(track) => track.id}
                  renderItem={(track, index) => (
                    <CoverCard
                      track={track}
                      active={activeTrackId === track.id}
                      playing={playing}
                      onPlay={() => onPlayContext(filteredLikes, index)}
                      onTogglePause={onTogglePause}
                      onEnqueue={onEnqueue}
                      onPlayNext={onPlayNext}
                      onOpenTrack={onOpenTrack}
                    />
                  )}
                />
              )}
            </>
          )}
        </section>
      )}

      {sub === 'playlists' && (
        <section>
          {!profile ? (
            <>
              <ConnectBanner onConnectProfile={onConnectProfile} />
              <div className="block-head">
                <h2 className="block-title">Популярное на SoundCloud</h2>
              </div>
              {discoverLoading ? (
                <LoadingRow text="Загружаем популярные треки…" />
              ) : (
                <TrackGrid
                  tracks={discover}
                  activeTrackId={activeTrackId}
                  playing={playing}
                  onPlayContext={onPlayContext}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                  onPlayNext={onPlayNext}
                  onOpenTrack={onOpenTrack}
                />
              )}
            </>
          ) : libraryLoading && playlists.length === 0 ? (
            <LoadingRow text="Загружаем Playlists из SoundCloud…" />
          ) : playlists.length > 0 ? (
            <>
              <div className="lib-section-head">
                <div className="lib-section-title-row">
                  <h2 className="block-title">Playlists · {profile.username}</h2>
                  <SyncIndicator active={libraryLoading} />
                  <button
                    type="button"
                    className="icon-btn small-btn lib-refresh-btn"
                    title="Обновить Likes и Playlists"
                    aria-label="Обновить библиотеку"
                    onClick={onRefreshLibrary}
                    disabled={libraryLoading}
                  >
                    <RefreshIcon size={14} />
                  </button>
                </div>
                <div className="chip-row playlist-chips" aria-label="Фильтр плейлистов">
                  {PLAYLIST_FILTERS.map((item) => (
                    <button
                      key={item.key}
                      type="button"
                      className={`chip${playlistFilter === item.key ? ' active' : ''}`}
                      onClick={() => setPlaylistFilter(item.key)}
                    >
                      {item.label}
                      <span className="chip-count">{playlistCounts[item.key]}</span>
                    </button>
                  ))}
                </div>
              </div>

              {filteredPlaylists.length === 0 ? (
                <EmptyHint text="В этой категории плейлистов пока нет." />
              ) : (
                <VirtualGrid
                  items={filteredPlaylists}
                  columns={6}
                  getKey={(playlist) => playlist.id}
                  renderItem={(playlist) => (
                    <article className="cover-card playlist-card">
                      <button
                        type="button"
                        className="cover-card-art playlist-cover-btn"
                        title={`Открыть плейлист «${playlist.title}»`}
                        aria-label={`Открыть плейлист ${playlist.title}`}
                        onClick={() => onOpenPlaylist(playlist.id)}
                      >
                        <Artwork url={playlistArtwork(playlist)} className="cover-art" iconSize={34} size="small" />
                        <span className="cover-play playlist-open-hint">
                          <PlayIcon size={17} />
                        </span>
                        <span className="playlist-count-badge">{playlist.track_count} треков</span>
                        {playlistSource(playlist) === 'liked' && (
                          <span className="playlist-source-badge">Лайкнут</span>
                        )}
                        {playlistSource(playlist) === 'album' && (
                          <span className="playlist-source-badge">Альбом</span>
                        )}
                      </button>
                      <button type="button" className="detail-link cover-title" title={playlist.title} onClick={() => onOpenPlaylist(playlist.id)}>{playlist.title}</button>
                      <div className="cover-artist" title={playlist.artist}>
                        {playlist.artist || 'SoundCloud'}
                      </div>
                    </article>
                  )}
                />
              )}
            </>
          ) : (
            <>
              <EmptyHint text="У профиля нет публичных плейлистов. Смотрите популярное на SoundCloud." />
              <TrackGrid
                tracks={discover.slice(0, 18)}
                activeTrackId={activeTrackId}
                playing={playing}
                onPlayContext={onPlayContext}
                onTogglePause={onTogglePause}
                onEnqueue={onEnqueue}
                onPlayNext={onPlayNext}
                onOpenTrack={onOpenTrack}
              />
            </>
          )}
        </section>
      )}

      {sub === 'following' && (
        <section>
          {!profile ? (
            <>
              <ConnectBanner onConnectProfile={onConnectProfile} />
              <div className="block-head">
                <h2 className="block-title">Популярное на SoundCloud</h2>
              </div>
              {discoverLoading ? (
                <LoadingRow text="Загружаем популярные треки…" />
              ) : (
                <TrackGrid
                  tracks={discover}
                  activeTrackId={activeTrackId}
                  playing={playing}
                  onPlayContext={onPlayContext}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                  onPlayNext={onPlayNext}
                  onOpenTrack={onOpenTrack}
                />
              )}
            </>
          ) : libraryLoading && followings.length === 0 ? (
            <LoadingRow text="Загружаем Following из SoundCloud…" />
          ) : followings.length > 0 ? (
            <>
              <div className="block-head">
                <h2 className="block-title">Following · {profile.username}</h2>
                <span className="block-sub">{followings.length} артистов</span>
              </div>
              <div className="artist-grid">
                {followings.map((artist) => (
                  <button
                    key={artist.id}
                    type="button"
                    className="artist-card"
                    title={`Открыть страницу ${artist.username}`}
                    onClick={() => onArtist(artist.id)}
                  >
                    <Artwork url={artist.avatar_url} className="artist-avatar" iconSize={26} size="large" />
                    <span className="artist-name">{artist.username}</span>
                    <span className="artist-meta">
                      {artist.followers_count != null ? `${formatCount(artist.followers_count)} подписчиков` : 'SoundCloud'}
                    </span>
                  </button>
                ))}
              </div>
            </>
          ) : (
            <EmptyHint text="Профиль пока ни на кого не подписан." />
          )}
        </section>
      )}

      {sub === 'history' && (
        <HistoryView
          embedded
          entries={history}
          activeTrackId={activeTrackId}
          playing={playing}
          onPlayContext={onPlayContext}
          onTogglePause={onTogglePause}
          onEnqueue={onEnqueue}
          onPlayNext={onPlayNext}
          onOpenTrack={onOpenTrack}
          onClear={onClearHistory}
        />
      )}
    </div>
  );
}
