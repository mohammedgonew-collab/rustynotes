import assert from 'node:assert/strict';
import test from 'node:test';
import { applyCalls, planBoxEdit, rangesMatchPage } from '../src/textstyle.ts';
import type { EditBand, TextRun } from '../src/textstyle.ts';

const plain = { font: 'Helvetica', fontSize: 12, color: '#000' };
const bold = { font: 'Bold', fontSize: 12, color: '#000' };
const rect = { x0: 10, x1: 100, y0: 8, y1: 20 };

/* "ab cd xyz" as the page really holds it: three words, no space characters, and a
   style change before the last one. */
const runs: TextRun[] = [
  {
    start: 10,
    end: 14,
    text: 'ab cd ',
    style: plain,
    spans: [
      { start: 10, end: 12, text: 'ab', spaceAfter: true },
      { start: 12, end: 14, text: 'cd', spaceAfter: true },
    ],
  },
  { start: 14, end: 17, text: 'xyz', style: bold, spans: [{ start: 14, end: 17, text: 'xyz' }] },
];
const band: EditBand = { line: 0, rect, value: 'ab cd xyz', runs };

test('a write covers exactly one word of the page', () => {
  const { calls, refusal } = planBoxEdit([band], 'ab c xyz', 'refused');
  assert.equal(refusal, null);
  assert.deepEqual(calls, [{ start: 12, end: 14, text: 'c', oldText: 'cd', remove: false }]);
  /* The range is one span of the page, not a stretch of the line: a range that
     crossed a word boundary would carry a length the page does not have. */
  const spans = band.runs.flatMap((run) => run.spans);
  for (const call of calls) {
    assert.ok(
      spans.some((span) => span.start === call.start && span.end === call.end),
      `the call ${call.start}:${call.end} is not one word`,
    );
  }
});

test('deleting the first character of a line does not write the rest of the line', () => {
  const { calls } = planBoxEdit([band], 'b cd xyz', 'refused');
  assert.deepEqual(calls, [{ start: 10, end: 12, text: 'b', oldText: 'ab', remove: false }]);
});

test('rebasing moves the later words by the exact length difference, never by the spaces', () => {
  const first = planBoxEdit([band], 'b cd xyz', 'refused');
  const after = applyCalls([band], first.calls);
  assert.equal(after[0].value, 'b cd xyz');
  assert.deepEqual(
    after[0].runs.flatMap((run) => run.spans.map(({ start, end, text }) => [start, end, text])),
    [[10, 11, 'b'], [11, 13, 'cd'], [13, 16, 'xyz']],
  );
  const second = planBoxEdit(after, 'b cd xy', 'refused');
  assert.deepEqual(second.calls, [{ start: 13, end: 16, text: 'xy', oldText: 'xyz', remove: false }]);
});

test('a word the buffer empties is a removal, not an empty write', () => {
  const { calls } = planBoxEdit([band], 'ab xyz', 'refused');
  assert.deepEqual(calls, [{ start: 12, end: 14, text: '', oldText: 'cd', remove: true }]);
  const after = applyCalls([band], calls);
  assert.equal(after[0].value, 'ab  xyz');
  /* The gap the removed word left stays on the band as a hole: no characters, so it
     can never be written, and it is what keeps the words on either side of it apart
     when one is typed into the place the removed word had. */
  assert.deepEqual(
    after[0].runs.flatMap((run) => run.spans.map(({ start, end, text }) => [start, end, text])),
    [[10, 12, 'ab'], [12, 12, ''], [12, 15, 'xyz']],
  );
});

test('do not reuse a projected range that resolves to different page glyphs or a different line', () => {
  const single: EditBand = {
    line: 0,
    rect,
    value: 'text',
    runs: [{ start: 9, end: 13, text: 'text', style: plain, spans: [{ start: 9, end: 13, text: 'text' }] }],
  };
  const chars = [...'text'].map((text, offset) => ({ text, index: offset + 9,
    bbox: [10 + offset, 8, 11 + offset, 20] as [number, number, number, number] }));
  assert.equal(rangesMatchPage([single], chars), true);
  assert.equal(rangesMatchPage([single], chars.map((c) => ({ ...c, text: 'x' }))), false);
  assert.equal(rangesMatchPage([single], chars.map((c) => ({ ...c, bbox: [10, 50, 11, 60] }))), false);
});

/* The page's own space characters: "ab cd xyz" written as eleven characters, spaces
   included, which is what a real extraction carries. The engine takes the space after a
   deleted word with it, so a removal has to name that space, or the box counts one
   character fewer than the page lost and every range after it lands one early. */
const spaced: EditBand = {
  line: 0,
  rect,
  value: 'ab cd xyz',
  runs: [
    {
      start: 20,
      end: 29,
      text: 'ab cd xyz',
      style: plain,
      spans: [
        { start: 20, end: 22, text: 'ab', spaceAfter: true, spaceChar: true },
        { start: 23, end: 25, text: 'cd', spaceAfter: true, spaceChar: true },
        { start: 26, end: 29, text: 'xyz' },
      ],
    },
  ],
};

test('a removal names the page space the engine takes with the word', () => {
  const { calls } = planBoxEdit([spaced], 'ab xyz', 'refused');
  assert.deepEqual(calls, [{ start: 23, end: 26, text: '', oldText: 'cd', remove: true, spaceEnd: true }]);
  const after = applyCalls([spaced], calls);
  /* Three characters left the page - the two of the word and the space the engine takes
     with it - and the word after it moved by three, not by the two the word is long. */
  assert.deepEqual(
    after[0].runs.flatMap((run) => run.spans.map(({ start, end, text }) => [start, end, text])),
    [[20, 22, 'ab'], [23, 23, ''], [23, 26, 'xyz']],
  );
});

test('a word with no space character after it is removed as its own length', () => {
  const { calls } = planBoxEdit([band], 'ab xyz', 'refused');
  assert.equal(calls[0].spaceEnd, undefined);
});
