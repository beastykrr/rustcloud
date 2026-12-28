import { test } from 'node:test';
import assert from 'node:assert/strict';
import { computeVirtualRange } from '../src/virtualRange.ts';

test('empty grid renders zero rows and zero items', () => {
  const range = computeVirtualRange({
    itemCount: 0,
    columns: 6,
    rowHeight: 250,
    viewportTop: 0,
    viewportHeight: 800,
    overscan: 2,
  });
  assert.equal(range.totalRows, 0);
  assert.equal(range.startRow, 0);
  assert.equal(range.endRow, 0);
  assert.equal(range.renderedRows, 0);
  assert.equal(range.renderedItems, 0);
  assert.equal(range.totalHeight, 0);
});

test('50 tracks at the top render a bounded window', () => {
  const range = computeVirtualRange({
    itemCount: 50,
    columns: 6,
    rowHeight: 250,
    viewportTop: 0,
    viewportHeight: 800,
    overscan: 2,
  });
  assert.equal(range.totalRows, 9);
  assert.equal(range.startRow, 0);
  // ceil(800 / 250) = 4 visible rows + 2 overscan rows
  assert.equal(range.endRow, 6);
  assert.equal(range.renderedRows, 6);
  assert.equal(range.renderedItems, 36);
});

test('1200 tracks scrolled to the very bottom stay bounded', () => {
  const rowHeight = 250;
  const columns = 6;
  const totalHeight = Math.ceil(1200 / columns) * rowHeight;
  const range = computeVirtualRange({
    itemCount: 1200,
    columns,
    rowHeight,
    viewportTop: totalHeight - 800,
    viewportHeight: 800,
    overscan: 2,
  });
  assert.equal(range.totalRows, 200);
  assert.equal(range.endRow, 200);
  assert.equal(range.renderedRows, 6);
  assert.equal(range.renderedItems, 36);
  assert.ok(range.renderedItems <= 48, `rendered ${range.renderedItems} nodes`);
  assert.equal(range.startRow, 194);
});

test('middle scroll of 1200 tracks renders at most visible + overscan rows', () => {
  const range = computeVirtualRange({
    itemCount: 1200,
    columns: 6,
    rowHeight: 250,
    viewportTop: 10000,
    viewportHeight: 800,
    overscan: 2,
  });
  assert.equal(range.startRow, 38);
  assert.equal(range.endRow, 46);
  assert.equal(range.renderedRows, 8);
  assert.equal(range.renderedItems, 48);
});

test('negative viewport top and tiny row height are clamped safely', () => {
  const range = computeVirtualRange({
    itemCount: 30,
    columns: 6,
    rowHeight: 0,
    viewportTop: -500,
    viewportHeight: 300,
    overscan: 1,
  });
  assert.equal(range.totalRows, 5);
  assert.ok(range.startRow >= 0);
  assert.ok(range.endRow <= 5);
  assert.ok(range.renderedRows <= 5);
});
