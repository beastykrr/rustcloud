import { useEffect, useId, useMemo, useState } from 'react';
import { api } from '../api';
import { clamp, formatDuration } from '../format';
import type { Comment, Track } from '../types';
import { Artwork } from './Artwork';

const N=120;
export function TrackWave({track,time,duration,comments,seek}:{track:Track;time:number;duration:number;comments:Comment[];seek:(ms:number)=>void}) {
  const [values,setValues]=useState<number[]|null>(null);
  const [show,setShow]=useState<number|null>(null);
  const clip=useId().replace(/:/g,'');
  useEffect(()=>{
    let live=true;
    setValues(null);
    if(track.waveform_url)api.getTrackWaveform(track.waveform_url).then(data=>{
      if(live && data.length && data.every(Number.isFinite))setValues(Array.from({length:N},(_,i)=>clamp(data[Math.floor(i*data.length/N)],0,100)));
    }).catch(()=>{ /* The time ruler still works without waveform metadata. */ });
    return ()=>{live=false;};
  },[track.waveform_url]);
  const path=useMemo(()=>Array.from({length:N},(_,i)=>{
    const h=values?Math.max(2,values[i]*0.68):3;
    return 'M'+(i*4)+','+(70-h)+'h3v'+h+'h-3z';
  }).join(' '),[values]);
  const progress=duration?clamp(time/duration,0,1):0;
  const markers=useMemo(()=>{
    if(!duration)return [];
    const cells=new Set<number>();
    return comments.filter(c=>{
      if(!Number.isFinite(c.timestamp_ms)||c.timestamp_ms<0||c.timestamp_ms>duration)return false;
      const cell=Math.min(44,Math.floor(c.timestamp_ms/duration*45));
      if(cells.has(cell))return false;cells.add(cell);return true;
    });
  },[comments,duration]);
  const active=markers.find(c=>c.id===show);
  return <div className="rp-wave-block">
    <div className="rp-wave-control" role="slider" aria-label="Позиция воспроизведения" aria-valuemin={0}
      aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(time)} aria-valuetext={formatDuration(time)} tabIndex={duration>0?0:-1}
      onClick={e=>{const box=e.currentTarget.getBoundingClientRect();if(duration && box.width>0)seek(clamp((e.clientX-box.left)/box.width,0,1)*duration);}}
      onKeyDown={e=>{const target=e.key==='Home'?0:e.key==='End'?duration:e.key==='ArrowLeft'?time-5000:e.key==='ArrowRight'?time+5000:null;
        if(target!==null){e.preventDefault();seek(clamp(target,0,duration));}}}>
      <svg viewBox="0 0 480 72" preserveAspectRatio="none" aria-hidden="true">
        <defs><clipPath id={clip}><rect x="0" y="0" width={480*progress} height="72"/></clipPath></defs>
        <path className="rp-wave-idle" d={path}/><path className="rp-wave-done" clipPath={'url(#'+clip+')'} d={path}/>
      </svg>
    </div>
    <div className="rp-markers" aria-label="Комментарии на волне">
      {markers.map(c=><button key={c.id} type="button" className="rp-marker" style={{left:'clamp(9px,'+(100*c.timestamp_ms/duration)+'%,calc(100% - 9px))'}}
        onMouseEnter={()=>setShow(c.id)} onMouseLeave={()=>setShow(null)} onFocus={()=>setShow(c.id)} onBlur={()=>setShow(null)}
        onClick={()=>seek(c.timestamp_ms)} aria-label={formatDuration(c.timestamp_ms)+', '+c.username+': '+c.body}>
        <Artwork className="rp-marker-avatar" size="large" url={c.avatar_url} iconSize={10}/>
      </button>)}
      {active && <span role="tooltip" className="rp-marker-tip"><strong>{active.username} · {formatDuration(active.timestamp_ms)}</strong> {active.body}</span>}
    </div>
    <div className="rp-wave-times"><span>{formatDuration(time)}</span><span>{formatDuration(duration)}</span></div>
  </div>;
}
