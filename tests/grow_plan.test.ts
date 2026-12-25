// What pressing Grow does to the page's lines, before anything is written.
//
// Grow widens a box into the room the page visibly has, and the words that follow come
// up into it. These are the page's own boxes: a word is as wide as its letters, a line
// is where the page puts it, and the leading is the page's.

import assert from 'node:assert/strict';
import test from 'node:test';
import { growPlan, growWidth, pageLines, pagePitch } from '../src/box.ts';

const LETTER = 6;

const word = (text: string, x0: number, y0: number) => ({
  word_index: 0,
  line_index: 0,
  text,
  bbox: { x0, y0, x1: x0 + text.length * LETTER, y1: y0 + 10 },
});

/** A page of lines, each given as words, laid out from the left margin. */
function page(rows: { y: number; words: string[] }[]) {
  const words: ReturnType<typeof word>[] = [];
  for (const row of rows) {
    let x = 72;
    for (const text of row.words) {
      words.push(word(text, x, row.y));
      x += text.length * LETTER + 4;
    }
  }
  return words;
}

const band = (from: number, to: number) => ({ line: 0, from, to });

test('grow takes the room up to the page own text edge', () => {
  const words = page([
    { y: 700, words: ['Alpha', 'beta'] },
    { y: 670, words: ['gamma', 'delta'] },
    { y: 640, words: ['The page reaches this far'] },
  ]);
  const width = growWidth(words, [band(0, 1)], 612);
  const edge = Math.max(...words.map((entry) => entry.bbox.x1));
  assert.equal(Math.round(width), Math.round(edge - 72));
});

test('grow stops at text that shares the box lines', () => {
  const words = page([
    { y: 700, words: ['Alpha', 'beta'] },
    { y: 670, words: ['gamma', 'delta'] },
    { y: 640, words: ['The page reaches this far'] },
  ]);
  /* Something drawn beside the box on its own line: the box may not run into it. */
  words.push(word('beside', 400, 700));
  const width = growWidth(words, [band(0, 1)], 612);
  assert.equal(Math.round(width), 400 - 72, 'the box grew over the text beside it');
});

test('grow pulls the next line up and leaves that line empty', () => {
  const words = page([
    { y: 700, words: ['Alpha', 'beta'] },
    { y: 670, words: ['gamma', 'delta'] },
    /* A line of its own, a paragraph below: it says where the page's text ends without
       being text the box may take. */
    { y: 610, words: ['The page reaches this far'] },
  ]);
  const width = growWidth(words, [band(0, 1)], 612);
  const plan = growPlan(words, [band(0, 1)], width, 4);
  assert.ok(plan, 'no plan');
  assert.equal(plan.rows.length, 2, 'the grow did not touch the line below');
  assert.equal(plan.lines.length, 1, 'the words did not come up onto one line');
  assert.deepEqual(plan.lines[0], [0, 1, 2, 3], 'the words that came up are not the whole line');
  assert.deepEqual(plan.lines[1] ?? [], [], 'the line below was left with words');
});

test('grow leaves a word that does not fit where it is', () => {
  const words = page([
    { y: 700, words: ['Alpha', 'beta'] },
    { y: 670, words: ['gamma', 'delta'] },
    { y: 640, words: ['The page reaches this far'] },
  ]);
  /* Wide enough for one more word and no more: Alpha beta gamma is 92pt. */
  const width = 100;
  const plan = growPlan(words, [band(0, 1)], width, 4);
  assert.ok(plan, 'no plan');
  assert.deepEqual(plan.lines[0], [0, 1, 2], 'the first line did not take the next word');
  assert.deepEqual(plan.rows[1], [2, 3], 'the line below is not the line the grow touched');
  assert.deepEqual(plan.lines[1], [3], 'the line below lost a word it should keep');
});

test('grow does not take text from the next paragraph', () => {
  const words = page([
    { y: 700, words: ['Alpha', 'beta'] },
    { y: 670, words: ['gamma', 'delta'] },
    { y: 610, words: ['Another paragraph entirely'] },
  ]);
  const width = growWidth(words, [band(0, 1)], 612);
  const plan = growPlan(words, [band(0, 1)], width, 4);
  assert.ok(plan, 'no plan');
  assert.equal(plan.rows.length, 2, 'the grow reached past the paragraph break');
  assert.ok(
    !plan.lines.flat().includes(4),
    'a word from the next paragraph was pulled into the box',
  );
});

test('the page lines and leading come from the page', () => {
  const words = page([
    { y: 700, words: ['Alpha'] },
    { y: 670, words: ['beta'] },
    { y: 640, words: ['gamma'] },
  ]);
  assert.equal(pageLines(words).length, 3);
  assert.equal(Math.round(pagePitch(words)), 30);
});
