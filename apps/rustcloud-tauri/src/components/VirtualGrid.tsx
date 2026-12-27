import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import type { ReactNode } from 'react';

interface VirtualGridProps<T> {
  items: T[];
  columns?: number;
  columnGap?: number;
  rowGap?: number;
  /** Extra rows rendered above/below the visible window (default 2). */
  overscan?: number;
  getKey: (item: T, index: number) => string | number;
  renderItem: (item: T, index: number) => ReactNode;
  className?: string;
}

interface Viewport {
  top: number;
  height: number;
}

/**
 * Windowed grid for long lists (Likes, Playlists). The page scroll container is the closest
 * `.app-main`; only the visible row range plus `overscan` rows is mounted in the DOM.
 */
export function VirtualGrid<T>({
  items,
  columns = 6,
  columnGap = 14,
  rowGap = 18,
  overscan = 2,
  getKey,
  renderItem,
  className,
}: VirtualGridProps<T>) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const firstRowRef = useRef<HTMLDivElement | null>(null);
  const [view, setView] = useState<Viewport>({ top: 0, height: 900 });
  const [width, setWidth] = useState(0);
  const [measuredRow, setMeasuredRow] = useState(0);

  // Read the scroller position relative to the grid's top edge.
  const syncView = useCallback(() => {
    const grid = containerRef.current;
    if (!grid) return;
    const scroller = grid.closest('.app-main') as HTMLElement | null;
    if (!scroller) return;
    const gridRect = grid.getBoundingClientRect();
    const scrollRect = scroller.getBoundingClientRect();
    const gridTop = gridRect.top - scrollRect.top + scroller.scrollTop;
    const nextTop = scroller.scrollTop - gridTop;
    const nextHeight = scroller.clientHeight;
    setView((prev) =>
      Math.abs(prev.top - nextTop) < 0.5 && prev.height === nextHeight
        ? prev
        : { top: nextTop, height: nextHeight },
    );
  }, []);

  // Track scroll position of the nearest page scroller.
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const scroller = el.closest('.app-main') as HTMLElement | null;
    if (!scroller) return;
    let frame = 0;
    const onScroll = () => {
      if (!frame) {
        frame = window.requestAnimationFrame(() => {
          frame = 0;
          syncView();
        });
      }
    };
    syncView();
    scroller.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('resize', onScroll);
    return () => {
      if (frame) window.cancelAnimationFrame(frame);
      scroller.removeEventListener('scroll', onScroll);
      window.removeEventListener('resize', onScroll);
    };
  }, [syncView]);

  // Track container width so the row-height estimate is correct before the first measure.
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const readWidth = () => setWidth(el.clientWidth);
    readWidth();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(readWidth);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const estimatedRow = useMemo(() => {
    const inner = Math.max(0, width);
    const colWidth = Math.max(80, (inner - columnGap * (columns - 1)) / columns);
    return colWidth + 56 + rowGap;
  }, [width, columns, columnGap, rowGap]);
  const rowHeight = measuredRow > 0 ? measuredRow : estimatedRow;

  const totalRows = Math.ceil(items.length / columns);
  const firstVisible = Math.max(0, Math.floor(Math.max(0, view.top) / rowHeight));
  const lastVisible = Math.min(totalRows, Math.ceil((Math.max(0, view.top) + view.height) / rowHeight));
  const startRow = Math.max(0, firstVisible - overscan);
  const endRow = Math.min(totalRows, lastVisible + overscan);

  // Measure the real height of a rendered row once and keep it in sync.
  useLayoutEffect(() => {
    const row = firstRowRef.current;
    if (!row) return;
    const next = row.offsetHeight + rowGap;
    if (next > 0 && Math.abs(next - measuredRow) > 0.5) setMeasuredRow(next);
  });

  // Re-read the scroll window after any layout change (header height, filter, etc.).
  useLayoutEffect(() => {
    syncView();
  });

  // Reset the measurement when the column count changes.
  useEffect(() => {
    setMeasuredRow(0);
  }, [columns]);

  const rows = useMemo(() => {
    const out: number[] = [];
    for (let row = startRow; row < endRow; row += 1) out.push(row);
    return out;
  }, [startRow, endRow]);

  return (
    <div
      ref={containerRef}
      className={className ? `virtual-grid ${className}` : 'virtual-grid'}
      style={{ height: Math.max(0, totalRows * rowHeight - rowGap) }}
    >
      {rows.map((row) => {
        const slice = items.slice(row * columns, row * columns + columns);
        return (
          <div
            key={row}
            ref={row === startRow ? firstRowRef : undefined}
            className="vrow"
            style={{
              top: row * rowHeight,
              gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
              columnGap,
            }}
          >
            {slice.map((item, offset) => {
              const index = row * columns + offset;
              return (
                <div className="vcell" key={getKey(item, index)}>
                  {renderItem(item, index)}
                </div>
              );
            })}
          </div>
        );
      })}
    </div>
  );
}
