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
