//! The ranges an emptied box sends: one per line, never one per word.
//!
//! Clearing a line by backspacing used to send one range per word in a single call.
//! Each of those ranges takes the page's own trailing space with it, so the spans the
//! batch records for two consecutive words touch, and the engine refuses the batch as
//! overlapping ranges - after the words have already gone, one keystroke at a time. The
//! box then showed its error over a line it had just cleared. One range over the whole
//! line is the shape the page's own delete uses and the engine serves it.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { emptyBoxRanges } from '../src/textstyle.ts';
import type { EditBand, TextSpan } from '../src/textstyle.ts';

const style = { font: 'LiberationSerif', fontSize: 10, color: '#000000' };

function band(spans: TextSpan[], line = 0): EditBand {
  return {
    line,
    rect: { x0: 0, y0: 98, x1: 200, y1: 114 },
    value: spans.map((span) => span.text).join(' '),
    runs: [
      {
        start: spans[0]?.start ?? 0,
        end: spans[spans.length - 1]?.end ?? 0,
        text: spans.map((span) => span.text).join(' '),
        style,
        spans,
      },
    ],
  };
}

const word = (start: number, end: number, text: string, spaceChar = true): TextSpan => ({ start, end, text, spaceChar });

test('a line of many words is one range, not one per word', () => {
  const spans = [word(10, 11, '•'), word(12, 18, 'Rectal'), word(19, 25, 'venous'), word(26, 34, 'drainage')];
  const ranges = emptyBoxRanges([band(spans)]);
  assert.deepEqual(ranges, [{ start: 10, end: 34 }], 'one range over the whole line');
});

test('a line the box already emptied needs no call', () => {
  const spans = [{ start: 10, end: 10, text: '', hole: true }, { start: 10, end: 10, text: '', hole: true }];
  assert.deepEqual(emptyBoxRanges([band(spans)]), [], 'nothing left on the page to remove');
});

test('a hole inside a line does not shorten the range', () => {
  const spans = [word(10, 11, '•'), { start: 12, end: 12, text: '', hole: true }, word(19, 25, 'venous')];
  assert.deepEqual(emptyBoxRanges([band(spans)]), [{ start: 10, end: 25 }]);
});

test('one range per line, in page order', () => {
  const first = band([word(10, 18, 'Rectal'), word(19, 25, 'venous')], 0);
  const second = band([word(30, 40, 'shunts.')], 1);
  assert.deepEqual(emptyBoxRanges([first, second]), [
    { start: 10, end: 25 },
    { start: 30, end: 40 },
  ]);
});
