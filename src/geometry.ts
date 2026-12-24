import type { BBox, PageObject, Word } from './bridge';

/**
 * The one transform in the app. PDF points have their origin at the bottom-left
 * with y up; the screen has its origin at the top-left with y down. Everything
 * that draws or hit-tests goes through these two functions.
 */
export type View = { scale: number; pageHeight: number };

export function bboxToScreen(bbox: BBox, view: View) {
  const { scale, pageHeight } = view;
  return {
    left: bbox.x0 * scale,
    top: (pageHeight - bbox.y1) * scale,
    width: (bbox.x1 - bbox.x0) * scale,
    height: (bbox.y1 - bbox.y0) * scale,
  };
}

export function screenToPdf(x: number, y: number, view: View) {
  return { x: x / view.scale, y: view.pageHeight - y / view.scale };
}

/** How far outside an object's box a point still counts as on it, in points. */
const OBJECT_SLOP = 0.5;

/**
 * The object under a page point, or null.
 *
 * The same rule the engine applies: the topmost object wins, because that is the
 * one he can see there; among objects that cover the point the later one is
 * painted over the earlier, and at equal depth the smaller box wins. An object
 * that cannot be edited is never returned.
 */
export function objectAt(objects: PageObject[], x: number, y: number): PageObject | null {
  const hits = objects.filter((object) => {
    if (object.refusal) return false;
    const b = object.bbox;
    return (
      x >= b.x0 - OBJECT_SLOP &&
      x <= b.x1 + OBJECT_SLOP &&
      y >= b.y0 - OBJECT_SLOP &&
      y <= b.y1 + OBJECT_SLOP
    );
  });
  if (hits.length === 0) return null;
  const area = (o: PageObject) => (o.bbox.x1 - o.bbox.x0) * (o.bbox.y1 - o.bbox.y0);
  return hits.reduce((best, object) => {
    if (object.index !== best.index) return object.index > best.index ? object : best;
    return area(object) < area(best) ? object : best;
  });
}

/** The word under a screen point, or null. */
export function wordAt(words: Word[], x: number, y: number, view: View): Word | null {
  const p = screenToPdf(x, y, view);
  for (const w of words) {
    const b = w.bbox;
    if (p.x >= b.x0 && p.x <= b.x1 && p.y >= b.y0 && p.y <= b.y1) return w;
  }
  return null;
}