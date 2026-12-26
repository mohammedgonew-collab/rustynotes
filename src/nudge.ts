/**
 * What a nudge takes with it, and what it leaves behind.
 *
 * A move is a translation, so a mark that sits entirely inside the box that moved
 * belongs to that box and travels with it by the same delta. A mark that only partly
 * overlaps stays where it is: a highlight across a whole paragraph must not jump when
 * one line of it is nudged, and a long ink stroke must not be dragged by one end. The
 * count of what stays is what the app says out loud before the write, so nothing moves
 * that he did not see coming.
 */

export type Box = { x0: number; y0: number; x1: number; y1: number };

export type Markish = { id: number; kind: 'box' | 'image' | 'stroke'; bbox: Box };

const within = (mark: Box, box: Box) =>
  mark.x0 >= box.x0 - 0.5 &&
  mark.x1 <= box.x1 + 0.5 &&
  mark.y0 >= box.y0 - 0.5 &&
  mark.y1 <= box.y1 + 0.5;

const touches = (mark: Box, box: Box) =>
  mark.x1 > box.x0 + 0.5 && mark.x0 < box.x1 - 0.5 && mark.y1 > box.y0 + 0.5 && mark.y0 < box.y1 - 0.5;

/** The marks a nudge carries, and how many it leaves where they are. */
export function marksForNudge(
  marks: Markish[],
  box: Box,
): { moving: Markish[]; staying: number } {
  const moving: Markish[] = [];
  let staying = 0;
  for (const mark of marks) {
    if (within(mark.bbox, box)) moving.push(mark);
    else if (touches(mark.bbox, box)) staying += 1;
  }
  return { moving, staying };
}

/** The same box, moved. */
export const movedBox = (box: Box, dx: number, dy: number): Box => ({
  x0: box.x0 + dx,
  y0: box.y0 + dy,
  x1: box.x1 + dx,
  y1: box.y1 + dy,
});

/** The characters a box covers, as the text layer reports them. */
export function charactersUnder(
  chars: { text: string; bbox: [number, number, number, number] }[],
  box: Box,
): string {
  return chars
    .filter((char) => {
      const cx = (char.bbox[0] + char.bbox[2]) / 2;
      const cy = (char.bbox[1] + char.bbox[3]) / 2;
      return cx >= box.x0 - 0.5 && cx <= box.x1 + 0.5 && cy >= box.y0 - 0.5 && cy <= box.y1 + 0.5;
    })
    .map((char) => char.text)
    .join('');
}
