/* The whole document as one list.
 *
 * A note only ever showed on its own page, so finding what you wrote meant
 * walking the handout. This turns every note, highlight and question, and every
 * mark you made - ink, a text box, a cover, a placed picture - into one row with
 * a page, so the list can be read, filtered and jumped from.
 *
 * The logic lives here, away from the sheet, so it can be tested without a
 * browser: what a row is, what order rows come in, what a filter keeps, and how
 * much of the list is drawn at once.
 */

import type { ImageMark, Note, NoteKind, RectMark, Stroke, TextBox } from './bridge';

/** What a row is. The three note kinds are the engine's own; the rest are the
 *  marks a person places on a page. */
export type StudyKind = NoteKind | 'ink' | 'box' | 'cover' | 'picture';

/** Every kind in the order the list groups them. */
export const STUDY_KINDS: StudyKind[] = [
  'note',
  'highlight',
  'question',
  'ink',
  'box',
  'cover',
  'picture',
];

/** One line of the list. */
export interface StudyEntry {
  /** Stable across reloads: the engine's id with its kind in front. */
  id: string;
  kind: StudyKind;
  /** Zero-based page index, the engine's own. */
  page: number;
  /** The word a note is attached to; empty for a mark. */
  word: string;
  /** The note's text, or a text box's. Empty for ink, covers and pictures. */
  body: string;
  /** The note's tag, already normalized by the engine. */
  tag: string | null;
  /** Unix seconds, for ordering inside one page. */
  at: number;
  /** The engine's row id, for jumping to it. */
  ref: number;
}

/** What the list is showing. `kind` and `tag` are the two filters; the exam
 *  switch is the third, and it is the one the reviews asked for by name. */
export interface StudyFilter {
  kind: StudyKind | 'all';
  tag: string | null;
  examOnly: boolean;
}

export const NO_FILTER: StudyFilter = { kind: 'all', tag: null, examOnly: false };

/** Tags that mean "this is exam material".
 *
 *  The app's own tag field suggests `exam`, and a note written in Arabic is
 *  tagged `امتحان` for the same thing. A tag that starts with either counts, so
 *  `exam-2026` and `امتحان نهائي` land here too. Matching is on the normalized
 *  form the engine stores, which is trimmed and lowercased. */
const EXAM_TAGS = ['exam', 'امتحان'];

/** True when a tag marks its note as exam material. */
export function isExamTag(tag: string | null): boolean {
  if (!tag) return false;
  const normalized = tag.trim().toLowerCase();
  if (normalized.length === 0) return false;
  return EXAM_TAGS.some((exam) => normalized.startsWith(exam));
}

/** Rows for the notes, highlights and questions of a document. */
export function entriesFromNotes(notes: Note[]): StudyEntry[] {
  return notes.map((note) => ({
    id: `note-${note.id}`,
    kind: note.kind,
    page: note.anchor.page_index,
    word: note.anchor.word_text,
    body: note.body,
    tag: note.tag,
    at: note.created_at,
    ref: note.id,
  }));
}

/** What one page's marks are, as the page itself reports them. */
export interface PageMarks {
  page: number;
  strokes: Stroke[];
  boxes: TextBox[];
  rects: RectMark[];
  images: ImageMark[];
}

/** Rows for the marks a person placed: ink, text boxes, covers and pictures. */
export function entriesFromMarks(pages: PageMarks[]): StudyEntry[] {
  const rows: StudyEntry[] = [];
  for (const marks of pages) {
    for (const stroke of marks.strokes) {
      rows.push({
        id: `ink-${stroke.id}`,
        kind: 'ink',
        page: marks.page,
        word: '',
        body: '',
        tag: null,
        at: stroke.created_at,
        ref: stroke.id,
      });
    }
    for (const box of marks.boxes) {
      rows.push({
        id: `box-${box.id}`,
        kind: 'box',
        page: marks.page,
        word: '',
        body: box.text,
        tag: null,
        at: box.created_at,
        ref: box.id,
      });
    }
    for (const rect of marks.rects) {
      rows.push({
        id: `cover-${rect.id}`,
        kind: 'cover',
        page: marks.page,
        word: '',
        body: '',
        tag: null,
        at: rect.created_at,
        ref: rect.id,
      });
    }
    for (const image of marks.images) {
      rows.push({
        id: `picture-${image.id}`,
        kind: 'picture',
        page: marks.page,
        word: '',
        body: '',
        tag: null,
        at: image.created_at,
        ref: image.id,
      });
    }
  }
  return rows;
}

/** The list in reading order: page first, because that is how a handout is
 *  read, then the order things were made on that page. */
export function sortEntries(entries: StudyEntry[]): StudyEntry[] {
  return [...entries].sort((a, b) => {
    if (a.page !== b.page) return a.page - b.page;
    if (a.at !== b.at) return a.at - b.at;
    const order = STUDY_KINDS.indexOf(a.kind) - STUDY_KINDS.indexOf(b.kind);
    if (order !== 0) return order;
    return a.ref - b.ref;
  });
}

/** The rows a filter keeps. A tag filter keeps notes only: a mark carries no tag,
 *  so it cannot match one, and pretending it did would be a lie in the list. */
export function filterEntries(entries: StudyEntry[], filter: StudyFilter): StudyEntry[] {
  return entries.filter((entry) => {
    if (filter.kind !== 'all' && entry.kind !== filter.kind) return false;
    if (filter.tag !== null && entry.tag !== filter.tag) return false;
    if (filter.examOnly && !isExamTag(entry.tag)) return false;
    return true;
  });
}

/** Every tag the document uses, sorted, for the tag filter. */
export function tagOptions(entries: StudyEntry[]): string[] {
  const seen = new Set<string>();
  for (const entry of entries) {
    if (entry.tag) seen.add(entry.tag);
  }
  return [...seen].sort((a, b) => a.localeCompare(b));
}

/** How many rows of each kind the list holds, for the filter chips. */
export function countByKind(entries: StudyEntry[]): Record<StudyKind, number> {
  const counts = {
    note: 0,
    highlight: 0,
    question: 0,
    ink: 0,
    box: 0,
    cover: 0,
    picture: 0,
  } as Record<StudyKind, number>;
  for (const entry of entries) counts[entry.kind] += 1;
  return counts;
}

/** How many rows are drawn at a time.
 *
 *  A handout with sixty handouts' worth of notes in it is thousands of rows, and
 *  every row here is a button with a tag, a word and a paragraph. Sixty rows is
 *  more than a screen shows, so the list never draws a row nobody can see; the
 *  rest arrive as the reader scrolls. */
export const STUDY_CHUNK = 60;

/** The next window of rows to draw, never past the end of the list. */
export function nextWindow(shown: number, total: number): number {
  return Math.min(total, Math.max(0, shown) + STUDY_CHUNK);
}

/** The rows to draw right now. */
export function windowOf(entries: StudyEntry[], shown: number): StudyEntry[] {
  return entries.slice(0, Math.max(0, shown));
}
