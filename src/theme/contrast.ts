/* ==========================================================================
   Contrast, measured rather than eyeballed
   --------------------------------------------------------------------------
   WCAG 2.1 relative luminance and the contrast ratio it feeds. The audit
   (`npm run theme:audit`) walks TEXT_PAIRS for every preset and fails when a
   pair lands under its floor, so a dark preset cannot quietly make the
   Arabic note text unreadable.

   Alpha matters here: several surfaces are translucent (surface-glass sits
   over the ground, accent-soft over a panel). A pair is measured on the
   colour the eye actually sees, so translucent layers are composited over
   the surface behind them before the ratio is taken.
   ========================================================================== */

export interface Rgba {
  r: number;
  g: number;
  b: number;
  a: number;
}

const NAMED: Record<string, string> = {
  white: '#ffffff',
  black: '#000000',
  transparent: 'rgba(0, 0, 0, 0)',
};

/** Read a CSS colour: #rgb, #rrggbb, rgb(), rgba(), or a named shorthand. */
export function parseColour(input: string): Rgba | null {
  const value = NAMED[input.trim().toLowerCase()] ?? input.trim();
  const hex = value.match(/^#([0-9a-f]{3,8})$/i);
  if (hex) {
    let h = hex[1];
    if (h.length === 3) h = h.split('').map((c) => c + c).join('');
    if (h.length === 4) h = h.split('').map((c) => c + c).join('');
    const [r, g, b, a] = [0, 2, 4, 6].map((i) =>
      i < h.length ? parseInt(h.slice(i, i + 2), 16) : 255,
    );
    return { r, g, b, a: h.length === 8 ? a / 255 : 1 };
  }
  const fn = value.match(/^rgba?\(([^)]+)\)$/i);
  if (fn) {
    const parts = fn[1].split(/[,/\s]+/).filter(Boolean).map(Number);
    if (parts.length >= 3 && parts.slice(0, 3).every((n) => Number.isFinite(n))) {
      return { r: parts[0], g: parts[1], b: parts[2], a: parts[3] ?? 1 };
    }
  }
  return null;
}

/** `top` laid over `under`, as the eye sees it. */
export function composite(top: Rgba, under: Rgba): Rgba {
  const a = top.a + under.a * (1 - top.a);
  if (a === 0) return { r: 0, g: 0, b: 0, a: 0 };
  const mix = (t: number, u: number) => (t * top.a + u * under.a * (1 - top.a)) / a;
  return { r: mix(top.r, under.r), g: mix(top.g, under.g), b: mix(top.b, under.b), a };
}

function channel(value: number): number {
  const c = value / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

export function luminance(colour: Rgba): number {
  return 0.2126 * channel(colour.r) + 0.7152 * channel(colour.g) + 0.0722 * channel(colour.b);
}

/** WCAG 2.1 contrast ratio between two opaque colours, 1 to 21. */
export function ratio(a: Rgba, b: Rgba): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

export type PairRole =
  | 'body'
  | 'large'
  | 'ui'
  | 'decorative';

export interface ContrastPair {
  /** What the pair is, in words, for the report. */
  what: string;
  /** Token name for the foreground. */
  fg: string;
  /** Token name for the background. */
  bg: string;
  /** Token laid over the background before measuring, when the surface is translucent. */
  over?: string;
  role: PairRole;
  /** The floor this pair has to clear. */
  min: number;
}

const TEXT_TOKENS = ['text-primary', 'text-secondary', 'text-muted', 'text-faint'];
const SURFACE_TOKENS = [
  'bg-app',
  'bg-stage',
  'surface-1',
  'surface-2',
  'surface-3',
  'surface-hover',
  'surface-sunken',
];

function textPairs(): ContrastPair[] {
  const out: ContrastPair[] = [];
  for (const fg of TEXT_TOKENS) {
    for (const bg of SURFACE_TOKENS) {
      out.push({ what: `${fg} on ${bg}`, fg, bg, role: 'body', min: 4.5 });
    }
    /* The floating bars are translucent; measure them over the ground. */
    out.push({ what: `${fg} on surface-glass over bg-app`, fg, bg: 'bg-app', over: 'surface-glass', role: 'body', min: 4.5 });
  }
  return out;
}

/**
 * Every pair the app actually paints, with the floor each one has to clear.
 * Body text is 4.5:1 (WCAG 2.1 AA, 1.4.3). Large text and UI glyphs are 3:1
 * (1.4.11), but the app has no text large enough to claim the large-text
 * exemption, so everything readable is held to 4.5:1.
 */
export const TEXT_PAIRS: ContrastPair[] = [
  ...textPairs(),
  { what: 'text-on-accent on accent', fg: 'text-on-accent', bg: 'accent', role: 'body', min: 4.5 },
  { what: 'accent on surface-1', fg: 'accent', bg: 'surface-1', role: 'body', min: 4.5 },
  { what: 'accent on bg-app', fg: 'accent', bg: 'bg-app', role: 'body', min: 4.5 },
  /* The app mark: the glyph on its chip, and the chip on the bar it sits on. */
  { what: 'brand on brand-soft over surface-sunken', fg: 'brand', bg: 'surface-sunken', over: 'brand-soft', role: 'ui', min: 4.5 },
  { what: 'brand on surface-sunken', fg: 'brand', bg: 'surface-sunken', role: 'ui', min: 4.5 },
  { what: 'accent-contrast on surface-1', fg: 'accent-contrast', bg: 'surface-1', role: 'body', min: 4.5 },
  { what: 'accent-contrast on surface-2', fg: 'accent-contrast', bg: 'surface-2', role: 'body', min: 4.5 },
  ...(['note', 'highlight', 'question'] as const).flatMap((kind) =>
    ['surface-1', 'surface-2', 'bg-app'].map((bg) => ({
      what: `kind-${kind}-text on ${bg}`,
      fg: `kind-${kind}-text`,
      bg,
      role: 'body' as PairRole,
      min: 4.5,
    })),
  ),
  ...(['danger', 'warn', 'ok'] as const).flatMap((signal) =>
    ['surface-1', 'surface-2'].map((bg) => ({
      what: `${signal}-text on ${bg}`,
      fg: `${signal}-text`,
      bg,
      role: 'body' as PairRole,
      min: 4.5,
    })),
  ),
];

export interface PairResult extends ContrastPair {
  ratio: number;
  pass: boolean;
  fgValue: string;
  bgValue: string;
}

/** Measure one pair against a token set. */
export function measurePair(
  tokens: Record<string, string>,
  pair: ContrastPair,
): PairResult | null {
  const fg = parseColour(tokens[pair.fg] ?? '');
  const base = parseColour(tokens[pair.bg] ?? '');
  if (!fg || !base) return null;
  let bg = base;
  if (pair.over) {
    const over = parseColour(tokens[pair.over] ?? '');
    if (!over) return null;
    bg = composite(over, base);
  }
  const seen = fg.a < 1 ? composite(fg, bg) : fg;
  const value = ratio(seen, bg);
  return {
    ...pair,
    ratio: value,
    pass: value >= pair.min,
    fgValue: tokens[pair.fg],
    bgValue: tokens[pair.bg],
  };
}

/** Every pair, measured, for one token set. */
export function auditTokens(tokens: Record<string, string>): PairResult[] {
  const out: PairResult[] = [];
  for (const pair of TEXT_PAIRS) {
    const result = measurePair(tokens, pair);
    if (result) out.push(result);
  }
  return out;
}

/** A ratio the way a report wants to read it: "5.12:1". */
export function contrastRatioLabel(value: number): string {
  return `${value.toFixed(2)}:1`;
}
