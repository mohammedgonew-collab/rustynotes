//! The box's own check, against the one span it makes that covers nothing.
//!
//! Deleting the last letter of a word leaves a hole where the word was: the box keeps
//! the gap until it closes, so a word typed there does not run into its neighbour. The
//! page has no characters at a hole, and the check that compares the box against the
//! page used to refuse every run that covered no glyphs - which is the hole itself. On
//! 0.1.58 that turned every whole-word delete into a red message and the word came
//! back. The check now skips a span that says it is a hole, and stays strict about
//! everything else: an empty span that is not marked, and a run that has drifted by one
//! character, both still fail.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { applyCalls, rangesMatchPage } from '../src/textstyle.ts';
import type { EditBand, PageChar } from '../src/textstyle.ts';

const bbox = (x0: number): [number, number, number, number] => [x0, 100, x0 + 6, 112];

/** One line, one run, holding "abc" and the page's own space after it. */
function band(): EditBand {
  return {
    line: 0,
    rect: { x0: 0, y0: 98, x1: 40, y1: 114 },
    value: 'abc ',
    runs: [
      {
        start: 0,
        end: 3,
        text: 'abc ',
        style: { font: 'LiberationSerif', fontSize: 10, color: '#000000' },
        spans: [{ start: 0, end: 3, text: 'abc', spaceChar: true }],
      },
    ],
  };
}

const page = (text: string, at = 0): PageChar[] =>
  Array.from(text).map((ch, i) => ({
    index: at + i,
    text: ch,
    bbox: bbox(10 + 6 * i),
    font: 'LiberationSerif',
    font_size: 10,
    color: '#000000',
  }));

test('the hole a deleted word leaves is not a run the page has lost', () => {
  const chars = page('abc ');
  const before = band();
  assert.equal(rangesMatchPage([before], chars), true, 'the line matches before the delete');

  const after = applyCalls([before], [{ start: 0, end: 4, text: '', oldText: 'abc ', remove: true, spaceEnd: true }]);
  assert.equal(after[0].runs.flatMap((run) => run.spans).some((span) => span.hole), true, 'the hole is marked');
  assert.equal(rangesMatchPage(after, []), true, 'the page has nothing there, and the box says so');
});

test('an empty span that is not marked is still refused', () => {
  const empty = band();
  empty.runs[0] = { ...empty.runs[0], start: 0, end: 0, text: '', spans: [{ start: 0, end: 0, text: '' }] };
  assert.equal(rangesMatchPage([empty], page('abc ')), false, 'nothing there and nothing says why');
});

test('a run whose characters drifted by one is still refused', () => {
  /* The page says "abc" one character later than the box does: exactly the drift the
     check exists to catch. */
  assert.equal(rangesMatchPage([band()], page(' abc', 0)), false);
});
