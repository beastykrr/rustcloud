import { useCallback, useEffect, useRef, useState } from 'react';
import type { CSSProperties } from 'react';
import { api } from '../api';
import type { Snapshot, Track } from '../types';
import { clamp, formatDuration } from '../format';
import { Artwork } from './Artwork';
import {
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
  eqOpen: boolean;
  queueOpen: boolean;
  onTogglePause: () => void;
  onNext: () => void;
  onPrev: () => void;
  onSeek: (ms: number) => void;
  onVolume: (value: number) => void;
  onToggleShuffle: () => void;
  onCycleRepeat: () => void;
  onToggleEq: () => void;
  onToggleQueue: () => void;
}

const ZERO_LEVELS: number[] = new Array(32).fill(0);
const CANVAS_HEIGHT = 22;

export function PlayerBar({
  snapshot,
  currentTrack,
  playing,
  eqOpen,
  queueOpen,
  onTogglePause,
  onNext,
  onPrev,
  onSeek,
  onVolume,
  onToggleShuffle,
  onCycleRepeat,
  onToggleEq,
  onToggleQueue,
}: PlayerBarProps) {
  const shuffle = snapshot?.shuffle ?? false;
  const repeat = snapshot?.repeat ?? 'off';
  const queueCount = snapshot?.queue_tracks.length ?? 0;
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

  const currentMs = dragMs ?? Math.min(positionMs, durationMs > 0 ? durationMs : positionMs);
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

  // ---- visualiser -----------------------------------------------------------------------
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const levelsRef = useRef<number[]>(ZERO_LEVELS);
  const playingRef = useRef(playing);

  useEffect(() => {
    playingRef.current = playing;
  }, [playing]);

  const drawBars = useCallback((levels: number[] | null, active: boolean) => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const parent = canvas.parentElement;
    if (!parent) return;
    const cssWidth = Math.max(1, parent.clientWidth);
    const dpr = window.devicePixelRatio || 1;
    const pixelWidth = Math.max(1, Math.round(cssWidth * dpr));
    const pixelHeight = Math.max(1, Math.round(CANVAS_HEIGHT * dpr));
    if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
      canvas.width = pixelWidth;
      canvas.height = pixelHeight;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssWidth, CANVAS_HEIGHT);

    const style = getComputedStyle(document.documentElement);
    const accent = style.getPropertyValue('--sc-accent').trim() || '#FF5500';
    const idle = style.getPropertyValue('--sc-border').trim() || '#2A2A2A';

    const count = 32;
    const gap = 2;
    const barWidth = Math.max(1, (cssWidth - gap * (count - 1)) / count);
    const source = levels && levels.length > 0 ? levels : ZERO_LEVELS;

    for (let i = 0; i < count; i += 1) {
      const raw = active ? source[i] ?? 0 : 0;
      const value = clamp(raw, 0, 1);
      const height = active ? Math.max(2, value * (CANVAS_HEIGHT - 1)) : 2;
      const x = i * (barWidth + gap);
      ctx.globalAlpha = active && value > 0.01 ? 0.35 + 0.65 * value : 0.9;
      ctx.fillStyle = active && value > 0.01 ? accent : idle;
      ctx.fillRect(x, CANVAS_HEIGHT - height, barWidth, height);
    }
    ctx.globalAlpha = 1;
  }, []);

  useEffect(() => {
    if (!playing) {
      levelsRef.current = ZERO_LEVELS;
      drawBars(null, false);
      return;
    }

    let cancelled = false;
    let timer = 0;

    const tick = async () => {
      if (cancelled) return;
      if (document.visibilityState === 'visible') {
        try {
          const levels = await api.getSpectrum();
          if (!cancelled) {
            levelsRef.current = levels;
            drawBars(levels, true);
          }
        } catch {
          // transient IPC errors are ignored; the next frame retries
        }
        timer = window.setTimeout(tick, 33);
      } else {
        drawBars(null, false);
        timer = window.setTimeout(tick, 500);
      }
    };

    tick();

    const onVisibility = () => {
      if (cancelled) return;
      if (document.visibilityState !== 'visible') drawBars(null, false);
    };
    document.addEventListener('visibilitychange', onVisibility);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
      document.removeEventListener('visibilitychange', onVisibility);
    };
  }, [playing, drawBars]);

  useEffect(() => {
    const parent = canvasRef.current?.parentElement;
    if (!parent || typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(() => {
      drawBars(levelsRef.current, playingRef.current);
    });
    observer.observe(parent);
    return () => observer.disconnect();
  }, [drawBars]);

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
          {playing ? <PauseIcon size={16} /> : <PlayIcon size={15} />}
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
          <ShuffleIcon size={17} />
        </button>
        <button
          type="button"
          className={`ctrl-btn${repeat !== 'off' ? ' active' : ''}`}
          data-tip={repeatTitle}
          aria-label={repeatTitle}
          onClick={onCycleRepeat}
        >
          <RepeatIcon size={17} />
          {repeat === 'one' && <span className="repeat-one-badge">1</span>}
        </button>
      </div>

      <div className="player-center">
        <div className="seek-row">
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
        </div>
        <div className="visualizer-wrap">
          <canvas ref={canvasRef} className="visualizer" />
        </div>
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
          {currentTrack?.artwork_url ? (
            <Artwork url={currentTrack.artwork_url} className="np-art" iconSize={16} />
          ) : (
            <div className="np-art">
              <div className="art-ph">
                <MusicNoteIcon size={16} />
              </div>
            </div>
          )}
          <div className="np-text">
            <div className="np-title">{currentTrack?.title ?? 'Ничего не играет'}</div>
            <div className="np-artist">{currentTrack?.artist ?? 'Выберите трек из поиска'}</div>
          </div>
        </div>

        <div className="player-shortcuts">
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
