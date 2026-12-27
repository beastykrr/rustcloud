import { useMemo } from 'react';
import type { HistoryEntry, LibrarySub, PersistedProfile, Playlist, ProfileLibrary, Track } from '../types';
import { formatCount } from '../format';
import { Artwork } from './Artwork';
import { CoverCard } from './CoverCard';
import { HistoryView } from './HistoryView';
import { MusicNoteIcon, PlayIcon, UserIcon } from './Icons';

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
  onPlay: (track: Track) => void;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
  onPlayNext: (track: Track) => void;
  onOpenPlaylist: (id: number) => void;
  onConnectProfile: () => void;
  onClearHistory: () => void;
  onSearch: (query: string) => void;
}

const SUBS: { key: LibrarySub; label: string }[] = [
  { key: 'overview', label: 'Overview' },
  { key: 'likes', label: 'Likes' },
  { key: 'playlists', label: 'Playlists' },
  { key: 'following', label: 'Following' },
  { key: 'history', label: 'History' },
];

export function playlistArtwork(playlist: Playlist): string | null {
  if (playlist.artwork_url) return playlist.artwork_url;
  const withArt = playlist.tracks.find((track) => track.artwork_url);
  return withArt?.artwork_url ?? null;
}

function TrackGrid({
  tracks,
  activeTrackId,
  playing,
  onPlay,
  onTogglePause,
  onEnqueue,
}: {
  tracks: Track[];
  activeTrackId: number | null;
  playing: boolean;
  onPlay: (track: Track) => void;
  onTogglePause: () => void;
  onEnqueue: (track: Track) => void;
}) {
  return (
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
  onPlay,
  onTogglePause,
  onEnqueue,
  onPlayNext,
  onOpenPlaylist,
  onConnectProfile,
  onClearHistory,
  onSearch,
}: LibraryViewProps) {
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

  const playlists = library?.playlists ?? [];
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
              onPlay={onPlay}
              onTogglePause={onTogglePause}
              onEnqueue={onEnqueue}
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
                  onPlay={onPlay}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                />
              )}
            </>
          )}
        </section>
      )}

      {sub === 'likes' && (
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
                  onPlay={onPlay}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                />
              )}
            </>
          ) : (
            <>
              <div className="block-head">
                <h2 className="block-title">Likes · {profile.username}</h2>
                {!libraryLoading && <span className="block-sub">{likesTracks.length} треков</span>}
              </div>
              {libraryLoading && likesTracks.length === 0 ? (
                <LoadingRow text="Загружаем Likes из SoundCloud…" />
              ) : likesTracks.length > 0 ? (
                <TrackGrid
                  tracks={likesTracks}
                  activeTrackId={activeTrackId}
                  playing={playing}
                  onPlay={onPlay}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                />
              ) : (
                <>
                  <EmptyHint text="В публичных Likes профиля пока нет треков. Смотрите популярное на SoundCloud." />
                  <TrackGrid
                    tracks={discover.slice(0, 18)}
                    activeTrackId={activeTrackId}
                    playing={playing}
                    onPlay={onPlay}
                    onTogglePause={onTogglePause}
                    onEnqueue={onEnqueue}
                  />
                </>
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
                  onPlay={onPlay}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
                />
              )}
            </>
          ) : libraryLoading && playlists.length === 0 ? (
            <LoadingRow text="Загружаем Playlists из SoundCloud…" />
          ) : playlists.length > 0 ? (
            <>
              <div className="block-head">
                <h2 className="block-title">Playlists · {profile.username}</h2>
                <span className="block-sub">{playlists.length} плейлистов</span>
              </div>
              <div className="cover-grid">
                {playlists.map((playlist) => (
                  <article key={playlist.id} className="cover-card playlist-card">
                    <button
                      type="button"
                      className="cover-card-art playlist-cover-btn"
                      title={`Открыть плейлист «${playlist.title}»`}
                      aria-label={`Открыть плейлист ${playlist.title}`}
                      onClick={() => onOpenPlaylist(playlist.id)}
                    >
                      <Artwork url={playlistArtwork(playlist)} className="cover-art" iconSize={34} />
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
                ))}
              </div>
            </>
          ) : (
            <>
              <EmptyHint text="У профиля нет публичных плейлистов. Смотрите популярное на SoundCloud." />
              <TrackGrid
                tracks={discover.slice(0, 18)}
                activeTrackId={activeTrackId}
                playing={playing}
                onPlay={onPlay}
                onTogglePause={onTogglePause}
                onEnqueue={onEnqueue}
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
                  onPlay={onPlay}
                  onTogglePause={onTogglePause}
                  onEnqueue={onEnqueue}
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
                    title={`Найти треки ${artist.username}`}
                    onClick={() => onSearch(artist.username)}
                  >
                    <Artwork url={artist.avatar_url} className="artist-avatar" iconSize={26} />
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
          onPlay={onPlay}
          onTogglePause={onTogglePause}
          onEnqueue={onEnqueue}
          onPlayNext={onPlayNext}
          onClear={onClearHistory}
        />
      )}
    </div>
  );
}
