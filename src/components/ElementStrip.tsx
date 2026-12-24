import { useEffect, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { IconName } from './Icon';
import type { BBox } from '../bridge';

export interface StripAction {
  id: string;
  label: string;
  icon: IconName;
  /** Danger for the one that removes it. */
  tone?: 'danger';
  onClick: () => void;
}

export interface ElementStripSpec {
  /** The page the element is on. The strip draws on that page only. */
  page: number;
  bbox: BBox;
  actions: StripAction[];
  /** The arrow-key nudge, when the element can move. */
  nudge?: { label: string; on: boolean; onToggle: () => void };
}

interface View {
  scale: number;
  pageHeight: number;
}

const STRIP_WIDTH = 152;
const STRIP_HEIGHT = 44;
const STRIP_GAP = 8;

/**
 * The controls for whatever is selected on the page: a picture in the file, a
 * picture he placed, a text box or a cover. One implementation, so the rules
 * are in one place - below the element, pulled back inside the page at its
 * right edge, flipped above it at the foot, above the panels in z, and drawn
 * only on the element's own page.
 */
export function ElementStrip({
  strip,
  pageIndex,
  view,
  width,
}: {
  strip: ElementStripSpec | null | undefined;
  pageIndex: number;
  view: View;
  width: number;
}) {
  /* The row is as wide as its buttons, not as wide as the thing it acts on: a
     narrow picture still gets a strip with room for every control. So its real
     width is measured and used to pull it back inside the page. */
  const rowRef = useRef<HTMLDivElement | null>(null);
  const [rowWidth, setRowWidth] = useState(STRIP_WIDTH);
  const actionCount = strip?.actions.length ?? 0;
  const hasNudge = Boolean(strip?.nudge);
  const onPage = Boolean(strip) && strip!.page === pageIndex;

  useEffect(() => {
    const row = rowRef.current;
    if (!row) return;
    const measure = () => {
      const measured = Math.ceil(row.getBoundingClientRect().width);
      if (measured > 0) setRowWidth(measured);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(row);
    return () => observer.disconnect();
  }, [onPage, actionCount, hasNudge]);

  if (!strip || strip.page !== pageIndex) return null;

  const box = {
    left: strip.bbox.x0 * view.scale,
    top: (view.pageHeight - strip.bbox.y1) * view.scale,
    width: (strip.bbox.x1 - strip.bbox.x0) * view.scale,
    height: (strip.bbox.y1 - strip.bbox.y0) * view.scale,
  };
  const pageHeight = view.pageHeight * view.scale;
  const left = Math.max(0, Math.min(box.left, width - rowWidth - 4));
  const fitsBelow = box.top + box.height + STRIP_HEIGHT + STRIP_GAP <= pageHeight;

  return (
    <div
      className="picture-strip"
      style={{ ...box, left }}
      data-flip={fitsBelow ? 'below' : 'above'}
    >
      <div className="picture-strip__row" ref={rowRef}>
        {strip.nudge && (
          <button
            type="button"
            className="btn btn--sm btn--icon"
            aria-pressed={strip.nudge.on}
            aria-label={strip.nudge.label}
            title={strip.nudge.label}
            onClick={strip.nudge.onToggle}
          >
            <Icon name="grip" />
          </button>
        )}
        {strip.actions.map((action) => (
          <button
            key={action.id}
            type="button"
            data-action={action.id}
            className={action.tone === 'danger' ? 'btn btn--sm btn--danger' : 'btn btn--sm'}
            onClick={action.onClick}
          >
            <Icon name={action.icon} />
            <span>{action.label}</span>
          </button>
        ))}
      </div>
    </div>
  );
}
