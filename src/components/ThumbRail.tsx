import { useEffect, useRef } from 'react';
import type { MouseEvent } from 'react';
import { Icon } from './Icon';
import type { OpenResult } from '../bridge';
import type { PlanSlot, PlanSource } from '../plan';
import type { UiStrings } from '../i18n/translations';

/** Matches `.thumb__frame`'s width inside the 96px rail. */
const FRAME_W = 72;

export interface ThumbRailProps {
  strings: UiStrings;
  doc: OpenResult;
  /** Current document page, 1-based. */
  page: number;
  notesByPage: Record<number, number>;
  thumbs: Record<number, string>;
  /** The pages as the plan will export them. */
  slots: PlanSlot[];
  sources: PlanSource[];
  editing: boolean;
  /** Slot indices selected for a page operation. */
  selection: number[];
  onNavigate: (page: number) => void;
  onSlotClick: (index: number, event: MouseEvent<HTMLElement>) => void;
  /** Ask for one page's bytes; the parent caches them by index. */
  onNeed: (page: number) => void;
  onMerge: () => void;
}

/**
 * Page rail. It draws the projected document, not the raw file: rotated pages
 * are rotated, deleted ones are gone, and blanks and merged files sit in their
 * place with a placeholder, because Rust can only render pages of the open
 * file. Thumbnails are requested once each, when their slot comes into view.
 */
export function ThumbRail({
  strings,
  doc,
  page,
  notesByPage,
  thumbs,
  slots,
  sources,
  editing,
  selection,
  onNavigate,
  onSlotClick,
  onNeed,
  onMerge,
}: ThumbRailProps) {
  const railRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const root = railRef.current;
    if (!root || typeof IntersectionObserver === 'undefined') {
      doc.pages.forEach((_, index) => onNeed(index));
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const target = entry.target as HTMLElement;
          if (target.dataset.kind !== 'doc') continue;
          const index = Number(target.dataset.page);
          if (!Number.isNaN(index)) onNeed(index);
        }
      },
      { root, rootMargin: '160px' },
    );
    for (const node of Array.from(root.querySelectorAll('.thumb'))) {
      observer.observe(node);
    }
    return () => observer.disconnect();
  }, [doc, slots, onNeed]);

  return (
    <nav
      className="thumb-rail"
      aria-label={strings.thumbnailsAria}
      data-editing={editing}
      ref={railRef}
    >
      {editing && (
        <button
          type="button"
          className="rail-merge"
          onClick={onMerge}
          title={strings.opMerge}
          aria-label={strings.opMerge}
        >
          <Icon name="plus" />
          <span>{strings.mergeShort}</span>
        </button>
      )}

      {slots.map((slot, index) => {
        const selected = selection.includes(index);
        const current =
          slot.kind === 'doc' && !editing && slot.page === page - 1;
        const rotation = slot.rotation % 360;
        const sideways = rotation === 90 || rotation === 270;
        const size = doc.pages[slot.page] ?? { width: 595, height: 842 };
        /* A quarter turn swaps the frame's axes, so the image is laid out as
           the frame's height by its width and then rotated into place. */
        const frameH = Math.round(FRAME_W * (size.width / size.height));
        const url = slot.kind === 'doc' ? thumbs[slot.page] : undefined;
        const notes =
          slot.kind === 'doc' ? notesByPage[slot.page] ?? 0 : 0;
        const source =
          slot.kind === 'merged'
            ? sources.find((item) => item.id === slot.sourceId)
            : undefined;
        const label =
          slot.kind === 'blank'
            ? strings.blankPage
            : slot.kind === 'merged'
              ? strings.mergedSlot(source?.name ?? '')
              : strings.thumbPage(slot.page + 1, notes);

        return (
          <button
            key={`${index}-${slot.kind}-${slot.sourceId ?? ''}-${slot.page}`}
            type="button"
            className="thumb"
            data-kind={slot.kind}
            data-page={slot.kind === 'doc' ? slot.page : undefined}
            data-selected={selected}
            data-current={current}
            data-rotated={rotation !== 0}
            aria-pressed={editing ? selected : undefined}
            aria-current={current ? 'page' : undefined}
            aria-label={label}
            title={label}
            onClick={(event) => {
              if (editing) {
                onSlotClick(index, event);
                return;
              }
              if (slot.kind === 'doc') onNavigate(slot.page);
            }}
            onDoubleClick={() => {
              if (editing && slot.kind === 'doc') onNavigate(slot.page);
            }}
          >
            <span
              className="thumb__frame"
              style={{
                /* A merged file is not a page yet: no page count, no render,
                   so it gets a file-shaped slot instead of a fake page. */
                aspectRatio:
                  slot.kind === 'merged'
                    ? '4 / 5'
                    : sideways
                      ? `${size.height} / ${size.width}`
                      : `${size.width} / ${size.height}`,
              }}
            >
              {slot.kind === 'doc' ? (
                url ? (
                  <img
                    src={url}
                    alt=""
                    draggable={false}
                    style={{
                      transform: `rotate(${rotation}deg)`,
                      ...(sideways
                        ? { width: `${frameH}px`, height: `${FRAME_W}px` }
                        : null),
                    }}
                  />
                ) : (
                  <span className="thumb__pending" aria-hidden="true" />
                )
              ) : slot.kind === 'blank' ? (
                <span className="thumb__blank">
                  <Icon name="plus" />
                  <span>{strings.blankPage}</span>
                </span>
              ) : (
                <span className="thumb__merged">
                  <Icon name="folder" />
                  {source?.pages ? (
                    <span className="thumb__merged-page tnum">
                      {slot.page + 1}/{source.pages}
                    </span>
                  ) : null}
                  {slot.page === 0 && (
                    <span className="thumb__merged-name">
                      {source?.name ?? strings.mergedSlot('')}
                    </span>
                  )}
                  <span className="thumb__chip">{strings.mergedChip}</span>
                </span>
              )}

              {notes > 0 && slot.kind === 'doc' && (
                <span className="thumb__badge tnum">{notes}</span>
              )}
              {editing && (
                <span className="thumb__check" aria-hidden="true">
                  {selected && <Icon name="check" />}
                </span>
              )}
            </span>
            <span className="thumb__num tnum">{index + 1}</span>
          </button>
        );
      })}
    </nav>
  );
}
