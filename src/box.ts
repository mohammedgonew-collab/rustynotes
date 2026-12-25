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
