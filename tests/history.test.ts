/* Unit tests for the document history, run against a fake engine that keeps
 * rows the way the sidecar does: ids handed out on insert, the file hash
 * stamped at insert time, and a save that moves every row to a new hash the way
 * a rewritten PDF does.
 *
 *   node --test tests/history.test.ts
 */

import assert from 'node:assert/strict';
import test from 'node:test';

import {
  DocumentHistory,
  boxAdded,
  boxChanged,
  boxRemoved,
  imageAdded,
  imageMoved,
  imageRemoved,
  noteAdded,
  noteDraftOf,
  noteEdited,
  noteRemoved,
  rectAdded,
  rectRemoved,
  strokeAdded,
  strokeRemoved,
} from '../src/history.ts';
import type { HistoryEntry, HistoryTarget } from '../src/history.ts';
import type {
  BBox,
  ImageMark,
  Note,
  NoteDraft,
  Point,
  RectMark,
  Rgb,
  Stroke,
  StrokeKind,
  TextBox,
} from '../src/bridge.ts';

const BOX: BBox = { x0: 10, y0: 10, x1: 110, y1: 40 };

function note(id: number, page: number, body: string): Note {
  return {
    id,
    kind: 'note',
    tag: 'exam',
    body,
    anchor: {
      file_hash: 'hash-1',
      page_index: page,
      word_index: 41,
      line_index: 5,
      bbox: { x0: 60, y0: 700, x1: 140, y1: 714 },
      word_text: 'Neutrophilic',
      context_before: 'in the',
      context_after: 'layer',
    },
    created_at: 1_766_410_800,
    updated_at: 1_766_411_260,
  };
}

function stroke(id: number, page: number): Stroke {
  return {
    id,
    page_index: page,
    points: [{ x: 10, y: 10 }, { x: 40, y: 60 }],
    color: [20, 40, 60],
    width: 2,
    kind: 'pen',
    alpha: 1,
    created_at: 1_766_410_800,
    updated_at: 1_766_410_800,
  };
}

function textBox(id: number, page: number, text: string): TextBox {
  return {
    id,
    page_index: page,
    bbox: BOX,
    text,
    color: [0, 0, 0],
    font_size: 11,
    created_at: 1_766_410_800,
    updated_at: 1_766_410_800,
  };
}

function rect(id: number, page: number): RectMark {
  return {
    id,
    page_index: page,
    bbox: BOX,
    color: [255, 255, 255],
    created_at: 1_766_410_800,
    updated_at: 1_766_410_800,
  };
}

function image(id: number, page: number): ImageMark {
  return {
    id,
    page_index: page,
    bbox: BOX,
    created_at: 1_766_410_800,
    updated_at: 1_766_410_800,
  };
}

/** A stand-in for the sidecar: same rules, no disk, and a save that changes the
 *  hash under every row the way a rewritten PDF does. */
class FakeEngine implements HistoryTarget {
  hash = 'hash-1';
  saved = 0;
  notes: Note[] = [];
  strokes: Stroke[] = [];
  boxes: TextBox[] = [];
  rects: RectMark[] = [];
  images: ImageMark[] = [];
  /** When set, the next call fails and is cleared. */
  refuse: string | null = null;
  private nextId = 100;
  private readonly idOf: () => number;

  constructor() {
    this.idOf = () => this.nextId++;
  }

  /** What a save does: new bytes, new hash, every row moved to it. */
  save(): void {
    this.saved += 1;
    this.hash = `hash-${this.saved + 1}`;
    for (const row of this.notes) row.anchor.file_hash = this.hash;
  }

  /** The notes the document would show: the ones filed under the hash in force. */
  visibleNotes(): Note[] {
    return this.notes.filter((row) => row.anchor.file_hash === this.hash);
  }

  private maybeRefuse(): void {
    if (this.refuse) {
      const reason = this.refuse;
      this.refuse = null;
      throw new Error(reason);
    }
  }

  async insertNote(draft: NoteDraft, now: number): Promise<{ id: number }> {
    this.maybeRefuse();
    const id = this.idOf();
    this.notes.push({
      id,
      kind: draft.kind,
      tag: draft.tag,
      body: draft.body,
      anchor: {
        file_hash: this.hash,
        page_index: draft.page_index,
        word_index: draft.word_index,
        line_index: draft.line_index,
        bbox: draft.bbox,
        word_text: draft.word_text,
        context_before: draft.context_before,
        context_after: draft.context_after,
      },
      created_at: now,
      updated_at: now,
    });
    return { id };
  }

  async updateNote(id: number, body: string, tag: string | null, now: number): Promise<unknown> {
    this.maybeRefuse();
    const found = this.notes.find((row) => row.id === id);
    if (!found) throw new Error(`note ${id} not found`);
    const next: Note = { ...found, body, tag, updated_at: now };
    this.notes = this.notes.map((row) => (row.id === id ? next : row));
    return next;
  }

  async deleteNote(id: number): Promise<unknown> {
    this.maybeRefuse();
    const before = this.notes.length;
    this.notes = this.notes.filter((row) => row.id !== id);
    return this.notes.length < before;
  }

  async addStroke(
    page: number,
    points: Point[],
    color: Rgb,
    width: number,
    kind: StrokeKind,
    alpha: number,
    now: number,
  ): Promise<{ id: number }> {
    this.maybeRefuse();
    const id = this.idOf();
    this.strokes.push({ id, page_index: page, points, color, width, kind, alpha, created_at: now, updated_at: now });
    return { id };
  }

  async deleteStroke(id: number): Promise<unknown> {
    this.maybeRefuse();
    const before = this.strokes.length;
    this.strokes = this.strokes.filter((row) => row.id !== id);
    return this.strokes.length < before;
  }

  async addBox(
    page: number,
    bbox: BBox,
    text: string,
    color: Rgb,
    fontSize: number,
    now: number,
  ): Promise<{ id: number }> {
    this.maybeRefuse();
    const id = this.idOf();
    this.boxes.push({ id, page_index: page, bbox, text, color, font_size: fontSize, created_at: now, updated_at: now });
    return { id };
  }

  async updateBox(id: number, bbox: BBox | null, text: string | null, now: number): Promise<unknown> {
    this.maybeRefuse();
    const found = this.boxes.find((row) => row.id === id);
    if (!found) throw new Error(`text box ${id} not found`);
    const next: TextBox = {
      ...found,
      bbox: bbox ?? found.bbox,
      text: text ?? found.text,
      updated_at: now,
    };
    this.boxes = this.boxes.map((row) => (row.id === id ? next : row));
    return next;
  }

  async moveBox(id: number, pageIndex: number, bbox: BBox, now: number): Promise<unknown> {
    this.maybeRefuse();
    const found = this.boxes.find((row) => row.id === id);
    if (!found) throw new Error(`text box ${id} not found`);
    const next: TextBox = { ...found, page_index: pageIndex, bbox, updated_at: now };
    this.boxes = this.boxes.map((row) => (row.id === id ? next : row));
    return next;
  }

  async deleteBox(id: number): Promise<unknown> {
    this.maybeRefuse();
    const before = this.boxes.length;
    this.boxes = this.boxes.filter((row) => row.id !== id);
    return this.boxes.length < before;
  }

  async addRect(page: number, bbox: BBox, color: Rgb, now: number): Promise<{ id: number }> {
    this.maybeRefuse();
    const id = this.idOf();
    this.rects.push({ id, page_index: page, bbox, color, created_at: now, updated_at: now });
    return { id };
  }

  async deleteRect(id: number): Promise<unknown> {
    this.maybeRefuse();
    const before = this.rects.length;
    this.rects = this.rects.filter((row) => row.id !== id);
    return this.rects.length < before;
  }

  async addImage(page: number, bbox: BBox, path: string, now: number): Promise<{ id: number }> {
    this.maybeRefuse();
    if (path === '') throw new Error('that picture cannot be placed again: the app no longer has the file it came from');
    const id = this.idOf();
    this.images.push({ id, page_index: page, bbox, created_at: now, updated_at: now });
    return { id };
  }

  async moveImage(id: number, pageIndex: number, bbox: BBox, now: number): Promise<unknown> {
    this.maybeRefuse();
    const found = this.images.find((row) => row.id === id);
    if (!found) throw new Error(`image ${id} not found`);
    const next: ImageMark = { ...found, page_index: pageIndex, bbox, updated_at: now };
    this.images = this.images.map((row) => (row.id === id ? next : row));
    return next;
  }

  async deleteImage(id: number): Promise<unknown> {
    this.maybeRefuse();
    const before = this.images.length;
    this.images = this.images.filter((row) => row.id !== id);
    return this.images.length < before;
  }
}

/** Records a change the way the interface does: make it, then record it. */
async function recordAdd(engine: FakeEngine, history: DocumentHistory, row: Note): Promise<Note> {
  const created = { ...row, id: (await engine.insertNote(noteDraftOf(row), row.created_at)).id };
  history.record(noteAdded(created));
  return created;
}

function entryOf(entry: HistoryEntry): string {
  return JSON.stringify(entry);
}

test('undoing a delete brings the note back with its text, kind, tag and anchor', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const original = note(1, 3, 'the definition that comes up every year');
  engine.notes.push({ ...original });

  await engine.deleteNote(1);
  history.record(noteRemoved(original));
  assert.equal(engine.notes.length, 0);

  const step = await history.undo();
  assert.ok(step);
  assert.deepEqual(step.pages, [3]);

  const back = engine.notes.at(-1);
  assert.ok(back);
  assert.equal(back.kind, 'note');
  assert.equal(back.tag, 'exam');
  assert.equal(back.body, 'the definition that comes up every year');
  assert.deepEqual(back.anchor, original.anchor);
  assert.equal(back.anchor.word_text, 'Neutrophilic');
  assert.equal(back.anchor.word_index, 41);
  assert.deepEqual(back.anchor.bbox, original.anchor.bbox);
  assert.equal(back.created_at, original.created_at);
});

test('redo deletes it again, and the next undo brings it back once more', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const original = note(1, 0, 'pearl');
  engine.notes.push({ ...original });
  await engine.deleteNote(1);
  history.record(noteRemoved(original));

  const revived = await history.undo();
  assert.ok(revived?.revived);
  const revivedId = revived.revived.id;
  assert.notEqual(revivedId, 1, 'a revived row gets the id the engine hands it');
  assert.equal(engine.notes.length, 1);

  await history.redo();
  assert.equal(engine.notes.length, 0);

  const again = await history.undo();
  assert.ok(again?.revived);
  assert.equal(engine.notes.length, 1);
  assert.equal(engine.notes[0].body, 'pearl');
  assert.equal(again.revived.id, engine.notes[0].id);
});

test('an edit made after a revive is undone on the revived row', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const original = note(1, 0, 'first wording');
  engine.notes.push({ ...original });
  await engine.deleteNote(1);
  history.record(noteRemoved(original));

  const step = await history.undo();
  const revivedId = step?.revived?.id;
  assert.ok(revivedId);

  /* The person edits the note they just brought back. */
  const before = engine.notes[0];
  await engine.updateNote(revivedId, 'second wording', 'pearl', 1_766_420_000);
  const after = engine.notes[0];
  history.record(noteEdited(before, after));

  await history.undo();
  assert.equal(engine.notes[0].body, 'first wording');
  assert.equal(engine.notes[0].tag, 'exam');
  assert.equal(engine.notes[0].id, revivedId, 'the edit was undone on the row the revive made');

  /* Recording the edit dropped the delete it came after, as a new step always
     drops the redo trail; the edit itself goes forward again on the same row. */
  assert.equal(history.canUndo(), false);
  await history.redo();
  assert.equal(engine.notes[0].body, 'second wording');
  assert.equal(engine.notes[0].id, revivedId);
});

test('a new step drops the redo trail', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const original = note(1, 0, 'pearl');
  engine.notes.push({ ...original });
  await engine.deleteNote(1);
  history.record(noteRemoved(original));
  await history.undo();
  assert.ok(history.canRedo());

  history.record(strokeAdded(stroke(9, 0)));
  assert.equal(history.canRedo(), false);
});

test('the depth keeps the newest steps and drops the oldest', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine, 3);
  for (let index = 0; index < 5; index += 1) {
    const row = await recordAdd(engine, history, note(index + 1, 0, `note ${index}`));
    assert.ok(row.id);
  }
  assert.deepEqual(history.counts(), { undo: 3, redo: 0 });
  for (let index = 0; index < 3; index += 1) await history.undo();
  assert.equal(history.canUndo(), false);
  /* Three of the five notes are gone; the two oldest steps were dropped. */
  assert.equal(engine.notes.length, 2);
  assert.deepEqual(engine.notes.map((row) => row.body), ['note 0', 'note 1']);
});

test('nothing to undo and nothing to redo report nothing', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  assert.equal(await history.undo(), null);
  assert.equal(await history.redo(), null);
  assert.equal(history.canUndo(), false);
  assert.equal(history.canRedo(), false);
});

test('two documents keep their own history', async () => {
  const engine = new FakeEngine();
  const first = new DocumentHistory(engine);
  const second = new DocumentHistory(engine);
  const row = await recordAdd(engine, first, note(1, 0, 'only in the first'));
  assert.ok(row);
  assert.equal(first.canUndo(), true);
  assert.equal(second.canUndo(), false);
  assert.equal(await second.undo(), null);
  assert.equal(engine.notes.length, 1, 'the second document undid nothing');
});

test('a stroke, a text box, a cover and a picture each come back from a delete', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);

  const drawn = stroke(4, 2);
  engine.strokes.push({ ...drawn });
  await engine.deleteStroke(4);
  history.record(strokeRemoved(drawn));
  await history.undo();
  assert.deepEqual(engine.strokes.map((row) => row.points), [drawn.points]);

  const box = textBox(7, 1, 'the two kinds of appendicitis');
  engine.boxes.push({ ...box });
  await engine.deleteBox(7);
  history.record(boxRemoved(box));
  await history.undo();
  assert.equal(engine.boxes[0].text, 'the two kinds of appendicitis');
  assert.deepEqual(engine.boxes[0].bbox, box.bbox);

  const cover = rect(3, 5);
  engine.rects.push({ ...cover });
  await engine.deleteRect(3);
  history.record(rectRemoved(cover));
  await history.undo();
  assert.deepEqual(engine.rects.map((row) => row.bbox), [cover.bbox]);

  const picture = image(8, 4);
  engine.images.push({ ...picture });
  await engine.deleteImage(8);
  history.record(imageRemoved(picture, '/downloads/diagram.png'));
  const step = await history.undo();
  assert.equal(step?.revived?.kind, 'image');
  assert.equal(step?.revived?.source, '/downloads/diagram.png');
  assert.equal(engine.images.length, 1);
  assert.deepEqual(engine.images[0].bbox, picture.bbox);
});

test('a text box that crossed pages comes back to the page it was on', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const before = textBox(2, 0, 'moved down the handout');
  engine.boxes.push({ ...before });
  await engine.moveBox(2, 1, { x0: 20, y0: 20, x1: 120, y1: 50 }, 1_766_430_000);
  const after = engine.boxes[0];
  history.record(boxChanged(before, after));

  const step = await history.undo();
  assert.deepEqual(step?.pages, [0, 1]);
  assert.equal(engine.boxes[0].page_index, 0);
  assert.deepEqual(engine.boxes[0].bbox, before.bbox);

  await history.redo();
  assert.equal(engine.boxes[0].page_index, 1);
});

test('a picture that was moved is put back where it was', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const before = image(5, 0);
  engine.images.push({ ...before });
  await engine.moveImage(5, 0, { x0: 300, y0: 300, x1: 400, y1: 400 }, 1_766_430_000);
  const after = engine.images[0];
  history.record(imageMoved(before, after));
  await history.undo();
  assert.deepEqual(engine.images[0].bbox, before.bbox);
});

test('a step the engine refuses stays on the stack and is reported', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const original = note(1, 0, 'pearl');
  engine.notes.push({ ...original });
  await engine.deleteNote(1);
  history.record(noteRemoved(original));

  engine.refuse = 'the notes file is busy';
  await assert.rejects(() => history.undo(), /busy/);
  assert.equal(history.canUndo(), true);
  assert.equal(engine.notes.length, 0);

  await history.undo();
  assert.equal(engine.notes.length, 1);
});

test('a picture whose file is gone reports it instead of vanishing', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const picture = image(3, 0);
  history.record(imageRemoved(picture, ''));
  await assert.rejects(() => history.undo(), /no longer has the file/);
  assert.equal(history.canUndo(), true);
});

test('no step carries a file hash, so a save cannot strand a restored row', async () => {
  const entries = [
    noteAdded(note(1, 0, 'a')),
    noteEdited(note(1, 0, 'a'), note(1, 0, 'b')),
    noteRemoved(note(1, 0, 'a')),
    strokeAdded(stroke(1, 0)),
    strokeRemoved(stroke(1, 0)),
    boxAdded(textBox(1, 0, 'a')),
    boxChanged(textBox(1, 0, 'a'), textBox(1, 0, 'b')),
    boxRemoved(textBox(1, 0, 'a')),
    rectAdded(rect(1, 0)),
    rectRemoved(rect(1, 0)),
    imageAdded(image(1, 0), '/downloads/a.png'),
    imageMoved(image(1, 0), image(1, 0)),
    imageRemoved(image(1, 0), '/downloads/a.png'),
  ];
  for (const entry of entries) {
    assert.equal(entryOf(entry).includes('file_hash'), false, entryOf(entry));
  }
});

test('a note deleted before a save comes back under the hash in force now', async () => {
  const engine = new FakeEngine();
  const history = new DocumentHistory(engine);
  const original = await recordAdd(engine, history, note(1, 0, 'written before the save'));
  assert.equal(engine.visibleNotes().length, 1);

  await engine.deleteNote(original.id);
  history.record(noteRemoved(original));

  /* The document is saved: a page edit rewrote the file and the sidecar moved
     every row to the new hash. */
  engine.save();
  assert.notEqual(engine.hash, 'hash-1');
  assert.equal(engine.visibleNotes().length, 0);

  await history.undo();
  const visible = engine.visibleNotes();
  assert.equal(visible.length, 1, 'the note is filed under the hash in force, not the old one');
  assert.equal(visible[0].anchor.file_hash, engine.hash);
  assert.equal(visible[0].body, 'written before the save');
});
