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

export type TextRun = {
  /** Character indices on the page, end exclusive. */
  start: number;
  end: number;
  text: string;
  style: TextStyle;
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
    } else {
      current = { start: char.index, end: char.index + 1, text: char.text, style };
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
    for (const char of own) {
      const style = styleOf(char);
      const last = runs[runs.length - 1];
      const same =
        last &&
        last.style.font === style.font &&
        Math.abs(last.style.fontSize - style.fontSize) < 0.01 &&
        last.style.color === style.color;
      if (same) {
        last.end = char.index + 1;
        last.text += char.text;
      } else {
        runs.push({ start: char.index, end: char.index + 1, text: char.text, style });
      }
      text += char.text;
      charAt.push(char.index);
      rect.x0 = Math.min(rect.x0, char.bbox[0]);
      rect.y0 = Math.min(rect.y0, char.bbox[1]);
      rect.x1 = Math.max(rect.x1, char.bbox[2]);
      rect.y1 = Math.max(rect.y1, char.bbox[3]);
    }
    if (position < lineWords.length - 1) {
      /* The space between two words belongs to the run before it. */
      const last = runs[runs.length - 1];
      if (last) last.text += ' ';
      text += ' ';
      charAt.push(-1);
    }
  });

  if (runs.length === 0 || !Number.isFinite(rect.x0)) return null;
  return { runs, text, charAt, rect };
}

export type EditPlan = {
  /** One entry per run that has to be written. */
  calls: { start: number; end: number; text: string; oldText: string }[];
  /** Set when the edit cannot be expressed as one call per run. */
  refusal: string | null;
};

/**
 * Split one edited line back into per-run writes. The changed span lands in the
 * first run it touches; later runs lose only the part it covered. An edit that
 * would empty a run cannot be written, because the engine takes no empty text,
 * so it is refused before anything is sent.
 */
export function splitLineEdit(
  runs: TextRun[],
  newText: string,
  cannotEmpty: string,
): EditPlan {
  const oldText = runs.map((run) => run.text).join('');
  if (newText === oldText) return { calls: [], refusal: null };

  let prefix = 0;
  while (prefix < oldText.length && prefix < newText.length && oldText[prefix] === newText[prefix]) {
    prefix += 1;
  }
  let suffix = 0;
  while (
    suffix < oldText.length - prefix &&
    suffix < newText.length - prefix &&
    oldText[oldText.length - 1 - suffix] === newText[newText.length - 1 - suffix]
  ) {
    suffix += 1;
  }
  const inserted = newText.slice(prefix, newText.length - suffix);
  const changeEnd = oldText.length - suffix;

  const calls: EditPlan['calls'] = [];
  let cursor = 0;
  let placed = false;
  for (const run of runs) {
    const from = cursor;
    const to = cursor + run.text.length;
    cursor = to;
    /* An insertion exactly at a run's boundary touches that run: without this,
       typing at the very end of a line would be dropped on the floor. */
    const atBoundary = inserted.length > 0 && !placed && from <= prefix && to >= prefix;
    const overlaps = (from < changeEnd && to > prefix) || atBoundary;
    if (!overlaps) continue;
    const keepLeft = run.text.slice(0, Math.max(0, prefix - from));
    const keepRight = run.text.slice(Math.max(0, changeEnd - from));
    const next = keepLeft + (placed ? '' : inserted) + keepRight;
    placed = true;
    if (next === run.text) continue;
    if (next.length === 0) return { calls: [], refusal: cannotEmpty };
    calls.push({ start: run.start, end: run.end, text: next, oldText: run.text });
  }
  return { calls, refusal: null };
}