import type { BBox, Point, Rgb } from './bridge';

/** What a pointer gesture on the page does right now. */
export type Tool = 'select' | 'pen' | 'text';

export type InkColour = {
  id: string;
  /** Palette swatch colour; marks themselves travel as 0..1 rgb. */
  hex: string;
  rgb: Rgb;
};

/**
 * Mark colours are the user's choice, not chrome, so they are fixed here
 * rather than in the theme tokens. The palette that shows them is styled from
 * tokens like everything else.
 */
export const INK_COLOURS: InkColour[] = [
  { id: 'ink', hex: '#1d2430', rgb: [29, 36, 48] },
  { id: 'amber', hex: '#c8862b', rgb: [200, 134, 43] },
  { id: 'teal', hex: '#2f7d78', rgb: [47, 125, 120] },
  { id: 'red', hex: '#bf3b2b', rgb: [191, 59, 43] },
  { id: 'blue', hex: '#2f6db5', rgb: [47, 109, 181] },
];

/** Pen widths in PDF points. */
export const INK_WIDTHS = [1.2, 2.2, 3.6];

/** Text box font size in PDF points. */
export const TEXT_FONT_SIZE = 11;

export const DEFAULT_INK_COLOUR = 'ink';
export const DEFAULT_INK_WIDTH = INK_WIDTHS[1];

export function colourById(id: string): InkColour {
  return INK_COLOURS.find((colour) => colour.id === id) ?? INK_COLOURS[0];
}

/** An rgb triplet (0..255) as a CSS colour, for strokes and boxes on screen. */
export function rgbCss(rgb: Rgb): string {
  const channel = (value: number) => Math.max(0, Math.min(255, Math.round(value)));
  return `rgb(${channel(rgb[0])}, ${channel(rgb[1])}, ${channel(rgb[2])})`;
}

/**
 * An SVG path in PDF units with the y axis flipped for the page image, so the
 * same path is correct at every zoom level: the layer's viewBox does the
 * scaling. Segments run through midpoints, which rounds a freehand gesture
 * without moving where it starts or ends.
 */
export function strokePath(points: Point[], pageHeight: number): string {
  if (points.length === 0) return '';
  const at = (point: Point) => `${round(point.x)} ${round(pageHeight - point.y)}`;
  if (points.length === 1) {
    const [x, y] = [round(points[0].x), round(pageHeight - points[0].y)];
    return `M ${x} ${y} l 0.01 0`;
  }
  let path = `M ${at(points[0])}`;
  for (let index = 1; index < points.length - 1; index += 1) {
    const cx = points[index].x;
    const cy = pageHeight - points[index].y;
    const nx = points[index + 1].x;
    const ny = pageHeight - points[index + 1].y;
    path += ` Q ${round(cx)} ${round(cy)} ${round((cx + nx) / 2)} ${round(
      (cy + ny) / 2,
    )}`;
  }
  path += ` L ${at(points[points.length - 1])}`;
  return path;
}

const round = (value: number) => Math.round(value * 100) / 100;

/** Drop points the gesture produced that are too close to matter. */
export function thinPoints(points: Point[], minDistance = 0.7): Point[] {
  if (points.length < 3) return points;
  const kept: Point[] = [points[0]];
  for (const point of points.slice(1, -1)) {
    const last = kept[kept.length - 1];
    if (Math.hypot(point.x - last.x, point.y - last.y) >= minDistance) {
      kept.push(point);
    }
  }
  kept.push(points[points.length - 1]);
  return kept;
}

/** One Chaikin pass: softens the corners of a freehand gesture. */
export function smoothPoints(points: Point[]): Point[] {
  if (points.length < 3) return points;
  const out: Point[] = [points[0]];
  for (let index = 0; index < points.length - 1; index += 1) {
    const a = points[index];
    const b = points[index + 1];
    out.push({ x: a.x * 0.75 + b.x * 0.25, y: a.y * 0.75 + b.y * 0.25 });
    out.push({ x: a.x * 0.25 + b.x * 0.75, y: a.y * 0.25 + b.y * 0.75 });
  }
  out.push(points[points.length - 1]);
  return out;
}

/** Keep a box on the page, with a minimum size. */
export function clampBBox(
  bbox: BBox,
  pageWidth: number,
  pageHeight: number,
  minWidth = 24,
  minHeight = 12,
): BBox {
  const x0 = Math.max(0, Math.min(bbox.x0, bbox.x1));
  const x1 = Math.min(pageWidth, Math.max(bbox.x0, bbox.x1));
  const y0 = Math.max(0, Math.min(bbox.y0, bbox.y1));
  const y1 = Math.min(pageHeight, Math.max(bbox.y0, bbox.y1));
  return {
    x0,
    y0,
    x1: Math.max(x0 + minWidth, x1),
    y1: Math.max(y0 + minHeight, y1),
  };
}

/** A box built from two corners, in PDF space. */
export function bboxFromCorners(a: Point, b: Point): BBox {
  return {
    x0: Math.min(a.x, b.x),
    y0: Math.min(a.y, b.y),
    x1: Math.max(a.x, b.x),
    y1: Math.max(a.y, b.y),
  };
}