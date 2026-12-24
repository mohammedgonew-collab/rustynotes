import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';

export type ElementKind = 'picture' | 'image' | 'box' | 'cover';

/** One thing placed on a page: a picture in the file, a picture he put there,
 *  a text box or a cover. */
export interface ElementRow {
  kind: ElementKind;
  /** Stable within a page, so a jump can find the thing again. */
  id: string;
  page: number;
  /** Its place among its kind on that page, counting from one. */
  ordinal: number;
  /** The engine's own id, for the kinds that are selected by it. */
  ref?: number;
  label: string;
  meta: string;
}

export interface ElementGroup {
  page: number;
  rows: ElementRow[];
}

export interface ElementsSheetProps {
  open: boolean;
  strings: UiStrings;
  groups: ElementGroup[];
  /** Pages read so far, while the document is being walked. */
  loading: { done: number; total: number } | null;
  onJump: (row: ElementRow) => void;
  onClose: () => void;
}

const KIND_LABEL: Record<ElementKind, keyof UiStrings> = {
  picture: 'elementKindPicture',
  image: 'elementKindImage',
  box: 'elementKindBox',
  cover: 'elementKindCover',
};

/**
 * Everything placed on the document, page by page.
 *
 * The file's own pictures and the pictures he added live in different places in
 * the engine, and until now only one of them could be found again. This is the
 * one list: each row takes him to its page with the thing selected.
 */
export function ElementsSheet({
  open,
  strings,
  groups,
  loading,
  onJump,
  onClose,
}: ElementsSheetProps) {
  const closeRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (open) closeRef.current?.focus();
  }, [open]);

  if (!open) return null;

  const total = groups.reduce((count, group) => count + group.rows.length, 0);

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.elementsTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.elementsTitle}</h2>
            <p className="sheet__subtitle">{strings.elementsSubtitle}</p>
          </div>
          <button
            type="button"
            className="btn btn--ghost btn--sm btn--icon sheet__close"
            onClick={onClose}
            aria-label={strings.exportClose}
            title={strings.exportClose}
          >
            <Icon name="close" />
          </button>
        </div>

        <div className="modal__body">
          {loading && (
            <p className="elements__loading tnum" role="status">
              {strings.elementsLoading(loading.done, loading.total)}
            </p>
          )}

          {!loading && total === 0 ? (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.elementsEmpty}</span>
            </div>
          ) : (
            groups.map((group) => (
              <section className="elements__group" key={group.page}>
                <h3 className="elements__page tnum">{strings.pageOf(group.page + 1, groups.length)}</h3>
                <ul className="elements__list">
                  {group.rows.map((row) => (
                    <li key={row.id}>
                      <button
                        type="button"
                        className="elements__row"
                        onClick={() => onJump(row)}
                        data-kind={row.kind}
                      >
                        <span className="elements__tag">{String(strings[KIND_LABEL[row.kind]])}</span>
                        <span className="elements__label">{row.label}</span>
                        {row.meta && (
                          <span className="elements__meta tnum" dir="ltr">
                            {row.meta}
                          </span>
                        )}
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            ))
          )}
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note tnum">{strings.elementsCount(total)}</span>
          <button ref={closeRef} type="button" className="btn btn--sm" onClick={onClose}>
            {strings.cancel}
          </button>
        </div>
      </div>
    </div>
  );
}
