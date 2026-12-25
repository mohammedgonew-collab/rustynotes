import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import type { BBox } from '../bridge';

/**
 * The bar that acts on a selected line, kept off the line it acts on.
 *
 * It used to open at the pointer, which is on the words he selected: the bar then sat
 * over the very line he was reading and hid it. Now it is placed against the band it
 * acts on - above it when the page has room there, below it when it does not, and beside
 * the band or past the page's edge when neither side has room - so it never covers the
 * selection.
 *
 * The band is given in page points and the bar is placed against the page's own box on
 * screen, which is measured here and measured again whenever the page moves: a scroll of
 * the column, a zoom, or a window resize. That is the same rule the page tile uses, and
 * for the same reason: the bar belongs to the page, not to the viewport.
 */
export type SelectionAnchor = {
  /** The page the band is on. */
  page: number;
  /** The band's box in page points, y up, as the page reports it. */
  bbox: BBox;
  /** The page's size in points, so the box can be turned into pixels. */
  pageWidth: number;
  pageHeight: number;
};

const GAP = 8;
const EDGE = 8;

type Spot = { left: number; top: number };

export function SelectionBar({
  anchor,
  label,
  children,
}: {
  anchor: SelectionAnchor | null;
  label: string;
  children: React.ReactNode;
}) {
  const barRef = useRef<HTMLDivElement | null>(null);
  const [spot, setSpot] = useState<Spot | null>(null);

  const place = useCallback(() => {
    const bar = barRef.current;
    if (!bar || !anchor) return;
    const sheet = document.querySelector<HTMLElement>(`.page[data-page="${anchor.page + 1}"]`);
    if (!sheet) return;
    const page = sheet.getBoundingClientRect();
    if (page.width < 1 || page.height < 1) return;
    const box = bar.getBoundingClientRect();
    const width = box.width;
    const height = box.height;
    const viewWidth = window.innerWidth;
    /* The window's own bottom edge is not the last free line: the status bar sits
       across it, and a bar pushed under it is a bar he cannot read. It counts as the
       floor when it is there. */
    const status = document.querySelector<HTMLElement>('.statusbar');
    const floor = status ? status.getBoundingClientRect().top : window.innerHeight;
    const viewHeight = floor > EDGE ? floor : window.innerHeight;

    const scale = page.width / Math.max(1, anchor.pageWidth);
    /* Page points are y up and the screen is y down, so the band's top edge is its y1. */
    const band = {
      left: page.left + anchor.bbox.x0 * scale,
      right: page.left + anchor.bbox.x1 * scale,
      top: page.top + (anchor.pageHeight - anchor.bbox.y1) * scale,
      bottom: page.top + (anchor.pageHeight - anchor.bbox.y0) * scale,
    };

    const clampX = (x: number) =>
      Math.min(Math.max(EDGE, x), Math.max(EDGE, viewWidth - width - EDGE));
    const clampY = (y: number) =>
      Math.min(Math.max(EDGE, y), Math.max(EDGE, viewHeight - height - EDGE));
    const inside = (left: number, top: number) =>
      left >= EDGE - 0.5 &&
      top >= EDGE - 0.5 &&
      left + width <= viewWidth - EDGE + 0.5 &&
      top + height <= viewHeight - EDGE + 0.5;
    const clear = (left: number, top: number) =>
      !(left < band.right && left + width > band.left && top < band.bottom && top + height > band.top);

    /* Above the band, then below it, then beside it, then past the nearest edge of the
       page. The first place that both fits the window and leaves the band uncovered
       wins; a place that only fits is kept as a fall-back. */
    const candidates: Spot[] = [
      /* Clamped, so a line at the very bottom of the window still gets a bar above it
         that is not pushed under the status bar. */
      { left: clampX(band.left), top: clampY(band.top - GAP - height) },
      { left: clampX(band.left), top: clampY(band.bottom + GAP) },
      { left: band.left - GAP - width, top: clampY(band.top) },
      { left: band.right + GAP, top: clampY(band.top) },
      {
        left: clampX(band.left),
        top:
          band.top - page.top < page.bottom - band.bottom
            ? clampY(page.top - GAP - height)
            : clampY(page.bottom + GAP),
      },
    ];
    const fitting = candidates.find((spot) => inside(spot.left, spot.top) && clear(spot.left, spot.top));
    const uncovered = fitting ?? candidates.find((spot) => clear(spot.left, spot.top));
    const chosen = uncovered ?? candidates[0];
    setSpot({ left: Math.round(chosen.left), top: Math.round(chosen.top) });
  }, [anchor]);

  /* Placed before the paint, so the bar never shows up on the line and then jumps off
     it. */
  useLayoutEffect(() => {
    place();
  }, [place, children]);

  useEffect(() => {
    const again = () => place();
    /* Capture, so the column's own scroll is heard and not only the window's. */
    window.addEventListener('scroll', again, true);
    window.addEventListener('resize', again);
    const sheet = anchor
      ? document.querySelector<HTMLElement>(`.page[data-page="${anchor.page + 1}"]`)
      : null;
    const watcher = sheet ? new ResizeObserver(again) : null;
    if (sheet && watcher) watcher.observe(sheet);
    return () => {
      window.removeEventListener('scroll', again, true);
      window.removeEventListener('resize', again);
      watcher?.disconnect();
    };
  }, [anchor, place]);

  if (!anchor) return null;

  return (
    <div
      ref={barRef}
      className="selbar"
      role="toolbar"
      aria-label={label}
      style={{
        left: `${spot ? spot.left : -9999}px`,
        top: `${spot ? spot.top : -9999}px`,
      }}
    >
      {children}
    </div>
  );
}
