import { useEffect, useMemo, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { IconName } from './Icon';
import {
  STUDY_CHUNK,
  STUDY_KINDS,
  countByKind,
  filterEntries,
  nextWindow,
  tagOptions,
  windowOf,
} from '../study';
import type { StudyEntry, StudyFilter, StudyKind } from '../study';
import type { UiStrings } from '../i18n/translations';

export interface StudySheetProps {
  open: boolean;
  strings: UiStrings;
  /** Every row the document has: notes first, then the marks as they arrive. */
  entries: StudyEntry[];
  /** Pages read so far while the marks are walked, or null when done. */
  loading: { done: number; total: number } | null;
  filter: StudyFilter;
  onFilter: (filter: StudyFilter) => void;
  onJump: (entry: StudyEntry) => void;
  onExport: () => void;
  exportBusy: boolean;
  /** What the last save said, with the file it wrote kept apart so an English
   *  path inside an Arabic sentence cannot reorder it. */
  exportNote: { text: string; path?: string; tone: 'ok' | 'error' } | null;
  onClose: () => void;
}

const KIND_ICON: Record<StudyKind, IconName> = {
  note: 'note',
  highlight: 'highlight',
  question: 'question',
  ink: 'pen',
  box: 'text',
  cover: 'cover',
  picture: 'image',
};

function kindLabel(strings: UiStrings, kind: StudyKind): string {
  if (kind === 'note' || kind === 'highlight' || kind === 'question') {
    return strings.kinds[kind];
  }
  if (kind === 'ink') return strings.studyKindInk;
  if (kind === 'box') return strings.studyKindBox;
  if (kind === 'cover') return strings.studyKindCover;
  return strings.studyKindPicture;
}

/**
 * Everything in the document, as one list to read before an exam.
 *
 * A note only ever showed on its own page, so finding what you wrote meant
 * walking the handout. This is every note, highlight and question and every
 * mark you made, page by page, with the word it hangs on, its text, its kind and
 * its tag. A row takes you to its page with the thing itself picked out, and the
 * whole list saves as a text file through the engine's own notes export.
 *
 * Only the first window of rows is drawn; the rest arrive as you scroll, so a
 * file with sixty handouts of notes in it still opens at once.
 */
export function StudySheet({
  open,
  strings,
  entries,
  loading,
  filter,
  onFilter,
  onJump,
  onExport,
  exportBusy,
  exportNote,
  onClose,
}: StudySheetProps) {
  const closeRef = useRef<HTMLButtonElement | null>(null);
  const sentinelRef = useRef<HTMLDivElement | null>(null);
  const [shown, setShown] = useState(STUDY_CHUNK);

  useEffect(() => {
    if (open) closeRef.current?.focus();
  }, [open]);

  /* A new filter is a new list: it starts from the first window again. */
  useEffect(() => {
    setShown(STUDY_CHUNK);
  }, [filter, open]);

  const rows = useMemo(() => filterEntries(entries, filter), [entries, filter]);
  const counts = useMemo(() => countByKind(entries), [entries]);
  const tags = useMemo(() => tagOptions(entries), [entries]);
  const visible = windowOf(rows, shown);
  const more = rows.length > visible.length;

  /* Scrolling to the bottom brings the next window. The button below does the
     same thing for the keyboard and for anything that cannot scroll. */
  useEffect(() => {
    if (!open || !more) return;
    const node = sentinelRef.current;
    if (!node || typeof IntersectionObserver === 'undefined') return;
    const observer = new IntersectionObserver((records) => {
      if (records.some((record) => record.isIntersecting)) {
        setShown((current) => nextWindow(current, rows.length));
      }
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, [open, more, rows.length, shown]);

  if (!open) return null;

  const examOn = filter.examOnly;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.studyTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="modal modal--study">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.studyTitle}</h2>
            <p className="sheet__subtitle">{strings.studySubtitle}</p>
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

        <div className="study__filters">
          <div className="seg seg--wrap" role="group" aria-label={strings.studyFilterKind}>
            <button
              type="button"
              className="seg__btn"
              aria-pressed={filter.kind === 'all'}
              data-kind="all"
              onClick={() => onFilter({ ...filter, kind: 'all' })}
            >
              {strings.studyAllKinds}
              <span className="study__chip-count tnum">{entries.length}</span>
            </button>
            {STUDY_KINDS.map((kind) => (
              <button
                key={kind}
                type="button"
                className="seg__btn"
                aria-pressed={filter.kind === kind}
                data-kind={kind}
                disabled={counts[kind] === 0 && filter.kind !== kind}
                onClick={() => onFilter({ ...filter, kind })}
              >
                {kindLabel(strings, kind)}
                <span className="study__chip-count tnum">{counts[kind]}</span>
              </button>
            ))}
          </div>

          <div className="study__filter-row">
            <label className="study__field">
              <span className="study__field-label">{strings.studyTagLabel}</span>
              <select
                className="study__select"
                value={filter.tag ?? ''}
                aria-label={strings.studyTagLabel}
                onChange={(event) =>
                  onFilter({ ...filter, tag: event.target.value === '' ? null : event.target.value })
                }
              >
                <option value="">{strings.studyTagAll}</option>
                {tags.map((tag) => (
                  <option key={tag} value={tag}>
                    {tag}
                  </option>
                ))}
              </select>
            </label>

            <button
              type="button"
              className="btn btn--sm study__exam"
              aria-pressed={examOn}
              data-on={examOn}
              onClick={() => onFilter({ ...filter, examOnly: !examOn })}
            >
              <Icon name="star" />
              {strings.studyExamOnly}
            </button>
          </div>
        </div>

        <div className="modal__body study__body">
          {loading && (
            <p className="study__loading tnum" role="status">
              {strings.studyLoading(loading.done, loading.total)}
            </p>
          )}

          {entries.length === 0 && !loading ? (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.studyEmpty}</span>
            </div>
          ) : rows.length === 0 ? (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.studyNoMatch}</span>
            </div>
          ) : (
            <ul className="study__list">
              {visible.map((entry) => {
                const label = kindLabel(strings, entry.kind);
                const title = entry.word || entry.body.split('\n')[0] || label;
                return (
                  <li key={entry.id}>
                    <button
                      type="button"
                      className="study__row"
                      data-kind={entry.kind}
                      onClick={() => onJump(entry)}
                    >
                      <span className="study__line">
                        <span className="study__badge" aria-hidden="true">
                          <Icon name={KIND_ICON[entry.kind]} />
                        </span>
                        <span className="study__kind">{label}</span>
                        <span className="study__word" dir="auto">
                          {title}
                        </span>
                        <span className="study__page tnum" dir="auto">
                          {strings.studyPage(entry.page + 1)}
                        </span>
                      </span>
                      {entry.body && entry.word && (
                        <span className="study__text" dir="auto">
                          {entry.body}
                        </span>
                      )}
                      {entry.tag && (
                        <span className="tag-chip">
                          <Icon name="tag" />
                          <span className="tag-chip__text" dir="auto">
                            {entry.tag}
                          </span>
                        </span>
                      )}
                    </button>
                  </li>
                );
              })}
            </ul>
          )}

          {more && (
            <>
              <div ref={sentinelRef} className="study__sentinel" aria-hidden="true" />
              <button
                type="button"
                className="btn btn--sm study__more"
                onClick={() => setShown((current) => nextWindow(current, rows.length))}
              >
                {strings.studyMore(rows.length - visible.length)}
              </button>
            </>
          )}
        </div>

        <div className="sheet__foot study__foot">
          <span className="sheet__foot-note tnum">
            {strings.studyCount(visible.length, rows.length)}
          </span>
          {exportNote && (
            <span className="study__note" data-tone={exportNote.tone} role="status">
              <span dir="auto">{exportNote.text}</span>
              {exportNote.path && (
                <span className="study__note-path tnum" dir="ltr">
                  {exportNote.path}
                </span>
              )}
            </span>
          )}
          <button
            type="button"
            className="btn btn--sm btn--primary"
            onClick={onExport}
            disabled={exportBusy || rows.length === 0}
            data-testid="study-export"
          >
            <Icon name="export" />
            {exportBusy ? strings.studyExportBusy : strings.studyExport}
          </button>
          <button ref={closeRef} type="button" className="btn btn--sm" onClick={onClose}>
            {strings.cancel}
          </button>
        </div>
      </div>
    </div>
  );
}
