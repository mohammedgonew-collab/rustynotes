/**
 * The colour of the paper around a box, read off the page itself.
 *
 * The editor covers the glyphs it is replacing with a patch of paper, and a fixed
 * paper colour is wrong on every page that is not white: a deck with a coloured
 * panel, a photo behind the text, a tinted box, and the patch shows as a rectangle
 * of somebody else's white. So the colour is sampled from the page image just
 * outside the box, and when that ring is not one flat colour there is no patch at
 * all: the old glyphs stay visible under the editor for the few seconds it is open,
 * which is a smaller wrong than a rectangle of the wrong colour.
 */
export type Box = { x0: number; y0: number; x1: number; y1: number };

/** How far outside the box the ring is sampled, in pixels. */
const NEAR = 2;
const FAR = 6;

/**
 * The page's own colour around `box`, as `#rrggbb`, or null when the ring is not
 * one flat colour.
 *
 * `pixels` is RGBA as `getImageData` returns it, and `box` is in the same pixels.
 */
export function paperAround(
  pixels: Uint8ClampedArray,
  width: number,
  height: number,
  box: Box,
): string | null {
  if (width <= 0 || height <= 0) return null;
  if (pixels.length < width * height * 4) return null;
  const at = (x: number, y: number): [number, number, number] | null => {
    if (x < 0 || y < 0 || x >= width || y >= height) return null;
    const index = (y * width + x) * 4;
    return [pixels[index], pixels[index + 1], pixels[index + 2]];
  };

  const left = Math.floor(box.x0);
  const right = Math.ceil(box.x1);
  const top = Math.floor(box.y0);
  const bottom = Math.ceil(box.y1);

  /* A frame just outside the box: the paper the text sits on, not the text. */
  const ring: [number, number, number][] = [];
  for (let d = NEAR; d <= FAR; d += 1) {
    for (let x = left - d; x <= right + d; x += 1) {
      const above = at(x, top - d);
      if (above) ring.push(above);
      const below = at(x, bottom + d);
      if (below) ring.push(below);
    }
    for (let y = top - d; y <= bottom + d; y += 1) {
      const before = at(left - d, y);
      if (before) ring.push(before);
      const after = at(right + d, y);
      if (after) ring.push(after);
    }
  }
  if (ring.length < 32) return null;

  /* The commonest exact colour: a flat fill repeats exactly, a gradient does not. */
  const commonest = (samples: [number, number, number][]) => {
    const counts = new Map<number, number>();
    for (const [r, g, b] of samples) {
      const key = (r << 16) | (g << 8) | b;
      counts.set(key, (counts.get(key) ?? 0) + 1);
    }
    let mode = 0;
    let best = 0;
    for (const [key, count] of counts) {
      if (count > best) {
        best = count;
        mode = key;
      }
    }
    return { mode, best };
  };

  let { mode, best } = commonest(ring);
  let from = ring.length;

  /* A ring that is not one flat colour is not an answer by itself. Two to six pixels
     outside a line's box is the descender of the line above on a page whose lines sit
     close together, so one dark pixel there used to refuse a patch and leave the old
     glyphs showing under the editor. The box's own inside answers the same question
     and the ink cannot veto it: antialiased glyphs are many colours, the paper behind
     them is one. */
  if (best * 100 < from * 98) {
    const inner: [number, number, number][] = [];
    for (let y = top + 2; y < bottom - 2; y += 1) {
      for (let x = left + 2; x < right - 2; x += 1) {
        const pixel = at(x, y);
        if (pixel) inner.push(pixel);
      }
    }
    if (inner.length >= 16) {
      ({ mode, best } = commonest(inner));
      from = inner.length;
    }
  }

  /* Whatever it was read from, the colour has to be a real share of it. A picture or
     a filled shape has no paper to name, and a patch there would be a lie. */
  if (from === 0 || best * 100 < from * 20) return null;

  const mr = (mode >> 16) & 0xff;
  const mg = (mode >> 8) & 0xff;
  const mb = mode & 0xff;
  const hex = (value: number) => value.toString(16).padStart(2, '0');
  return `#${hex(mr)}${hex(mg)}${hex(mb)}`;
}
