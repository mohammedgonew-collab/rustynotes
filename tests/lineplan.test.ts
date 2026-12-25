/* What a commit to one line sends to the engine.
 *
 *   node --test tests/lineplan.test.ts
 *
 * The page has no space characters, so a line of n words is one span per word and
 * the box shows the words joined by single spaces. Every call has to carry one
 * span's own text: a call whose range covers one word and whose text carries three
 * writes words the user never touched, and a call counted forward from a write that
 * changed the line's length lands on the wrong characters.
 */

import assert from 'node:assert/strict';
import test from 'node:test';

import { splitLineEdit } from '../src/textstyle.ts';
import type { TextRun } from '../src/textstyle.ts';

/** A line as the app holds it: one span per word, no page characters for spaces. */
function line(words: string[]): TextRun[] {
  let index = 0;
  const spans = words.map((word, at) => {
    const span = {
      start: index,
      end: index + word.length,
      text: word,
      spaceAfter: at < words.length - 1,
    };
    index += word.length;
    return span;
  });
  return [
    {
      start: 0,
      end: index,
      text: words.join(''),
      style: {},
      spans,
    } as unknown as TextRun,
  ];
}

const WORDS = ['Rejoin', 'the', 'rest'];

test('two words changed in one edit send two calls, each with its own word', () => {
  const plan = splitLineEdit(line(WORDS), 'Rejo the rast', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [
      [0, 6, 'Rejo'],
      [9, 13, 'rast'],
    ],
  );
});

test('a backspace that joins two words writes the joined word and removes the second', () => {
  const plan = splitLineEdit(line(WORDS), 'Rejointhe rest', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text, call.remove ?? false]),
    [
      [0, 6, 'Rejointhe', false],
      [6, 9, '', true],
    ],
  );
});

test('an inserted word goes into the word before it, not into a later one', () => {
  const plan = splitLineEdit(line(WORDS), 'Rejoin the big rest', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [[6, 9, 'the big']],
  );
  assert.equal(plan.calls.some((call) => call.remove), false, 'nothing is removed to insert a word');
});

test('the single-word path still sends one call covering that word', () => {
  const plan = splitLineEdit(line(WORDS), 'Rejoin the rest!', 'cannot empty');
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text, call.oldText]),
    [[9, 13, 'rest!', 'rest']],
  );
});

test('an untouched line sends nothing, and an emptied line is refused', () => {
  assert.deepEqual(splitLineEdit(line(WORDS), 'Rejoin the rest', 'cannot empty').calls, []);
  const emptied = splitLineEdit(line(WORDS), '   ', 'cannot empty');
  assert.equal(emptied.calls.length, 0);
  assert.equal(emptied.refusal, 'cannot empty');
});

test('the calls, applied one at a time with the shift, land on the right characters', () => {
  /* The loop the app runs: each call goes out with its range moved by exactly what
     the calls before it added or took away. The plan is what makes that sound, so
     this test walks the page characters and checks what each call actually covered. */
  const words = ['Rejoin', 'the', 'rest'];
  const plan = splitLineEdit(line(words), 'Rejo the rast', 'cannot empty');
  assert.equal(plan.calls.length, 2, 'two changed words are two calls');

  let page = words.join('').split('');
  let shift = 0;
  const covered: string[] = [];
  for (const call of plan.calls) {
    const start = call.start + shift;
    const end = call.end + shift;
    covered.push(page.slice(start, end).join(''));
    page = [...page.slice(0, start), ...Array.from(call.text), ...page.slice(end)];
    shift += Array.from(call.text).length - (end - start);
  }
  assert.deepEqual(covered, ['Rejoin', 'rest'], 'each call covered the word it was planned for');
  /* The fixture's page holds the words with no space characters between them, so
     the new line on the page is the three words run together. */
  assert.equal(page.join(''), 'Rejotherast', 'the page holds the new line, with no word written twice');
});

test('a joining backspace and a later edit do not land on each other', () => {
  const words = ['Rejoin', 'the', 'rest'];
  const plan = splitLineEdit(line(words), 'Rejointhe rst', 'cannot empty');
  assert.equal(plan.refusal, null);
  /* The first call joins two words; everything after it moves by exactly that much. */
  const writes = plan.calls.filter((call) => !call.remove);
  const removals = plan.calls.filter((call) => call.remove);
  assert.equal(writes.length, 1, 'the joined words are one write');
  assert.equal(removals.length, 2, 'the two words it swallowed are removed');
  assert.equal(writes[0].text, 'Rejointhe rst');
  assert.ok(removals.every((call) => call.text === ''), 'a removal carries no text');
});
