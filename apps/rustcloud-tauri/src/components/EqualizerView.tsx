import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent, PointerEvent } from 'react';
import { api, errText } from '../api';
import { boundGain, EQ_CENTERS, frequencyResponse } from '../eqResponse';
import { EQ_FREQ_LABELS, EQ_PRESETS } from '../themes';
import '../settings-eq.css';

type EqSettings = Awaited<ReturnType<typeof api.getEqSettings>>;
type Operation = { key: string; run: () => Promise<void> };
// One ordered stream of edits, even if the user navigates away and immediately returns.
// Coalesce neighbouring slider updates. Presets, reset and save create ordering barriers.
const writes: Operation[] = [];
let writing = false;
function enqueue(run: () => Promise<void>, key = '') {
  const last = writes[writes.length-1];
  if (key && last?.key === key) last.run = run;
  else writes.push({ key, run });
  if (writing) return;
  writing = true;
  void (async () => {
    try { while (writes.length) await writes.shift()!.run(); }
    finally { writing = false; }
  })();
}

const dbText = (v: number) => (v > 0 ? '+' : '') + v.toLocaleString('ru-RU', {maximumFractionDigits:1}) + ' дБ';
const X0=44,X1=854,Y0=18,Y1=170;
const xFor = (f:number) => X0+(X1-X0)*Math.log10(f/20)/3;
const yFor = (v:number) => Y0+(12-v)*(Y1-Y0)/24;

function ResponsePlot({gains,preamp,enabled,onGain}:{gains:number[];preamp:number;enabled:boolean;onGain:(i:number,v:number)=>void}) {
  const curve=useMemo(()=>frequencyResponse(gains,preamp,enabled),[gains,preamp,enabled]);
  const path=useMemo(()=>curve.map(({f,db},i)=>(i?'L':'M')+xFor(f).toFixed(1)+' '+yFor(db).toFixed(1)).join(' '),[curve]);
  const id=useId().replace(/:/g,'');
  const drag=useRef<{index:number;startY:number;gain:number;pointerId:number}|null>(null);
  const move=(e:PointerEvent<SVGSVGElement>)=>{
    const d=drag.current;
    if(!d||e.pointerId!==d.pointerId)return;
    const matrix=e.currentTarget.getScreenCTM();
    if(!matrix || !matrix.d)return;
    const gain=boundGain(d.gain+(d.startY-e.clientY)*24/(matrix.d*(Y1-Y0)));
    onGain(d.index,Math.round(gain*2)/2);
  };
  const key=(e:KeyboardEvent<SVGCircleElement>,i:number)=>{
    const delta=e.key==='ArrowUp'||e.key==='ArrowRight'?0.5:e.key==='ArrowDown'||e.key==='ArrowLeft'?-0.5:0;
    if(!delta&&e.key!=='Home'&&e.key!=='End')return;
    e.preventDefault();onGain(i,e.key==='Home'?-12:e.key==='End'?12:boundGain((gains[i]??0)+delta));
  };
  const peak=Math.max(...curve.map(p=>p.db));
  return <div className="rc-eq-plot">
    <div className="rc-eq-section-title"><h2>АЧХ</h2><span>Расчёт при 48 кГц · до лимитера</span></div>
    <svg viewBox="0 0 880 198" role="group" aria-label="Частотная характеристика. Точки регулируют усиление полос."
      onPointerMove={move} onPointerUp={()=>{drag.current=null;}} onPointerCancel={()=>{drag.current=null;}} onLostPointerCapture={()=>{drag.current=null;}}>
      <defs><clipPath id={'clip'+id}><rect x={X0} y={Y0} width={X1-X0} height={Y1-Y0}/></clipPath></defs>
      {[-12,-6,0,6,12].map(v=><g key={v}><line className={v===0?'zero':''} x1={X0} x2={X1} y1={yFor(v)} y2={yFor(v)}/>
        <text x={X0-7} y={yFor(v)+4} textAnchor="end">{v>0?'+'+v:v}</text></g>)}
      {[31,125,500,2000,8000,16000].map(f=><g key={f}><line x1={xFor(f)} x2={xFor(f)} y1={Y0} y2={Y1}/>
        <text x={xFor(f)} y={Y1+18} textAnchor="middle">{f<1000?f:f/1000+'k'}</text></g>)}
      <g clipPath={'url(#clip'+id+')'}><path d={path+'L'+X1+' '+Y1+'H'+X0+'Z'} className="eq-area"/>
        <path d={path} className="eq-curve"/></g>
      {EQ_CENTERS.map((f,i)=><circle key={f} cx={xFor(f)} cy={yFor(boundGain(gains[i]??0))} r={5}
        className="rc-eq-handle" role="slider" tabIndex={0} aria-label={f+' Гц'} aria-valuemin={-12} aria-valuemax={12}
        aria-valuenow={gains[i]??0} aria-valuetext={dbText(gains[i]??0)} onKeyDown={e=>key(e,i)}
        onPointerDown={e=>{if(e.button!==0)return;drag.current={index:i,startY:e.clientY,gain:gains[i]??0,pointerId:e.pointerId};
          e.currentTarget.setPointerCapture(e.pointerId);}}><title>{f} Гц · {dbText(gains[i]??0)}</title></circle>)}
    </svg>
    <p className="rc-eq-meter" title="Расчётное усиление; не измеритель уровня играющей записи.">
      <span className={'rc-eq-dot'+(enabled&&peak>0.05?' engaged':'')}/>
      {enabled ? 'Лимитер включён · максимум АЧХ '+dbText(peak) : 'Bypass · сигнал без эквализации'}
    </p>
  </div>;
}

function Spectrum({playing,enabled}:{playing:boolean;enabled:boolean}) {
  const [bars,setBars]=useState<number[]>([]);
  const [failure,setFailure]=useState('');
  const [visible,setVisible]=useState(()=>!document.hidden);
  useEffect(()=>{const update=()=>setVisible(!document.hidden);document.addEventListener('visibilitychange',update);
    return ()=>document.removeEventListener('visibilitychange',update);},[]);
  useEffect(()=>{
    let live=true,timer:ReturnType<typeof setTimeout>|undefined;
    setBars([]);setFailure('');
    if(!playing||!enabled||!visible)return;
    const poll=async()=>{
      try {
        const next=await api.getFftBars();
        if(live){setBars(next);setFailure('');}
      }catch(e){if(live)setFailure(errText(e));}
      if(live)timer=setTimeout(()=>void poll(),80);
    };
    void poll();
    return ()=>{live=false;clearTimeout(timer);};
  },[playing,enabled,visible]);
  const N=64;
  const path=Array.from({length:Math.min(N,bars.length)},(_,i)=>{
    const start=Math.floor(i*bars.length/Math.min(N,bars.length)),end=Math.ceil((i+1)*bars.length/Math.min(N,bars.length));
    const level=Math.max(0,...bars.slice(start,end).filter(Number.isFinite));const h=Math.min(1,level)*60;
    const width=640/Math.min(N,bars.length), x=i*width;
    return 'M'+x.toFixed(1)+' 64v-'+h.toFixed(2)+'h'+(width*.7).toFixed(1)+'v'+h.toFixed(2)+'z';
  }).join(' ');
  return <section className="rc-eq-card rc-spectrum"><div className="rc-eq-section-title"><h2>Спектр</h2>
    <span>{!enabled?'Выключен в настройках аудио':!playing?'На паузе':failure?'Нет данных':'FFT'}</span></div>
    <svg viewBox="0 0 640 68" preserveAspectRatio="none" role="img" aria-label="Живой спектр сигнала"><path d={path}/></svg>
    {failure && <p role="status">{failure}</p>}</section>;
}

export function EqualizerView({playing,visualizerEnabled=true}:{playing:boolean;visualizerEnabled?:boolean}) {
  const [settings,setSettings]=useState<EqSettings|null>(null);
  const [name,setName]=useState(''),[error,setError]=useState(''),[busy,setBusy]=useState(false);
  const live=useRef(false);
  const pending=useRef(false);
  const load=useCallback(async()=>{const s=await api.getEqSettings();if(live.current)setSettings(s);},[]);
  const refresh=useCallback(()=>enqueue(async()=>{try{await load();if(live.current)setError('');}
    catch(e){if(live.current)setError(errText(e));}}),[load]);
  useEffect(()=>{live.current=true;refresh();return()=>{live.current=false;};},[refresh]);
  const change=(optimistic:(s:EqSettings)=>EqSettings,write:()=>Promise<unknown>,key:string)=>{
    if(pending.current)return;
    setSettings(s=>s?optimistic(s):s);setError('');
    enqueue(async()=>{try{await write();}catch(e){if(live.current)setError(errText(e));
      try{await load();}catch{/* keep original error */}}},key);
  };
  const action=(write:()=>Promise<unknown>,clearName=false)=>{
    if(pending.current)return;
    pending.current=true;setBusy(true);setError('');
    enqueue(async()=>{try{await write();await load();if(live.current&&clearName)setName('');}
      catch(e){if(live.current)setError(errText(e));}
      finally{pending.current=false;if(live.current)setBusy(false);}});
  };
  const gain=(i:number,next:number)=>change(s=>({...s,gains:s.gains.map((v,j)=>j===i?next:v),preset:null}),
    ()=>api.eqSetBand(i,next),'band'+i);
  const s=settings;
  return <div className="view rc-equalizer">
    <header className="rc-eq-header"><div><h1 className="view-title">Эквалайзер</h1><p className="view-sub">10 полос · 31 Гц — 16 кГц</p></div>
      {s&&<button type="button" className={'rc-eq-power'+(s.enabled?' on':'')} role="switch" aria-checked={s.enabled}
        disabled={busy} onClick={()=>change(v=>({...v,enabled:!s.enabled}),()=>api.eqSetEnabled(!s.enabled),'enabled')}>
        <i aria-hidden="true"/>{s.enabled?'Включён':'Bypass'}</button>}</header>
    {error && <p className="rc-inline-error" role="alert">{error} <button type="button" className="rc-link" onClick={refresh}>Повторить</button></p>}
    {!s ? <p role="status">{error?'Настройки не загружены.':'Загрузка эквалайзера…'}</p> :
    <><section className="rc-eq-card"><ResponsePlot gains={s.gains} preamp={s.preamp_db} enabled={s.enabled} onGain={gain}/>
      <fieldset disabled={busy} className="rc-eq-controls"><legend className="rc-assist">Полосы эквалайзера</legend>
        {EQ_FREQ_LABELS.map((f,i)=><label className="rc-eq-band" key={f}><output>{dbText(s.gains[i]??0)}</output>
          <input type="range" min={-12} max={12} step={0.5} value={s.gains[i]??0} aria-label={'Усиление '+EQ_CENTERS[i]+' Гц'}
            onChange={e=>gain(i,Number(e.currentTarget.value))}/><span>{f}</span></label>)}</fieldset>
      <div className="rc-eq-preamp"><label>Preamp <output>{dbText(s.preamp_db)}</output><input type="range" min={-12} max={12} step={0.5}
        aria-label="Предусиление" disabled={busy} value={s.preamp_db} onChange={e=>{const v=Number(e.currentTarget.value);
          change(a=>({...a,preamp_db:v,preset:null}),()=>api.eqSetPreamp(v),'preamp');}}/></label>
        <button type="button" className="btn" disabled={busy} onClick={()=>action(()=>api.eqReset())}>Сброс в 0</button></div>
    </section>
    <Spectrum playing={playing} enabled={visualizerEnabled}/>
    <section className="rc-eq-card rc-eq-presets"><h2>Пресеты</h2><div className="rc-eq-pills">
      {EQ_PRESETS.map(p=><button key={p.key} type="button" className="preset-btn" disabled={busy}
        aria-pressed={s.preset===p.key} onClick={()=>action(()=>api.eqApplyPreset(p.key))}>{p.label}</button>)}</div>
      {s.custom_eq_presets.length>0 && <ul className="rc-custom-presets">{s.custom_eq_presets.map(p=><li key={p.name}>
        <button className="btn" type="button" disabled={busy} onClick={()=>action(()=>api.applyCustomEqPreset(p.name))}>{p.name}</button>
        <button className="rc-link" type="button" aria-label={'Удалить пресет '+p.name} disabled={busy} onClick={()=>action(()=>api.deleteEqPreset(p.name))}>Удалить</button></li>)}</ul>}
      <form className="rc-eq-save" onSubmit={e=>{e.preventDefault();const trimmed=name.trim();if(trimmed&&!busy)action(()=>api.saveEqPreset(trimmed),true);}}>
        <input aria-label="Название пользовательского пресета" placeholder="Название пресета" maxLength={64} value={name} onChange={e=>setName(e.currentTarget.value)}/>
        <button type="submit" className="btn" disabled={busy||!name.trim()}>Сохранить свой пресет</button></form>
    </section></>}
  </div>;
}
