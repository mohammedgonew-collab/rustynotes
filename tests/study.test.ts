/* Unit tests for the whole-document list: what a row is, what order rows come
 * in, what the filters keep, and how much of the list is drawn at once.
 *
 *   node --test tests/study.test.ts
 */

import assert from 'node:assert/strict';
import test from 'node:test';

import {
  NO_FILTER,
  STUDY_CHUNK,
  STUDY_KINDS,
  countByKind,
  entriesFromMarks,
  entriesFromNotes,
  filterEntries,
  isExamTag,
  nextWindow,
  sortEntries,
  tagOptions,
  windowOf,
} from '../src/study.ts';
import type { StudyEntry } from '../src/study.ts';
import type { ImageMark, Note, NoteKind, RectMark, Stroke, TextBox } from '../src/bridge.ts';

function note(
  id: number,
  page: number,
  kind: NoteKind,
  body: string,
  tag: string | null,
  at = 1_766_410_800,
  word = 'Neutrophilic',
): Note {
  return {
    id,
    kind,
    tag,
    body,
    anchor: {
      file_hash: 'hash',
      page_index: page,
      word_index: 3,
      line_index: 1,
      bbox: { x0: 0, y0: 0, x1: 10, y1: 10 },
      word_text: word,
      context_before: '',
      context_after: '',
    },
    created_at: at,
    updated_at: at,
  };
}

function stroke(id: number, page: number, at: number): Stroke {
  return {
    id,
    page_index: page,
    points: [{ x: 0, y: 0 }, { x: 1, y: 1 }],
    color: [0, 0, 0],
    width: 2,
    kind: 'pen',
    alpha: 1,
    created_at: at,
    updated_at: at,
  };
}

function box(id: number, page: number, text: string, at: number): TextBox {
  return {
    id,
    page_index: page,
    bbox: { x0: 0, y0: 0, x1: 10, y1: 10 },
    text,
    color: [0, 0, 0],
    font_size: 11,
    created_at: at,
    updated_at: at,
  };
}

function rect(id: number, page: number, at: number): RectMark {
  return {
    id,
    page_index: page,
    bbox: { x0: 0, y0: 0, x1: 10, y1: 10 },
    color: [255, 255, 255],
    created_at: at,
    updated_at: at,
  };
}

function image(id: number, page: number, at: number): ImageMark {
  return { id, page_index: page, bbox: { x0: 0, y0: 0, x1: 10, y1: 10 }, created_at: at, updated_at: at };
}

test('a note becomes a row with its word, body, kind, tag and page', () => {
  const rows = entriesFromNotes([
    note(7, 2, 'question', 'why does the pain stop?', 'exam'),
    note(9, 0, 'highlight', 'the pearl', null),
  ]);
  assert.equal(rows.length, 2);
  assert.deepEqual(
    { ...rows[0], at: 0 },
    {
      id: 'note-7',
      kind: 'question',
      page: 2,
      word: 'Neutrophilic',
      body: 'why does the pain stop?',
      tag: 'exam',
      at: 0,
      ref: 7,
    },
  );
  assert.equal(rows[1].tag, null);
  assert.equal(rows[1].kind, 'highlight');
});

test('marks become rows of their own kind, on their own page', () => {
  const rows = entriesFromMarks([
    {
      page: 1,
      strokes: [stroke(4, 1, 50)],
      boxes: [box(5, 1, 'the two kinds of appendicitis', 60)],
      rects: [rect(6, 1, 70)],
      images: [image(8, 1, 80)],
    },
  ]);
  assert.deepEqual(rows.map((row) => row.id), ['ink-4', 'box-5', 'cover-6', 'picture-8']);
  assert.deepEqual(rows.map((row) => row.kind), ['ink', 'box', 'cover', 'picture']);
  assert.equal(rows[1].body, 'the two kinds of appendicitis');
  assert.equal(rows[0].body, '');
  assert.ok(rows.every((row) => row.page === 1));
  assert.ok(rows.every((row) => row.tag === null));
});

test('the list reads page by page, then in the order things were made', () => {
  const rows = sortEntries([
    { id: 'note-3', kind: 'note', page: 4, word: 'w', body: 'b', tag: null, at: 10, ref: 3 },
    { id: 'note-1', kind: 'note', page: 0, word: 'w', body: 'b', tag: null, at: 99, ref: 1 },
    { id: 'ink-2', kind: 'ink', page: 4, word: '', body: '', tag: null, at: 5, ref: 2 },
    { id: 'note-4', kind: 'note', page: 4, word: 'w', body: 'b', tag: null, at: 5, ref: 4 },
  ]);
  /* Same moment on page 4: the note comes before the ink, which is the order
     the kinds are listed in. */
  assert.deepEqual(rows.map((row) => row.id), ['note-1', 'note-4', 'ink-2', 'note-3']);
});

test('the kind filter keeps one kind and the tag filter keeps one tag', () => {
  const rows: StudyEntry[] = [
    { id: 'a', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'exam', at: 1, ref: 1 },
    { id: 'b', kind: 'highlight', page: 0, word: 'w', body: 'b', tag: 'pearl', at: 2, ref: 2 },
    { id: 'c', kind: 'ink', page: 0, word: '', body: '', tag: null, at: 3, ref: 3 },
  ];
  assert.deepEqual(filterEntries(rows, { ...NO_FILTER, kind: 'note' }).map((r) => r.id), ['a']);
  assert.deepEqual(filterEntries(rows, { ...NO_FILTER, tag: 'pearl' }).map((r) => r.id), ['b']);
  /* A mark carries no tag, so a tag filter never keeps one. */
  assert.equal(filterEntries(rows, { ...NO_FILTER, tag: 'exam' }).length, 1);
  assert.equal(filterEntries(rows, NO_FILTER).length, 3);
});

test('exam material is the exam tag in either language, and nothing else', () => {
  assert.equal(isExamTag('exam'), true);
  assert.equal(isExamTag('Exam'), true);
  assert.equal(isExamTag('exam-2026'), true);
  assert.equal(isExamTag('امتحان'), true);
  assert.equal(isExamTag('امتحان نهائي'), true);
  assert.equal(isExamTag('pearl'), false);
  assert.equal(isExamTag(''), false);
  assert.equal(isExamTag(null), false);

  const rows: StudyEntry[] = [
    { id: 'a', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'exam', at: 1, ref: 1 },
    { id: 'b', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'امتحان', at: 2, ref: 2 },
    { id: 'c', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'pearl', at: 3, ref: 3 },
    { id: 'd', kind: 'ink', page: 0, word: '', body: '', tag: null, at: 4, ref: 4 },
  ];
  const kept = filterEntries(rows, { ...NO_FILTER, examOnly: true });
  assert.deepEqual(kept.map((row) => row.id), ['a', 'b']);
});

test('the tag filter offers each tag once, in order', () => {
  const rows: StudyEntry[] = [
    { id: 'a', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'pearl', at: 1, ref: 1 },
    { id: 'b', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'exam', at: 2, ref: 2 },
    { id: 'c', kind: 'note', page: 0, word: 'w', body: 'b', tag: 'pearl', at: 3, ref: 3 },
    { id: 'd', kind: 'note', page: 0, word: 'w', body: 'b', tag: null, at: 4, ref: 4 },
  ];
  assert.deepEqual(tagOptions(rows), ['exam', 'pearl']);
});

test('the chips count every kind, including the ones that are empty', () => {
  const counts = countByKind([
    { id: 'a', kind: 'note', page: 0, word: 'w', body: 'b', tag: null, at: 1, ref: 1 },
    { id: 'b', kind: 'ink', page: 0, word: '', body: '', tag: null, at: 2, ref: 2 },
    { id: 'c', kind: 'ink', page: 0, word: '', body: '', tag: null, at: 3, ref: 3 },
  ]);
  assert.equal(counts.note, 1);
  assert.equal(counts.ink, 2);
  assert.equal(counts.cover, 0);
  assert.equal(Object.keys(counts).length, STUDY_KINDS.length);
});

test('the list draws one window at a time and stops at the end', () => {
  assert.equal(STUDY_CHUNK, 60);
  assert.equal(nextWindow(0, 500), 60);
  assert.equal(nextWindow(60, 500), 120);
  assert.equal(nextWindow(480, 500), 500);
  assert.equal(nextWindow(500, 500), 500);

  const rows: StudyEntry[] = Array.from({ length: 500 }, (_, index) => ({
    id: `n-${index}`,
    kind: 'note' as const,
    page: index,
    word: 'w',
    body: 'b',
    tag: null,
    at: index,
    ref: index,
  }));
  assert.equal(windowOf(rows, 60).length, 60);
  assert.equal(windowOf(rows, 60)[59].id, 'n-59');
  assert.equal(windowOf(rows, 5000).length, 500);
});

test('a file with sixty handouts of notes filters and sorts without trouble', () => {
  const notes: Note[] = [];
  for (let page = 0; page < 60; page += 1) {
    for (let index = 0; index < 15; index += 1) {
      const id = page * 15 + index;
      notes.push(
        note(
          id,
          page,
          index % 3 === 0 ? 'note' : index % 3 === 1 ? 'highlight' : 'question',
          `body ${id}`,
          index % 5 === 0 ? 'exam' : 'pearl',
          1_766_410_800 + id,
        ),
      );
    }
  }
  const rows = sortEntries(entriesFromNotes(notes));
  assert.equal(rows.length, 900);
  assert.equal(rows[0].page, 0);
  assert.equal(rows.at(-1).page, 59);

  const exam = filterEntries(rows, { ...NO_FILTER, examOnly: true });
  assert.equal(exam.length, 180);
  assert.ok(exam.every((row) => row.tag === 'exam'));

  const questions = filterEntries(rows, { ...NO_FILTER, kind: 'question' });
  assert.equal(questions.length, 300);
  assert.ok(questions.every((row) => row.kind === 'question'));
});
