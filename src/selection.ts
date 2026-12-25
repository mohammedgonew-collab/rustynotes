import type { Word } from './bridge';
import type { View } from './geometry';
import { screenToPdf } from './geometry';

/**
 * One line of a box: the words it carries, and the width the box keeps on that line.
 *
 * A band is a line, not a run of indices, so two columns on the same baseline are two
 * bands and never one range that swallows both. `width` and `growth` are carried per
 * band because a box can grow to the page edge on one line and wrap inside a fixed
 * width on another, and the box has to be able to say which before it is drawn.
 */
export type TextBand = {
  /** The line this band sits on, as the word map numbers lines. */
  line: number;
  /** First word of the band, inclusive. */
  from: number;
  /** Last word of the band, inclusive. */
  to: number;
  /** The box's own right edge in page points, when it has one of its own. */
  width?: number;
  /** How the band takes new text: widen to the page edge, or wrap inside `width`. */
  growth?: 'grow' | 'wrap';
  /** Where the band sits, when a wrap laid it out rather than the page: a line the page
      has not drawn yet has no words at that height to measure. */
  bbox?: { x0: number; y0: number; x1: number; y1: number };
};

/** A box on one page: one band per line it covers. */
export type TextSelection = { page: number; bands: TextBand[] };

/** The index of the word under a point, or null over empty paper. */
export function wordIndexAt(
  words: Word[],
  x: number,
  y: number,
  view: View,
): number | null {
  const point = screenToPdf(x, y, view);
  for (let index = 0; index < words.length; index += 1) {
    const box = words[index].bbox;
    if (
      point.x >= box.x0 &&
      point.x <= box.x1 &&
      point.y >= box.y0 &&
      point.y <= box.y1
    ) {
      return index;
    }
  }
  return null;
}

/** The words a box covers, in band order, without repeats. */
export function boxWords(words: Word[], selection: TextSelection): Word[] {
  const seen = new Set<number>();
  const out: Word[] = [];
  for (const band of selection.bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    for (let index = from; index <= to; index += 1) {
      if (seen.has(index)) continue;
      const word = words[index];
      if (!word) continue;
      seen.add(index);
      out.push(word);
    }
  }
  return out;
}

/** The words a selection covers, in reading order. */
export function selectionWords(words: Word[], selection: TextSelection): Word[] {
  return boxWords(words, selection);
}

/** One box per band: the box that band draws, and the line it belongs to. */
export function boxBands(
  words: Word[],
  selection: TextSelection,
): { line: number; bbox: { x0: number; y0: number; x1: number; y1: number }; band: TextBand }[] {
  return selection.bands.map((band) => {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    let x0 = Infinity;
    let y0 = Infinity;
    let x1 = -Infinity;
    let y1 = -Infinity;
    for (let index = from; index <= to; index += 1) {
      const word = words[index];
      if (!word) continue;
      x0 = Math.min(x0, word.bbox.x0);
      y0 = Math.min(y0, word.bbox.y0);
      x1 = Math.max(x1, word.bbox.x1);
      y1 = Math.max(y1, word.bbox.y1);
    }
    if (!Number.isFinite(x0)) return { line: band.line, bbox: { x0: 0, y0: 0, x1: 0, y1: 0 }, band };
    return { line: band.line, bbox: { x0, y0, x1, y1 }, band };
  });
}

/** One highlight box per line the selection touches. */
export function selectionBands(
  words: Word[],
  selection: TextSelection,
): { line: number; bbox: { x0: number; y0: number; x1: number; y1: number } }[] {
  return boxBands(words, selection).map(({ line, bbox }) => ({ line, bbox }));
}

/**
 * The selected text as the page reads it: words in order, a line break at every band,
 * and a space between words on the same band.
 */
export function selectionText(words: Word[], selection: TextSelection): string {
  const lines: string[] = [];
  for (const band of selection.bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    const onBand: string[] = [];
    for (let index = from; index <= to; index += 1) {
      const word = words[index];
      if (word) onBand.push(word.text);
    }
    if (onBand.length > 0) lines.push(onBand.join(' '));
  }
  return lines.join('\n');
}

/**
 * The selection as one word span, or null when the bands do not form one.
 *
 * Two columns on a page are two bands whose indices are interleaved, so their span
 * would take in the other column's words. Anything that can only act on one span has
 * to refuse that selection rather than widen it.
 */
export function selectionExtent(selection: TextSelection): { from: number; to: number } | null {
  const indices: number[] = [];
  for (const band of selection.bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    for (let index = from; index <= to; index += 1) indices.push(index);
  }
  if (indices.length === 0) return null;
  indices.sort((a, b) => a - b);
  for (let at = 1; at < indices.length; at += 1) {
    if (indices[at] !== indices[at - 1] + 1) return null;
  }
  return { from: indices[0], to: indices[indices.length - 1] };
}

/**
 * The column a clicked word sits in: the words beside it that it actually runs into.
 *
 * Two columns share a baseline, so the whole line is not the column. Starting at the
 * clicked word, the band grows left and right while the gap to the next word is no
 * more than the height of the text: a space is a fraction of that, a column gutter is
 * several times it. This is what keeps a click in the left column out of the right.
 */
function columnOf(words: Word[], anchor: Word): { left: number; right: number } {
  const line = words
    .filter((word) => word.line_index === anchor.line_index)
    .sort((a, b) => a.bbox.x0 - b.bbox.x0);
  if (line.length === 0) return { left: anchor.bbox.x0, right: anchor.bbox.x1 };
  const height = Math.max(1, anchor.bbox.y1 - anchor.bbox.y0);
  const reach = height * 1.5;
  let at = line.findIndex((word) => word === anchor);
  if (at < 0) at = line.findIndex((word) => word.bbox.x0 >= anchor.bbox.x0);
  if (at < 0) at = 0;
  let first = at;
  let last = at;
  while (first > 0 && line[first].bbox.x0 - line[first - 1].bbox.x1 <= reach) first -= 1;
  while (last < line.length - 1 && line[last + 1].bbox.x0 - line[last].bbox.x1 <= reach) last += 1;
  return { left: line[first].bbox.x0, right: line[last].bbox.x1 };
}

/** The words on `line` that belong to the column the clicked word sits in. */
function columnBand(words: Word[], line: number, column: { left: number; right: number }): TextBand | null {
  let from = -1;
  let to = -1;
  words.forEach((word, index) => {
    if (word.line_index !== line) return;
    const middle = (word.bbox.x0 + word.bbox.x1) / 2;
    if (middle < column.left - 1 || middle > column.right + 1) return;
    if (from < 0) from = index;
    to = index;
  });
  return from < 0 ? null : { line, from, to };
}

/** One line, as a box. */
export function lineBox(words: Word[], page: number, word: number): TextSelection {
  const anchor = words[word];
  if (!anchor) return { page, bands: [] };
  const band = columnBand(words, anchor.line_index, columnOf(words, anchor));
  return { page, bands: band ? [band] : [] };
}

/**
 * The paragraph the word sits in, as a box: one band per line it covers.
 *
 * Lines join while the space between them is no more than the height of the text
 * itself, which is what separates one paragraph from the next in a deck. Each band is
 * its own word range in the clicked word's column, so a two-column page gives two
 * boxes and never one box across both.
 */
export function paragraphBox(words: Word[], page: number, word: number): TextSelection {
  const anchor = words[word];
  if (!anchor) return { page, bands: [] };
  const height = Math.max(1, anchor.bbox.y1 - anchor.bbox.y0);
  const limit = height * 1.8;
  const boxes = new Map<number, { y0: number; y1: number }>();
  for (const entry of words) {
    const box = boxes.get(entry.line_index);
    if (!box) {
      boxes.set(entry.line_index, { y0: entry.bbox.y0, y1: entry.bbox.y1 });
    } else {
      box.y0 = Math.min(box.y0, entry.bbox.y0);
      box.y1 = Math.max(box.y1, entry.bbox.y1);
    }
  }
  const ordered = Array.from(boxes.entries()).sort((a, b) => a[1].y0 - b[1].y0);
  const at = ordered.findIndex(([index]) => index === anchor.line_index);
  if (at < 0) return { page, bands: [] };
  let first = at;
  let last = at;
  while (first > 0 && ordered[first][1].y0 - ordered[first - 1][1].y1 <= limit) first -= 1;
  while (last < ordered.length - 1 && ordered[last + 1][1].y0 - ordered[last][1].y1 <= limit) last += 1;
  const column = columnOf(words, anchor);
  const bands: TextBand[] = [];
  for (const [line] of ordered.slice(first, last + 1)) {
    const band = columnBand(words, line, column);
    if (band) bands.push(band);
  }
  return { page, bands };
}

/** The box between two words, for a drag: the lines they span, clipped to them. */
export function boxBetween(words: Word[], page: number, anchor: number, other: number): TextSelection {
  const start = words[anchor];
  const end = words[other];
  if (!start || !end) return { page, bands: [] };
  const column = columnOf(words, start);
  const lowLine = Math.min(start.line_index, end.line_index);
  const highLine = Math.max(start.line_index, end.line_index);
  const low = Math.min(anchor, other);
  const high = Math.max(anchor, other);
  const bands: TextBand[] = [];
  for (let line = lowLine; line <= highLine; line += 1) {
    let from = -1;
    let to = -1;
    words.forEach((word, index) => {
      if (word.line_index !== line) return;
      if (index < low || index > high) return;
      const middle = (word.bbox.x0 + word.bbox.x1) / 2;
      if (middle < column.left - 1 || middle > column.right + 1) return;
      if (from < 0) from = index;
      to = index;
    });
    if (from >= 0) bands.push({ line, from, to });
  }
  return { page, bands };
}

/**
 * The character ranges a box covers, one per band, merged where they touch.
 *
 * One range per band is the point: on a two-column page the left column's box is its
 * own range, and the right column's words are never inside it.
 */
export function charRanges(
  chars: { index: number; text: string; bbox: [number, number, number, number] }[],
  words: Word[],
  selection: TextSelection,
): { start: number; end: number }[] {
  if (chars.length === 0) return [];
  const real = chars.filter(
    (char) =>
      char.text !== '\r\n' &&
      (char.bbox[2] - char.bbox[0] > 0.001 || char.bbox[3] - char.bbox[1] > 0.001),
  );
  const inside = (
    char: { bbox: [number, number, number, number] },
    box: { x0: number; y0: number; x1: number; y1: number },
  ) => {
    const cx = (char.bbox[0] + char.bbox[2]) / 2;
    const cy = (char.bbox[1] + char.bbox[3]) / 2;
    return cx >= box.x0 - 0.5 && cx <= box.x1 + 0.5 && cy >= box.y0 - 0.5 && cy <= box.y1 + 0.5;
  };
  const out: { start: number; end: number }[] = [];
  for (const band of selection.bands) {
    const firstWord = words[Math.min(band.from, band.to)];
    const lastWord = words[Math.max(band.from, band.to)];
    if (!firstWord || !lastWord) continue;
    const startChar = real.find((char) => inside(char, firstWord.bbox));
    let endChar: typeof startChar;
    for (const char of real) {
      if (inside(char, lastWord.bbox)) endChar = char;
    }
    if (!startChar || !endChar) continue;
    out.push({ start: startChar.index, end: endChar.index + 1 });
  }
  return mergeRanges(out);
}

/** The box as one character range, or null when it is more than one. */
export function charRange(
  chars: { index: number; text: string; bbox: [number, number, number, number] }[],
  words: Word[],
  selection: TextSelection,
): { start: number; end: number } | null {
  const ranges = charRanges(chars, words, selection);
  if (ranges.length !== 1) return null;
  return ranges[0];
}

/** True when a word is a bullet the deck draws as a character, not a shape. */
export function isBulletWord(text: string): boolean {
  const chars = Array.from(text);
  if (chars.length !== 1) return false;
  return '\u2022\u25CF\u25AA\u25A0\u25CB\u25E6\u25FC\u25FE\u25BA\u27A2'.includes(chars[0]);
}

/**
 * The ranges one delete should remove: the selection, plus the bullet that opens any
 * line the selection covers whole.
 *
 * A handout's bullets are characters, each its own run, so selecting a bullet line's
 * words and deleting them left the bullet behind: the line went and its square stayed.
 * A line counts as covered when the selection starts after its bullet and runs to the
 * line's last word; a selection that begins in the middle of a line leaves the bullet
 * alone, because that is not "delete this line".
 */
export function deleteRanges(
  chars: { index: number; text: string; bbox: [number, number, number, number] }[],
  words: Word[],
  selection: TextSelection,
): { start: number; end: number }[] {
  const ranges = charRanges(chars, words, selection);
  if (ranges.length === 0) return [];
  const extent = selectionExtent(selection);
  const from = extent
    ? extent.from
    : Math.min(...selection.bands.map((band) => Math.min(band.from, band.to)));
  const to = extent
    ? extent.to
    : Math.max(...selection.bands.map((band) => Math.max(band.from, band.to)));
  const out: { start: number; end: number }[] = ranges.map((range) => ({ ...range }));
  const lines = new Set<number>();
  for (let index = from; index <= to; index += 1) {
    const word = words[index];
    if (word) lines.add(word.line_index);
  }
  for (const line of lines) {
    const onLine: number[] = [];
    words.forEach((word, index) => {
      if (word.line_index === line) onLine.push(index);
    });
    const first = onLine[0];
    const last = onLine[onLine.length - 1];
    if (first == null || last == null) continue;
    if (!isBulletWord(words[first].text)) continue;
    /* The selection has to run from the line's first word to its last, and has to
       start after the bullet, or the bullet is already inside the range. */
    if (from <= first || to < last) continue;
    const bullet = charRange(chars, words, { page: selection.page, bands: [{ line, from: first, to: first }] });
    if (bullet) out.push({ start: bullet.start, end: bullet.end });
  }
  /* The engine refuses overlapping ranges, and a bullet whose box touches the first
     word produces exactly that: one range, not two, is the right answer there. */
  return mergeRanges(out);
}

/** Sorts ranges and joins the ones that touch or overlap. */
export function mergeRanges(ranges: { start: number; end: number }[]): { start: number; end: number }[] {
  const sorted = [...ranges].sort((a, b) => a.start - b.start || a.end - b.end);
  const out: { start: number; end: number }[] = [];
  for (const range of sorted) {
    const last = out[out.length - 1];
    if (last && range.start <= last.end) {
      last.end = Math.max(last.end, range.end);
    } else {
      out.push({ ...range });
    }
  }
  return out;
}

/** The words a band covers, in reading order. */
export function wordsOfBand(words: Word[], band: TextBand): string[] {
  const from = Math.min(band.from, band.to);
  const to = Math.max(band.from, band.to);
  const out: string[] = [];
  for (let index = from; index <= to; index += 1) {
    const word = words[index];
    if (word) out.push(word.text);
  }
  return out;
}

/**
 * How wide a space is on this page, from the page itself: the median gap between
 * words that sit next to each other on a band. A drag has to know this to lay words
 * out again, and guessing it from a font would put the breaks in the wrong place.
 */
export function spaceWidthOf(words: Word[], bands: TextBand[]): number {
  const gaps: number[] = [];
  for (const band of bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    for (let index = from; index < to; index += 1) {
      const here = words[index];
      const next = words[index + 1];
      if (!here || !next) continue;
      const gap = next.bbox.x0 - here.bbox.x1;
      if (gap > 0) gaps.push(gap);
    }
  }
  if (gaps.length === 0) {
    const first = words[Math.min(bands[0]?.from ?? 0, bands[0]?.to ?? 0)];
    const height = first ? first.bbox.y1 - first.bbox.y0 : 10;
    return Math.max(1, height * 0.25);
  }
  gaps.sort((a, b) => a - b);
  return gaps[Math.floor(gaps.length / 2)];
}
