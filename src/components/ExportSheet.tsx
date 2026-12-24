import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';

export interface ExportSheetProps {
  open: boolean;
  strings: UiStrings;
  fileName: string;
  notesOnPage: number;
  notesTotal: number;
  busy: boolean;
  /** A pending page plan that no command can apply yet blocks the export. */
  blocked: boolean;
  blockedReason: string;
  onClose: () => void;
  onConfirm: () => void;
}

export function ExportSheet({
  open,
  strings,
  fileName,
  notesOnPage,
  notesTotal,
  busy,
  blocked,
  blockedReason,
  onClose,
  onConfirm,
}: ExportSheetProps) {
  const confirmRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (open) confirmRef.current?.focus();
  }, [open]);

  if (!open) return null;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.exportTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.exportTitle}</h2>
            <p className="sheet__subtitle">
              {strings.exportSubtitle(notesTotal)}
            </p>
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
          <div className="stat-row">
            <span className="stat-row__value tnum">{notesTotal}</span>
            <span>{strings.exportStatTotal}</span>
            <span className="file__meta-dot" aria-hidden="true" />
            <span className="stat-row__value tnum">{notesOnPage}</span>
            <span>{strings.exportStatPage}</span>
          </div>

          <div className="modal__note">
            <Icon name="info" />
            <span>{strings.exportScopeNote}</span>
          </div>

          {blocked && (
            <div className="modal__note modal__note--warn" role="status">
              <Icon name="info" />
              <span>{blockedReason}</span>
            </div>
          )}

          <div className="file" dir="ltr">
            <span className="file__name">{fileName}</span>
          </div>
        </div>

        <div className="sheet__foot">
          <span className="spacer" />
          <button type="button" className="btn btn--sm" onClick={onClose}>
            {strings.cancel}
          </button>
          <button
            ref={confirmRef}
            type="button"
            className="btn btn--primary btn--sm"
            onClick={onConfirm}
            disabled={busy || blocked || notesTotal === 0}
          >
            <Icon name={busy ? 'spinner' : 'export'} className={busy ? 'spin' : undefined} />
            <span>{busy ? strings.exporting : strings.exportChoose}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
