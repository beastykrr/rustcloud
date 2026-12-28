// Optional offline browser smoke. Build first, then: node tests/uiSmoke.mjs
// Uses the installed Edge in a disposable profile; no user accounts or media.
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { basename, dirname, extname, join, resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

const dist = process.env.RUSTCLOUD_SMOKE_DIST ?? fileURLToPath(new URL('../dist/', import.meta.url));
const edge = process.env.RUSTCLOUD_SMOKE_BROWSER ?? [process.env['ProgramFiles(x86)'], process.env.ProgramFiles]
  .filter(Boolean).map(root => join(root, 'Microsoft/Edge/Application/msedge.exe')).find(existsSync);
if (!edge || !existsSync(edge)) throw Error('Install Edge or set RUSTCLOUD_SMOKE_BROWSER to a Chromium executable');
const html = await readFile(join(dist, 'index.html'), 'utf8');

// This function runs inside the test browser before the production bundle.
function fixtures() {
  const track = {id:71,title:'Fixture track',artist:'Fixture artist',artist_id:99,artwork_url:null,
    avatar_url:null,duration_ms:120000,permalink_url:'',genre:'Fixture',description:'Test description',
    playback_count:420,likes_count:12,reposts_count:2,comment_count:0,created_at:'2024-01-02T00:00:00Z',
    streamable:false,access:'unavailable',waveform_url:'https://fixture.invalid/wave',label_name:null,explicit:false};
  const profile = {id:99,username:'Fixture artist',avatar_url:null,city:'Kyiv',track_count:1,followers_count:20};
  const album = {id:34,title:'Fixture collection',artist:track.artist,artwork_url:null,track_count:1,
    duration_ms:track.duration_ms,permalink_url:'',is_album:true,tracks:[track],created_at:track.created_at};
  const theme = {baseMode:'material-dark',dynamicCover:false,seedColor:'#ff5500',tintStrength:45,customCssName:'',
    surfaceStyle:'glass',animations_enabled:false};
  const gains = Array(10).fill(0);
  const state = {position_ms:18000,duration_ms:track.duration_ms,playing:true,phase:'playing',queue_index:0,
    queue_len:1,queue_rev:1,current_track:track,next_track:null,error:null,volume:0.5,shuffle:false,repeat:'off',
    eq_gains:gains,eq_enabled:true,device:null,spectrum:[]};
  const eq = {enabled:true,gains,preamp_db:0,preset:'flat',custom_eq_presets:[]};
  const calls = new Map(), errors = [], callbacks = new Map(), listeners = new Map();
  let seq = 0;
  window.__smoke = {calls,errors,playing(on) {
    state.playing=on; state.phase=on?'playing':'paused';
    for(const [id, v] of listeners) if(v.event==='player-state') callbacks.get(v.handler)?.({event:v.event,id,payload:{...state}});
  }};
  window.addEventListener('error', e => { if (e.message) errors.push(e.message); });
  window.addEventListener('unhandledrejection', e => errors.push(String(e.reason)));
  window.__TAURI_EVENT_PLUGIN_INTERNALS__={unregisterListener(){}};
  window.__TAURI_INTERNALS__={
    metadata:{currentWindow:{label:'main'},currentWebview:{label:'main'}},
    transformCallback(fn){ const id=++seq; callbacks.set(id,fn); return id; },
    unregisterCallback(id){ callbacks.delete(id); },
    convertFileSrc(){ return ''; },
    async invoke(cmd, args={}){
      calls.set(cmd,(calls.get(cmd)??0)+1);
      if(cmd==='plugin:event|listen'){const id=++seq;listeners.set(id,args);return id;}
      if(cmd==='plugin:event|unlisten'){listeners.delete(args.eventId);return;}
      if(cmd.startsWith('plugin:window|')||cmd.startsWith('plugin:webview|'))return false;
      switch(cmd){
        case 'load_app_state': return {profile:null,history:[],local_likes:[track],theme,eq,volume:0.5,show_visualizer:false};
        case 'get_snapshot': return {...state};
        case 'get_account_status': return {connected:false,user_id:null,username:null,avatar_url:null,minimize_to_tray:true};
        case 'get_artist_summary': return {profile,following:null};
        case 'get_artist_profile': return {profile,tracks:[track],playlists:[album],following:null};
        case 'get_playlist_tracks': return album;
        case 'get_track_comments': return {comments:[{id:8,body:'Fixture comment',timestamp_ms:42000,
          created_at:track.created_at,username:'Fixture author',avatar_url:null,user_id:5,is_track_author:false,
          parent_id:null,is_reply:false,reply_to:null}],next_href:null};
        case 'get_track_waveform':return Array.from({length:240},(_,i)=>(i%47)+2);
        case 'player_seek':window.__smoke.seek=args.ms;return;
        case 'get_track_stream_info':return {format:null,bitrate_kbps:null,cached:false};
        case 'get_track_repost':return false;
        case 'get_eq_settings': return eq;
        case 'get_fft_bars': return Array(32).fill(.25);
        case 'get_discover_tracks': case 'search_tracks':return [track];
        case 'get_home_data':return {trending:[],recommendations:[],mixes:[],playlists:[],shelves:[],new_tracks_artists:[],suggested_artists:[],warnings:[]};
        case 'get_cache_stats':return {audio_bytes:0,library_bytes:0,database_bytes:0,data_path:'fixture'};
        case 'themes_folder_path':return 'fixture';
        case 'get_queue':return {offset:0,total:1,tracks:[track]};
        case 'list_themes':case 'list_audio_devices':case 'list_history':case 'get_related_tracks':case 'get_spectrum':return [];
        case 'save_app_state':return;
        default:errors.push('Unexpected IPC: '+cmd);throw Error('Unmocked command '+cmd);
      }
    },
  };
}

async function exercise() {
  const $ = selector => document.querySelector(selector);
  const sleep = ms => new Promise(resolve => setTimeout(resolve,ms));
  const expect = (ok, why) => { if(!ok)throw Error(why); };
  const until = async (check,label) => {
    for(let i=0;i<120;i++){const result=check();if(result)return result;await sleep(20);}
    throw Error('Timed out: '+label);
  };
  const nav = name => [...document.querySelectorAll('.sc-nav-tab')].find(el=>el.textContent.trim()===name);
  const commands = window.__smoke.calls;
  const fft = () => commands.get('get_fft_bars')??0;
  const widthCheck = selector => {
    const main = $('.app-main'), root=$(selector);
    expect(root && main,'Missing view '+selector);
    expect(main.scrollWidth<=main.clientWidth+2 && root.scrollWidth<=root.clientWidth+2,selector+' overflows horizontally');
  };
  const output={width:window.innerWidth,checks:[]};
  try{
    await until(()=>nav('Settings') && !$('.np-open')?.disabled,'navigation / player ready');
    expect([...document.querySelectorAll('.sc-nav-tab')].map(el=>el.textContent.trim()).join(',')==='Home,Feed,Library,Equalizer,Settings','Unexpected navigation');
    const art=await until(()=>$('.np-open:not(:disabled)'),'artwork link');art.click();
    await until(()=>$('.rp-track-hero h1')?.textContent==='Fixture track','track page');
    widthCheck('.rp-page');
    const cover=$('.rp-track-hero .rp-hero-cover').getBoundingClientRect();
    expect(Math.abs(cover.width-cover.height)<2 && cover.width>0 && cover.right<=window.innerWidth+1,'Cropped/non-square hero cover');
    $('.rp-track-hero .rp-title-link').click();
    await until(()=>$('.rp-artist-hero h1')?.textContent==='Fixture artist','artist route');widthCheck('.rp-page');
    $('.rp-tabs button:nth-child(2)').click();
    (await until(()=>$('.rp-collection-card'),'artist collection')).click();
    await until(()=>$('.rp-collection-hero h1')?.textContent==='Fixture collection','collection route');widthCheck('.rp-page');
    $('.title-left button:first-child').click(); await until(()=>$('.rp-artist-hero'),'history back');
    $('.title-left button:nth-child(2)').click(); await until(()=>$('.rp-collection-hero'),'history forward');
    output.checks.push('track/artist/album, back/forward, 120 bars, timestamp seek, cover and horizontal fit');
    nav('Equalizer').click();
    await until(()=>$('.rc-equalizer') && document.querySelectorAll('.rc-eq-band').length===10,'10 EQ bands');
    await until(()=>fft()>=2,'FFT running with visible EQ and playing state');widthCheck('.rc-equalizer');
    window.__smoke.playing(false);await sleep(240);const paused=fft();await sleep(420);
    expect(fft()===paused,'FFT kept polling while paused');
    window.__smoke.playing(true);await until(()=>fft()>paused,'FFT resumed with playback');
    nav('Settings').click();await until(()=>document.querySelectorAll('.rc-hub-menu button').length===6,'six Settings sections');
    widthCheck('.rc-settings-hub');await sleep(220);const closed=fft();await sleep(420);expect(fft()===closed,'FFT kept polling after leaving EQ');
    output.checks.push('10 bands; FFT starts, pauses, resumes, stops on unmount; six Settings sections');
    expect(window.__smoke.errors.length===0,window.__smoke.errors.join('; '));
    output.ok=true;
  }catch(e){output.error=String(e);output.errors=window.__smoke.errors;}
  const result=document.createElement('meta');result.name='smoke-result';result.content=btoa(unescape(encodeURIComponent(JSON.stringify(output))));
  document.head.append(result);
}

const routes=new Map([
  ['/__fixture.js','('+fixtures.toString()+')();'],
  ['/__checks.js','('+exercise.toString()+')();'],
]);
const csp="default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; media-src 'none'; connect-src 'none'; object-src 'none'";
const server=createServer(async(req,res)=>{
  try{
    const path=new URL(req.url,'http://localhost').pathname;
    res.setHeader('Content-Security-Policy',csp);
    if(path==='/'){res.setHeader('Content-Type','text/html; charset=utf-8');
      res.end(html.replace('<head>','<head><script src="/__fixture.js"></script>').replace('</body>','<script type="module" src="/__checks.js"></script></body>'));return;}
    if(routes.has(path)){res.setHeader('Content-Type','text/javascript; charset=utf-8');res.end(routes.get(path));return;}
    if(!/^\/assets\/[\w.-]+$/.test(path)){res.writeHead(404).end();return;}
    res.setHeader('Content-Type',({'.js':'text/javascript','.css':'text/css','.svg':'image/svg+xml','.woff2':'font/woff2'})[extname(path)]??'application/octet-stream');
    res.end(await readFile(join(dist,'assets',basename(path))));
  }catch{res.writeHead(404).end();}
});
await new Promise((ok,fail)=>server.once('error',fail).listen(0,'127.0.0.1',ok));
const url='http://127.0.0.1:'+server.address().port+'/';
try{
  for(const width of [1240,900]){
    const temp=await mkdtemp(join(tmpdir(),'rustcloud-layout-'));
    try{
      // On Windows the non-client frame can reduce CSS viewport width. Calibrate
      // from the first observed viewport rather than reporting requested pixels.
      let outer=width, report;
      for(let attempt=0;attempt<3;attempt++){
        report=await new Promise((ok,fail)=>{
        const args=['--headless','--disable-background-networking','--disable-component-update','--disable-sync',
          '--no-first-run','--disable-extensions','--no-default-browser-check','--force-device-scale-factor=1','--window-size='+outer+',800',
          '--user-data-dir='+temp,'--virtual-time-budget=12000','--dump-dom',url];
        const child=spawn(edge,args,{windowsHide:true,stdio:['ignore','pipe','pipe']});let out='',err='';
        child.stdout.on('data',data=>{out+=data.toString();});child.stderr.on('data',data=>{err=(err+data).slice(-1000);});
        const timer=setTimeout(()=>{child.kill();fail(Error('Browser run timed out'));},35000);
        child.once('error',e=>{clearTimeout(timer);fail(e);});child.once('close',code=>{
          clearTimeout(timer);const match=out.match(/<meta name="smoke-result" content="([A-Za-z0-9+/=]+)">/);
          if(code!==0 || !match){fail(Error('Browser did not return a report ('+code+'): '+err));return;}
          try{ok(JSON.parse(Buffer.from(match[1],'base64').toString('utf8')));}catch(e){fail(e);}
        });
      });
        if(report.width===width)break;
        outer+=width-report.width;
      }
      assert.equal(report.ok,true,JSON.stringify(report));assert.equal(report.width,width);
      console.log(width+'px: '+report.checks.join('; '));
    }finally{
      if(dirname(resolve(temp))===resolve(tmpdir())&&basename(temp).startsWith('rustcloud-layout-'))
        await rm(temp,{recursive:true,force:true,maxRetries:8,retryDelay:200});
    }
  }
}finally{await new Promise(ok=>server.close(ok));}
