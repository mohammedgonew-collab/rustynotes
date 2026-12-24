import { useLayoutEffect, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';
import type { PagePicture } from '../bridge';

export interface PicturesPanelProps {
  strings: UiStrings;
  pictures: PagePicture[];
  selected: number | null;
  busy: boolean;
  onSelect: (index: number) => void;
  onDelete: () => void;
  /** Swap the image behind the selected picture for another one. */
  onReplace: () => void;
  /** The one limitation worth a sentence: a picture a shared form paints. */
  sharedFormNote: string | null;
  onClose: () => void;
}

/**
 * The pictures on the current page. One row each, click to select it on the
 * page, Delete removes it, and dragging its outline on the page moves it.
 */
export function PicturesPanel({
  strings,
  pictures,
  selected,
  busy,
  onSelect,
  onDelete,
  onReplace,
  sharedFormNote,
  onClose,
}: PicturesPanelProps) {
  /* Anchored to the page column itself, measured, so it sits over the page in
     either direction and never over the notes. */
  const self = useRef<HTMLDivElement | null>(null);
  const [spot, setSpot] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const place = () => {
      const stage = document.querySelector('.stage');
      const box = self.current;
      if (!stage || !box) return;
      const rect = stage.getBoundingClientRect();
      const width = box.offsetWidth;
      const height = box.offsetHeight;
      const left = Math.min(
        Math.max(rect.left + 12, 8),
        window.innerWidth - width - 8,
      );
      const top = Math.min(
        Math.max(rect.top + 12, 8),
        window.innerHeight - height - 8,
      );
      setSpot({ left, top });
    };
    place();
    window.addEventListener('resize', place);
    return () => window.removeEventListener('resize', place);
  }, [pictures.length]);

  return (
    <div
      ref={self}
      className="pictures"
      role="dialog"
      aria-label={strings.picturesTitle}
      style={spot ? { left: `${spot.left}px`, top: `${spot.top}px` } : undefined}
    >
      <div className="pictures__head">
        <span className="pictures__title">{strings.picturesTitle}</span>
        <span className="pictures__count tnum">{pictures.length}</span>
        <button
          type="button"
          className="pictures__x"
          onClick={onClose}
          aria-label={strings.peekClose}
          title={strings.peekClose}
        >
          <Icon name="close" />
        </button>
      </div>

      {pictures.length === 0 ? (
        <p className="pictures__empty">{strings.picturesNone}</p>
      ) : (
        <ul className="pictures__list">
          {pictures.map((picture, index) => (
            <li key={`${picture.object_number ?? 'inline'}-${picture.draw}`}>
              <button
                type="button"
                className="pictures__row"
                data-active={selected === index ? 'true' : 'false'}
                onClick={() => onSelect(index)}
                aria-pressed={selected === index}
              >
                <span className="pictures__glyph" aria-hidden="true">
                  <Icon name="image" />
                </span>
                <span className="pictures__body">
                  <span className="pictures__name">
                    {strings.picturesRow(index + 1)}
                  </span>
                  <span className="pictures__meta tnum" dir="ltr">
                    {picture.width_px} × {picture.height_px} px
                  </span>
                </span>
                {picture.in_form && (
                  <span className="pictures__tag">{strings.picturesInForm}</span>
                )}
                {picture.object_number === null && (
                  <span className="pictures__tag">{strings.picturesInline}</span>
                )}
              </button>
            </li>
          ))}
        </ul>
      )}

      {sharedFormNote && (
        /* Here, under the selected picture, and never over the page: a sentence
           about a limitation must not cover the thing it is about. */
        <p className="pictures__note">{sharedFormNote}</p>
      )}

      <div className="pictures__foot">
        <span className="pictures__hint">{strings.picturesHint}</span>
        <div className="pictures__actions">
        <button
          type="button"
          className="btn btn--sm"
          onClick={onReplace}
          disabled={busy || selected === null}
        >
          <Icon name="image" />
          <span>{strings.picturesReplace}</span>
        </button>
        <button
          type="button"
          className="btn btn--sm btn--danger"
          onClick={onDelete}
          disabled={busy || selected === null}
        >
          <Icon name="trash" />
          <span>{strings.delete}</span>
        </button>
        </div>
      </div>
    </div>
  );
}
