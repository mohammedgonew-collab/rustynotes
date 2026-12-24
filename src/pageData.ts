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
  };
}

export function pageHeight(size: PageSize, width: number): number {
  return Math.round((width * size.height) / size.width);
}