/**
 * Leaving a text box with the arrows.
 *
 * The inline editor takes its keys while it is open, so the arrows move the caret
 * inside the line. At the two edges they mean something else: Up on the box's first
 * line and Down on its last line are a step to the box above or below, with the caret
 * kept in its column. A box with no box above it (or below it) is the top (or bottom)
 * of the page, and there the arrow does nothing at all.
 *
 * The page's words are the map: each one carries the line it sits on and its own box,
 * so the line above is the nearest line whose words sit higher on the page, and the
 * place to land on it is the word nearest the x the caret had. Nothing here touches
 * React or the engine, so the cases can be run as plain functions.
 */
import type { Word } from './bridge';

export type ArrowStep = 'up' | 'down';

/** One line of the page: the line index its words carry, and the box around them. */
export type PageLine = {
  line: number;
  x0: number;
  y0: number;
  x1: number;
  y1: number;
};

/** A character of the page's text layer, as far as this module needs it. */
export type CharBox = {
  index: number;
  text: string;
  bbox: [number, number, number, number];
};

/** One line of the open box: where it sits on the page and what it holds. */
export type CaretBand = {
  /** The line index this band sits on. */
  line: number;
  /** The band's text, as the editor shows it. */
  value: string;
  /** The band's box in page points. */
  rect: { x0: number; y0: number; x1: number; y1: number };
  /** The runs the band covers, with the page characters they stand for. */
  runs: { start: number; end: number; text: string }[];
};

/**
 * Where the caret sits in the box's own text: on its first line, on its last, or
 * neither. A box of one line is both, which is what makes a single-line box step on
 * either arrow.
 */
export function caretLines(value: string, caret: number): { first: boolean; last: boolean } {
  const at = Math.max(0, Math.min(caret, value.length));
  return {
    first: value.lastIndexOf('\n', at - 1) < 0,
    last: value.indexOf('\n', at) < 0,
  };
}

/**
 * The step the editor should take for a key, or null when the key belongs to the
 * field. Only Up on the first line and Down on the last line leave the box; every
 * other arrow, Left and Right included, is the field's own caret movement.
 */
export function edgeArrow(value: string, caret: number, key: string): ArrowStep | null {
  if (key !== 'ArrowUp' && key !== 'ArrowDown') return null;
  const { first, last } = caretLines(value, caret);
  if (key === 'ArrowUp') return first ? 'up' : null;
  return last ? 'down' : null;
}

/**
 * Every line of the page, top to bottom, with the box its words cover.
 *
 * Page points put the origin at the bottom left with y up, so the top of the page has
 * the largest y and the lines are ordered from the largest y down.
 */
export function pageLines(words: Word[]): PageLine[] {
  const byLine = new Map<number, PageLine>();
  for (const word of words) {
    const box = word.bbox;
    if (!box) continue;
    const line = byLine.get(word.line_index);
    if (!line) {
      byLine.set(word.line_index, {
        line: word.line_index,
        x0: box.x0,
        y0: box.y0,
        x1: box.x1,
        y1: box.y1,
      });
      continue;
    }
    line.x0 = Math.min(line.x0, box.x0);
    line.y0 = Math.min(line.y0, box.y0);
    line.x1 = Math.max(line.x1, box.x1);
    line.y1 = Math.max(line.y1, box.y1);
  }
  return [...byLine.values()].sort((a, b) => b.y0 - a.y0 || a.x0 - b.x0);
}

/** How far x is from a horizontal span: 0 when it falls inside it. */
function spanDistance(x0: number, x1: number, x: number): number {
  if (x < x0) return x0 - x;
  if (x > x1) return x - x1;
  return 0;
}

/**
 * The word to open above or below the line the caret is on, or null when there is no
 * line that way.
 *
 * The nearest line is the one closest vertically; a line the caret's x already falls
 * inside wins over one it does not, so a step on a two-column page stays in its own
 * column instead of crossing the gutter. On that line the word is the one nearest the
 * caret's x, which is what keeps the caret where it was on the page.
 */
export function neighbourWord(
  words: Word[],
  line: number,
  step: ArrowStep,
  x: number,
): number | null {
  const lines = pageLines(words);
  const current = lines.find((entry) => entry.line === line);
  if (!current) return null;
  const middle = (current.y0 + current.y1) / 2;
  /* Up is the way the page reads upwards, which in page points is a larger y. */
  const above = step === 'up';
  let best: { entry: PageLine; score: number } | null = null;
  for (const entry of lines) {
    if (entry.line === current.line) continue;
    const mid = (entry.y0 + entry.y1) / 2;
    if (above ? mid <= middle + 0.01 : mid >= middle - 0.01) continue;
    const gap = Math.abs(mid - middle);
    const across = spanDistance(entry.x0, entry.x1, x);
    /* Vertical distance decides; being under the caret decides before that, and breaks
       a tie when two lines sit at the same height. */
    const score = (across > 0 ? 1e9 : 0) + gap * 1e3 + across;
    if (!best || score < best.score) best = { entry, score };
  }
  if (!best) return null;
  let found: { index: number; score: number } | null = null;
  words.forEach((word, index) => {
    if (word.line_index !== best!.entry.line) return;
    if (!word.bbox) return;
    const across = spanDistance(word.bbox.x0, word.bbox.x1, x);
    const score = across * 1e3 + Math.abs(word.bbox.x0 - x);
    if (!found || score < found.score) found = { index, score };
  });
  return found ? (found as { index: number }).index : null;
}

/**
 * Where the caret is, in page points: the line it sits on and the x it sits at.
 *
 * The band holding the caret is found by counting the box's own lines the way the
 * editor joins them, with a newline between. Inside the band, the character just
 * before the caret gives the x the caret is drawn at: its right edge, which is the
 * gap between it and the next character. A caret at the start of a line is the band's
 * own left edge. Anything the page cannot place (a space between runs, a band laid
 * out by a wrap) falls back to the caret's place along the band's own box.
 */
export function caretSpot(
  bands: CaretBand[],
  caret: number,
  chars: CharBox[],
): { line: number; x: number } | null {
  if (bands.length === 0) return null;
  const at = Math.max(0, caret);
  let offset = 0;
  let band = bands[0];
  let local = 0;
  for (const entry of bands) {
    if (at <= offset + entry.value.length) {
      band = entry;
      local = at - offset;
      break;
    }
    offset += entry.value.length + 1;
    band = entry;
    local = entry.value.length;
  }
  const width = Math.max(1e-6, band.rect.x1 - band.rect.x0);
  const fallback = band.rect.x0 + (local / Math.max(1, band.value.length)) * width;
  if (local === 0) return { line: band.line, x: band.rect.x0 };
  if (chars.length === 0) return { line: band.line, x: fallback };
  const byIndex = new Map<number, CharBox>();
  for (const char of chars) byIndex.set(char.index, char);
  /* The character the caret has just passed, found by walking the band's runs. */
  let walked = 0;
  for (const run of band.runs) {
    const end = walked + run.text.length;
    const last = run === band.runs[band.runs.length - 1];
    if (local - 1 >= end && !last) {
      walked = end;
      continue;
    }
    const inside = Math.max(0, Math.min(local - 1 - walked, run.text.length - 1));
    const wanted = Math.max(run.start, Math.min(run.start + inside, run.end - 1));
    let hit: CharBox | undefined = byIndex.get(wanted);
    for (let step = 1; !hit && step < 8; step += 1) {
      hit = byIndex.get(wanted - step) ?? byIndex.get(wanted + step);
    }
    if (hit) return { line: band.line, x: hit.bbox[2] };
    break;
  }
  return { line: band.line, x: fallback };
}

/**
 * The place between characters nearest an x, so the caret lands where it was on the
 * page rather than at the start of the line.
 *
 * The places are the two edges of every character between the two indices: the gap in
 * front of a character and the gap behind it. Taking the nearest gap, rather than the
 * nearest character and then a side, is what keeps the caret still when it steps up a
 * line and back down again: the x it had is the same gap it lands in.
 */
export function charAtX(
  chars: CharBox[],
  start: number,
  end: number,
  x: number,
): { index: number; after: boolean } | null {
  let best: { index: number; after: boolean; distance: number } | null = null;
  for (const char of chars) {
    if (char.text === '\r\n' || char.text.trim() === '') continue;
    if (char.index < start || char.index >= end) continue;
    const left = Math.abs(char.bbox[0] - x);
    const right = Math.abs(char.bbox[2] - x);
    if (!best || left < best.distance) best = { index: char.index, after: false, distance: left };
    if (right < best.distance) best = { index: char.index, after: true, distance: right };
  }
  return best ? { index: best.index, after: best.after } : null;
}

/**
 * The box the page's own characters cover between two character indices.
 *
 * After a write the page carries different glyphs in the same place, and the box they
 * now fill is what the tile has to cover: the old box covers what was erased, this one
 * covers what was written, and a tile over both is the whole of the change.
 */
export function textBoxInRange(
  chars: CharBox[],
  start: number,
  end: number,
): { x0: number; y0: number; x1: number; y1: number } | null {
  let box: { x0: number; y0: number; x1: number; y1: number } | null = null;
  for (const char of chars) {
    if (char.text === '\r\n') continue;
    if (char.index < start || char.index >= end) continue;
    const [x0, y0, x1, y1] = char.bbox;
    if (x1 - x0 <= 0.001 && y1 - y0 <= 0.001) continue;
    box = box
      ? {
          x0: Math.min(box.x0, x0),
          y0: Math.min(box.y0, y0),
          x1: Math.max(box.x1, x1),
          y1: Math.max(box.y1, y1),
        }
      : { x0, y0, x1, y1 };
  }
  return box;
}
