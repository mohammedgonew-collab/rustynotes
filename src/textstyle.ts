/**
 * Text styling in the editor.
 *
 * The page comes back as characters, each carrying its own font, size and
 * colour. A selection can cross several of those runs, and the engine restyles
 * one run per call, so the selection is split into runs here and each run is
 * sent on its own. Sending the whole selection once would flatten the styles
 * inside it, which is exactly what a handout full of bold terms must not do.
 */
import type { PageChar } from './bridge';

export type TextStyle = {
  font: string;
  fontSize: number;
  color: string;
};

/** One word of the page's own text, and the characters it is drawn from. */
export type TextSpan = {
  /** Character indices on the page, end exclusive. */
  start: number;
  end: number;
  text: string;
  /**
   * True when the editor shows a space after this word that the page has no
   * character for. The page draws a gap between words, not a space glyph, so the
   * line the editor shows is longer than the characters it is written from, and
   * every index this module hands the engine has to ignore that difference.
   */
  spaceAfter?: boolean;
};

export type TextRun = {
  /** Character indices on the page, end exclusive. */
  start: number;
  end: number;
  text: string;
  style: TextStyle;
  /**
   * The page's own words inside this run, in order. A write is planned per span
   * and never across one, so a range this module sends covers one word and its
   * length is the length of the text sent for it.
   */
  spans: TextSpan[];
};

const FALLBACK: TextStyle = { font: 'Helvetica', fontSize: 10.3, color: '#1d2430' };

/**
 * PDFium's synthetic line break: no width, no height, an empty font name and a
 * 1pt size. It is a real entry with a real index, so it stays in the array; it
 * is simply never positioned, measured or styled.
 */
export function isBreak(char: PageChar): boolean {
  const text = char.text;
  if (text === '\r' || text === '\n' || text === '\r\n') return true;
  const [x0, y0, x1, y1] = char.bbox;
  return Math.abs(x1 - x0) < 0.001 && Math.abs(y1 - y0) < 0.001;
}

function styleOf(char: PageChar): TextStyle {
  return {
    font: char.font ?? FALLBACK.font,
    fontSize: typeof char.font_size === 'number' ? char.font_size : FALLBACK.fontSize,
    color: normalizeHex(char.color) ?? FALLBACK.color,
  };
}

/**
 * Whatever the engine sends, keep only the characters this code can draw with.
 * The character payload grew a font, a size and a colour per run, and a shape
 * change there must never be able to take the window down: anything that does
 * not fit is dropped, and an empty list is a valid answer.
 */
export function sanitizeChars(input: unknown): PageChar[] {
  if (!Array.isArray(input)) return [];
  const out: PageChar[] = [];
  for (const raw of input) {
    if (!raw || typeof raw !== 'object') continue;
    const entry = raw as Record<string, unknown>;
    const index = typeof entry.index === 'number' ? entry.index : null;
    const text = typeof entry.text === 'string' ? entry.text : null;
    const box = entry.bbox;
    if (index === null || text === null) continue;
    if (!Array.isArray(box) || box.length < 4) continue;
    const [x0, y0, x1, y1] = box;
    if (![x0, y0, x1, y1].every((value) => typeof value === 'number' && Number.isFinite(value))) {
      continue;
    }
    const char: PageChar = { index, text, bbox: [x0, y0, x1, y1] as [number, number, number, number] };
    if (typeof entry.font === 'string' && entry.font.length > 0) char.font = entry.font;
    if (
      typeof entry.font_size === 'number' &&
      Number.isFinite(entry.font_size) &&
      entry.font_size > 0
    ) {
      char.font_size = entry.font_size;
    }
    /* The engine sends [r, g, b, a]; older shapes sent a hex string. */
    const colour = entry.color;
    if (typeof colour === 'string') {
      char.color = colour;
    } else if (Array.isArray(colour) && colour.length >= 3) {
      const [r, g, b] = colour;
      if ([r, g, b].every((value) => typeof value === 'number' && Number.isFinite(value))) {
        char.color = rgbToHex(r as number, g as number, b as number);
      }
    }
    out.push(char);
  }
  return out;
}

export function normalizeHex(value: string | null | undefined): string | null {
  if (!value) return null;
  const hex = value.trim().toLowerCase();
  if (/^#[0-9a-f]{6}$/.test(hex)) return hex;
  if (/^#[0-9a-f]{3}$/.test(hex)) {
    return `#${hex[1]}${hex[1]}${hex[2]}${hex[2]}${hex[3]}${hex[3]}`;
  }
  const rgb = hex.match(/^rgba?\((\d+),\s*(\d+),\s*(\d+)/);
  if (rgb) {
    const part = (n: string) => Number(n).toString(16).padStart(2, '0');
    return `#${part(rgb[1])}${part(rgb[2])}${part(rgb[3])}`;
  }
  return null;
}

/**
 * The runs a character range covers. Line breaks are the engine's own marker
 * and carry no style, so they split runs but are never sent back.
 */
export function textRuns(chars: PageChar[], start: number, end: number): TextRun[] {
  const inside = chars.filter(
    (char) => char.index >= start && char.index < end && !isBreak(char),
  );
  const runs: TextRun[] = [];
  let current: TextRun | null = null;
  for (const char of inside) {
    const style = styleOf(char);
    const same =
      current &&
      current.style.font === style.font &&
      Math.abs(current.style.fontSize - style.fontSize) < 0.01 &&
      current.style.color === style.color;
    if (current && same) {
      current.end = char.index + 1;
      current.text += char.text;
      current.spans[0] = { start: current.start, end: current.end, text: current.text };
    } else {
      current = {
        start: char.index,
        end: char.index + 1,
        text: char.text,
        style,
        spans: [{ start: char.index, end: char.index + 1, text: char.text }],
      };
      runs.push(current);
    }
  }
  return runs;
}

/** What the style control shows: a value when the runs agree, null when not. */
export function runSummary(runs: TextRun[]): { color: string | null; fontSize: number | null } {
  if (runs.length === 0) return { color: null, fontSize: null };
  const first = runs[0].style;
  const color = runs.every((run) => run.style.color === first.color) ? first.color : null;
  const fontSize = runs.every(
    (run) => Math.abs(run.style.fontSize - first.fontSize) < 0.01,
  )
    ? first.fontSize
    : null;
  return { color, fontSize };
}

/** The colours this page already uses, most used first. */
export function pageColours(chars: PageChar[], limit = 6): string[] {
  const counts = new Map<string, number>();
  for (const char of chars) {
    if (isBreak(char)) continue;
    const hex = normalizeHex(char.color);
    if (!hex) continue;
    counts.set(hex, (counts.get(hex) ?? 0) + 1);
  }
  return Array.from(counts.entries())
    .sort((a, b) => b[1] - a[1])
    .slice(0, limit)
    .map(([hex]) => hex);
}

/** A PDF font name as a CSS family and weight, so the caret looks like the run. */
export function cssFont(font: string): { family: string; weight: number; italic: boolean } {
  const name = font.toLowerCase();
  const family = /times|serif|georgia|garamond/.test(name)
    ? '"Times New Roman", Times, serif'
    : /courier|mono|consol/.test(name)
      ? '"Courier New", Courier, monospace'
      : /helvetica|arial|sans/.test(name)
        ? 'Helvetica, Arial, sans-serif'
        : `"${font}", Helvetica, Arial, sans-serif`;
  return {
    family,
    weight: /bold|black|heavy|semibold|demi/.test(name) ? 700 : 400,
    italic: /italic|oblique/.test(name),
  };
}

/* ---- colour space, for the picker ---- */

export function hexToRgb(hex: string): { r: number; g: number; b: number } {
  const value = normalizeHex(hex) ?? '#000000';
  return {
    r: parseInt(value.slice(1, 3), 16),
    g: parseInt(value.slice(3, 5), 16),
    b: parseInt(value.slice(5, 7), 16),
  };
}

export function rgbToHex(r: number, g: number, b: number): string {
  const part = (n: number) => Math.max(0, Math.min(255, Math.round(n))).toString(16).padStart(2, '0');
  return `#${part(r)}${part(g)}${part(b)}`;
}

export function rgbToHsv(r: number, g: number, b: number): { h: number; s: number; v: number } {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const d = max - min;
  let h = 0;
  if (d !== 0) {
    if (max === rn) h = ((gn - bn) / d) % 6;
    else if (max === gn) h = (bn - rn) / d + 2;
    else h = (rn - gn) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return { h, s: max === 0 ? 0 : d / max, v: max };
}

export function hsvToRgb(h: number, s: number, v: number): { r: number; g: number; b: number } {
  const c = v * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = v - c;
  const [r, g, b] =
    h < 60
      ? [c, x, 0]
      : h < 120
        ? [x, c, 0]
        : h < 180
          ? [0, c, x]
          : h < 240
            ? [0, x, c]
            : h < 300
              ? [x, 0, c]
              : [c, 0, x];
  return { r: (r + m) * 255, g: (g + m) * 255, b: (b + m) * 255 };
}

/* ---- one click, one line ------------------------------------------------ */

export type LineModel = {
  /** Runs across the line, each with its own style and its share of the text. */
  runs: TextRun[];
  /** The whole line as the editor shows it, spaces included. */
  text: string;
  /** For each index in `text`, the page character it came from (-1 a space). */
  charAt: number[];
  /** The line's box in page points. */
  rect: { x0: number; y0: number; x1: number; y1: number };
};

/**
 * The line a word sits on, as runs of characters. Inter-word spaces are folded
 * into the run before them, so `runs.map(r => r.text).join('')` is exactly the
 * line's text and every character of it belongs to a run the engine can edit.
 */
export function lineModel(
  chars: PageChar[],
  words: { text: string; line_index: number; bbox: { x0: number; y0: number; x1: number; y1: number } }[],
  wordIndex: number,
): LineModel | null {
  const anchor = words[wordIndex];
  if (!anchor) return null;
  const lineWords = words
    .map((word, index) => ({ word, index }))
    .filter((entry) => entry.word.line_index === anchor.line_index)
    .sort((a, b) => a.word.bbox.x0 - b.word.bbox.x0);
  if (lineWords.length === 0) return null;

  const inside = (char: PageChar, box: typeof anchor.bbox) => {
    const cx = (char.bbox[0] + char.bbox[2]) / 2;
    const cy = (char.bbox[1] + char.bbox[3]) / 2;
    return cx >= box.x0 - 0.5 && cx <= box.x1 + 0.5 && cy >= box.y0 - 0.5 && cy <= box.y1 + 0.5;
  };

  const runs: TextRun[] = [];
  const charAt: number[] = [];
  let text = '';
  const rect = { x0: Infinity, y0: Infinity, x1: -Infinity, y1: -Infinity };

  lineWords.forEach((entry, position) => {
    /* Spaces between words are ours to place: any the engine sends as their own
       character are dropped here and put back once, between the words. */
    const own = chars
      .filter(
        (char) => !isBreak(char) && char.text.trim() !== '' && inside(char, entry.word.bbox),
      )
      .sort((a, b) => a.index - b.index);
    /* One span per stretch of one style inside one word. A word drawn in two styles
       is two spans and stays two writes, so no range this module sends ever crosses
       a word boundary. */
    let group: PageChar[] = [];
    const flush = () => {
      if (group.length === 0) return;
      const style = styleOf(group[0]);
      const span: TextSpan = {
        start: group[0].index,
        end: group[group.length - 1].index + 1,
        text: group.map((char) => char.text).join(''),
      };
      const last = runs[runs.length - 1];
      const same =
        last &&
        last.end === span.start &&
        last.style.font === style.font &&
        Math.abs(last.style.fontSize - style.fontSize) < 0.01 &&
        last.style.color === style.color;
      if (same) {
        last.end = span.end;
        last.text += span.text;
        last.spans.push(span);
      } else {
        runs.push({ start: span.start, end: span.end, text: span.text, style, spans: [span] });
      }
      group = [];
    };
    for (const char of own) {
      if (group.length > 0) {
        const first = styleOf(group[0]);
        const style = styleOf(char);
        if (
          first.font !== style.font ||
          Math.abs(first.fontSize - style.fontSize) >= 0.01 ||
          first.color !== style.color
        ) {
          flush();
        }
      }
      group.push(char);
      text += char.text;
      charAt.push(char.index);
      rect.x0 = Math.min(rect.x0, char.bbox[0]);
      rect.y0 = Math.min(rect.y0, char.bbox[1]);
      rect.x1 = Math.max(rect.x1, char.bbox[2]);
      rect.y1 = Math.max(rect.y1, char.bbox[3]);
    }
    flush();
    if (position < lineWords.length - 1) {
      /* The space between two words belongs to the run before it, and to the word
         it follows: it is the one place the line the editor shows is longer than
         the characters the page holds. */
      const last = runs[runs.length - 1];
      if (last) {
        last.text += ' ';
        const tail = last.spans[last.spans.length - 1];
        if (tail) tail.spaceAfter = true;
      }
      text += ' ';
      charAt.push(-1);
    }
  });

  if (runs.length === 0 || !Number.isFinite(rect.x0)) return null;
  return { runs, text, charAt, rect };
}

export type EditCall = {
  /** The page characters this call covers, end exclusive. */
  start: number;
  end: number;
  /** What the page should say there. Empty means the characters go. */
  text: string;
  /** What the page says there now. */
  oldText: string;
  /** True when this call removes the characters instead of rewriting them. */
  remove?: boolean;
};

export type EditPlan = {
  /** One entry per word that has to be written or removed, in page order. */
  calls: EditCall[];
  /** Set when the edit cannot be expressed as one call per word. */
  refusal: string | null;
};

/**
 * Split one edited line back into per-word writes.
 *
 * A call covers one span, never two: the page has no space characters, so the line
 * the editor shows is longer than the characters behind it, and a range that spans
 * words would carry a length the page does not have. Writing one word at a time
 * keeps every range the length of the text sent for it, which is what makes the
 * indices after a write predictable.
 *
 * A word whose new text is empty is a removal, not a write: the engine takes no
 * empty text, so it goes to the delete path.
 */
export function splitLineEdit(runs: TextRun[], newText: string, cannotEmpty: string): EditPlan {
  const oldText = runs.map((run) => run.text).join('');
  if (newText === oldText) return { calls: [], refusal: null };
  if (newText.trim() === '') return { calls: [], refusal: cannotEmpty };

  const spans = runs.flatMap((run) => run.spans);
  if (spans.length === 0) return { calls: [], refusal: null };
  const oldWords = spans.map((span) => span.text);
  const newWords = newText.split(/\s+/).filter((word) => word.length > 0);

  /* The same number of words on both sides: the line was edited word by word, so
     each word is compared with the word in its own place. Every call then carries
     that word's own text, which is the only shape in which a range and the text
     sent for it have the same meaning. */
  if (oldWords.length === newWords.length) {
    const calls: EditCall[] = [];
    for (let at = 0; at < oldWords.length; at += 1) {
      if (oldWords[at] === newWords[at]) continue;
      calls.push({
        start: spans[at].start,
        end: spans[at].end,
        text: newWords[at],
        oldText: oldWords[at],
        remove: newWords[at].length === 0,
      });
    }
    return { calls, refusal: null };
  }

  /* A different number of words: a space was typed or deleted, or a word was
     inserted. Align the two lists at both ends - the words that did not change are
     the same words in the same order - so the difference is one stretch in the
     middle. The stretch is written into the first span it covers, and the spans
     after it are removed, which is what the page has to do to change the number of
     words on a line. */
  let head = 0;
  while (head < oldWords.length && head < newWords.length && oldWords[head] === newWords[head]) {
    head += 1;
  }
  let tail = 0;
  while (
    tail < oldWords.length - head &&
    tail < newWords.length - head &&
    oldWords[oldWords.length - 1 - tail] === newWords[newWords.length - 1 - tail]
  ) {
    tail += 1;
  }
  const oldEnd = oldWords.length - tail;
  const newEnd = newWords.length - tail;
  const replacement = newWords.slice(head, newEnd).join(' ');

  const calls: EditCall[] = [];
  /* Nothing to remove on the old side: this is a pure insertion, so it is written
     into the word before it (or the first word when it goes at the front). */
  const insertOnly = oldEnd <= head;
  const firstAt = insertOnly && head > 0 ? head - 1 : Math.min(head, spans.length - 1);
  const firstText = insertOnly
    ? head > 0
      ? `${oldWords[head - 1]} ${replacement}`.trim()
      : `${replacement} ${oldWords[0]}`.trim()
    : replacement;
  if (firstText !== oldWords[firstAt]) {
    calls.push({
      start: spans[firstAt].start,
      end: spans[firstAt].end,
      text: firstText,
      oldText: oldWords[firstAt],
      remove: firstText.length === 0,
    });
  }
  for (let at = Math.max(firstAt + 1, insertOnly ? head : head + 1); at < oldEnd; at += 1) {
    if (oldWords[at].length === 0) continue;
    calls.push({
      start: spans[at].start,
      end: spans[at].end,
      text: '',
      oldText: oldWords[at],
      remove: true,
    });
  }
  return { calls, refusal: null };
}

/* ------------------------------------------------------- writing a whole box */

/** One line of the box being edited: its runs, its text, and where it sits. */
export type EditBand = {
  runs: TextRun[];
  value: string;
  rect: { x0: number; y0: number; x1: number; y1: number };
  line: number;
};

export type BoxPlan = {
  /** Every write the box needs, in page order. */
  calls: EditCall[];
  /** Set when one line cannot be written, which refuses the whole box. */
  refusal: string | null;
};

/**
 * What the box holds now against what it should hold, word by word.
 *
 * A box is written whole or not at all, so every line is planned before anything is
 * sent: one refusal anywhere refuses the box. The spans come from the page, so a
 * plan is only right while they still describe the page's own characters, which is
 * what `applyCalls` keeps true after every write.
 */
export function planBoxEdit(bands: EditBand[], value: string, cannotEmpty: string): BoxPlan {
  const lines = value.split('\n');
  const calls: EditCall[] = [];
  for (let at = 0; at < bands.length; at += 1) {
    const plan = splitLineEdit(bands[at].runs, lines[at] ?? '', cannotEmpty);
    if (plan.refusal) return { calls: [], refusal: plan.refusal };
    calls.push(...plan.calls);
  }
  return { calls, refusal: null };
}

/**
 * The box after those writes have landed.
 *
 * A call replaces the characters it covers with its own text, so the characters
 * after it move by the length it added or took away - exactly, because a call
 * covers one word and its text is the text that word now has. Without this the
 * second delete of a fast Backspace would be planned against the page as it was
 * before the first one, and the engine would either refuse the range or write over
 * a neighbour.
 *
 * A call that matches no span is not a write this box can carry, and it is ignored
 * rather than shifting text by a guess.
 */
export function applyCalls(bands: EditBand[], calls: EditCall[]): EditBand[] {
  type Slot = { band: number; style: TextStyle; span: TextSpan };
  const slots: Slot[] = [];
  bands.forEach((band, at) => {
    band.runs.forEach((run) => {
      run.spans.forEach((span) => slots.push({ band: at, style: run.style, span: { ...span } }));
    });
  });
  const ordered = [...calls].sort((a, b) => a.start - b.start);
  let shift = 0;
  for (const call of ordered) {
    const start = call.start + shift;
    const index = slots.findIndex((slot) => slot.span.start === start);
    if (index < 0) continue;
    const length = call.remove ? 0 : Array.from(call.text).length;
    const delta = length - (slots[index].span.end - slots[index].span.start);
    if (call.remove) slots.splice(index, 1);
    else slots[index].span = { ...slots[index].span, end: start + length, text: call.text };
    for (let at = call.remove ? index : index + 1; at < slots.length; at += 1) {
      slots[at].span.start += delta;
      slots[at].span.end += delta;
    }
    shift += delta;
  }
  return bands.map((band, at) => {
    const runs: TextRun[] = [];
    for (const slot of slots) {
      if (slot.band !== at) continue;
      const span = slot.span;
      const last = runs[runs.length - 1];
      if (last && last.end === span.start && sameStyle(last.style, slot.style)) {
        last.end = span.end;
        last.text += span.text + (span.spaceAfter ? ' ' : '');
        last.spans.push(span);
      } else {
        runs.push({
          start: span.start,
          end: span.end,
          text: span.text + (span.spaceAfter ? ' ' : ''),
          style: slot.style,
          spans: [span],
        });
      }
    }
    return { ...band, runs, value: runs.map((run) => run.text).join('') };
  });
}

function sameStyle(first: TextStyle, second: TextStyle): boolean {
  return (
    first.font === second.font &&
    Math.abs(first.fontSize - second.fontSize) < 0.01 &&
    first.color === second.color
  );
}

/** The page characters a box covers once its lines are where `applyCalls` put them. */
export function boxRange(
  bands: EditBand[],
): { start: number; end: number } | null {
  const first = bands[0]?.runs[0];
  const lastBand = bands[bands.length - 1];
  const last = lastBand?.runs[lastBand.runs.length - 1];
  if (!first || !last) return null;
  return { start: first.start, end: last.end };
}

/** Verify projected indices against fresh extraction before reusing them to write.
 * Display spaces can be synthetic, so check the glyphs and the line coordinates. */
export function rangesMatchPage(bands: EditBand[], chars: PageChar[]): boolean {
  const compact = (text: string) => text.replace(/\s/g, '');
  return bands.every((band) => band.runs.every((run) => {
    const glyphs = chars.filter((char) => char.index >= run.start && char.index < run.end && compact(char.text));
    return glyphs.length > 0 && compact(glyphs.map((char) => char.text).join('')) === compact(run.text) &&
      glyphs.every(({ bbox }) => (bbox[1] + bbox[3]) / 2 >= band.rect.y0 - 2 &&
        (bbox[1] + bbox[3]) / 2 <= band.rect.y1 + 2);
  }));
}
