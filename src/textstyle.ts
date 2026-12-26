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
  /**
   * True when the page draws a space of its own right after this word, as one more
   * character in the text layer. A delete takes that space with the word it deletes
   * (`pieces_for_run` in the engine), so a removal has to name it: a range that stops
   * at the word leaves the editor counting one character fewer than the page lost, and
   * every range after it in the box lands one early.
   */
  spaceChar?: boolean;
  /**
   * A place on the line a word was deleted from, kept until the box closes. It has no
   * characters - the page no longer has any there - so it can never be written; it is
   * what keeps the gap the deleted word left in the box, so the word typed in its place
   * is separated from its neighbour instead of running into it.
   */
  hole?: boolean;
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
      /* The page's own space character, when it has one, is the character right after
         the word: `own` above keeps only the word's own glyphs. */
      const after = chars.find((char) => char.index === span.end);
      if (after && !isBreak(after) && after.text.trim() === '') span.spaceChar = true;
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
  /**
   * True when `end` is one past the span it names, over the page's own space
   * character: the engine takes that space with a deleted word, so a removal names it
   * rather than letting the page lose a character the plan did not count.
   */
  spaceEnd?: boolean;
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
export function splitLineEdit(
  runs: TextRun[],
  newText: string,
  cannotEmpty: string,
  cannotJoin = 'the page holds one space between two words, so two spaces in a row cannot be written',
  ambiguous = 'the line repeats a word in more than one style, so this edit could fall on either one',
  cannotRestyle = 'this word is drawn in two styles, and a write covers one of them, so it cannot be rewritten as one word',
  deleting = false,
): EditPlan {
  const oldText = runs.map((run) => run.text).join('');
  if (newText === oldText) return { calls: [], refusal: null };
  if (newText.trim() === '') return { calls: [], refusal: cannotEmpty };

  const spans = runs.flatMap((run) => run.spans);
  if (spans.length === 0) return { calls: [], refusal: null };
  const styles = runs.flatMap((run) => run.spans.map(() => run.style));
  const oldWords = pageWords(spans);
  if (oldWords.length === 0) return { calls: [], refusal: null };

  const edited = editedWords(newText, cannotJoin, deleting);
  if (edited.refusal) return { calls: [], refusal: edited.refusal };
  const newWords = edited.words;
  if (newWords.length === 0) return { calls: [], refusal: cannotEmpty };

  const aligned = alignWords(
    oldWords.map((word) => word.word),
    newWords,
  );

  /* A word that was removed, where the same word is still on the line in another
     style, is an edit that could have fallen on either of them. Nothing in the
     line says which, so it is refused instead of guessed: rewriting the wrong one
     moves a bold word into a plain one, which is exactly the damage this whole
     path exists to avoid. */
  for (const removed of aligned.removed) {
    const twins = aligned.pairs.filter(([kept]) => oldWords[kept].word === oldWords[removed].word);
    if (twins.length === 0) continue;
    const style = styles[oldWords[removed].span];
    if (twins.some(([kept]) => !sameStyle(styles[oldWords[kept].span], style))) {
      return { calls: [], refusal: ambiguous };
    }
  }

  /* What each old word's own range should say afterwards. A word keeps its range
     unless it was changed, removed, or an inserted word was attached to it. */
  const writes = new Map<number, string>();
  for (const [oldAt, newAt] of aligned.pairs) {
    if (oldWords[oldAt].word !== newWords[newAt]) writes.set(oldAt, newWords[newAt]);
  }
  for (const removed of aligned.removed) writes.set(removed, '');
  /* An inserted word is written into the word in front of it, so it takes that
     word's formatting: the page has one style per span and the insertion has no
     style of its own. At the front of the line there is no word in front, so it is
     written into the first word and takes the first word's formatting. */
  /* Where each inserted word is written.
   *
   * A stretch of removed words that the user replaced with the same number of words
   * is a replacement, and each new word goes into the range of the word it replaces.
   * Writing them all into the first one merges two spans into one: the second word
   * loses its own formatting, and the space between them is written as a literal
   * character into a span that may have no glyph for one. When the counts differ -
   * a backspace that joins two words into one, say - there is no such pairing, and
   * the new words go into the word in front of the stretch, in the order typed.
   */
  const byPlace = new Map<number, number[]>();
  for (const insertion of aligned.added) {
    const list = byPlace.get(insertion.before) ?? [];
    list.push(insertion.word);
    byPlace.set(insertion.before, list);
  }
  for (const [before, inserted] of byPlace) {
    const run: number[] = [];
    let at = before - 1;
    while (at >= 0 && aligned.removed.includes(at)) {
      run.unshift(at);
      at -= 1;
    }
    if (aligned.removed.includes(before)) run.push(before);
    if (run.length > 0 && inserted.length > 0) {
      /* As many words as there are ranges go into those ranges, one each: a two-word
         stretch replaced by two words keeps both spans and both styles. Anything left
         over is written into the last range it can reach, because the page has no
         more spans to put it in. */
      if (inserted.length <= run.length) {
        /* The first new word takes the first range - it is the one a backspace grew
           by swallowing its neighbour - and the words after it take the ranges at the
           end, so an edited last word keeps the style of the last word. */
        writes.set(run[0], newWords[inserted[0]]);
        const tail = inserted.length - 1;
        for (let k = 1; k <= tail; k += 1) {
          writes.set(run[run.length - tail + k - 1], newWords[inserted[k]]);
        }
      } else {
        for (let k = 0; k < run.length; k += 1) writes.set(run[k], newWords[inserted[k]]);
        const rest = inserted.slice(run.length).map((word) => newWords[word]);
        const last = run[run.length - 1];
        writes.set(last, [writes.get(last) ?? '', ...rest].filter((part) => part.length > 0).join(' '));
      }
      continue;
    }
    let host = before > 0 ? before - 1 : 0;
    while (host > 0 && aligned.removed.includes(host - 1)) host -= 1;
    const base = writes.get(host) ?? oldWords[host].word;
    const added = inserted.map((word) => newWords[word]);
    const parts = before > host ? [base, ...added] : [...added, base];
    writes.set(host, parts.filter((part) => part.length > 0).join(' '));
  }

  const calls: EditCall[] = [];
  for (const at of [...writes.keys()].sort((a, b) => a - b)) {
    const word = oldWords[at];
    const next = writes.get(at) ?? word.word;
    if (next === word.word) continue;
    /* A word the file draws in two styles is one word on the page and two spans in
       the stream, and a write covers one span. Rewriting it would have to move the
       other span's characters, so it is refused rather than written as one style. */
    if (word.endSpan !== word.span) return { calls: [], refusal: cannotRestyle };
    const span = spans[word.span];
    const remove = next.length === 0;
    /* A removal names the page's space after the word as well: the engine takes it
       with the word, and a range that stops short of it leaves this module's count of
       the page one character ahead of the page. */
    const spaceEnd =
      remove && word.to === Array.from(span.text).length && span.spaceChar === true;
    calls.push({
      start: span.start + word.from,
      end: span.start + word.to + (spaceEnd ? 1 : 0),
      text: next,
      oldText: word.word,
      remove,
      ...(spaceEnd ? { spaceEnd: true } : {}),
    });
  }
  return { calls, refusal: null };
}

/** One word of the page's own text, and where it sits inside its span. */
type PageWord = {
  word: string;
  /** Index of the span this word starts in. */
  span: number;
  /**
   * Index of the span this word ends in. A word drawn in two styles - a bold "Re"
   * followed by a plain "join" with no space between them - is one word on the page
   * and two spans in the file, and the page's line shows it as one word.
   */
  endSpan: number;
  /** Code points from the start of the first span to the start of the word. */
  from: number;
  /** Code points from the start of the last span to the end of the word. */
  to: number;
};

/**
 * The page's words, each with its own range inside the span it is drawn from.
 *
 * A span is usually one word, but not always: a file can draw several words inside
 * one text-showing operator, and then the span carries the space as well. Keeping
 * the offset of each word means an edit lands on the word it names, not on the
 * whole span around it.
 */
function pageWords(spans: TextSpan[]): PageWord[] {
  const perSpan: PageWord[][] = spans.map((span, at) => {
    const words: PageWord[] = [];
    const chars = Array.from(span.text);
    let from = -1;
    for (let i = 0; i <= chars.length; i += 1) {
      /* Only a plain space and a tab separate words. A non-breaking space is a
         character the page draws, so it stays inside the word it belongs to. */
      const separator = i === chars.length || chars[i] === ' ' || chars[i] === '\t';
      if (separator) {
        if (from >= 0) {
          words.push({ word: chars.slice(from, i).join(''), span: at, endSpan: at, from, to: i });
          from = -1;
        }
      } else if (from < 0) {
        from = i;
      }
    }
    return words;
  });
  /* A span with no space after it runs straight into the next one, so the word it
     ends with is the word the next span starts with. Left apart, a word drawn in two
     styles looks like two words, and an edit of another word rewrites it: a "Rejoin"
     with a bold "Re" is written all bold and the "join" is removed.

     `spaceAfter` is only ever set to true, by `lineModel`, on the last span before a
     space; every other span leaves it undefined. Testing for `false` therefore never
     matched a line the product builds, and only a hand-written fixture could make it
     work. The chain is followed with a loop, because a word can be drawn in three
     styles or more. */
  const out: PageWord[] = [];
  perSpan.forEach((words, at) => {
    if (words.length === 0) return;
    const before = spans[at - 1];
    const previous = out[out.length - 1];
    const runsOn =
      at > 0 &&
      previous !== undefined &&
      before !== undefined &&
      previous.endSpan === at - 1 &&
      previous.to === Array.from(before.text).length &&
      !before.spaceAfter &&
      before.text.trim() !== '';
    if (runsOn) {
      const first = words[0];
      previous.word += first.word;
      previous.endSpan = first.endSpan;
      previous.to = first.to;
      out.push(...words.slice(1));
      return;
    }
    out.push(...words);
  });
  return out;
}

/**
 * The words of the line the editor shows, or the reason they cannot be written.
 *
 * The page draws the space between two words as a gap, not as a character, so there
 * is nowhere for a second space to go. Two spaces in a row are refused rather than
 * quietly collapsed: collapsing them would change what was typed without saying so.
 */
function editedWords(
  text: string,
  doubleSpace: string,
  deleting = false,
): { words: string[]; refusal: string | null } {
  const words: string[] = [];
  let at = 0;
  while (at < text.length) {
    while (at < text.length && (text[at] === ' ' || text[at] === '\t')) at += 1;
    if (at >= text.length) break;
    const from = at;
    while (at < text.length && text[at] !== ' ' && text[at] !== '\t') at += 1;
    words.push(text.slice(from, at));
    let spaces = 0;
    while (at < text.length && (text[at] === ' ' || text[at] === '\t')) {
      at += 1;
      spaces += 1;
    }
    /* Two spaces in a row are two gaps, and the page holds one. A deletion is the one
       case where the second space is not something he typed: taking a word out from
       between two words leaves the space on either side of it, and the page's answer is
       one gap. Refusing there refused every deletion of a word that had a word on each
       side of it, which is the edit this whole path exists for. */
    if (spaces > 1 && at < text.length && !deleting) return { words, refusal: doubleSpace };
  }
  return { words, refusal: null };
}

type Alignment = {
  /** Old word index and the new word index it became, where the text is the same. */
  pairs: Array<[number, number]>;
  /** Old words with nothing on the new side. */
  removed: number[];
  /** New words with nothing on the old side, and the old word they go in front of. */
  added: Array<{ before: number; word: number }>;
};

/**
 * Match the words that did not change, and leave the rest as insertions and
 * removals.
 *
 * Comparing word by word by position is what rewrites words nobody touched: with
 * "a b c" edited to "x a b" every position differs, so every word is rewritten and
 * the formatting of "a" and "b" moves onto words they never belonged to. The
 * longest common subsequence keeps the words that are still the same words, so the
 * edit is one insertion and one removal.
 *
 * A tie between removing and inserting is settled by removing, which keeps the
 * change at the end of the stretch rather than at its start.
 */
function alignWords(oldWords: string[], newWords: string[]): Alignment {
  const n = oldWords.length;
  const m = newWords.length;
  const table: number[][] = [];
  for (let i = 0; i <= n; i += 1) table.push(new Array<number>(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i -= 1) {
    for (let j = m - 1; j >= 0; j -= 1) {
      table[i][j] =
        oldWords[i] === newWords[j]
          ? table[i + 1][j + 1] + 1
          : Math.max(table[i + 1][j], table[i][j + 1]);
    }
  }
  const pairs: Array<[number, number]> = [];
  const removed: number[] = [];
  const added: Array<{ before: number; word: number }> = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (oldWords[i] === newWords[j]) {
      pairs.push([i, j]);
      i += 1;
      j += 1;
      continue;
    }
    if (table[i + 1][j] >= table[i][j + 1]) {
      removed.push(i);
      i += 1;
    } else {
      added.push({ before: i, word: j });
      j += 1;
    }
  }
  while (i < n) {
    removed.push(i);
    i += 1;
  }
  while (j < m) {
    added.push({ before: n, word: j });
    j += 1;
  }
  return { pairs, removed, added };
}

/** One call, with the range it really covers once the calls before it are done. */
export type PlacedCall = {
  start: number;
  end: number;
  text: string;
  remove: boolean;
};

/**
 * The plan's calls with their ranges counted forward.
 *
 * Each call is written against the page as it was before the edit started, and every
 * call before it moved the characters after it by exactly what it added or took
 * away. The amount is counted in code points, because the page counts characters:
 * an emoji is one character to the page and two units to JavaScript, and counting
 * units would put every range after it off by one.
 */
export function placeCalls(calls: EditCall[]): PlacedCall[] {
  let shift = 0;
  return calls.map((call) => {
    const start = call.start + shift;
    const end = call.end + shift;
    const length = call.remove ? 0 : Array.from(call.text).length;
    shift += length - (end - start);
    return { start, end, text: call.text, remove: Boolean(call.remove) };
  });
}

/** One step of a plan, in the shape the engine's apply_plan takes. */
export type PlanStep =
  | { kind: 'delete'; ranges: Array<{ start: number; end: number }> }
  | { kind: 'edit'; ranges: Array<{ start: number; end: number; new_text: string }> };

/**
 * The placed calls as one plan: a delete and the write that follows it are one
 * action, and the engine applies them on a scratch copy and replaces the file once.
 *
 * The ranges are the placed ones, so each step is counted against the page as the
 * steps before it left it - which is what applying them in order does.
 */
export function planSteps(calls: PlacedCall[]): PlanStep[] {
  return calls.map((call) =>
    call.remove
      ? { kind: 'delete' as const, ranges: [{ start: call.start, end: call.end }] }
      : {
          kind: 'edit' as const,
          ranges: [{ start: call.start, end: call.end, new_text: call.text }],
        },
  );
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
export function planBoxEdit(
  bands: EditBand[],
  value: string,
  cannotEmpty: string,
  deleting = false,
): BoxPlan {
  const lines = value.split('\n');
  const calls: EditCall[] = [];
  for (let at = 0; at < bands.length; at += 1) {
    const plan = splitLineEdit(bands[at].runs, lines[at] ?? '', cannotEmpty, undefined, undefined, undefined, deleting);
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
    const end = call.end + shift;
    /* A call covers a word, and a word is usually a whole span but not always, so
       the slot is the span that contains the range rather than the span that starts
       at it. A removal may name one character past its span - the page's own space,
       which the engine takes with the word - and that character belongs to no span. */
    const over = call.remove && call.spaceEnd ? 1 : 0;
    const index = slots.findIndex((slot) =>
      slot.span.start <= start && end - over <= slot.span.end && end <= slot.span.end + over,
    );
    if (index < 0) continue;
    const slot = slots[index];
    const span = slot.span;
    const length = call.remove ? 0 : Array.from(call.text).length;
    const delta = length - (end - start);
    const chars = Array.from(span.text);
    const left = start - span.start;
    const right = end - span.start;
    const pieces: Slot[] = [];
    if (left > 0) {
      pieces.push({
        band: slot.band,
        style: slot.style,
        span: { start: span.start, end: start, text: chars.slice(0, left).join(''), spaceAfter: false },
      });
    }
    if (length > 0) {
      pieces.push({
        band: slot.band,
        style: slot.style,
        span: {
          start,
          end: start + length,
          text: call.text,
          spaceAfter: span.spaceAfter && end === span.end,
        },
      });
    }
    if (end < span.end) {
      pieces.push({
        band: slot.band,
        style: slot.style,
        span: {
          start: start + length,
          end: span.end + delta,
          text: chars.slice(right).join(''),
          spaceAfter: span.spaceAfter,
        },
      });
    }
    /* The word is gone and the gap it left is not: a hole stays where it was, so the
       next word typed there is written as a word of its own and not run into the one
       after it. A hole at the front of a line owns the gap, because no word is left in
       the box to carry it. */
    if (call.remove && left === 0 && end >= span.end) {
      pieces.push({
        band: slot.band,
        style: slot.style,
        span: {
          start,
          end: start,
          text: '',
          hole: true,
          /* The hole keeps the gap the word left: the page holds one gap where the
             word was, and the box has to show room for a word to be typed into it, on
             both sides. At the front of a line there is no word before it, so the gap
             it keeps is the only one. */
          spaceAfter: Boolean(span.spaceAfter),
        },
      });
    }
    slots.splice(index, 1, ...pieces);
    for (let at = index + pieces.length; at < slots.length; at += 1) {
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

/**
 * How many words a nudge would land on top of.
 *
 * A move is his to make, and landing a line on another line is legal - but it costs
 * the page its text order: search and copy start reporting the two lines interleaved,
 * and nothing on the page looks wrong. So the app says it before the write, in one
 * sentence, rather than refusing or staying quiet.
 */
export function nudgeOverlap(
  words: { bbox: { x0: number; y0: number; x1: number; y1: number }; text: string }[],
  rect: { x0: number; y0: number; x1: number; y1: number },
  dx: number,
  dy: number,
): number {
  const moved = { x0: rect.x0 + dx, y0: rect.y0 + dy, x1: rect.x1 + dx, y1: rect.y1 + dy };
  let hits = 0;
  for (const word of words) {
    if (!word.text.trim()) continue;
    const box = word.bbox;
    /* A word that is already inside the selection travels with it. */
    const inside =
      box.x0 >= rect.x0 - 0.5 && box.x1 <= rect.x1 + 0.5 && box.y0 >= rect.y0 - 0.5 && box.y1 <= rect.y1 + 0.5;
    if (inside) continue;
    const across = box.x1 > moved.x0 + 0.5 && box.x0 < moved.x1 - 0.5;
    const down = box.y1 > moved.y0 + 0.5 && box.y0 < moved.y1 - 0.5;
    if (across && down) hits += 1;
  }
  return hits;
}

/**
 * The ranges one empty box needs: one per line it covers.
 *
 * A line's words sit in one span each, and the page draws a space of its own between
 * them. A batch of one range per word is not a delete the engine will serve: each of
 * those ranges takes the page's trailing space with it, so the spans the batch records
 * for two consecutive words touch, and the batch is refused as overlapping ranges -
 * after the words have already gone, one keystroke at a time, which is the red box he
 * saw on a line he had just cleared. One range over the whole line is the shape the
 * page's own delete uses, and the engine serves it.
 *
 * A line the box has already emptied holds holes and no characters; it needs no call at
 * all, so it contributes no range.
 */
export function emptyBoxRanges(bands: EditBand[]): { start: number; end: number }[] {
  const out: { start: number; end: number }[] = [];
  for (const band of bands) {
    const live = band.runs.flatMap((run) => run.spans).filter((span) => !span.hole);
    if (live.length === 0) continue;
    out.push({
      start: Math.min(...live.map((span) => span.start)),
      end: Math.max(...live.map((span) => span.end)),
    });
  }
  return out;
}

/** Verify projected indices against fresh extraction before reusing them to write.
 * Display spaces can be synthetic, so check the glyphs and the line coordinates.
 *
 * A hole is the place a deleted word was, which the box keeps until it closes so a
 * word typed there does not run into its neighbour. The page has no characters
 * there, so the one span that may cover nothing is the one that says it is a hole -
 * `hole` is set when the hole is made, never read back off an empty span. A span with
 * no glyphs that is not marked is still a run the page has lost, and it still fails;
 * so does a run whose characters have moved by one. */
export function rangesMatchPage(bands: EditBand[], chars: PageChar[]): boolean {
  const compact = (text: string) => text.replace(/\s/g, '');
  const onBand = (glyphs: PageChar[], band: EditBand) =>
    glyphs.every(({ bbox }) => (bbox[1] + bbox[3]) / 2 >= band.rect.y0 - 2 &&
      (bbox[1] + bbox[3]) / 2 <= band.rect.y1 + 2);
  return bands.every((band) => band.runs.every((run) => {
    const spans: TextSpan[] = run.spans.length > 0 ? run.spans : [run];
    return spans.every((span) => {
      if (span.hole) return true;
      const glyphs = chars.filter(
        (char) => char.index >= span.start && char.index < span.end && compact(char.text),
      );
      return glyphs.length > 0 && compact(glyphs.map((char) => char.text).join('')) === compact(span.text) &&
        onBand(glyphs, band);
    });
  }));
}
