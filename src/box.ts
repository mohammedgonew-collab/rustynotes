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
 * Re-flows a box's words across the lines it already has, at a new width.
 *
 * This is the honest half of Wrap. The box keeps its line count: the words are laid
 * out again at the new width, and if they need more lines than the box has - or fewer
 * - the drag is refused rather than allowed to move the page below it. Words are
 * measured from the page's own boxes, so the breaks land where the page's own type
 * would put them, without asking the browser for font metrics.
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
  if (lines.length > bands.length) return { ok: false, reason: 'needs-more-lines' };
  if (lines.length < bands.length) return { ok: false, reason: 'needs-fewer-lines' };
  return {
    ok: true,
    bands: bands.map((band, at) => ({
      ...band,
      from: lines[at][0],
      to: lines[at][lines[at].length - 1],
      width,
      growth: 'wrap',
    })),
  };
}
