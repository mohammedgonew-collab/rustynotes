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

import { lineModel, placeCalls, planSteps, splitLineEdit } from '../src/textstyle.ts';
import type { TextRun } from '../src/textstyle.ts';

/** A line as the app holds it: one span per word, no page characters for spaces. */
function line(words: string[], style: Record<string, unknown> = {}): TextRun[] {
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
      style,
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
  /* Three words become two. The first new word takes the first range - the one the
     backspace grew - and the last new word takes the last range, so it keeps the
     style of the word it replaces and the word in between is the one removed. The
     space between them is the page's own gap, not a character written into a span. */
  const writes = plan.calls.filter((call) => !call.remove);
  const removals = plan.calls.filter((call) => call.remove);
  assert.deepEqual(
    writes.map((call) => [call.start, call.end, call.text]),
    [
      [0, 6, 'Rejointhe'],
      [9, 13, 'rst'],
    ],
  );
  assert.equal(removals.length, 1, 'the word the backspace swallowed is the one removed');
  assert.equal(removals[0].start, 6);
  assert.ok(removals.every((call) => call.text === ''), 'a removal carries no text');
  assert.ok(
    plan.calls.every((call) => !call.text.includes(' ')),
    'no call writes a space character into a span',
  );
});

/* ------------------------------------------------- what the second review found */

/** A line whose spans are exactly what the page draws: one span may hold two words. */
function lineOfSpans(texts: string[]): TextRun[] {
  let index = 0;
  const spans = texts.map((text, at) => {
    const span = { start: index, end: index + text.length, text, spaceAfter: at < texts.length - 1 };
    index += text.length;
    return span;
  });
  return [{ start: 0, end: index, text: texts.join(''), style: {}, spans } as unknown as TextRun];
}

const plainStyle = { font: 'Plain', fontSize: 10, color: '#000000' };
const boldStyle = { font: 'Bold', fontSize: 10, color: '#000000' };

test('inserting a word at the front leaves the words after it alone', () => {
  /* Word by word by position, every word here differs from the one above it, so all
     three would be rewritten and the formatting of "aa" and "bb" would move onto
     words nobody touched. The words that are still the same words are matched, so
     the edit is one insertion and one removal. */
  const plan = splitLineEdit(line(['aa', 'bb', 'cc']), 'x aa bb', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text, call.remove ?? false]),
    [
      [0, 2, 'x aa', false],
      [4, 6, '', true],
    ],
  );
  assert.ok(
    !plan.calls.some((call) => call.start === 2),
    'the word "bb" was rewritten although it did not change',
  );
});

test('a span that carries two words is edited at the word inside it', () => {
  /* The page may draw "foo bar" in one operator. A change to "bar" is a range
     inside that span, not a rewrite of the span around it. */
  const plan = splitLineEdit(lineOfSpans(['foo bar', 'baz']), 'foo qux baz', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [[4, 7, 'qux']],
  );
  const other = splitLineEdit(lineOfSpans(['foo bar', 'baz']), 'foo bar qux', 'cannot empty');
  assert.deepEqual(
    other.calls.map((call) => [call.start, call.end, call.text]),
    [[7, 10, 'qux']],
  );
});

test('two spaces in a row are refused rather than collapsed', () => {
  const plan = splitLineEdit(line(['aa', 'bb']), 'aa  bb', 'cannot empty');
  assert.ok(plan.refusal, 'a second space has nowhere to go on the page');
  assert.deepEqual(plan.calls, []);
});

test('a non-breaking space stays inside its word', () => {
  const plan = splitLineEdit(lineOfSpans(['aa\u00a0bb', 'cc']), 'aa\u00a0bb dd', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [[5, 7, 'dd']],
  );
});

test('a word that repeats in one style is removed at its own place', () => {
  const plan = splitLineEdit(line(['the', 'the', 'rest'], plainStyle), 'the rest', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.remove ?? false]),
    [[3, 6, true]],
  );
});

test('a word that repeats in two styles is refused, not guessed', () => {
  /* "the the rest" with the two "the"s in different faces: removing either one
     leaves the same words but a different page, and nothing in the line says which
     was meant. */
  const styled: TextRun[] = [
    { start: 0, end: 4, text: 'the ', style: plainStyle, spans: [{ start: 0, end: 3, text: 'the', spaceAfter: true }] },
    { start: 3, end: 7, text: 'the ', style: boldStyle, spans: [{ start: 3, end: 6, text: 'the', spaceAfter: true }] },
    { start: 6, end: 10, text: 'rest', style: plainStyle, spans: [{ start: 6, end: 10, text: 'rest' }] },
  ];
  const plan = splitLineEdit(styled, 'the rest', 'cannot empty');
  assert.ok(plan.refusal, 'the edit could fall on either "the"');
  assert.deepEqual(plan.calls, []);
});

test('an inserted word takes the formatting of the word before it', () => {
  const styled: TextRun[] = [
    { start: 0, end: 3, text: 'ab ', style: plainStyle, spans: [{ start: 0, end: 2, text: 'ab', spaceAfter: true }] },
    { start: 2, end: 4, text: 'cd', style: boldStyle, spans: [{ start: 2, end: 4, text: 'cd' }] },
  ];
  const plan = splitLineEdit(styled, 'ab x cd', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [[0, 2, 'ab x']],
  );
  assert.ok(
    !plan.calls.some((call) => call.start === 2),
    'the bold word was rewritten, so the insertion did not stay in the plain one',
  );
});

test('the shift counts characters, not UTF-16 units', () => {
  /* The page counts characters. An emoji is one character to the page and two units
     to JavaScript, so counting units would put the call after it one place off. */
  const placed = placeCalls([
    { start: 0, end: 2, text: '\u{1f600}', oldText: 'ab' },
    { start: 4, end: 6, text: 'cd', oldText: 'cd' },
  ]);
  assert.deepEqual(
    placed.map((call) => [call.start, call.end]),
    [
      [0, 2],
      [3, 5],
    ],
  );
});

test('an arabic word and a removal move the calls after them by their own lengths', () => {
  const placed = placeCalls([
    { start: 0, end: 4, text: '\u0645\u0631\u062d\u0628\u0627', oldText: 'word' },
    { start: 10, end: 12, text: '', oldText: 'zz', remove: true },
    { start: 20, end: 22, text: 'ok', oldText: 'zz' },
  ]);
  assert.deepEqual(
    placed.map((call) => [call.start, call.end]),
    [
      [0, 4],
      [11, 13],
      [19, 21],
    ],
  );
});

/** A line whose words do not all share one style: one run per word. */
function styled(words: Array<[string, Record<string, unknown>]>): TextRun[] {
  let index = 0;
  return words.map(([text, style], at) => {
    const span = { start: index, end: index + text.length, text, spaceAfter: at < words.length - 1 };
    index += text.length;
    return {
      start: span.start,
      end: span.end,
      text,
      style,
      spans: [span],
    } as unknown as TextRun;
  });
}

test('two words inserted at the front of a line keep the order they were typed in', () => {
  const plan = splitLineEdit(line(['a', 'b']), 'cc dd a b', 'cannot empty');
  assert.equal(plan.refusal, null);
  const written = plan.calls.map((call) => call.text).join(' ');
  assert.equal(written, 'cc dd a', 'the two inserted words came out in the wrong order');
});

test('editing two adjacent words writes each into its own span', () => {
  const bold = { bold: true };
  const plain = {};
  const plan = splitLineEdit(
    styled([
      ['Rejoin', bold],
      ['the', plain],
      ['rest', plain],
    ]),
    'Rejo an rest',
    'cannot empty',
  );
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text, call.remove ?? false]),
    [
      [0, 6, 'Rejo', false],
      [6, 9, 'an', false],
    ],
    'the second word was merged into the first span and lost its own formatting',
  );
});

test('a word drawn in two styles survives an edit, through the line model', () => {
  /* Built the way the app builds it: characters and words in, runs out. A fixture
     that writes spaceAfter by hand is what let the first version of this fix pass
     while the product stayed broken. */
  const bold = { font: 'LiberationSerif-Bold', font_size: 11, color: '#000000' };
  const plain = { font: 'LiberationSerif', font_size: 11, color: '#000000' };
  /* The page holds no space characters: the words are drawn with a gap between them,
     so the characters run together and the spaces come from lineModel. */
  const text = 'Rejointherest';
  const chars = Array.from(text).map((ch, i) => ({
    index: i,
    text: ch,
    bbox: [i * 6, 0, i * 6 + 6, 11] as [number, number, number, number],
    ...(i < 2 ? bold : plain),
  }));
  const words = [
    { text: 'Rejoin', line_index: 0, bbox: { x0: 0, y0: 0, x1: 36, y1: 11 } },
    { text: 'the', line_index: 0, bbox: { x0: 36, y0: 0, x1: 54, y1: 11 } },
    { text: 'rest', line_index: 0, bbox: { x0: 54, y0: 0, x1: 78, y1: 11 } },
  ];
  const model = lineModel(chars as never, words, 0);
  assert.ok(model, 'the line model is built');
  const plan = splitLineEdit(model.runs, 'Rejoin the rast', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [[9, 13, 'rast']],
    'the word drawn in two styles was rewritten instead of being left alone',
  );
});

test('a two-word stretch replaced by three words keeps the spans it has', () => {
  const bold = { bold: true };
  const plain = {};
  const plan = splitLineEdit(
    styled([
      ['aa', bold],
      ['bb', plain],
      ['cc', plain],
    ]),
    'xx yy zz cc',
    'cannot empty',
  );
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [
      [0, 2, 'xx'],
      [2, 4, 'yy zz'],
    ],
    'the first new word lost its own span',
  );
});

test('a word drawn in two styles is left alone when another word is edited', () => {
  const bold = { bold: true };
  const plain = {};
  /* "Re" is bold and "join" is plain, with no space between them: one word on the
     page, two spans in the file. */
  const runs = [
    { start: 0, end: 2, text: 'Re', style: bold, spans: [{ start: 0, end: 2, text: 'Re', spaceAfter: false }] },
    { start: 2, end: 6, text: 'join', style: plain, spans: [{ start: 2, end: 6, text: 'join', spaceAfter: true }] },
    { start: 6, end: 9, text: 'the', style: plain, spans: [{ start: 6, end: 9, text: 'the', spaceAfter: true }] },
    { start: 9, end: 13, text: 'rest', style: plain, spans: [{ start: 9, end: 13, text: 'rest', spaceAfter: false }] },
  ] as unknown as TextRun[];
  const plan = splitLineEdit(runs, 'Rejoin the rast', 'cannot empty');
  assert.equal(plan.refusal, null);
  assert.deepEqual(
    plan.calls.map((call) => [call.start, call.end, call.text]),
    [[9, 13, 'rast']],
    'the word drawn in two styles was rewritten instead of being left alone',
  );
});


test('a box save that deletes a word and writes another is one plan', () => {
  /* One plan, sent once: the app calls applyPlan with this array, so the delete and the
     write reach the engine as one operation and the file is replaced once. Two calls
     were two writes with a window between them. */
  const plan = splitLineEdit(line(['Rejoin', 'the', 'rest']), 'Rejo rest', 'cannot empty');
  assert.equal(plan.refusal, null);
  const steps = planSteps(placeCalls(plan.calls));
  assert.deepEqual(
    steps,
    [
      { kind: 'edit', ranges: [{ start: 0, end: 6, new_text: 'Rejo' }] },
      { kind: 'delete', ranges: [{ start: 4, end: 7 }] },
    ],
    'the box save did not become one plan with the delete and the write in it',
  );
});
