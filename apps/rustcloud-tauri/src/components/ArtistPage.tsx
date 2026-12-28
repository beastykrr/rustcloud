import { useEffect, useState } from 'react';
import { api, errText } from '../api';
import type { Playlist } from '../types';
import { Artwork } from './Artwork';
import { PageTracks, shortCount, type Notice, type TrackListActions } from './PageTracks';
import '../pages.css';

export interface ArtistPageProps extends TrackListActions {
  artistId: number;
  oauthConnected: boolean;
  onCollection: (collection: Playlist) => void;
  onToast: Notice;
}
type Artist = Awaited<ReturnType<typeof api.getArtistProfile>>;
export function ArtistPage(props: ArtistPageProps) {
  return <ArtistDetails key={props.artistId + ':' + props.oauthConnected} {...props}/>;
}
function ArtistDetails({ artistId, oauthConnected, onCollection, onToast, ...actions }: ArtistPageProps) {
  const [data,setData]=useState<Artist | null>(null);
  const [error,setError]=useState('');
  const [revision,retry]=useState(0);
  const [tab,setTab]=useState<'tracks'|'collections'>('tracks');
  const [busy,setBusy]=useState(false);
  useEffect(()=>{
    let live=true;
    setError('');
    api.getArtistProfile(artistId).then(next=>{if(live)setData(next);}).catch(e=>{if(live)setError(errText(e));});
    return ()=>{live=false;};
  },[artistId,revision]);
  if(!data) return <section className="view rp-page"><p className="rp-state" role="status">{error || 'Загружаем артиста…'} {error && <button className="rp-link" onClick={()=>retry(r=>r+1)}>Повторить</button>}</p></section>;
  const {profile,tracks,playlists,following}=data;
  const follow=async()=>{
    if(!oauthConnected){onToast('info','Войдите по OAuth, чтобы подписаться');return;}
    if(busy || following == null)return;
    setBusy(true);
    try{await api.toggleFollowArtist(artistId,!following);setData(prev=>prev && ({...prev,following:!following}));}
    catch(e){onToast('error',errText(e));}finally{setBusy(false);}
  };
  return <section className="view rp-page">
    <header className="rc-page-hero rp-hero rp-artist-hero">
      <Artwork className="rp-artist-portrait" size="full" url={profile.avatar_url} iconSize={54}/>
      <div className="rp-hero-data"><span className="rp-kicker">Артист</span><h1>{profile.username}</h1>
        <div className="rp-byline">{profile.city && <span>{profile.city}</span>}{profile.followers_count != null && <span>Подписчики: {shortCount(profile.followers_count)}</span>}
          {profile.track_count != null && <span>Треки: {shortCount(profile.track_count)}</span>}</div>
        {oauthConnected && following!=null && <button className={'btn '+(following?'':'primary')} disabled={busy} aria-pressed={following} onClick={()=>void follow()}>{following?'Вы подписаны':'Подписаться'}</button>}
      </div>
    </header>
    <div className="rp-tabs" role="group" aria-label="Раздел профиля">
      <button aria-pressed={tab==='tracks'} onClick={()=>setTab('tracks')}>Треки</button>
      <button aria-pressed={tab==='collections'} onClick={()=>setTab('collections')}>Альбомы / Плейлисты</button>
    </div>
    {tab==='tracks' ? tracks.length ? <PageTracks tracks={tracks} {...actions}/> : <p className="rp-state">Нет доступных треков.</p>
      : playlists.length ? <div className="rp-collection-grid">{playlists.map(p=><button key={p.id} className="rp-collection-card" onClick={()=>onCollection(p)}>
        <Artwork url={p.artwork_url ?? p.tracks[0]?.artwork_url} className="rp-collection-art" iconSize={28}/>
        <strong>{p.title}</strong><span>{p.is_album?'Альбом':'Плейлист'} · Треков: {p.track_count}</span>
      </button>)}</div> : <p className="rp-state">Нет доступных альбомов или плейлистов.</p>}
  </section>;
}
