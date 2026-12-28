import { useEffect, useRef, useState } from 'react';
import type { CSSProperties } from 'react';
import { api, errText } from '../api';
import { clamp } from '../format';
import type { Track } from '../types';
import { Artwork } from './Artwork';
import { ExternalIcon, HeartIcon, NextIcon, PauseIcon, PlayIcon, PlusIcon, RepeatIcon, SlidersIcon } from './Icons';
import { dateLabel, shortCount, type Notice } from './PageTracks';
import { CommentForm, DiscussionList, useDiscussion } from './TrackDiscussion';
import { TrackWave } from './TrackWave';
import '../pages.css';

export interface TrackPageProps {
  track: Track; isCurrent: boolean; playing: boolean; positionMs: number; durationMs: number;
  oauthConnected: boolean; liked: boolean; eqLabel: string;
  onLike: (t:Track)=>void; onPlay:(t:Track)=>void; onTogglePause:()=>void; onSeekTo:(t:Track,ms:number)=>void;
  onOpenExternal:(url:string)=>void; onEnqueue:(t:Track)=>void; onPlayNext:(t:Track)=>void;
  onArtist:(id:number)=>void; onTrack:(t:Track)=>void; onEqualizer:()=>void; onToast:Notice;
}
type Artist=Awaited<ReturnType<typeof api.getArtistSummary>>;
type StreamInfo=Awaited<ReturnType<typeof api.getTrackStreamInfo>>;
export function TrackPage(props:TrackPageProps){return <TrackDetails key={props.track.id} {...props}/>;}

function TrackDetails(p:TrackPageProps) {
  const {track:t,oauthConnected,onToast}=p;
  const discussion=useDiscussion(t);
  const [stream,setStream]=useState<StreamInfo|null>(null);
  const [related,setRelated]=useState<Track[]|null>(null);
  const [relatedError,setRelatedError]=useState('');
  const [artist,setArtist]=useState<Artist|null>(null);
  const [seed,setSeed]=useState('');
  const [reposted,setReposted]=useState<boolean|null>(null), [repostError,setRepostError]=useState('');
  const [repostDelta,setRepostDelta]=useState(0);
  const [checkingRepost,setCheckingRepost]=useState(oauthConnected);
  const [repostBusy,setRepostBusy]=useState(false), [followBusy,setFollowBusy]=useState(false);
  const repostLock=useRef(false),followLock=useRef(false);
  const initialLiked=useRef(p.liked);
  const duration=Math.max(0,p.isCurrent && p.durationMs>0 ? p.durationMs : t.duration_ms);
  const time=p.isCurrent ? clamp(p.positionMs,0,duration):0;
  const seek=(ms:number)=>p.onSeekTo(t,Math.round(clamp(ms,0,duration)));
  useEffect(()=>{
    let live=true;
    api.getTrackStreamInfo(t.id).then(r=>{if(live)setStream(r);}).catch(()=>{});
    return ()=>{live=false;};
  },[t.id,p.isCurrent,p.playing]);
  useEffect(()=>{
    let live=true;
    api.getRelatedTracks(t.id).then(list=>{if(live)setRelated(list.filter(x=>x.id!==t.id).slice(0,5));})
      .catch(e=>{if(live)setRelatedError(errText(e));});
    return ()=>{live=false;};
  },[t.id]);
  useEffect(()=>{
    let live=true;
    if(t.artwork_url)api.extractArtworkColor(t.artwork_url).then(rgb=>{
      if(live && rgb.length===3 && rgb.every(Number.isFinite))setSeed('rgb('+rgb.map(v=>clamp(v,0,255)).join(',')+')');
    }).catch(()=>{});
    return ()=>{live=false;};
  },[t.artwork_url]);
  useEffect(()=>{
    let live=true;setArtist(null);
    if(t.artist_id!=null)api.getArtistSummary(t.artist_id).then(r=>{if(live)setArtist(r);}).catch(()=>{});
    return ()=>{live=false;};
  },[t.artist_id,oauthConnected]);
  useEffect(()=>{
    let live=true;setCheckingRepost(oauthConnected);setReposted(null);setRepostError('');setRepostDelta(0);
    if(oauthConnected)api.getTrackRepost(t.id).then(r=>{if(live)setReposted(r);}).catch(e=>{if(live)setRepostError(errText(e));}).finally(()=>{if(live)setCheckingRepost(false);});
    return ()=>{live=false;};
  },[t.id,oauthConnected]);
  const toggleRepost=async()=>{
    if(!oauthConnected){onToast('info','Войдите по OAuth, чтобы делать репосты');return;}
    if(repostLock.current)return;
    repostLock.current=true;setRepostBusy(true);
    try {
      const old=reposted ?? await api.getTrackRepost(t.id);
      await api.setTrackRepost(t.id,!old);
      setReposted(!old);setRepostDelta(n=>n+(old?-1:1));setRepostError('');
      onToast('info',old?'Репост удалён':'Репост добавлен');
    }catch(e){onToast('error',errText(e));}finally{repostLock.current=false;setRepostBusy(false);}
  };
  const follow=async()=>{
    if(followLock.current || !artist || artist.following==null || t.artist_id==null || !oauthConnected)return;
    followLock.current=true;setFollowBusy(true);
    const next=!artist.following;
    try{await api.toggleFollowArtist(t.artist_id,next);setArtist(a=>a && ({...a,following:next}));}
    catch(e){onToast('error',errText(e));}finally{followLock.current=false;setFollowBusy(false);}
  };
  const copy=async()=>{try{await navigator.clipboard.writeText(t.permalink_url);onToast('info','Ссылка скопирована');}catch(e){onToast('error','Не удалось скопировать ссылку: '+errText(e));}};
  const profile=artist?.profile;
  const city=profile?.city ?? t.artist_city;
  const followers=profile?.followers_count ?? t.artist_followers;
  const artistTracks=profile?.track_count ?? t.artist_tracks_count;
  const artistName=t.artist || profile?.username || 'Неизвестный исполнитель';
  const artistLink=t.artist_id!=null ? <button type="button" className="rp-title-link" onClick={()=>p.onArtist(t.artist_id!)}>{artistName}</button> : <strong>{artistName}</strong>;
  const likes=t.likes_count==null?null:Math.max(0,t.likes_count+(oauthConnected?Number(p.liked)-Number(initialLiked.current):0));
  const reposts=t.reposts_count==null?null:Math.max(0,t.reposts_count+repostDelta);
  const released=dateLabel(t.created_at);
  return <section className="view rp-page">
    <header className="rc-page-hero rp-hero rp-track-hero" style={seed?({'--rp-cover-color':seed} as CSSProperties):undefined}>
      <div className="rp-hero-data">
        <div className="rp-track-heading">
          <button className="rp-round-play" aria-label={p.isCurrent && p.playing?'Пауза':'Слушать трек'} onClick={()=>p.isCurrent?p.onTogglePause():p.onPlay(t)}>
            {p.isCurrent && p.playing?<PauseIcon size={22}/>:<PlayIcon size={21}/>}</button>
          <div className="rp-heading-copy"><h1>{t.title}</h1><div className="rp-byline">{artistLink}{released && <time dateTime={t.created_at ?? undefined} title={t.created_at ?? undefined}>{released}</time>}</div></div>
        </div>
        <div className="rp-chips">
          {t.genre && <span>{t.genre}</span>}
          {stream?.format && <span>{stream.format.toUpperCase()}{stream.bitrate_kbps != null && ' '+stream.bitrate_kbps+'k'}</span>}
          {stream && <span>{stream.cached?'В кэше':'Онлайн'}</span>}
          <button className="rp-eq-chip" onClick={p.onEqualizer}><SlidersIcon size={12}/> EQ{p.eqLabel ? ' · '+p.eqLabel : ''}</button>
        </div>
        <TrackWave track={t} time={time} duration={duration} comments={discussion.comments} seek={seek}/>
        <CommentForm d={discussion} time={time} connected={oauthConnected}/>
        <div className="rp-actions rp-track-actions">
          <button className={'btn'+(p.liked?' is-on':'')} aria-pressed={p.liked} onClick={()=>p.onLike(t)}
            title={oauthConnected?'Лайк SoundCloud':'Лайк сохраняется на этом устройстве'}><HeartIcon size={14} filled={p.liked}/> {likes!=null?shortCount(likes):'Нравится'}</button>
          <button className={'btn'+(reposted?' is-on':'')} aria-pressed={reposted===true} disabled={repostBusy || (oauthConnected && checkingRepost)} onClick={()=>void toggleRepost()} title={repostError || undefined}><RepeatIcon size={14}/> Репост</button>
          <button className="btn" disabled={!t.permalink_url} onClick={()=>void copy()}>Копировать ссылку</button>
          <button className="btn" onClick={()=>p.onEnqueue(t)}><PlusIcon size={13}/> В очередь</button>
          <button className="btn" onClick={()=>p.onPlayNext(t)}><NextIcon size={13}/> Играть следующим</button>
          <button className="btn" disabled={!t.permalink_url} onClick={()=>p.onOpenExternal(t.permalink_url)}>Открыть на SC <ExternalIcon size={13}/></button>
        </div>
      </div>
      <Artwork url={t.artwork_url} className="rp-hero-cover" size="full" iconSize={64}/>
    </header>
    <div className="rp-track-body">
      <DiscussionList track={t} d={discussion} connected={oauthConnected} seek={seek}/>
      <aside className="rp-aside">
        <section className="rp-box rp-artist-box">
          <div className="rp-artist-line"><Artwork url={profile?.avatar_url ?? t.artist_avatar ?? t.avatar_url} className="rp-artist-avatar" iconSize={22}/>
            <div>{artistLink}{city && <small>{city}</small>}</div></div>
          {(followers!=null || artistTracks!=null) && <p className="rp-artist-numbers">{followers!=null && <span>Подписчики: {shortCount(followers)}</span>}{artistTracks!=null && <span>Треки: {shortCount(artistTracks)}</span>}</p>}
          {oauthConnected && artist?.following!=null && <button className="btn" aria-pressed={artist.following} disabled={followBusy} onClick={()=>void follow()}>{artist.following?'Вы подписаны':'Подписаться'}</button>}
        </section>
        <dl className="rp-stats">{[['Прослушивания',t.playback_count],['Лайки',likes],['Репосты',reposts]].map(([label,value])=>
          <div key={String(label)}><dt>{label}</dt><dd title={value==null?undefined:String(value)}>{shortCount(typeof value==='number'?value:null)}</dd></div>)}</dl>
        {t.description && <details className="rp-box rp-description"><summary>Описание трека<span className="rp-description-preview">{t.description}</span></summary><p>{t.description}</p></details>}
        <section className="rp-box"><h2>Похожие треки</h2>
          {related && related.length>0 ? <ol className="rp-related">{related.map(r=><li key={r.id}><button onClick={()=>p.onTrack(r)}>
            <Artwork url={r.artwork_url??r.avatar_url} className="rp-related-cover" iconSize={13}/><span><strong>{r.title}</strong><small>{r.artist}</small></span>
          </button></li>)}</ol> : <p className="rp-muted">{relatedError?'Не удалось загрузить рекомендации.':related?'Похожие треки не найдены.':'Загружаем…'}</p>}
        </section>
      </aside>
    </div>
  </section>;
}
