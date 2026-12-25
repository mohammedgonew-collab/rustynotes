import type { ImageMark, Note, RectMark, Stroke, TextBox, Word } from './bridge';
import type { PageSize } from './bridge';

/** Everything one page needs to draw, fetched the first time it comes near. */
export type PageData = {
  status: 'loading' | 'ready';
  url: string | null;
  words: Word[];
  hasTextLayer: boolean;
  notes: Note[];
  strokes: Stroke[];
  boxes: TextBox[];
  rects: RectMark[];
  images: ImageMark[];
  imageUrls: Record<number, string>;
  /**
   * The part of the page redrawn after an edit, in percentages of the page's own box.
   *
   * A percentage is the point: the tile was cut from a render at one pixel width, and
   * the page under it is shown at whatever zoom the reader has. Held as percentages the
   * two scale together, so the tile lands on the same words at 100% and at 130%, and
   * scrolling cannot move one without the other.
   */
  tile: { url: string; left: number; top: number; width: number; height: number } | null;
};

export function emptyPage(): PageData {
  return {
    status: 'loading',
    url: null,
    words: [],
    hasTextLayer: true,
    notes: [],
    strokes: [],
    boxes: [],
    rects: [],
    images: [],
    imageUrls: {},
    tile: null,
  };
}

export function pageHeight(size: PageSize, width: number): number {
  return Math.round((width * size.height) / size.width);
}