import { DetailLink } from '../detailNavigation';
import { useEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import { api } from '../api';
import type { Track } from '../types';
import { Artwork } from './Artwork';
import { MusicNoteIcon, XIcon } from './Icons';

const ROW_HEIGHT = 52;
const OVERSCAN = 6;
const MAX_FETCH = 120;
const DEFAULT_VIEWPORT = 420;

interface QueueDrawerProps {
  open: boolean;
  queueLen: number;
  queueRev: number;
  currentIndex: number | null;
  playing: boolean;
  onJump: (index: number) => void;
  onRemove: (index: number) => void;
  onClear: () => void;
  onClose: () => void;
}

function PlayingBars({ active }: { active: boolean }) {
  return (
    <span className={`playing-bars${active ? '' : ' paused'}`} aria-label={active ? 'Играет' : 'Пауза'}>
      <span />
      <span />
      <span />
    </span>
  );
}

/**
 * Windowed queue drawer: the backend queue is fetched in pages via `get_queue(offset, limit)`
 * and only the rows visible in the current scroll window are mounted. Cached rows are dropped
 * when the drawer closes or the queue revision changes.
 */
export function QueueDrawer({
  open,
  queueLen,
  queueRev,
  currentIndex,
  playing,
  onJump,
  onRemove,
  onClear,
  onClose,
}: QueueDrawerProps) {
  const [total, setTotal] = useState(queueLen);
  const [rows, setRows] = useState<Map<number, Track>>(() => new Map());
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(DEFAULT_VIEWPORT);
  const listRef = useRef<HTMLDivElement | null>(null);
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const signatureRef = useRef('');
  const requestSeq = useRef(0);
  const frameRef = useRef(0);
  const wasOpenRef = useRef(false);

  // Release cached Track objects while the drawer is hidden.
  useEffect(() => {
    if (open) return;
    signatureRef.current = '';
    requestSeq.current += 1;
    if (rowsRef.current.size > 0) {
      const empty = new Map<number, Track>();
      rowsRef.current = empty;
      setRows(empty);
    }
    setScrollTop(0);
    if (listRef.current) listRef.current.scrollTop = 0;
  }, [open]);

  // Measure the visible list height while the drawer is open.
  useEffect(() => {
    const el = listRef.current;
    if (!el || !open) return;
    const read = () => setViewport(el.clientHeight || DEFAULT_VIEWPORT);
    read();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(read);
    observer.observe(el);
    return () => observer.disconnect();
  }, [open]);

  // On the closed -> open transition scroll the currently playing row near the top.
  useEffect(() => {
    if (open && !wasOpenRef.current) {
      const target = Math.max(0, (currentIndex ?? 0) * ROW_HEIGHT - 96);
      if (listRef.current) listRef.current.scrollTop = target;
      setScrollTop(target);
    }
    wasOpenRef.current = open;
    // Only on the closed -> open transition; later track changes don't yank the scroll.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // Fetch the window around the current scroll position; invalidate on queue revision.
  useEffect(() => {
    if (!open) return;
    const sig = `${queueRev}:${queueLen}`;
    if (signatureRef.current !== sig) {
      signatureRef.current = sig;
      requestSeq.current += 1;
      const empty = new Map<number, Track>();
      rowsRef.current = empty;
      setRows(empty);
      setTotal(queueLen);
    }
    if (queueLen === 0) return;
    const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
    const visible = Math.ceil(viewport / ROW_HEIGHT) + OVERSCAN * 2 + 2;
    const limit = Math.min(MAX_FETCH, Math.min(queueLen - start, visible));
    if (start >= queueLen || limit <= 0) return;
    let missing = false;
    for (let i = start; i < start + limit; i += 1) {
      if (!rowsRef.current.has(i)) {
        missing = true;
        break;
      }
    }
    if (!missing) return;
    const seq = ++requestSeq.current;
    const rev = queueRev;
    api
      .getQueue(start, limit)
      .then((page) => {
        if (seq !== requestSeq.current || signatureRef.current !== `${rev}:${queueLen}`) return;
        setTotal(page.total);
        const next = new Map(rowsRef.current);
        page.items.forEach((track, offset) => next.set(page.offset + offset, track));
        rowsRef.current = next;
        setRows(next);
      })
      .catch(() => {
        // Keep whatever is cached; the next scroll or reopen retries.
      });
  }, [open, queueRev, queueLen, scrollTop, viewport]);

  const handleScroll = () => {
    if (frameRef.current) return;
    frameRef.current = window.requestAnimationFrame(() => {
      frameRef.current = 0;
      const el = listRef.current;
      if (el) setScrollTop(el.scrollTop);
    });
  };

  useEffect(
    () => () => {
      if (frameRef.current) window.cancelAnimationFrame(frameRef.current);
    },
    [],
  );

  const visibleRows = useMemo(() => {
    if (!open || total === 0) return [];
    const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
    const end = Math.min(total, Math.ceil((scrollTop + viewport) / ROW_HEIGHT) + OVERSCAN);
    const out: number[] = [];
    for (let i = start; i < end; i += 1) out.push(i);
    return out;
  }, [open, total, scrollTop, viewport]);

  const handleKey = (event: KeyboardEvent<HTMLDivElement>, index: number) => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      onJump(index);
    }
  };

  return (
    <aside className={`queue-drawer${open ? ' open' : ''}`} aria-hidden={!open} aria-label="Очередь воспроизведения">
      <div className="queue-head">
        <h3>Очередь</h3>
        <span className="queue-count">{total}</span>
        <button type="button" className="queue-clear-btn" disabled={total === 0} onClick={onClear}>
          Очистить
        </button>
        <button type="button" className="icon-btn small-btn" title="Закрыть" aria-label="Закрыть очередь" onClick={onClose}>
          <XIcon size={15} />
        </button>
      </div>

      <div className="queue-list" ref={listRef} onScroll={handleScroll}>
        {total === 0 ? (
          <div className="queue-empty">
            <MusicNoteIcon size={30} />
            <span>Очередь пуста. Добавляйте треки кнопкой «В очередь» или запускайте их из поиска.</span>
          </div>
        ) : (
          <div className="queue-inner" style={{ height: total * ROW_HEIGHT }}>
            {visibleRows.map((index) => {
              const track = rows.get(index);
              if (!track) {
                return (
                  <div
                    key={`ph-${index}`}
                    className="queue-item virtual queue-placeholder"
                    style={{ top: index * ROW_HEIGHT }}
                  />
                );
              }
              const current = currentIndex === index;
              return (
                <div
                  key={`${track.id}-${index}`}
                  className={`queue-item virtual${current ? ' current' : ''}`}
                  style={{ top: index * ROW_HEIGHT }}
                  role="button"
                  tabIndex={0}
                  title="Перейти к треку"
                  onClick={() => onJump(index)}
                  onKeyDown={(event) => handleKey(event, index)}
                >
                  <span className="queue-index">{current ? <PlayingBars active={playing} /> : index + 1}</span>
                  <Artwork url={track.artwork_url} className="queue-art" iconSize={16} />
                  <div className="queue-text">
                    <DetailLink className="queue-title" track={track}/>
                    <DetailLink className="queue-artist" track={track} artist/>
                  </div>
                  <button
                    type="button"
                    className="queue-remove"
                    title="Убрать из очереди"
                    aria-label={`Убрать «${track.title}» из очереди`}
                    onClick={(event) => {
                      event.stopPropagation();
                      onRemove(index);
                    }}
                  >
                    <XIcon size={14} />
                  </button>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </aside>
  );
}
