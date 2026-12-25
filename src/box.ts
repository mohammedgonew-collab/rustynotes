/**
 * What a box does with the text it is given.
 *
 * Stirling's two rules, and they are not interchangeable:
 *
 * - Grow: the box keeps its lines and widens to the right, up to the page edge. The
 *   number of lines cannot change, because there is nowhere for another line to go.
 * - Wrap: the box keeps its width and the text flows onto as many lines as it needs.
 *
 * A band carries its own width and rule, because one box can hold a line that grows
 * and another that wraps, and the box has to say which before it is drawn.
 */
export type Growth = 'grow' | 'wrap';

export type BoxRule = {
  growth: Growth;
  /** The box's own right edge in page points. Set for wrap, grown for grow. */
  width?: number;
};

/**
 * What the rule says about an edit that would change the box's line count.
 *
 * `refused-by-grow` is the rule speaking: under Grow the line count is what the page
 * gave the box. The other two are the page speaking: Wrap allows a different number
 * of lines, and this app cannot yet place one - adding a line means writing a new line
 * into the page and moving everything below it, which the edit path does not do. The
 * two are said differently because they are fixed differently: one by choosing Wrap,
 * the other only by a change to the engine.
 */
export type LineCountVerdict =
  | 'ok'
  | 'refused-by-grow'
  | 'wrap-cannot-add'
  | 'wrap-cannot-remove';

export function checkLineCount(
  rule: BoxRule,
  bands: number,
  text: string,
): LineCountVerdict {
  const wanted = text.split('\n').length;
  if (wanted === bands) return 'ok';
  const adding = wanted > bands;
  if (rule.growth === 'grow') return 'refused-by-grow';
  return adding ? 'wrap-cannot-add' : 'wrap-cannot-remove';
}

/** The width a box keeps when it wraps: its own, from the page. */
export function wrapWidth(rect: { x0: number; x1: number }): number {
  return Math.max(1, rect.x1 - rect.x0);
}

/**
 * Re-flows a box's words at a new width.
 *
 * The box is the space: the width decides how many lines the words need, and the box
 * gets taller or shorter with them rather than refusing. Words are measured from the
 * page's own boxes, so the breaks land where the page's own type would put them, and the
 * pitch comes from the page's own line spacing, so a line the page does not have yet
 * lands where the page's type would put it.
 */
export type RewrapResult =
  | { ok: true; bands: TextBand[] }
  | { ok: false; reason: 'needs-more-lines' | 'needs-fewer-lines' };

export type TextBand = {
  line: number;
  from: number;
  to: number;
  width?: number;
  growth?: 'grow' | 'wrap';
  /** Where the band sits, when a wrap laid it out rather than the page. A band the page
      has not drawn yet has no words at that height, so its place has to be carried. */
  bbox?: { x0: number; y0: number; x1: number; y1: number };
};

type Word = { bbox: { x0: number; y0: number; x1: number; y1: number } };

export function rewrap(
  words: Word[],
  bands: TextBand[],
  width: number,
  spaceWidth: number,
): RewrapResult {
  if (bands.length === 0) return { ok: true, bands: [] };
  /* The box's words in reading order, band by band. */
  const order: number[] = [];
  for (const band of bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    for (let index = from; index <= to; index += 1) order.push(index);
  }
  const lines: number[][] = [];
  let line: number[] = [];
  let used = 0;
  for (const index of order) {
    const word = words[index];
    if (!word) continue;
    const wordWidth = word.bbox.x1 - word.bbox.x0;
    const needed = line.length === 0 ? wordWidth : used + spaceWidth + wordWidth;
    if (line.length > 0 && needed > width) {
      lines.push(line);
      line = [index];
      used = wordWidth;
    } else {
      line.push(index);
      used = needed;
    }
  }
  if (line.length > 0) lines.push(line);
  const pitch = linePitch(words, bands);
  const head = bands[0];
  const headBox = bandBox(words, head);
  const top = headBox.y0;
  const height = Math.max(1, headBox.y1 - top);
  const left = headBox.x0;
  return {
    ok: true,
    bands: lines.map((members, at) => {
      const firstIndex = members[0];
      const lastIndex = members[members.length - 1];
      const first = firstIndex === undefined ? undefined : words[firstIndex];
      const last = lastIndex === undefined ? undefined : words[lastIndex];
      const y0 = top + at * pitch;
      return {
        line: head.line + at,
        from: firstIndex ?? 0,
        to: lastIndex ?? 0,
        bbox: {
          x0: first ? first.bbox.x0 : left,
          y0,
          x1: last ? last.bbox.x1 : left + width,
          y1: y0 + height,
        },
        width,
        growth: 'wrap' as const,
      };
    }),
  };
}

/**
 * The width a box can grow to: every point of free space to its right, up to the page's
 * own text edge and no further than the nearest text that shares its lines.
 *
 * Grow is not a guess about where the margin is. The page says where its text ends and
 * which words sit beside the box, so a box grows into the gap it can see and stops at
 * the first thing already drawn there. A box with nothing to its right grows to the
 * page's edge; a box already there comes back at its own width, which is the caller's
 * cue to say so rather than to write anything.
 */
export function growWidth(words: Word[], bands: TextBand[], pageWidth: number): number {
  if (bands.length === 0) return 0;
  const inside = new Set<number>();
  for (const band of bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    for (let index = from; index <= to; index += 1) inside.add(index);
  }
  const boxes = bands.map((band) => bandBox(words, band));
  const left = Math.min(...boxes.map((box) => box.x0));
  const right = Math.max(...boxes.map((box) => box.x1));
  /* The page's text edge is the furthest any word on it reaches: the column the page's
     own type is set to, rather than a margin guessed from the paper. */
  let edge = 0;
  for (const word of words) {
    if (Number.isFinite(word.bbox.x1)) edge = Math.max(edge, word.bbox.x1);
  }
  if (pageWidth > 0) edge = edge > 0 ? Math.min(edge, pageWidth) : pageWidth;
  let limit = edge;
  words.forEach((word, at) => {
    if (inside.has(at)) return;
    const beside = boxes.some(
      (box) => word.bbox.y1 > box.y0 + 0.5 && word.bbox.y0 < box.y1 - 0.5,
    );
    if (!beside) return;
    if (word.bbox.x0 >= right - 0.5) limit = Math.min(limit, word.bbox.x0);
  });
  /* Never narrower than it already is: text that sits over the box is the box's own
     problem to keep, not a reason to shrink it. */
  return Math.max(right, limit) - left;
}

/** The page's lines, top line first, each with the height it sits at. */
function rowsOf(words: Word[]): { y: number; members: number[] }[] {
  const rows: { y: number; members: number[] }[] = [];
  words.forEach((word, index) => {
    if (!Number.isFinite(word.bbox.y0)) return;
    const row = rows.find((candidate) => Math.abs(candidate.y - word.bbox.y0) < 2);
    if (row) row.members.push(index);
    else rows.push({ y: word.bbox.y0, members: [index] });
  });
  /* Larger y is higher on the sheet, so the page reads from the largest down. */
  rows.sort((a, b) => b.y - a.y);
  rows.forEach((row) => row.members.sort((a, b) => words[a].bbox.x0 - words[b].bbox.x0));
  return rows;
}

/** The page's lines: the words that share a height, top line first. */
export function pageLines(words: Word[]): number[][] {
  return rowsOf(words).map((row) => row.members);
}

/** The page's own leading: the gap it sets from one line to the next. */
export function pagePitch(words: Word[]): number {
  const rows = rowsOf(words);
  const gaps: number[] = [];
  for (let at = 1; at < rows.length; at += 1) {
    const gap = Math.abs((rows[at - 1]?.y ?? 0) - (rows[at]?.y ?? 0));
    if (gap > 0.5) gaps.push(gap);
  }
  if (gaps.length === 0) return 0;
  /* The page's tightest leading is its body leading: a heading sits on more space than
     the text under it, and the text is what a line below the box is measured against. */
  gaps.sort((a, b) => a - b);
  return gaps[0];
}

/** A greedy layout of the given words at a width, line by line, in reading order. */
function layOut(order: number[], words: Word[], width: number, space: number): number[][] {
  const lines: number[][] = [];
  let line: number[] = [];
  let used = 0;
  for (const index of order) {
    const word = words[index];
    if (!word) continue;
    const wordWidth = word.bbox.x1 - word.bbox.x0;
    const needed = line.length === 0 ? wordWidth : used + space + wordWidth;
    if (line.length > 0 && needed > width) {
      lines.push(line);
      line = [index];
      used = wordWidth;
    } else {
      line.push(index);
      used = needed;
    }
  }
  if (line.length > 0) lines.push(line);
  return lines;
}

/**
 * What a grown box does to the page's lines.
 *
 * Grow widens the box, so the words it already holds need fewer lines, and the words
 * that follow it come up into the room the widening made. The plan is per page line,
 * because a line is what the page draws: every line the grow touches is given the words
 * it holds afterwards, in order, and a line left with no words at all is a line the page
 * has to lose. `lines` runs from the box's first line down, so the caller can say which
 * line each text belongs to and which lines go away.
 *
 * Words only come in from the next line down and never across a paragraph break, and a
 * word only comes in while it fits: the text that follows keeps its own lines otherwise.
 */
export type GrowPlan = {
  /** The words each touched page line holds afterwards, top line first. */
  lines: number[][];
  /** The page lines the grow touches, as word indices, top line first. */
  rows: number[][];
};

export function growPlan(
  words: Word[],
  bands: TextBand[],
  width: number,
  space: number,
): GrowPlan | null {
  if (bands.length === 0) return null;
  const order: number[] = [];
  for (const band of bands) {
    const from = Math.min(band.from, band.to);
    const to = Math.max(band.from, band.to);
    for (let index = from; index <= to; index += 1) order.push(index);
  }
  const firstIndex = order[0];
  const lastIndex = order[order.length - 1];
  if (firstIndex === undefined || lastIndex === undefined) return null;
  const rows = pageLines(words);
  const startRow = rows.findIndex((row) => row.includes(firstIndex));
  const endRow = rows.findIndex((row) => row.includes(lastIndex));
  if (startRow < 0 || endRow < startRow) return null;
  /* Whole lines, not halves of them: a line the box only partly covers is still one
     line on the page, and rewriting half of it would leave the other half behind. */
  const block = rows.slice(startRow, endRow + 1).flat();
  const lines = layOut(block, words, width, space);
  /* The page's own leading, not the box's: a one-line box has no pair to measure and
     the page does. */
  const pitch = pagePitch(words) || linePitch(words, bands);
  /* The words come in line by line, from the lines below, never by array position: a
     page reports its words in its own order, which is not the order the eye reads. */
  let touched = endRow;
  let row = endRow + 1;
  while (row < rows.length) {
    const here = words[rows[touched][0]];
    const below = words[rows[row][0]];
    const step = Math.abs((here?.bbox.y0 ?? 0) - (below?.bbox.y0 ?? 0));
    /* A gap wider than the page's own leading is a paragraph break: the text after it
       is not this box's to take. */
    if (pitch > 0 && step > pitch * 1.6) break;
    const last = lines[lines.length - 1];
    if (!last) break;
    let stop = false;
    for (const index of rows[row]) {
      const word = words[index];
      if (!word) continue;
      let used = 0;
      last.forEach((member, at) => {
        const entry = words[member];
        if (!entry) return;
        const wordWidth = entry.bbox.x1 - entry.bbox.x0;
        used = at === 0 ? wordWidth : used + space + wordWidth;
      });
      if (used + space + (word.bbox.x1 - word.bbox.x0) > width) {
        stop = true;
        break;
      }
      last.push(index);
    }
    touched = row;
    if (stop) break;
    row += 1;
  }
  /* Whatever the taking left behind on those lines keeps its own lines: the box grew, it
     did not swallow the page. */
  const placed = new Set(lines.flat());
  const leftover: number[] = [];
  for (const row of rows.slice(startRow, touched + 1)) {
    for (const index of row) if (!placed.has(index)) leftover.push(index);
  }
  if (leftover.length > 0) lines.push(...layOut(leftover, words, width, space));
  return { lines, rows: rows.slice(startRow, touched + 1) };
}

/**
 * Where a band sits. A band a wrap laid out carries its own place; one taken from the
 * page has none, and its place is the box around the words it covers.
 */
function bandBox(
  words: Word[],
  band: TextBand,
): { x0: number; y0: number; x1: number; y1: number } {
  if (band.bbox) return band.bbox;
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
  if (!Number.isFinite(x0)) return { x0: 0, y0: 0, x1: 0, y1: 0 };
  return { x0, y0, x1, y1 };
}

/**
 * The distance between one line of the box and the next, taken from the page itself so a
 * new line lands where the page's own type would put it. A single-line box has no pair to
 * measure, so it takes the leading a line of that size usually sits on.
 */
export function linePitch(words: Word[], bands: TextBand[]): number {
  if (bands.length === 0) return 0;
  const head = bandBox(words, bands[0]);
  const height = Math.max(1, head.y1 - head.y0);
  if (bands.length === 1) return height * 1.2;
  const gaps: number[] = [];
  for (let at = 1; at < bands.length; at += 1) {
    const gap = bandBox(words, bands[at]).y0 - bandBox(words, bands[at - 1]).y0;
    if (gap > 0) gaps.push(gap);
  }
  if (gaps.length === 0) return height * 1.2;
  gaps.sort((a, b) => a - b);
  return gaps[Math.floor(gaps.length / 2)];
}
