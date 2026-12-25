/* The arrows that leave a text box, run against plain word layouts the way the page
 * reports them: one entry per word, with the line it sits on and its own box.
 *
 *   node --test tests/textnav.test.ts
 */

import assert from 'node:assert/strict';
import test from 'node:test';

import { caretLines, caretSpot, charAtX, edgeArrow, neighbourWord, pageLines, textBoxInRange } from '../src/textnav.ts';
import type { CharBox } from '../src/textnav.ts';
import type { Word } from '../src/bridge.ts';

const word = (line: number, text: string, x0: number, x1: number, y0: number, y1: number): Word => ({
  word_index: 0,
  line_index: line,
  text,
  bbox: { x0, y0, x1, y1 },
});

/** Three lines of one column, top to bottom. */
const page: Word[] = [
  word(0, 'Hello', 72, 110, 730, 742),
  word(0, 'world', 115, 150, 730, 742),
  word(1, 'Second', 72, 115, 690, 702),
  word(1, 'line', 120, 140, 690, 702),
  word(2, 'Third', 72, 105, 650, 662),
];

test('Up on the first line goes to the box above, keeping the column', () => {
  /* x 125 is over "line" on the second line, and over "world" on the first. */
  assert.equal(neighbourWord(page, 1, 'up', 125), 1);
  assert.equal(neighbourWord(page, 2, 'up', 75), 2);
});

test('Down on the last line goes to the box below, keeping the column', () => {
  assert.equal(neighbourWord(page, 1, 'down', 75), 4);
  assert.equal(neighbourWord(page, 0, 'down', 130), 3);
});

test('the top box of the page has nothing above it', () => {
  assert.equal(neighbourWord(page, 0, 'up', 90), null);
});

test('the bottom box of the page has nothing below it', () => {
  assert.equal(neighbourWord(page, 2, 'down', 90), null);
});

test('a step on a two-column page stays in its own column', () => {
  const columns: Word[] = [
    word(0, 'left', 72, 90, 730, 742),
    word(1, 'right', 320, 340, 730, 742),
    word(2, 'below', 72, 90, 690, 694),
    word(3, 'beside', 320, 340, 690, 694),
  ];
  /* Up from the left column's lower line is the left column's upper line, not the
     right column's line at the same height. */
  assert.equal(neighbourWord(columns, 2, 'up', 80), 0);
  assert.equal(neighbourWord(columns, 3, 'up', 330), 1);
  /* Down the same way. */
  assert.equal(neighbourWord(columns, 0, 'down', 80), 2);
  assert.equal(neighbourWord(columns, 1, 'down', 330), 3);
});

test('lines come back top to bottom with the box their words cover', () => {
  const lines = pageLines(page);
  assert.deepEqual(
    lines.map((entry) => entry.line),
    [0, 1, 2],
  );
  /* Page points are y up, so the top line is the one with the largest y. */
  assert.deepEqual(lines[0], { line: 0, x0: 72, y0: 730, x1: 150, y1: 742 });
  assert.ok(lines[0].y0 > lines[2].y0);
});

test('a caret on the first line is the only one that steps up', () => {
  const value = 'one\ntwo\nthree';
  assert.deepEqual(caretLines(value, 0), { first: true, last: false });
  /* Index 3 is the end of "one", still the first line; 4 is past the break. */
  assert.deepEqual(caretLines(value, 3), { first: true, last: false });
  assert.deepEqual(caretLines(value, 4), { first: false, last: false });
  assert.deepEqual(caretLines(value, value.length), { first: false, last: true });
  assert.equal(edgeArrow(value, 0, 'ArrowUp'), 'up');
  assert.equal(edgeArrow(value, 4, 'ArrowUp'), null);
  assert.equal(edgeArrow(value, value.length, 'ArrowDown'), 'down');
  assert.equal(edgeArrow(value, 4, 'ArrowDown'), null);
});

test('a box of one line steps on either arrow', () => {
  assert.deepEqual(caretLines('single', 3), { first: true, last: true });
  assert.equal(edgeArrow('single', 3, 'ArrowUp'), 'up');
  assert.equal(edgeArrow('single', 3, 'ArrowDown'), 'down');
});

test('Left and Right never leave the box, and no other key does either', () => {
  assert.equal(edgeArrow('one\ntwo', 0, 'ArrowLeft'), null);
  assert.equal(edgeArrow('one\ntwo', 0, 'ArrowRight'), null);
  assert.equal(edgeArrow('one\ntwo', 0, 'Enter'), null);
});

test('the caret is placed on the line it sits on, not the box’s first', () => {
  const chars: CharBox[] = [];
  const push = (index: number, text: string, x0: number, y0: number) => {
    chars.push({ index, text, bbox: [x0, y0, x0 + 5, y0 + 10] });
  };
  /* "one" on the first line, "two" on the second, each character 5pt wide. */
  push(0, 'o', 72, 100);
  push(1, 'n', 77, 100);
  push(2, 'e', 82, 100);
  push(3, '\r\n', 0, 0);
  push(4, 't', 72, 120);
  push(5, 'w', 77, 120);
  push(6, 'o', 82, 120);
  const bands = [
    {
      line: 0,
      value: 'one',
      rect: { x0: 72, y0: 100, x1: 87, y1: 110 },
      runs: [{ start: 0, end: 3, text: 'one' }],
    },
    {
      line: 1,
      value: 'two',
      rect: { x0: 72, y0: 120, x1: 87, y1: 130 },
      runs: [{ start: 4, end: 7, text: 'two' }],
    },
  ];
  /* The caret is drawn at the right edge of the character it has passed. */
  const first = caretSpot(bands, 1, chars);
  assert.equal(first?.line, 0);
  assert.equal(first?.x, 77);
  const second = caretSpot(bands, 6, chars);
  assert.equal(second?.line, 1);
  assert.equal(second?.x, 82);
  /* A caret at the start of a line is the line's own left edge. */
  assert.equal(caretSpot(bands, 4, chars)?.x, 72);
  assert.equal(caretSpot(bands, 4, chars)?.line, 1);
});

test('the caret lands on the character nearest its old x', () => {
  const chars: CharBox[] = [
    { index: 10, text: 'a', bbox: [100, 100, 110, 112] },
    { index: 11, text: 'b', bbox: [110, 100, 120, 112] },
    { index: 12, text: 'c', bbox: [120, 100, 130, 112] },
  ];
  /* The nearest gap, not the nearest character: 100 is the left edge of 'a'. */
  assert.deepEqual(charAtX(chars, 10, 13, 100), { index: 10, after: false });
  assert.deepEqual(charAtX(chars, 10, 13, 101), { index: 10, after: false });
  assert.deepEqual(charAtX(chars, 10, 13, 118), { index: 11, after: true });
  assert.deepEqual(charAtX(chars, 10, 13, 999), { index: 12, after: true });
  /* A character outside the band is not a candidate. */
  assert.deepEqual(charAtX(chars, 10, 12, 999), { index: 11, after: true });
});

test('the box a written range now covers is the box the tile has to carry', () => {
  const chars: CharBox[] = [
    { index: 0, text: 'a', bbox: [10, 100, 16, 112] },
    { index: 1, text: 'b', bbox: [16, 100, 22, 112] },
    { index: 2, text: '\r\n', bbox: [0, 0, 0, 0] },
    { index: 3, text: 'c', bbox: [10, 80, 16, 92] },
    { index: 4, text: 'd', bbox: [16, 80, 22, 92] },
  ];
  /* A run on one line: its own box, and the line break is not part of it. */
  assert.deepEqual(textBoxInRange(chars, 0, 2), { x0: 10, y0: 100, x1: 22, y1: 112 });
  /* A range that carries a line break covers both lines, because both were rewritten. */
  assert.deepEqual(textBoxInRange(chars, 1, 5), { x0: 10, y0: 80, x1: 22, y1: 112 });
  /* Nothing there is nothing to carry. */
  assert.equal(textBoxInRange(chars, 9, 12), null);
  assert.equal(textBoxInRange(chars, 2, 3), null);
});
