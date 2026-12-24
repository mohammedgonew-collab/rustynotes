/* Undo and redo for the things a person does to one document.
 *
 * The history holds note, ink, text box, cover and placed picture changes: the
 * five things an annotator makes and removes while reading a handout. Page
 * operations, OCR, compression and text editing in Edit mode are not here; each
 * of those already writes a new file or has its own safety, and a Ctrl+Z over
 * them would undo something the person never saw as a step.
 *
 * Every step is a pair of calls to the engine, the same calls the interface
 * makes when the person does the thing. That is deliberate: the engine stamps
 * the file hash, hands out row ids and takes the version copy, so an undo goes
 * through exactly the path that wrote the row the first time. No step carries a
 * file hash, which is what keeps undo correct across a save: a note brought back
 * after the document was rewritten is filed under the hash in force now, not the
 * one it had when it was deleted. Row ids survive the rewrite that a save does
 * (the sidecar moves the rows to the new hash and keeps their ids), so a step
 * recorded before a save still addresses the same row after it.
 */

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
} from './bridge';

/** Which table a revived row belongs to. Ids are separate per table, so a note
 *  id and a stroke id can be the same number and mean different rows. */
export type MarkKind = 'note' | 'stroke' | 'box' | 'rect' | 'image';

/** One call the history can make, in the shape the bridge already takes. */
export type HistoryOp =
  | { op: 'note.add'; draft: NoteDraft; now: number }
  | { op: 'note.edit'; id: number; body: string; tag: string | null; now: number }
  | { op: 'note.remove'; id: number }
  | {
      op: 'stroke.add';
      page: number;
      points: Point[];
      color: Rgb;
      width: number;
      kind: StrokeKind;
      alpha: number;
      now: number;
    }
  | { op: 'stroke.remove'; id: number }
  | {
      op: 'box.add';
      page: number;
      bbox: BBox;
      text: string;
      color: Rgb;
      fontSize: number;
      now: number;
    }
  | { op: 'box.edit'; id: number; bbox: BBox; text: string; now: number }
  | { op: 'box.move'; id: number; page: number; bbox: BBox; now: number }
  | { op: 'box.remove'; id: number }
  | { op: 'rect.add'; page: number; bbox: BBox; color: Rgb; now: number }
  | { op: 'rect.remove'; id: number }
  | { op: 'image.add'; page: number; bbox: BBox; path: string; now: number }
  | { op: 'image.move'; id: number; page: number; bbox: BBox; now: number }
  | { op: 'image.remove'; id: number };

/** The part of the engine's API the history needs.
 *
 *  The bridge and the browser mock both satisfy it, so the same history runs
 *  against the real sidecar and against the mock backend. */
export interface HistoryTarget {
  insertNote(draft: NoteDraft, now: number): Promise<{ id: number }>;
  updateNote(id: number, body: string, tag: string | null, now: number): Promise<unknown>;
  deleteNote(id: number): Promise<unknown>;
  addStroke(
    page: number,
    points: Point[],
    color: Rgb,
    width: number,
    kind: StrokeKind,
    alpha: number,
    now: number,
  ): Promise<{ id: number }>;
  deleteStroke(id: number): Promise<unknown>;
  addBox(
    page: number,
    bbox: BBox,
    text: string,
    color: Rgb,
    fontSize: number,
    now: number,
  ): Promise<{ id: number }>;
  updateBox(id: number, bbox: BBox | null, text: string | null, now: number): Promise<unknown>;
  moveBox(id: number, pageIndex: number, bbox: BBox, now: number): Promise<unknown>;
  deleteBox(id: number): Promise<unknown>;
  addRect(page: number, bbox: BBox, color: Rgb, now: number): Promise<{ id: number }>;
  deleteRect(id: number): Promise<unknown>;
  addImage(page: number, bbox: BBox, path: string, now: number): Promise<{ id: number }>;
  moveImage(id: number, pageIndex: number, bbox: BBox, now: number): Promise<unknown>;
  deleteImage(id: number): Promise<unknown>;
}

/** One step: how to take the change back, and how to put it there again.
 *
 *  `revive` is set when the step brings a deleted row back. The engine hands
 *  that row a new id, and every step still pointing at the old one is re-pointed
 *  at the new one before the step moves to the other stack. */
export type HistoryEntry = {
  /** Pages whose marks changed, so the stage can re-read exactly those. */
  pages: number[];
  undo: HistoryOp;
  redo: HistoryOp;
  revive?: { kind: MarkKind; from: number };
};

/** What one undo or redo did. */
export type HistoryStep = {
  pages: number[];
  /** Set when the step created a row: the id it was given, and for a picture
   *  the file it was placed from. */
  revived: { kind: MarkKind; id: number; source?: string } | null;
};

/** Steps kept per open document.
 *
 *  The sidecar is the durable record and versions cover a whole-file restore, so
 *  the history is the safety net for a session of work: a hundred steps covers a
 *  long pass of annotating, and the cost is small because a step holds values,
 *  not bytes - a stroke's points are the largest thing in it, a few kilobytes,
 *  and a placed picture is remembered by the file it came from rather than by
 *  its contents. */
export const HISTORY_DEPTH = 100;

/** Runs one op against the engine. Returns the new row id when the op created
 *  one, and null when it did not. */
export async function runOp(target: HistoryTarget, op: HistoryOp): Promise<number | null> {
  switch (op.op) {
    case 'note.add':
      return (await target.insertNote(op.draft, op.now)).id;
    case 'note.edit':
      await target.updateNote(op.id, op.body, op.tag, op.now);
      return null;
    case 'note.remove':
      await target.deleteNote(op.id);
      return null;
    case 'stroke.add':
      return (
        await target.addStroke(
          op.page,
          op.points,
          op.color,
          op.width,
          op.kind,
          op.alpha,
          op.now,
        )
      ).id;
    case 'stroke.remove':
      await target.deleteStroke(op.id);
      return null;
    case 'box.add':
      return (
        await target.addBox(op.page, op.bbox, op.text, op.color, op.fontSize, op.now)
      ).id;
    case 'box.edit':
      await target.updateBox(op.id, op.bbox, op.text, op.now);
      return null;
    case 'box.move':
      await target.moveBox(op.id, op.page, op.bbox, op.now);
      return null;
    case 'box.remove':
      await target.deleteBox(op.id);
      return null;
    case 'rect.add':
      return (await target.addRect(op.page, op.bbox, op.color, op.now)).id;
    case 'rect.remove':
      await target.deleteRect(op.id);
      return null;
    case 'image.add':
      /* A picture is put back from the file it was placed from: the history
         keeps no bytes, so a session that never saw that file cannot place it
         again, and says so instead of failing on an empty path. */
      if (op.path === '') {
        throw new Error(
          'That picture cannot be put back: the app no longer has the file it was placed from.',
        );
      }
      return (await target.addImage(op.page, op.bbox, op.path, op.now)).id;
    case 'image.move':
      await target.moveImage(op.id, op.page, op.bbox, op.now);
      return null;
    case 'image.remove':
      await target.deleteImage(op.id);
      return null;
  }
}

/* ------------------------------------------------------------------ steps */
/* One builder per thing a person does. Each takes the rows as they are - the
 * note the panel handed over, the mark the stage had in its page - so the
 * inverse is built from what was actually stored, never from what the interface
 * meant to store. That is what makes an undone delete come back whole: the
 * draft is read field by field off the row that was removed. */

/** A copy of a box, so a step never aliases the row it was built from. */
function copyBox(bbox: BBox): BBox {
  return { x0: bbox.x0, y0: bbox.y0, x1: bbox.x1, y1: bbox.y1 };
}

/** A copy of a stroke's points, for the same reason. */
function copyPoints(points: Point[]): Point[] {
  return points.map((point) => ({ x: point.x, y: point.y }));
}

/** The note a delete removed, as the insert call wants it. */
export function noteDraftOf(note: Note): NoteDraft {
  return {
    page_index: note.anchor.page_index,
    word_index: note.anchor.word_index,
    line_index: note.anchor.line_index,
    bbox: copyBox(note.anchor.bbox),
    word_text: note.anchor.word_text,
    context_before: note.anchor.context_before,
    context_after: note.anchor.context_after,
    kind: note.kind,
    tag: note.tag,
    body: note.body,
  };
}

/** A note that was just made. */
export function noteAdded(note: Note): HistoryEntry {
  return {
    pages: [note.anchor.page_index],
    undo: { op: 'note.remove', id: note.id },
    redo: { op: 'note.add', draft: noteDraftOf(note), now: note.created_at },
    revive: { kind: 'note', from: note.id },
  };
}

/** A note whose text or tag changed. */
export function noteEdited(before: Note, after: Note): HistoryEntry {
  return {
    pages: [after.anchor.page_index],
    undo: { op: 'note.edit', id: after.id, body: before.body, tag: before.tag, now: before.updated_at },
    redo: { op: 'note.edit', id: after.id, body: after.body, tag: after.tag, now: after.updated_at },
  };
}

/** A note that was deleted. */
export function noteRemoved(note: Note): HistoryEntry {
  return {
    pages: [note.anchor.page_index],
    undo: { op: 'note.add', draft: noteDraftOf(note), now: note.created_at },
    redo: { op: 'note.remove', id: note.id },
    revive: { kind: 'note', from: note.id },
  };
}

/** A stroke that was drawn. */
export function strokeAdded(stroke: Stroke): HistoryEntry {
  return {
    pages: [stroke.page_index],
    undo: { op: 'stroke.remove', id: stroke.id },
    redo: {
      op: 'stroke.add',
      page: stroke.page_index,
      points: copyPoints(stroke.points),
      color: stroke.color,
      width: stroke.width,
      kind: stroke.kind,
      alpha: stroke.alpha,
      now: stroke.created_at,
    },
    revive: { kind: 'stroke', from: stroke.id },
  };
}

/** A stroke that was erased. */
export function strokeRemoved(stroke: Stroke): HistoryEntry {
  return {
    pages: [stroke.page_index],
    undo: {
      op: 'stroke.add',
      page: stroke.page_index,
      points: copyPoints(stroke.points),
      color: stroke.color,
      width: stroke.width,
      kind: stroke.kind,
      alpha: stroke.alpha,
      now: stroke.created_at,
    },
    redo: { op: 'stroke.remove', id: stroke.id },
    revive: { kind: 'stroke', from: stroke.id },
  };
}

/** A text box that was placed. */
export function boxAdded(box: TextBox): HistoryEntry {
  return {
    pages: [box.page_index],
    undo: { op: 'box.remove', id: box.id },
    redo: {
      op: 'box.add',
      page: box.page_index,
      bbox: copyBox(box.bbox),
      text: box.text,
      color: box.color,
      fontSize: box.font_size,
      now: box.created_at,
    },
    revive: { kind: 'box', from: box.id },
  };
}

/** A text box that was retyped, or moved to another place or another page.
 *
 *  A box that stayed on its page is put back with the update call; one that
 *  crossed pages needs the move call, which is what put it there. */
export function boxChanged(before: TextBox, after: TextBox): HistoryEntry {
  const moved = before.page_index !== after.page_index;
  const pages = moved ? [before.page_index, after.page_index] : [after.page_index];
  return {
    pages,
    undo: moved
      ? { op: 'box.move', id: after.id, page: before.page_index, bbox: copyBox(before.bbox), now: before.updated_at }
      : { op: 'box.edit', id: after.id, bbox: copyBox(before.bbox), text: before.text, now: before.updated_at },
    redo: moved
      ? { op: 'box.move', id: after.id, page: after.page_index, bbox: copyBox(after.bbox), now: after.updated_at }
      : { op: 'box.edit', id: after.id, bbox: copyBox(after.bbox), text: after.text, now: after.updated_at },
  };
}

/** A text box that was deleted. */
export function boxRemoved(box: TextBox): HistoryEntry {
  return {
    pages: [box.page_index],
    undo: {
      op: 'box.add',
      page: box.page_index,
      bbox: copyBox(box.bbox),
      text: box.text,
      color: box.color,
      fontSize: box.font_size,
      now: box.created_at,
    },
    redo: { op: 'box.remove', id: box.id },
    revive: { kind: 'box', from: box.id },
  };
}

/** A cover that was placed. */
export function rectAdded(rect: RectMark): HistoryEntry {
  return {
    pages: [rect.page_index],
    undo: { op: 'rect.remove', id: rect.id },
    redo: {
      op: 'rect.add',
      page: rect.page_index,
      bbox: copyBox(rect.bbox),
      color: rect.color,
      now: rect.created_at,
    },
    revive: { kind: 'rect', from: rect.id },
  };
}

/** A cover that was deleted. */
export function rectRemoved(rect: RectMark): HistoryEntry {
  return {
    pages: [rect.page_index],
    undo: {
      op: 'rect.add',
      page: rect.page_index,
      bbox: copyBox(rect.bbox),
      color: rect.color,
      now: rect.created_at,
    },
    redo: { op: 'rect.remove', id: rect.id },
    revive: { kind: 'rect', from: rect.id },
  };
}

/** A picture that was placed. `path` is the file it was read from, which is how
 *  a picture is put back: the engine takes a picture by path, not by bytes. */
export function imageAdded(image: ImageMark, path: string): HistoryEntry {
  return {
    pages: [image.page_index],
    undo: { op: 'image.remove', id: image.id },
    redo: { op: 'image.add', page: image.page_index, bbox: copyBox(image.bbox), path, now: image.created_at },
    revive: { kind: 'image', from: image.id },
  };
}

/** A picture that was moved. */
export function imageMoved(before: ImageMark, after: ImageMark): HistoryEntry {
  const pages = before.page_index === after.page_index
    ? [after.page_index]
    : [before.page_index, after.page_index];
  return {
    pages,
    undo: {
      op: 'image.move',
      id: after.id,
      page: before.page_index,
      bbox: copyBox(before.bbox),
      now: before.updated_at,
    },
    redo: {
      op: 'image.move',
      id: after.id,
      page: after.page_index,
      bbox: copyBox(after.bbox),
      now: after.updated_at,
    },
  };
}

/** A picture that was deleted, with the file it has to be read from again. */
export function imageRemoved(image: ImageMark, path: string): HistoryEntry {
  return {
    pages: [image.page_index],
    undo: { op: 'image.add', page: image.page_index, bbox: copyBox(image.bbox), path, now: image.created_at },
    redo: { op: 'image.remove', id: image.id },
    revive: { kind: 'image', from: image.id },
  };
}

/* ------------------------------------------------------------------ stack */

/** Re-points one op at a row that came back under a new id. */
function repoint(op: HistoryOp, kind: MarkKind, from: number, to: number): HistoryOp {
  switch (kind) {
    case 'note':
      if (op.op === 'note.edit' && op.id === from) return { ...op, id: to };
      if (op.op === 'note.remove' && op.id === from) return { ...op, id: to };
      return op;
    case 'stroke':
      if (op.op === 'stroke.remove' && op.id === from) return { ...op, id: to };
      return op;
    case 'box':
      if (op.op === 'box.edit' && op.id === from) return { ...op, id: to };
      if (op.op === 'box.move' && op.id === from) return { ...op, id: to };
      if (op.op === 'box.remove' && op.id === from) return { ...op, id: to };
      return op;
    case 'rect':
      if (op.op === 'rect.remove' && op.id === from) return { ...op, id: to };
      return op;
    case 'image':
      if (op.op === 'image.move' && op.id === from) return { ...op, id: to };
      if (op.op === 'image.remove' && op.id === from) return { ...op, id: to };
      return op;
  }
}

/** The undo history of one open document.
 *
 *  One of these per file. A tab switch keeps the history of the tab it leaves,
 *  so coming back to it does not lose the steps, and two open files never share
 *  a stack. */
export class DocumentHistory {
  private readonly target: HistoryTarget;
  private readonly depth: number;
  private undoStack: HistoryEntry[] = [];
  private redoStack: HistoryEntry[] = [];

  constructor(target: HistoryTarget, depth: number = HISTORY_DEPTH) {
    this.target = target;
    this.depth = Math.max(1, Math.floor(depth));
  }

  /** Records a change that the engine has already accepted.
   *
   *  Called after the write, never before: a change that failed is not a step,
   *  and a new step is what drops the redo trail. */
  record(entry: HistoryEntry): void {
    this.undoStack.push(entry);
    if (this.undoStack.length > this.depth) {
      this.undoStack.splice(0, this.undoStack.length - this.depth);
    }
    this.redoStack = [];
  }

  canUndo(): boolean {
    return this.undoStack.length > 0;
  }

  canRedo(): boolean {
    return this.redoStack.length > 0;
  }

  /** Steps waiting to be taken back, and steps waiting to be put back. */
  counts(): { undo: number; redo: number } {
    return { undo: this.undoStack.length, redo: this.redoStack.length };
  }

  /** Forgets every step: what closing a file does. */
  clear(): void {
    this.undoStack = [];
    this.redoStack = [];
  }

  /** Takes the last change back. Returns null when there is nothing to undo.
   *
   *  A step that the engine refuses is left on the stack, so a change that is
   *  blocked for a moment can be tried again, and the failure is reported to the
   *  caller rather than swallowed. */
  async undo(): Promise<HistoryStep | null> {
    const entry = this.undoStack.pop();
    if (!entry) return null;
    let revived: number | null;
    try {
      revived = await runOp(this.target, entry.undo);
    } catch (reason) {
      this.undoStack.push(entry);
      throw reason;
    }
    const step = this.settle(entry, entry.undo, revived);
    this.redoStack.push(entry);
    return step;
  }

  /** Puts the last undone change back. Returns null when there is nothing to redo. */
  async redo(): Promise<HistoryStep | null> {
    const entry = this.redoStack.pop();
    if (!entry) return null;
    let revived: number | null;
    try {
      revived = await runOp(this.target, entry.redo);
    } catch (reason) {
      this.redoStack.push(entry);
      throw reason;
    }
    const step = this.settle(entry, entry.redo, revived);
    this.undoStack.push(entry);
    return step;
  }

  /** Re-points every step at the row a revive brought back, and reports what
   *  the caller has to refresh. */
  private settle(entry: HistoryEntry, ran: HistoryOp, revived: number | null): HistoryStep {
    if (revived !== null && entry.revive) {
      this.repoint(entry.revive.kind, entry.revive.from, revived, entry);
      return {
        pages: entry.pages,
        revived: {
          kind: entry.revive.kind,
          id: revived,
          source: ran.op === 'image.add' ? ran.path : undefined,
        },
      };
    }
    return { pages: entry.pages, revived: null };
  }

  /** Rewrites the id in every step that still names the old row, including the
   *  step that is moving to the other stack right now. */
  private repoint(kind: MarkKind, from: number, to: number, also: HistoryEntry): void {
    if (from === to) return;
    for (const entry of [...this.undoStack, ...this.redoStack, also]) {
      entry.undo = repoint(entry.undo, kind, from, to);
      entry.redo = repoint(entry.redo, kind, from, to);
      if (entry.revive && entry.revive.kind === kind && entry.revive.from === from) {
        entry.revive = { kind, from: to };
      }
    }
  }
}
