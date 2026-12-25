/* A heading, through the path the editor actually uses: the page's words and
 * characters, lineModel (what the text box shows), splitLineEdit (what a commit
 * sends) and the mock's own editPageText.
 *
 *   node --test tests/heading.test.ts
 *
 * The mock used to hold a heading as one word. lineModel drops the whitespace
 * characters a page sends and puts one space back between two words, so a heading
 * held as a single word lost every space in it: the box read
 * "Emergencysurgery·clinicalhandout" and a commit wrote that back over the page.
 */

import assert from 'node:assert/strict';
import test from 'node:test';

import { createMockApi } from '../src/mock.ts';
import { lineModel, splitLineEdit } from '../src/textstyle.ts';

const HEADING = 'Emergency surgery · clinical handout';
const PAGE = 0;

async function headingLine() {
  const api = createMockApi();
  const words = (await api.pageWords(PAGE)).words;
  const chars = await api.pageChars(PAGE);
  const anchor = words.findIndex((word) => word.text === 'Emergency');
  assert.notEqual(anchor, -1, 'the heading is not split into words');
  const model = lineModel(chars, words, anchor);
  assert.ok(model, 'the heading has no line model');
  return { api, words, chars, anchor, model };
}

test('the heading reaches the editor with its spaces', async () => {
  const { words, anchor, model } = await headingLine();
  assert.equal(model.text, HEADING);
  /* One entry per word, not one for the whole line: the line is words on the page
     and words in the box. */
  const line = words[anchor].line_index;
  const onLine = words.filter((word) => word.line_index === line);
  assert.deepEqual(
    onLine.map((word) => word.text),
    ['Emergency', 'surgery', '·', 'clinical', 'handout'],
  );
});

test('committing the heading untouched writes nothing', async () => {
  const { model } = await headingLine();
  const plan = splitLineEdit(model.runs, model.text, 'cannot empty');
  assert.deepEqual(plan.calls, [], 'an untouched heading must not be rewritten');
  assert.equal(plan.refusal, null);
});

test('typing one character writes the heading back with its spaces', async () => {
  const { model } = await headingLine();
  const typed = `${model.text}!`;
  const plan = splitLineEdit(model.runs, typed, 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.equal(plan.calls.length, 1, 'only the run that changed is written');
  assert.equal(plan.calls[0].text, 'handout!');
  assert.equal(plan.calls[0].oldText, 'handout');
  /* The corruption this test exists for: the line the commit is diffed against has
     to be the heading with its spaces, not one stripped word. */
  const lineText = model.runs.map((run) => run.text).join('');
  assert.equal(lineText, HEADING);
  assert.ok(lineText.includes('Emergency surgery'), `the line lost its spaces: ${lineText}`);
  assert.ok(!lineText.includes('Emergencysurgery'), `the line is stripped: ${lineText}`);
});

test('the write lands on the heading line, not on a word above it', async () => {
  const { api, words, model } = await headingLine();
  const typed = `${model.text}!`;
  const plan = splitLineEdit(model.runs, typed, 'cannot empty');
  for (const call of plan.calls) {
    await api.editPageText(PAGE, call.start, call.end, call.text, {});
  }
  const after = (await api.pageWords(PAGE)).words;
  const anchor = after.findIndex((word) => word.text === 'Emergency');
  assert.notEqual(anchor, -1);
  const chars = await api.pageChars(PAGE);
  const reopened = lineModel(chars, after, anchor);
  assert.ok(reopened);
  assert.equal(reopened.text, typed, 'the heading did not read back as it was typed');
  /* Nothing above it moved: the subtitle keeps its own text. */
  const subtitle = after.filter((word) => word.line_index === words[anchor].line_index - 1);
  assert.ok(subtitle.length > 0);
  assert.ok(
    subtitle.every((word) => !word.text.includes('!')),
    'the write landed on another line',
  );
});

test('deleting a word clears that word, not the one above it in the same column', async () => {
  const { api, words, chars } = await headingLine();
  const inside = (
    char: { bbox: [number, number, number, number] },
    word: { bbox: { x0: number; y0: number; x1: number; y1: number } },
  ) => {
    const cx = (char.bbox[0] + char.bbox[2]) / 2;
    const cy = (char.bbox[1] + char.bbox[3]) / 2;
    return cx >= word.bbox.x0 - 0.5 && cx <= word.bbox.x1 + 0.5 && cy >= word.bbox.y0 - 0.5 && cy <= word.bbox.y1 + 0.5;
  };
  const firstOnLine = new Map<number, (typeof words)[number]>();
  for (const word of words) if (!firstOnLine.has(word.line_index)) firstOnLine.set(word.line_index, word);
  const lines = [...firstOnLine.values()].sort((a, b) => a.line_index - b.line_index);
  const target = lines.find((word, at) =>
    lines.slice(0, at).some((other) => Math.abs(other.bbox.x0 - word.bbox.x0) < 1),
  );
  assert.ok(target, 'no two lines start in the same column');
  const above = lines.find(
    (other) => other.line_index < target.line_index && Math.abs(other.bbox.x0 - target.bbox.x0) < 1,
  );
  assert.ok(above, 'the target word has nothing above it');
  const own = chars.filter((char) => char.text !== '\r\n' && inside(char, target));
  assert.equal(own.map((char) => char.text).join(''), target.text);
  await api.deletePageText(PAGE, [{ start: own[0].index, end: own[own.length - 1].index + 1 }], false);
  const after = await api.pageChars(PAGE);
  /* A deck's heading and its header share a column on every slide. A delete that
     resolved its range by column alone cleared the line above instead of the word
     it was ranged at, which is what the browser build did until this test existed. */
  assert.equal(
    after.filter((char) => char.text !== '\r\n' && inside(char, above)).map((char) => char.text).join(''),
    above.text,
    'the word above was cleared instead',
  );
  assert.equal(
    after.filter((char) => char.text !== '\r\n' && inside(char, target)).length,
    0,
    'the word it was ranged at is still on the page',
  );
});
