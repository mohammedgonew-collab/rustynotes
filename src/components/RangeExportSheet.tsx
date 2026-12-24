import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import { EngineRun } from './EngineRun';
import { formatBytes } from './CompressSheet';
import type { UiStrings } from '../i18n/translations';
import type { RangeExportReport, RangeNotesMode } from '../bridge';

export interface RangeExportSheetProps {
  open: boolean;
  strings: UiStrings;
  fileName: string;
  /** The open document's page count; the range is shown 1-based. */
  pageCount: number;
  /** One-based page numbers, as the person reads them. */
  first: number;
  last: number;
  notes: RangeNotesMode;
  notesPath: string | null;
  busy: boolean;
  report: RangeExportReport | null;
  /** Set when the PDF was written but its notes file was not. */
  notesFailed: string | null;
  error: string | null;
  onFirst: (page: number) => void;
  onLast: (page: number) => void;
  onNotes: (mode: RangeNotesMode) => void;
  onPickNotesPath: () => void;
  onRun: () => void;
  onClose: () => void;
}

/**
 * Pages of the open handout into their own file.
 *
 * Ink, text boxes, covers and placed pictures always travel inside the PDF, so
 * the only choice here is what happens to the notes: inside the file as
 * annotations, or in their own plain-text file beside it.
 */
export function RangeExportSheet({
  open,
  strings,
  fileName,
  pageCount,
  first,
  last,
  notes,
  notesPath,
  busy,
  report,
  notesFailed,
  error,
  onFirst,
  onLast,
  onNotes,
  onPickNotesPath,
  onRun,
  onClose,
}: RangeExportSheetProps) {
  const runRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (open && !busy) runRef.current?.focus();
  }, [open, busy]);

  if (!open) return null;

  const pages = Math.max(0, last - first + 1);
  const inside = first >= 1 && last >= first && last <= pageCount;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.rangeTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget && !busy) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.rangeTitle}</h2>
            <p className="sheet__subtitle">{strings.rangeSubtitle}</p>
          </div>
          <button
            type="button"
            className="btn btn--ghost btn--sm btn--icon sheet__close"
            onClick={onClose}
            disabled={busy}
            aria-label={strings.exportClose}
            title={strings.exportClose}
          >
            <Icon name="close" />
          </button>
        </div>

        <div className="modal__body">
          <div className="file" dir="ltr">
            <span className="file__name">{fileName}</span>
          </div>

          <div className="range">
            <label className="range__field">
              <span>{strings.rangeFrom}</span>
              <input
                type="number"
                className="range__input tnum"
                min={1}
                max={pageCount}
                value={first}
                disabled={busy}
                onChange={(event) => onFirst(Number(event.target.value))}
              />
            </label>
            <label className="range__field">
              <span>{strings.rangeTo}</span>
              <input
                type="number"
                className="range__input tnum"
                min={1}
                max={pageCount}
                value={last}
                disabled={busy}
                onChange={(event) => onLast(Number(event.target.value))}
              />
            </label>
            <span className="range__count tnum">{strings.rangePages(pages)}</span>
          </div>

          {!inside && (
            <span className="result__line result__line--warn">{strings.rangeOutside(pageCount)}</span>
          )}

          <div className="seg" role="group" aria-label={strings.rangeNotesTitle}>
            <button
              type="button"
              className="seg__btn"
              aria-pressed={notes === 'embedded'}
              disabled={busy}
              onClick={() => onNotes('embedded')}
            >
              {strings.rangeNotesEmbedded}
            </button>
            <button
              type="button"
              className="seg__btn"
              aria-pressed={notes === 'separate'}
              disabled={busy}
              onClick={() => onNotes('separate')}
            >
              {strings.rangeNotesSeparate}
            </button>
          </div>
          <span className="result__line result__line--muted">
            {notes === 'embedded' ? strings.rangeNotesEmbeddedHint : strings.rangeNotesSeparateHint}
          </span>

          {notes === 'separate' && (
            <div className="range">
              <span className="range__path" dir="ltr">
                {notesPath ?? strings.rangeNoNotesPath}
              </span>
              <button type="button" className="btn btn--sm" onClick={onPickNotesPath} disabled={busy}>
                <Icon name="folder" />
                <span>{strings.rangePickNotesPath}</span>
              </button>
            </div>
          )}

          {report && (
            <div className="result" role="status">
              <span className="result__title">{strings.rangeDone(report.pages_written)}</span>
              <span className="result__line tnum">
                {strings.rangeWritten(
                  formatBytes(report.output_bytes),
                  report.notes_embedded,
                  report.notes_file,
                )}
              </span>
              {report.skipped_notes + report.skipped_strokes + report.skipped_boxes + report.skipped_rects + report.skipped_images > 0 && (
                <span className="result__line result__line--muted tnum">
                  {strings.rangeSkipped(
                    report.skipped_notes,
                    report.skipped_strokes,
                    report.skipped_boxes,
                    report.skipped_rects,
                    report.skipped_images,
                  )}
                </span>
              )}
            </div>
          )}

          {notesFailed && (
            <div className="result" role="alert">
              {/* The PDF is already on disk: this must never read as "nothing
                  happened", so the block says what was written first. */}
              <span className="result__title">{strings.rangeNotesFailedTitle}</span>
              <span className="result__line">{strings.rangeNotesFailedBody}</span>
              {/* A sentence, not a path: it has to wrap rather than be cut
                  short, which is what the path style does. */}
              <span className="result__line">
                <EngineRun text={notesFailed} />
              </span>
            </div>
          )}

          {error && (
            <div className="result result--plain" role="alert">
              <span className="result__title">{strings.rangeRefusedTitle}</span>
              <span className="result__line result__line--warn">
                <EngineRun text={error} />
              </span>
            </div>
          )}
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note">{strings.rangeFootNote}</span>
          <button type="button" className="btn btn--sm" onClick={onClose} disabled={busy}>
            {strings.cancel}
          </button>
          <button
            ref={runRef}
            type="button"
            className="btn btn--primary btn--sm"
            onClick={onRun}
            disabled={busy || !inside}
          >
            <Icon name={busy ? 'spinner' : 'export'} className={busy ? 'spin' : undefined} />
            <span>{busy ? strings.rangeWorking : strings.rangeRun}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
