import { useEffect } from 'react';
import { Icon } from './Icon';
import { EngineRun } from './EngineRun';
import type { UiStrings } from '../i18n/translations';
import type { PptInstallEvent, PptStatus } from '../bridge';

export interface PptxSheetProps {
  open: boolean;
  strings: UiStrings;
  /** The deck that asked for the converter. */
  fileName: string;
  /** What the converter's state is, or null while it is being read. */
  status: PptStatus | null;
  /** The install as it runs, or null before it starts. */
  progress: PptInstallEvent | null;
  /** A conversion or install failure, already worded for the person. */
  error: string | null;
  onInstall: () => void;
  onCancel: () => void;
  onClose: () => void;
}

/** Bytes as the person thinks of them: a unit that fits, and no false precision. */
function size(bytes: number, strings: UiStrings): string {
  if (!bytes || bytes < 0) return strings.pptxSizeUnknown;
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} ${strings.pptxUnitGb}`;
  return `${mb.toFixed(mb >= 100 ? 0 : 1)} ${strings.pptxUnitMb}`;
}

/**
 * The one-time offer, and the download it starts.
 *
 * A deck is shown by converting it to PDF, and the converter is a separate download of
 * about a hundred megabytes. The sheet says that plainly before anything is fetched:
 * what is being downloaded, how big it is, that it happens once, and that the app keeps
 * working exactly as it does now if he would rather not.
 */
export function PptxSheet({
  open,
  strings,
  fileName,
  status,
  progress,
  error,
  onInstall,
  onCancel,
  onClose,
}: PptxSheetProps) {
  const running = Boolean(progress) && progress?.phase !== 'failed' && progress?.phase !== 'done';

  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !running) onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [open, running, onClose]);

  if (!open) return null;

  const percent =
    progress && progress.total > 0
      ? Math.min(100, Math.round((progress.received / progress.total) * 100))
      : 0;
  const phase =
    progress?.phase === 'verifying'
      ? strings.pptxVerifying
      : progress?.phase === 'extracting'
        ? strings.pptxExtracting
        : strings.pptxDownloading;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.pptxTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget && !running) onClose();
      }}
    >
      <div className="modal pptx-sheet">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.pptxTitle}</h2>
            <p className="sheet__subtitle">{fileName}</p>
          </div>
          <button
            type="button"
            className="btn btn--ghost btn--sm btn--icon sheet__close"
            onClick={onClose}
            disabled={running}
            aria-label={strings.exportClose}
            title={strings.exportClose}
          >
            <Icon name="close" />
          </button>
        </div>

        <div className="modal__body">
          <p className="pptx-sheet__lead">{strings.pptxLead(fileName)}</p>

          {status && !status.pinned && <p className="pptx-sheet__error">{strings.pptxUnavailable}</p>}

          {status?.pinned && (
            <dl className="pptx-sheet__facts">
              <dt>{strings.pptxSizeLabel}</dt>
              <dd>{size(status.compressed_bytes, strings)}</dd>
              <dt>{strings.pptxDiskLabel}</dt>
              <dd>{size(status.unpacked_bytes, strings)}</dd>
              <dt>{strings.pptxOnceLabel}</dt>
              <dd>{strings.pptxOnceValue}</dd>
              <dt>{strings.pptxLicenceLabel}</dt>
              <dd>
                <EngineRun text={`LibreOffice ${status.version} · ${status.licence}`} />
              </dd>
            </dl>
          )}

          {status && status.partial_bytes > 0 && !running && (
            <p className="pptx-sheet__note">{strings.pptxResume(size(status.partial_bytes, strings))}</p>
          )}

          {running && (
            <div className="pptx-sheet__progress">
              <div
                className="pptx-sheet__bar"
                role="progressbar"
                aria-valuenow={percent}
                aria-valuemin={0}
                aria-valuemax={100}
              >
                <span style={{ width: `${percent}%` }} />
              </div>
              <p className="pptx-sheet__status">
                {phase} · {size(progress?.received ?? 0, strings)} /{' '}
                {size(progress?.total ?? 0, strings)}
              </p>
            </div>
          )}

          {error && <p className="pptx-sheet__error">{error}</p>}

          <p className="pptx-sheet__note">{strings.pptxKeepsWorking}</p>
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note" />
          {running ? (
            <button type="button" className="btn btn--sm" onClick={onCancel}>
              {strings.pptxCancel}
            </button>
          ) : (
            <button type="button" className="btn btn--sm" onClick={onClose}>
              {strings.pptxNotNow}
            </button>
          )}
          <button
            type="button"
            className="btn btn--primary btn--sm"
            onClick={onInstall}
            disabled={running || !status?.pinned}
          >
            {status && status.partial_bytes > 0 ? strings.pptxResumeAction : strings.pptxDownload}
          </button>
        </div>
      </div>
    </div>
  );
}
