//! What a nudge carries, and what it must leave alone.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { charactersUnder, marksForNudge, movedBox } from '../src/nudge.ts';

const box = { x0: 50, y0: 280, x1: 280, y1: 300 };

test('a mark inside the moved box travels with it', () => {
  const marks = [{ id: 1, kind: 'box' as const, bbox: { x0: 60, y0: 285, x1: 200, y1: 296 } }];
  const { moving, staying } = marksForNudge(marks, box);
  assert.deepEqual(moving.map((m) => m.id), [1]);
  assert.equal(staying, 0);
});

test('a mark that only crosses the box stays, and is counted', () => {
  const marks = [
    { id: 2, kind: 'stroke' as const, bbox: { x0: 40, y0: 285, x1: 400, y1: 296 } },
    { id: 3, kind: 'box' as const, bbox: { x0: 60, y0: 285, x1: 200, y1: 296 } },
  ];
  const { moving, staying } = marksForNudge(marks, box);
  assert.deepEqual(moving.map((m) => m.id), [3], 'the highlight inside moves');
  assert.equal(staying, 1, 'the stroke that runs past the box stays');
});

test('a mark nowhere near the box is neither moved nor counted', () => {
  const marks = [{ id: 4, kind: 'image' as const, bbox: { x0: 300, y0: 500, x1: 400, y1: 600 } }];
  const { moving, staying } = marksForNudge(marks, box);
  assert.equal(moving.length, 0);
  assert.equal(staying, 0);
});

test('the moved box covers the same characters it did before', () => {
  const chars = [
    { text: 'A', bbox: [60, 285, 70, 296] as [number, number, number, number] },
    { text: 'B', bbox: [72, 285, 82, 296] as [number, number, number, number] },
  ];
  const after = chars.map((c) => ({
    text: c.text,
    bbox: [c.bbox[0], c.bbox[1] - 20, c.bbox[2], c.bbox[3] - 20] as [number, number, number, number],
  }));
  const highlight = { x0: 55, y0: 284, x1: 90, y1: 297 };
  assert.equal(charactersUnder(chars, highlight), 'AB');
  assert.equal(charactersUnder(after, movedBox(highlight, 0, -20)), 'AB', 'the highlight still sits on its letters');
  assert.notEqual(charactersUnder(after, highlight), 'AB', 'and would not if it had stayed');
});
