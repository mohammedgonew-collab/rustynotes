import assert from 'node:assert/strict';
import test from 'node:test';

import { refusalText } from '../src/refusals.ts';
import { TRANSLATIONS } from '../src/i18n/translations.ts';

const strings = TRANSLATIONS;

test('a refusal is one plain sentence, never the engine text', () => {
  const raw =
    'edit error: edit refused: [no_room] range 1: the new text would run 3.3pt past the edge of the page: it needs 98.3pt and there is 95.1pt left on the sheet';
  const text = refusalText(raw, strings.en);
  assert.equal(text, strings.en.refusalNoRoom);
  assert.ok(!text.includes('pt'), 'the sentence carries engine numbers');
  assert.ok(!text.includes('['), 'the sentence carries a code');
  assert.ok(!/range \d/.test(text), 'the sentence carries a range number');
});

test('every refusal kind has its own sentence, and they are not all the same', () => {
  const codes = ['no_room', 'empty_text', 'unsupported_layout', 'multi_run', 'alignment', 'unnamed_glyph'];
  const seen = new Set(codes.map((code) => refusalText(`edit refused: [${code}] something`, strings.en)));
  assert.ok(seen.size >= 5, 'the kinds collapsed into one sentence');
  for (const sentence of seen) {
    assert.ok(!sentence.includes('['), 'a sentence carries a code');
  }
});

test('a refusal we do not recognise still says the file was not changed', () => {
  assert.equal(refusalText('something new', strings.en), strings.en.refusalGeneric);
  assert.equal(refusalText(null, strings.ar), strings.ar.refusalGeneric);
});

test('the Arabic sentences are Arabic', () => {
  const text = refusalText('edit refused: [no_room] x', strings.ar);
  assert.match(text, /[\u0600-\u06FF]/, 'the Arabic refusal is not in Arabic');
});
