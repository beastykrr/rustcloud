import { useEffect, useId, useRef, useState } from 'react';
import type { ReactNode } from 'react';
import { api, errText } from '../api';
import type { AccountStatus, AudioDeviceInfo, CacheStats, PlaybackPreferences } from '../types';
import { ExternalIcon, FolderIcon, RefreshIcon, SlidersIcon } from './Icons';
import '../home-settings.css';
import '../settings-eq.css';

interface SettingsViewProps {
  themes: ReactNode;
  preferences: PlaybackPreferences;
  account: AccountStatus | null;
  username: string | null;
  device: string | null;
  onSavePreferences: (next: PlaybackPreferences) => Promise<unknown>;
  onOpenEq: () => void;
  onLogin: () => void;
  onLogout: () => Promise<unknown>;
}
const SECTIONS = [
  ['themes','Оформление и темы'], ['window','Общие и окно'], ['audio','Аудио и воспроизведение'],
  ['cache','Кэш и хранилище'], ['account','Аккаунт SoundCloud'], ['keys','Клавиши и о приложении'],
] as const;
type Section = typeof SECTIONS[number][0];
type CacheKind = 'audio' | 'library';
function bytes(value: number) {
  if (!Number.isFinite(value) || value < 0) return '—';
  if (value < 1024) return `${value} Б`;
  const i = Math.min(3, Math.floor(Math.log(value)/Math.log(1024)));
  return `${(value/1024**i).toLocaleString('ru-RU',{maximumFractionDigits:1})} ${['Б','КиБ','МиБ','ГиБ'][i]}`;
}
function SettingRow({ label, description, children }: { label: string; description?: string; children: ReactNode }) {
  return <div className="rc-setting-row"><div><strong>{label}</strong>{description && <p>{description}</p>}</div><div className="rc-setting-actions">{children}</div></div>;
}
function Toggle({title, detail, checked, disabled, onChange}: {title:string; detail:string; checked:boolean; disabled?:boolean; onChange:(checked:boolean)=>void}) {
  const id = useId();
  return <label className="rc-setting-row rc-toggle">
    <span><strong>{title}</strong><span id={id}>{detail}</span></span>
    <input type="checkbox" role="switch" aria-label={title} aria-describedby={id} checked={checked}
      disabled={disabled} onChange={e=>onChange(e.currentTarget.checked)}/>
  </label>;
}

export function SettingsView(p:SettingsViewProps) {
  const [section,setSection] = useState<Section>('themes');
  const [stats,setStats] = useState<CacheStats|null>(null);
  const [devices,setDevices] = useState<AudioDeviceInfo[]>([]);
  const [statsError,setStatsError] = useState('');
  const [devicesError,setDevicesError] = useState('');
  const [status,setStatus] = useState('');
  const [error,setError] = useState('');
  const [pending,setPending] = useState(false);
  const [confirm,setConfirm] = useState<CacheKind|null>(null);
  const [revision,setRevision] = useState(0);
  const busy = useRef(false);
  const mounted = useRef(false);
  const prompt = useRef<HTMLButtonElement|null>(null);
  const audioClear = useRef<HTMLButtonElement|null>(null);
  const libraryClear = useRef<HTMLButtonElement|null>(null);
  useEffect(() => { mounted.current=true; return () => { mounted.current=false; }; }, []);
  useEffect(() => {
    let live = true;
    setStatsError(''); setDevicesError('');
    if(section === 'cache') api.getCacheStats().then(s=>{if(live)setStats(s);},e=>{if(live)setStatsError(errText(e));});
    if(section === 'audio') api.listAudioDevices().then(d=>{if(live)setDevices(d);},e=>{if(live)setDevicesError(errText(e));});
    return () => { live=false; };
  },[revision,section]);
  useEffect(()=>{ if(confirm)prompt.current?.focus(); },[confirm]);
  const act = async (work:()=>Promise<unknown>, message?:string) => {
    if (busy.current) return;
    busy.current=true; setPending(true); setError(''); setStatus('');
    try { await work(); if(mounted.current&&message)setStatus(message); }
    catch(e) { if(mounted.current)setError(errText(e)); }
    finally { busy.current=false; if(mounted.current)setPending(false); }
  };
  const save = (key:keyof PlaybackPreferences,value:boolean) =>
    void act(()=>p.onSavePreferences({...p.preferences,[key]:value}), 'Настройка сохранена.');
  const cancel = () => {
    const control = confirm === 'audio' ? audioClear : libraryClear;
    setConfirm(null); control.current?.focus();
  };
  const clear = () => {
    if(!confirm) return;
    const target=confirm; cancel();
    void act(async()=>{
      if(target==='audio') await api.clearAudioCache(); else await api.clearLibraryCache();
      if(mounted.current)setRevision(i=>i+1);
    },target==='audio' ? 'Аудиокэш очищен.' : 'Кэш библиотеки сброшен.');
  };
  const check = (key:keyof PlaybackPreferences,title:string,detail:string,disabled=false) =>
    <Toggle title={title} detail={detail} checked={p.preferences[key]} disabled={pending||disabled} onChange={v=>save(key,v)}/>;
  const refresh = () => setRevision(i=>i+1);
  const knownAccount=p.account?.username||p.username;
  const accountState = p.account?.connected ? 'OAuth' : knownAccount ? 'Публичный' : 'Не подключён';
  return <div className="view rc-settings rc-settings-hub"><h1 className="view-title">Настройки</h1>
    <div className="rc-hub-grid">
      <nav className="rc-hub-menu" aria-label="Разделы настроек">
        {SECTIONS.map(([id,label]) => <button type="button" key={id} aria-current={section===id?'page':undefined}
          onClick={()=>{setSection(id);setConfirm(null);setStatus('');setError('');}}>{label}</button>)}
      </nav>
      <div className="rc-hub-content" key={section}>
        {section==='themes' && p.themes}
    {section==='audio' && <section><h2>Аудио и воспроизведение</h2>
      <SettingRow label="Устройство вывода" description={p.device || 'Устройство пока не открыто'}>
        <select aria-label="Сменить устройство вывода" value="" disabled={pending} onChange={e=>{
          const value=e.currentTarget.value;
          if(!value)return;
          void act(async()=>{await api.setAudioDevice(value==='default:' ? null : value.slice(3)); if(mounted.current)refresh();},'Запрошена смена устройства вывода. Текущее устройство указано выше.');
        }}>
          <option value="" disabled>Выбрать устройство…</option>
          <option value="default:">Системное по умолчанию</option>
          {devices.map(d=><option key={d.id} value={'id:'+d.id}>{d.name}{d.is_default ? ' (системное)' : ''}</option>)}
        </select>
        <button className="btn" type="button" disabled={pending} onClick={()=>void act(async()=>{await api.reconnectAudioOutput(); if(mounted.current)refresh();},'Запрошено переподключение вывода. Дождитесь обновления устройства.')}><RefreshIcon size={14}/> Переподключить</button>
      </SettingRow>
      {devicesError && <p className="rc-inline-error" role="alert">Устройства: {devicesError} <button type="button" className="rc-link" onClick={refresh}>Повторить</button></p>}
      {check('auto_skip_unavailable','Автопропуск недоступных треков','Пропускать недоступные и ограниченные Go+ треки в очереди.')}
      {check('sync_play_history','Синхронизация истории прослушиваний','Отправлять историю прослушиваний в SoundCloud при подключённом OAuth-аккаунте.')}
      {check('show_visualizer','Мини-спектр в плеере','Показывать компактный спектр в нижнем плеере. На странице Equalizer спектр включается при воспроизведении.')}
      <SettingRow label="Эквалайзер"><button className="btn" onClick={p.onOpenEq}><SlidersIcon size={15}/> Открыть EQ</button></SettingRow>
    </section>}
    {section==='window' && <section><h2>Память, окно и трей</h2>
      {check('minimize_to_tray','Сворачивать в трей при закрытии','Оставить плеер в трее вместо выхода из приложения.')}
      {check('unload_webview_in_tray','Выгружать WebView2 в трее','Освобождать память интерфейса. Экономия зависит от системы; плеер продолжает работу.',!p.preferences.minimize_to_tray)}
      {check('hardware_acceleration','Аппаратное ускорение GPU','Использовать графический процессор для интерфейса. После изменения перезапустите RustCloud.')}
    </section>}
    {section==='cache' && <section><h2>Кэш и данные</h2>
      <SettingRow label="Аудиокэш" description={stats ? bytes(stats.audio_bytes) : '—'}>
        <button ref={audioClear} className="btn" disabled={pending||!stats||stats.audio_bytes===0} onClick={()=>setConfirm('audio')}>Очистить аудиокэш</button></SettingRow>
      <SettingRow label="Кэш библиотеки и волн" description={stats ? bytes(stats.library_bytes) : '—'}>
        <button ref={libraryClear} className="btn" disabled={pending||!stats||stats.library_bytes===0} onClick={()=>setConfirm('library')}>Сбросить кэш библиотеки</button></SettingRow>
      {confirm && <div className="rc-confirm" role="group" aria-label="Подтверждение очистки" onKeyDown={e=>{if(e.key==='Escape'){e.stopPropagation();cancel();}}}>
        <strong>{confirm==='audio' ? 'Удалить сохранённые аудиоданные?' : 'Сбросить кэш библиотеки и волн?'}</strong>
        <span>Профиль и настройки сохранятся.</span>
        <button className="btn" ref={prompt} onClick={cancel}>Отмена</button><button className="btn primary" onClick={clear}>Подтвердить</button>
      </div>}
      <SettingRow label="Общая база кэша (SQLite)" description={stats ? bytes(stats.database_bytes) : '—'}>
        <button type="button" className="rc-link" disabled={pending} onClick={refresh}>Обновить размеры</button></SettingRow>
      {statsError && <p className="rc-inline-error" role="alert">Кэш: {statsError} <button type="button" className="rc-link" onClick={refresh}>Повторить</button></p>}
      <SettingRow label="Папка данных" description={stats?.data_path}>
        <button className="btn" disabled={pending} onClick={()=>void act(api.openDataFolder)}><FolderIcon size={15}/> Открыть папку данных</button></SettingRow>
      <SettingRow label="Пользовательские темы"><button className="btn" disabled={pending} onClick={()=>void act(api.openThemesFolder)}><FolderIcon size={15}/> Открыть папку тем</button></SettingRow>
    </section>}
    {section==='account' && <section><h2>Аккаунт SoundCloud</h2><SettingRow label={knownAccount || 'Профиль'} description={accountState}>
      {p.account?.connected ? <button className="btn" disabled={pending} onClick={()=>void act(p.onLogout)}>Выйти из OAuth</button>
        : <button className="btn" disabled={pending} onClick={p.onLogin}>Войти</button>}
      <button className="btn" disabled={pending} onClick={()=>void act(api.openScSettings)}>Настройки аккаунта SC <ExternalIcon size={13}/></button>
    </SettingRow></section>}
    {section==='keys' && <section><h2>Горячие клавиши</h2><dl className="rc-keys">
      {[['Space','Пауза / продолжить'],['Ctrl+K / Ctrl+F','Фокус на поиске'],['← / →','Перемотка на 5 секунд'],['Shift+← / Shift+→','Предыдущий / следующий трек'],['M','Выключить / вернуть звук']].map(([key,label])=>
        <div key={key}><dt>{label}</dt><dd><kbd>{key}</kbd></dd></div>)}</dl>
      <p className="rc-hint">Клавиши плеера не мешают вводу текста и работе с элементами управления.</p>
    <h3>О приложении</h3><p className="rc-hint">RustCloud · настольный клиент SoundCloud на Rust и Tauri.</p></section>}
    </div></div>
    <div className="rc-action-status" aria-live="polite">{pending?'Выполняется…':status}</div>
    {error && <p className="rc-inline-error" role="alert">{error}</p>}
  </div>;
}
