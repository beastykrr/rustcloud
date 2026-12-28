export interface VirtualRangeInput {
  itemCount: number;
  columns: number;
  /** Row pitch (row height + row gap) in pixels. Values <= 0 are treated as 1. */
  rowHeight: number;
  /** Grid top relative to the viewport (negative when the grid starts above the viewport). */
  viewportTop: number;
  viewportHeight: number;
  overscan: number;
}

export interface VirtualRange {
  totalRows: number;
  startRow: number;
  endRow: number;
  renderedRows: number;
  renderedItems: number;
  totalHeight: number;
}

/**
 * Pure row-window calculation for the virtualized grid.
 * Only rows intersecting the viewport plus `overscan` rows above/below are rendered.
 */
export function computeVirtualRange(input: VirtualRangeInput): VirtualRange {
  const columns = Math.max(1, Math.floor(input.columns || 1));
  const rowHeight = input.rowHeight > 0 ? input.rowHeight : 1;
  const overscan = Math.max(0, Math.floor(input.overscan || 0));
  const viewportHeight = Math.max(0, input.viewportHeight || 0);
  const itemCount = Math.max(0, Math.floor(input.itemCount || 0));
  const totalRows = Math.ceil(itemCount / columns);
  const top = Math.max(0, input.viewportTop || 0);
  const firstVisible = Math.floor(top / rowHeight);
  const lastVisible = Math.ceil((top + viewportHeight) / rowHeight);
  const startRow = Math.max(0, Math.min(totalRows, firstVisible - overscan));
  const endRow = Math.max(startRow, Math.min(totalRows, lastVisible + overscan));
  const renderedRows = endRow - startRow;
  const renderedItems =
    renderedRows <= 0
      ? 0
      : Math.min(itemCount, (endRow - 1) * columns + columns) - startRow * columns;
  const totalHeight = totalRows > 0 ? totalRows * rowHeight : 0;

  return {
    totalRows,
    startRow,
    endRow,
    renderedRows,
    renderedItems: Math.max(0, renderedItems),
    totalHeight,
  };
}
