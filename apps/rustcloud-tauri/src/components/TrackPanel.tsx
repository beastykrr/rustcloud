import { useEffect, useMemo, useRef, useState } from 'react';
import type { FormEvent, KeyboardEvent, MouseEvent } from 'react';
import { api, errText } from '../api';
import type { Comment, Track } from '../types';
import { clamp, formatCount, formatDuration } from '../format';
import { Artwork } from './Artwork';
import { CommentIcon, ExternalIcon, PauseIcon, PlayIcon, RefreshIcon, XIcon } from './Icons';

interface TrackPanelProps {
  track: Track;
  isCurrent: boolean;
  playing: boolean;
  positionMs: number;
  durationMs: number;
  oauthConnected: boolean;
  onClose: () => void;
  onPlay: (track: Track) => void;
  onTogglePause: () => void;
  onSeekTo: (track: Track, ms: number) => void;
  onOpenExternal: (url: string) => void;
}

const WAVE_BARS = 120;

function fallbackBars(id: number): number[] {
  let seed = (id % 2147483647) || 1;
  const out: number[] = [];
  for (let i = 0; i < WAVE_BARS; i += 1) {
    seed = (seed * 48271) % 2147483647;
    const noise = seed / 2147483647;
    const swell = 0.45 + 0.35 * Math.sin((i / WAVE_BARS) * Math.PI * 3 + (id % 10));
    const value = 0.2 + (noise * 0.6 + Math.abs(swell) * 0.45) * 0.85;
    out.push(Math.round(clamp(value, 0.16, 1) * 100));
  }
  return out;
}

export function TrackPanel({
  track,
  isCurrent,
  playing,
  positionMs,
  durationMs,
  oauthConnected,
  onClose,
  onPlay,
  onTogglePause,
  onSeekTo,
  onOpenExternal,
}: TrackPanelProps) {
  const [bars, setBars] = useState<number[]>(() => fallbackBars(track.id));
  const [waveLoading, setWaveLoading] = useState(false);
  const [comments, setComments] = useState<Comment[]>([]);
  const [nextHref, setNextHref] = useState<string | null>(null);
  const [commentsLoading, setCommentsLoading] = useState(true);
  const [moreLoading, setMoreLoading] = useState(false);
  const [commentsError, setCommentsError] = useState<string | null>(null);
  const [moreError, setMoreError] = useState<string | null>(null);
  const [commentCount, setCommentCount] = useState(track.comment_count ?? 0);
  const [body, setBody] = useState('');
  const [posting, setPosting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  // Esc closes the panel.
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  // Real 120-bar waveform (0..100) from SoundCloud, fallback to deterministic bars.
  useEffect(() => {
    if (!track.waveform_url) {
      setBars(fallbackBars(track.id));
      setWaveLoading(false);
      return;
    }
    let cancelled = false;
    setWaveLoading(true);
    api
      .getTrackWaveform(track.waveform_url)
      .then((data) => {
        if (!cancelled && Array.isArray(data) && data.length === WAVE_BARS) setBars(data);
      })
      .catch(() => {
        if (!cancelled) setBars(fallbackBars(track.id));
      })
      .finally(() => {
        if (!cancelled) setWaveLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [track.id, track.waveform_url]);

  // First page of threaded comments.
  useEffect(() => {
    let cancelled = false;
    setComments([]);
    setNextHref(null);
    setCommentsError(null);
    setMoreError(null);
    setCommentsLoading(true);
    setCommentCount(track.comment_count ?? 0);
    api
      .getTrackComments(track.id, null)
      .then((page) => {
        if (cancelled) return;
        setComments(page.comments);
        setNextHref(page.next_href);
      })
      .catch((err) => {
        if (!cancelled) setCommentsError(errText(err));
      })
      .finally(() => {
        if (!cancelled) setCommentsLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [track.id, track.comment_count]);

  const loadMore = async () => {
    if (!nextHref || moreLoading) return;
    setMoreLoading(true);
    setMoreError(null);
    try {
      const page = await api.getTrackComments(track.id, nextHref);
      setComments((prev) => {
        const seen = new Set(prev.map((item) => item.id));
        return [...prev, ...page.comments.filter((item) => !seen.has(item.id))];
      });
      setNextHref(page.next_href);
    } catch (err) {
      setMoreError(errText(err));
    } finally {
      setMoreLoading(false);
    }
  };

  const totalMs = isCurrent && durationMs > 0 ? durationMs : track.duration_ms || 0;
  const currentMs = isCurrent ? Math.min(positionMs, totalMs > 0 ? totalMs : positionMs) : 0;
  const progress = totalMs > 0 ? clamp(currentMs / totalMs, 0, 1) : 0;
  const totalComments = Math.max(commentCount, comments.length);

  const seekToMs = (ms: number) => {
    const max = totalMs > 0 ? totalMs : ms;
    onSeekTo(track, Math.round(clamp(ms, 0, max)));
  };

  const handleWaveClick = (event: MouseEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0) return;
    const fraction = clamp((event.clientX - rect.left) / rect.width, 0, 1);
    seekToMs(fraction * Math.max(totalMs, track.duration_ms || 0));
  };

  const handleWaveKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      seekToMs(currentMs - 5000);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      seekToMs(currentMs + 5000);
    }
  };

  const submitComment = async (event: FormEvent) => {
    event.preventDefault();
    const text = body.trim();
    if (!text || posting || !oauthConnected) return;
    setPosting(true);
    setFormError(null);
    try {
      const created = await api.postTrackComment(track.id, text, Math.max(0, currentMs));
      setComments((prev) => [created, ...prev.filter((item) => item.id !== created.id)]);
      setCommentCount((count) => count + 1);
      setBody('');
    } catch (err) {
      setFormError(errText(err));
    } finally {
      setPosting(false);
    }
  };

  // Comment nearest to the playhead for the popup bubble.
  const activeComment = useMemo(() => {
    if (!isCurrent || totalMs <= 0 || comments.length === 0) return null;
    let best: Comment | null = null;
    let bestDiff = Infinity;
    for (const item of comments) {
      if (item.timestamp_ms > totalMs + 1500) continue;
      const diff = Math.abs(item.timestamp_ms - currentMs);
      if (diff < bestDiff) {
        bestDiff = diff;
        best = item;
      }
    }
    return bestDiff <= 3000 ? best : null;
  }, [comments, currentMs, totalMs, isCurrent]);

  const activePct =
    activeComment && totalMs > 0
      ? clamp((activeComment.timestamp_ms / totalMs) * 100, 10, 90)
      : 0;

  return (
    <>
      <div className="track-panel-backdrop" role="presentation" onMouseDown={onClose} />
      <aside className="track-panel" aria-label={`Трек ${track.title} и комментарии`}>
        <div className="tp-top">
          <span className="tp-kicker">Трек и комментарии</span>
          <button
            type="button"
            className="icon-btn small-btn"
            title="Закрыть"
            aria-label="Закрыть панель трека"
            onClick={onClose}
          >
            <XIcon size={15} />
          </button>
        </div>
        <div className="tp-scroll" ref={scrollRef}>
          <header className="tp-head">
            <Artwork url={track.artwork_url} className="tp-cover" iconSize={46} size="full" />
            <div className="tp-head-info">
              <h2 className="tp-title" title={track.title}>
                {track.title}
              </h2>
              <div className="tp-artist" title={track.artist}>
                {track.artist || 'Неизвестный исполнитель'}
              </div>
              <div className="tp-meta">
                {track.genre && <span className="genre-tag">{track.genre}</span>}
                <span title="Количество прослушиваний">
                  {formatCount(track.playback_count)} прослушиваний
                </span>
                <span>·</span>
                <span>{totalComments} комментариев</span>
              </div>
              <div className="tp-actions">
                <button
                  type="button"
                  className="btn primary tp-play-btn"
                  onClick={() => (isCurrent ? onTogglePause() : onPlay(track))}
                >
                  {isCurrent && playing ? <PauseIcon size={14} /> : <PlayIcon size={13} />}
                  {isCurrent && playing ? 'Пауза' : 'Слушать'}
                </button>
                <button
                  type="button"
                  className="btn tp-ext-btn"
                  disabled={!track.permalink_url}
                  title={track.permalink_url || undefined}
                  onClick={() => onOpenExternal(track.permalink_url)}
                >
                  Открыть на SoundCloud
                  <ExternalIcon size={13} />
                </button>
              </div>
            </div>
          </header>

          <section className="tp-wave-section" aria-label="Waveform трека">
            <div className="tp-wave-head">
              <span className="tp-wave-label">
                {waveLoading ? 'Загружаем waveform…' : `Waveform · ${bars.length} баров`}
              </span>
              <span className="tp-wave-time">
                {formatDuration(currentMs)} / {formatDuration(totalMs)}
              </span>
            </div>

            <div
              className="tp-wave"
              role="slider"
              tabIndex={0}
              aria-label="Позиция воспроизведения"
              aria-valuemin={0}
              aria-valuemax={Math.max(0, Math.round(totalMs))}
              aria-valuenow={Math.max(0, Math.round(currentMs))}
              title="Клик — перейти к позиции"
              onClick={handleWaveClick}
              onKeyDown={handleWaveKey}
            >
              {activeComment && (
                <div className="tp-popup" style={{ left: `${activePct}%` }}>
                  <span className="tp-popup-user">{activeComment.username}:</span> {activeComment.body}
                </div>
              )}
              <div className="tp-wave-bars">
                {bars.map((value, index) => (
                  <span
                    key={index}
                    className={`tp-bar${index / bars.length < progress ? ' played' : ''}`}
                    style={{ height: `${Math.max(6, Math.min(100, value))}%` }}
                  />
                ))}
              </div>
              <div className="tp-markers">
                {totalMs > 0 &&
                  comments.map((item) => {
                    const pct = clamp((item.timestamp_ms / totalMs) * 100, 0, 100);
                    return (
                      <button
                        key={item.id}
                        type="button"
                        className="tp-marker"
                        style={{ left: `${pct}%` }}
                        title={`${item.username}: ${item.body}`}
                        aria-label={`Комментарий на ${formatDuration(item.timestamp_ms)}`}
                        onClick={(event) => {
                          event.stopPropagation();
                          seekToMs(item.timestamp_ms);
                        }}
                      />
                    );
                  })}
              </div>
            </div>
          </section>

          <section className="tp-comments-section">
            <div className="tp-section-head">
              <h3>Комментарии</h3>
              <span>{totalComments}</span>
            </div>

            <form className="tp-comment-form" onSubmit={submitComment}>
              <input
                className="tp-comment-input"
                value={body}
                onChange={(event) => setBody(event.target.value)}
                placeholder={
                  oauthConnected
                    ? `Оставить комментарий на текущей секунде (${formatDuration(currentMs)})`
                    : 'Оставить комментарий на текущей секунде'
                }
                aria-label="Текст комментария"
                disabled={!oauthConnected || posting}
                autoComplete="off"
              />
              <button
                type="submit"
                className="btn primary tp-post-btn"
                disabled={!oauthConnected || posting || !body.trim()}
              >
                {posting ? 'Отправляем…' : 'Отправить'}
              </button>
            </form>
            {!oauthConnected && (
              <div className="tp-hint">Войдите по токену, чтобы комментировать</div>
            )}
            {formError && <div className="tp-error">{formError}</div>}

            {commentsLoading && (
              <div className="loading-row">
                <span className="spinner" />
                <span>Загружаем комментарии…</span>
              </div>
            )}

            {!commentsLoading && commentsError && (
              <div className="message-box">
                <span className="strong">Не удалось загрузить комментарии</span>
                <span>{commentsError}</span>
              </div>
            )}

            {!commentsLoading && !commentsError && comments.length === 0 && (
              <div className="tp-empty">
                <CommentIcon size={20} />
                <span>Комментариев пока нет — будьте первым.</span>
              </div>
            )}

            {comments.length > 0 && (
              <div className="tp-comment-list">
                {comments.map((item) => (
                  <article key={item.id} className="tp-comment">
                    <Artwork
                      url={item.avatar_url}
                      className="tp-comment-avatar"
                      iconSize={14}
                      size="large"
                    />
                    <div className="tp-comment-body">
                      <div className="tp-comment-head">
                        <span className="tp-comment-user">{item.username || 'SoundCloud'}</span>
                        <button
                          type="button"
                          className="tp-comment-time"
                          title={`Перейти к ${formatDuration(item.timestamp_ms)}`}
                          onClick={() => seekToMs(item.timestamp_ms)}
                        >
                          {formatDuration(item.timestamp_ms)}
                        </button>
                      </div>
                      <div className="tp-comment-text">{item.body}</div>
                    </div>
                  </article>
                ))}
              </div>
            )}

            {moreError && <div className="tp-error">{moreError}</div>}

            {nextHref && (
              <button
                type="button"
                className="btn tp-more-btn"
                disabled={moreLoading}
                onClick={() => void loadMore()}
              >
                {moreLoading ? (
                  <>
                    <span className="spinner xs" />
                    Загружаем…
                  </>
                ) : (
                  <>
                    <RefreshIcon size={13} />
                    Ещё комментарии
                  </>
                )}
              </button>
            )}
          </section>
        </div>
      </aside>
    </>
  );
}
