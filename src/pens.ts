import type { Rgb } from './bridge';

/** A pen draws thin and opaque; a highlighter draws wide and light. */
export type PenKind = 'pen' | 'highlighter';

/**
 * One tool configuration: what the pen is, not just its colour. Saved presets,
 * the three quick slots and the favourites list all hold these.
 */
export type Preset = {
  id: string;
  kind: PenKind;
  /** CSS hex, e.g. #c8862b. */
  colour: string;
  /** Stroke width in PDF points. */
  size: number;
  /** 0..1. Kept in the model; see the note in the palette about export. */
  opacity: number;
};

/** The live state of one kind: what the next stroke of that kind will be. */
export type PenState = {
  kind: PenKind;
  colour: string;
  size: number;
  opacity: number;
};

export type PenBook = Record<PenKind, PenState>;

/** Sane widths per kind, in PDF points. */
export const SIZE_LIMITS: Record<PenKind, { min: number; max: number; step: number }> = {
  pen: { min: 0.6, max: 12, step: 0.1 },
  highlighter: { min: 6, max: 48, step: 0.5 },
};

export const DEFAULT_PENS: PenBook = {
  pen: { kind: 'pen', colour: '#1d2430', size: 2.2, opacity: 1 },
  highlighter: { kind: 'highlighter', colour: '#f2c94c', size: 14, opacity: 0.35 },
};

/**
 * The three tips, in the order the palette shows them. A tip is a tool
 * configuration, not a fourth backend kind: the pencil and the pen both draw
 * with kind 'pen' at different widths, and the marker is the highlighter, which
 * goes through add_stroke with kind 'highlighter' and its alpha. A quick slot
 * stores kind + colour + size + opacity, so it brings the tip back with it.
 */
export type TipId = 'pencil' | 'pen' | 'marker';

export const TIPS: { id: TipId; kind: PenKind; size: number; opacity: number }[] = [
  { id: 'pencil', kind: 'pen', size: 0.8, opacity: 1 },
  { id: 'pen', kind: 'pen', size: 2.2, opacity: 1 },
  { id: 'marker', kind: 'highlighter', size: 18, opacity: 0.38 },
];

/** Which tip the live tool is closest to, so the palette can show it chosen. */
export function tipOf(kind: PenKind, size: number): TipId {
  if (kind === 'highlighter') return 'marker';
  return size <= 1.2 ? 'pencil' : 'pen';
}

/** Colours the pen has used, newest first, so the next stroke is one click. */
export const MAX_RECENT_COLOURS = 6;

export function clampSize(kind: PenKind, size: number): number {
  const limit = SIZE_LIMITS[kind];
  return Math.min(limit.max, Math.max(limit.min, Math.round(size * 10) / 10));
}

export function hexToRgb(hex: string): Rgb {
  const value = hex.replace('#', '').trim();
  const full =
    value.length === 3
      ? value
          .split('')
          .map((part) => part + part)
          .join('')
      : value.padEnd(6, '0').slice(0, 6);
  const int = Number.parseInt(full, 16);
  if (Number.isNaN(int)) return [0, 0, 0];
  return [(int >> 16) & 255, (int >> 8) & 255, int & 255];
}

export function rgbToHex(rgb: Rgb): string {
  const part = (value: number) =>
    Math.max(0, Math.min(255, Math.round(value))).toString(16).padStart(2, '0');
  return `#${part(rgb[0])}${part(rgb[1])}${part(rgb[2])}`;
}

export function samePreset(a: Preset, b: Preset): boolean {
  return (
    a.kind === b.kind &&
    a.colour.toLowerCase() === b.colour.toLowerCase() &&
    Math.abs(a.size - b.size) < 0.05 &&
    Math.abs(a.opacity - b.opacity) < 0.02
  );
}

export function presetId(): string {
  return `preset-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

/** A preset is only valid if every field can be drawn. */
export function isPreset(value: unknown): value is Preset {
  if (!value || typeof value !== 'object') return false;
  const item = value as Partial<Preset>;
  return (
    typeof item.id === 'string' &&
    (item.kind === 'pen' || item.kind === 'highlighter') &&
    typeof item.colour === 'string' &&
    /^#[0-9a-fA-F]{6}$/.test(item.colour) &&
    typeof item.size === 'number' &&
    item.size > 0 &&
    typeof item.opacity === 'number' &&
    item.opacity > 0 &&
    item.opacity <= 1
  );
}
