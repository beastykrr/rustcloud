import { DetailLink } from '../detailNavigation';
import { useCallback, useEffect, useRef, useState } from 'react';
import type { CSSProperties } from 'react';
import { api } from '../api';
import type { Snapshot, Track } from '../types';
import { clamp, formatDuration } from '../format';
import { Artwork } from './Artwork';
import {
  BarsIcon,
  HeartIcon,
  MusicNoteIcon,
  NextIcon,
  PauseIcon,
  PlayIcon,
  PrevIcon,
  QueueIcon,
  RepeatIcon,
  ShuffleIcon,
  SlidersIcon,
  VolumeIcon,
  VolumeMuteIcon,
} from './Icons';

interface PlayerBarProps {
  snapshot: Snapshot | null;
  currentTrack: Track | null;
  playing: boolean;
  showVisualizer: boolean;
  suspendMiniSpectrum?: boolean;
  onToggleVisualizer: () => void;
  eqOpen: boolean;
  queueOpen: boolean;
  liked: boolean;
  onTogglePause: () => void;
  onNext: () => void;
  onPrev: () => void;
  onSeek: (ms: number) => void;
  onVolume: (value: number) => void;
  onToggleShuffle: () => void;
  onCycleRepeat: () => void;
  onToggleEq: () => void;
  onToggleQueue: () => void;
  onToggleLike: () => void;
  onOpenTrack: () => void;
}

const ZERO_LEVELS: number[] = new Array(32).fill(0);
const FFT_HEIGHT = 22;
const FFT_WIDTH = 84;

export function PlayerBar({
  snapshot,
  currentTrack,
  playing,
  showVisualizer: showFft,
  suspendMiniSpectrum = false,
  onToggleVisualizer,
  eqOpen,
  queueOpen,
  liked,
  onTogglePause,
  onNext,
  onPrev,
  onSeek,
  onVolume,
  onToggleShuffle,
  onCycleRepeat,
  onToggleEq,
  onToggleQueue,
  onToggleLike,
  onOpenTrack,
}: PlayerBarProps) {
  const shuffle = snapshot?.shuffle ?? false;
  const repeat = snapshot?.repeat ?? 'off';
  const queueCount = snapshot?.queue_len ?? 0;
  const durationMs = snapshot?.duration_ms || currentTrack?.duration_ms || 0;
  const positionMs = snapshot?.position_ms ?? 0;

  const [dragMs, setDragMs] = useState<number | null>(null);
  const [vol, setVol] = useState(0.8);
  const volEditing = useRef(false);
  const lastVol = useRef(0.8);
  const dragTrackId = useRef<number | null>(null);


  const snapVolume = snapshot?.volume ?? 0.8;
  useEffect(() => {
    const displayed = clamp(snapVolume, 0, 1);
    if (!volEditing.current) setVol(displayed);
    if (snapVolume > 0.001) lastVol.current = clamp(snapVolume, 0, 1);
  }, [snapVolume]);

  const trackId = currentTrack?.id ?? null;
  useEffect(() => {
    if (dragTrackId.current !== trackId) {
      dragTrackId.current = trackId;
      setDragMs(null);
    }
  }, [trackId]);

  // Local progress interpolation: ticks only while playing and the window is visible.
  // The backend emits one `player-state` position tick per second; between ticks we
  // extrapolate from the last snapshot position in the renderer, with zero IPC.
  const [interpMs, setInterpMs] = useState(positionMs);
  const anchorRef = useRef({ pos: positionMs, at: performance.now() });
  useEffect(() => {
    anchorRef.current = { pos: positionMs, at: performance.now() };
    setInterpMs(positionMs);
  }, [positionMs, trackId]);

  useEffect(() => {
    if (!playing) {
      setInterpMs(positionMs);
      return;
    }
    let timer = 0;
    const stop = () => {
      if (timer) {
        window.clearTimeout(timer);
        timer = 0;
      }
    };
    const tick = () => {
      timer = 0;
      if (document.hidden) return;
      const elapsed = performance.now() - anchorRef.current.at;
      const next = anchorRef.current.pos + elapsed;
      setInterpMs(durationMs > 0 ? Math.min(durationMs, next) : next);
      timer = window.setTimeout(tick, 250);
    };
    const onVisibility = () => {
      stop();
      if (document.hidden) {
        setInterpMs(positionMs);
      } else {
        anchorRef.current = { pos: positionMs, at: performance.now() };
        tick();
      }
    };
    if (!document.hidden) tick();
    else setInterpMs(positionMs);
    document.addEventListener('visibilitychange', onVisibility);
    return () => {
      stop();
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [playing, durationMs, positionMs, trackId]);

  const livePosition = playing ? interpMs : positionMs;
  const currentMs = dragMs ?? Math.min(livePosition, durationMs > 0 ? durationMs : livePosition);
  const seekMax = durationMs > 0 ? durationMs : 1;
  const seekValue = clamp(currentMs, 0, seekMax);
  const seekFill = durationMs > 0 ? clamp((seekValue / durationMs) * 100, 0, 100) : 0;
  const seekStyle = { '--fill': `${seekFill}%` } as CSSProperties;
  const volStyle = { '--fill': `${Math.round(clamp(vol, 0, 1) * 100)}%` } as CSSProperties;

  const commitSeek = () => {
    if (dragMs != null) {
      onSeek(dragMs);
      setDragMs(null);
    }
  };

  const toggleMute = () => {
    if (vol > 0.001) {
      lastVol.current = vol;
      setVol(0);
      onVolume(0);
    } else {
      const restore = lastVol.current > 0.001 ? lastVol.current : 0.8;
      setVol(restore);
      onVolume(restore);
    }
  };

  // ---- mini FFT visualiser ----------------------------------------------------------------
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const levelsRef = useRef<number[]>(ZERO_LEVELS);
  const playingRef = useRef(playing);

  useEffect(() => {
    playingRef.current = playing;
  }, [playing]);

  const drawBars = useCallback((levels: number[] | null, active: boolean) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    const pixelWidth = Math.max(1, Math.round(FFT_WIDTH * dpr));
    const pixelHeight = Math.max(1, Math.round(FFT_HEIGHT * dpr));
    if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
      canvas.width = pixelWidth;
      canvas.height = pixelHeight;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, FFT_WIDTH, FFT_HEIGHT);

    const style = getComputedStyle(document.documentElement);
    const accent = style.getPropertyValue('--sc-accent').trim() || '#FF5500';
    const idle = style.getPropertyValue('--sc-border').trim() || '#2A2A2A';

    const count = 24;
    const gap = 1.5;
    const barWidth = Math.max(1, (FFT_WIDTH - gap * (count - 1)) / count);
    const source = levels && levels.length > 0 ? levels : ZERO_LEVELS;

    for (let i = 0; i < count; i += 1) {
      const raw = active ? source[Math.min(source.length - 1, Math.round((i / count) * source.length))] ?? 0 : 0;
      const value = clamp(raw, 0, 1);
      const height = active ? Math.max(2, value * (FFT_HEIGHT - 1)) : 2;
      const x = i * (barWidth + gap);
      ctx.globalAlpha = active && value > 0.01 ? 0.35 + 0.65 * value : 0.9;
      ctx.fillStyle = active && value > 0.01 ? accent : idle;
      ctx.fillRect(x, FFT_HEIGHT - height, barWidth, height);
    }
    ctx.globalAlpha = 1;
  }, []);

  useEffect(() => {
    if (!showFft || suspendMiniSpectrum) return;
    if (!playing) {
      levelsRef.current = ZERO_LEVELS;
      drawBars(null, false);
      return;
    }

    let cancelled = false;
    let timer = 0;
    const stop = () => {
      if (timer) {
        window.clearTimeout(timer);
        timer = 0;
      }
    };

    let inFlight = false;
    // ~24 FPS loop, only while playing and the window is visible. Zero IPC while hidden/paused.
    const tick = async () => {
      timer = 0;
      if (cancelled || document.hidden || inFlight) return;
      inFlight = true;
      try {
        const levels = await api.getFftBars();
        if (!cancelled && !document.hidden) {
          levelsRef.current = levels;
          drawBars(levels, true);
        }
      } catch {
        // transient IPC errors are ignored; the next frame retries
      } finally {
        inFlight = false;
      }
      if (!cancelled && !document.hidden) timer = window.setTimeout(tick, 42);
    };

    const onVisibility = () => {
      if (cancelled) return;
      if (document.hidden) {
        stop();
        drawBars(null, false);
      } else {
        stop();
        void tick();
      }
    };

    if (!document.hidden) void tick();
    else drawBars(null, false);
    document.addEventListener('visibilitychange', onVisibility);

    return () => {
      cancelled = true;
      stop();
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [playing, showFft, suspendMiniSpectrum, drawBars]);

  useEffect(() => {
    if (showFft && !suspendMiniSpectrum) drawBars(levelsRef.current, playingRef.current);
  }, [showFft, suspendMiniSpectrum, drawBars]);

  const repeatTitle = repeat === 'off' ? 'Повтор: выкл' : repeat === 'all' ? 'Повтор очереди' : 'Повтор трека';

  return (
    <footer className="player-bar">
      <div className="player-controls">
        <button type="button" className="ctrl-btn" data-tip="Предыдущий" aria-label="Предыдущий трек" onClick={onPrev}>
          <PrevIcon size={17} />
        </button>
        <button
          type="button"
          className="ctrl-main"
          data-tip={playing ? 'Пауза' : 'Играть'}
          aria-label={playing ? 'Пауза' : 'Играть'}
          onClick={onTogglePause}
        >
          {playing ? <PauseIcon size={15} /> : <PlayIcon size={14} />}
        </button>
        <button type="button" className="ctrl-btn" data-tip="Следующий" aria-label="Следующий трек" onClick={onNext}>
          <NextIcon size={17} />
        </button>
        <button
          type="button"
          className={`ctrl-btn${shuffle ? ' active' : ''}`}
          data-tip={shuffle ? 'Перемешивание включено' : 'Перемешивание выключено'}
          aria-label="Перемешивание"
          aria-pressed={shuffle}
          onClick={onToggleShuffle}
        >
          <ShuffleIcon size={16} />
        </button>
        <button
          type="button"
          className={`ctrl-btn${repeat !== 'off' ? ' active' : ''}`}
          data-tip={repeatTitle}
          aria-label={repeatTitle}
          onClick={onCycleRepeat}
        >
          <RepeatIcon size={16} />
          {repeat === 'one' && <span className="repeat-one-badge">1</span>}
        </button>
      </div>

      <div className="player-center">
        <span className="time current">{formatDuration(currentMs)}</span>
        <input
          type="range"
          className="sc-range seek-range"
          min={0}
          max={seekMax}
          step={250}
          value={seekValue}
          style={seekStyle}
          disabled={!currentTrack || durationMs <= 0}
          aria-label="Позиция воспроизведения"
          onChange={(event) => setDragMs(Number(event.target.value))}
          onPointerUp={commitSeek}
          onKeyUp={(event) => {
            if (['ArrowLeft', 'ArrowRight', 'Home', 'End', 'PageUp', 'PageDown'].includes(event.key)) commitSeek();
          }}
          onBlur={commitSeek}
        />
        <span className="time total">{formatDuration(durationMs)}</span>
        <button
          type="button"
          className={`icon-btn small-btn fft-toggle${showFft ? ' active' : ''}`}
          data-tip={showFft ? 'Скрыть визуализатор' : 'Показать визуализатор'}
          aria-label="Мини-визуализатор спектра"
          aria-pressed={showFft}
          onClick={onToggleVisualizer}
        >
          <BarsIcon size={14} />
        </button>
        {showFft && !suspendMiniSpectrum && (
          <div className="fft-mini" aria-hidden>
            <canvas ref={canvasRef} className="fft-canvas" />
          </div>
        )}
      </div>

      <div className="player-right">
        <div className="volume-group">
          <button
            type="button"
            className="ctrl-btn small"
            data-tip={vol > 0.001 ? 'Выключить звук' : 'Включить звук'}
            aria-label={vol > 0.001 ? 'Выключить звук' : 'Включить звук'}
            onClick={toggleMute}
          >
            {vol > 0.001 ? <VolumeIcon size={16} /> : <VolumeMuteIcon size={16} />}
          </button>
          <input
            type="range"
            className="sc-range vol-range"
            min={0}
            max={1}
            step={0.01}
            value={vol}
            style={volStyle}
            aria-label="Громкость"
            onPointerDown={() => {
              volEditing.current = true;
            }}
            onChange={(event) => {
              const value = Number(event.target.value);
              volEditing.current = true;
              setVol(value);
              if (value > 0.001) lastVol.current = value;
              onVolume(value);
            }}
            onPointerUp={() => {
              volEditing.current = false;
            }}
            onKeyUp={() => {
              volEditing.current = false;
            }}
            onBlur={() => {
              volEditing.current = false;
            }}
          />
        </div>

        <div className="now-playing">
          <button
            type="button"
            className="np-open"
            disabled={!currentTrack}
            title={currentTrack ? 'Открыть трек и комментарии' : undefined}
            aria-label={currentTrack ? 'Открыть трек и комментарии' : undefined}
            onClick={onOpenTrack}
          >
            {currentTrack?.artwork_url ? (
              <Artwork url={currentTrack.artwork_url} className="np-art" iconSize={16} size="small" />
            ) : (
              <div className="np-art">
                <div className="art-ph">
                  <MusicNoteIcon size={16} />
                </div>
              </div>
            )}
          </button>
          <div className="np-text">
            {currentTrack ? <>
              <DetailLink className="np-title" track={currentTrack}/>
              <DetailLink className="np-artist" track={currentTrack} artist/>
            </> : <><div className="np-title">Ничего не играет</div>
              <div className="np-artist">Выберите трек из библиотеки</div></>}
          </div>
        </div>

        <div className="player-shortcuts">
          <button
            type="button"
            className={`icon-btn like-btn${liked ? ' liked' : ''}`}
            data-tip={liked ? 'Убрать лайк' : 'Добавить в локальные лайки'}
            aria-label={liked ? 'Убрать лайк' : 'Лайк'}
            aria-pressed={liked}
            disabled={!currentTrack}
            onClick={onToggleLike}
          >
            <HeartIcon size={17} filled={liked} />
          </button>
          <button
            type="button"
            className={`icon-btn${eqOpen ? ' active' : ''}`}
            data-tip="Эквалайзер"
            aria-label="Эквалайзер"
            onClick={onToggleEq}
          >
            <SlidersIcon size={18} />
            {snapshot?.eq_enabled && <span className="dot" />}
          </button>
          <button
            type="button"
            className={`icon-btn${queueOpen ? ' active' : ''}`}
            data-tip="Очередь"
            aria-label="Очередь воспроизведения"
            onClick={onToggleQueue}
          >
            <QueueIcon size={18} />
            {queueCount > 0 && <span className="badge">{queueCount > 99 ? '99+' : queueCount}</span>}
          </button>
        </div>
      </div>
    </footer>
  );
}
