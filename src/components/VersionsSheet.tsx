import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import { EngineRun } from './EngineRun';
import type { UiStrings } from '../i18n/translations';
import type { FileVersion, RestoreReport } from '../bridge';

export interface VersionsSheetProps {
  open: boolean;
  strings: UiStrings;
  lang: 'en' | 'ar';
  fileName: string;
  versions: FileVersion[] | null;
  busy: boolean;
  /** The version the confirmation is open on. */
  pending: FileVersion | null;
  last: RestoreReport | null;
  onClose: () => void;
  onAsk: (version: FileVersion | null) => void;
  onRestore: (version: FileVersion) => void;
}

const when = (unix: number, lang: 'en' | 'ar') =>
  new Date(unix * 1000).toLocaleString(lang === 'ar' ? 'ar-EG' : 'en-GB', {
    day: '2-digit',
    month: 'short',
    hour: '2-digit',
    minute: '2-digit',
  });

const size = (bytes: number) =>
  bytes >= 1024 * 1024
    ? `${(bytes / (1024 * 1024)).toFixed(1)} MB`
    : `${Math.max(1, Math.round(bytes / 1024))} KB`;

/**
 * The copies kept of the open file. Every write to a handout copies it aside
 * first, and this is where those copies can be seen and put back. A version is
 * the PDF and its notes together, so restoring one puts both back.
 */
export function VersionsSheet({
  open,
  strings,
  lang,
  fileName,
  versions,
  busy,
  pending,
  last,
  onClose,
  onAsk,
  onRestore,
}: VersionsSheetProps) {
  const keepRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open || busy || !pending) return;
    keepRef.current?.focus();
  }, [open, busy, pending]);

  if (!open) return null;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.versionsTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget && !busy) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.versionsTitle}</h2>
            <p className="sheet__subtitle">{strings.versionsSubtitle}</p>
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

          {!versions || versions.length === 0 ? (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.versionsEmpty}</span>
              <span className="result__line">{strings.versionsEmptyRename}</span>
            </div>
          ) : (
            <ul className="versions">
              {versions.map((version, index) => {
                /* The engine's Version carries no page or notes count today; both
                   arrive with the .meta beside each copy, and slot in here. */
                const pages = version.pages ?? null;
                const notesCount = version.notes_count ?? null;
                return (
                  <li className="version" key={version.id} data-newest={index === 0 ? 'true' : 'false'}>
                    <div className="version__body">
                      <span className="version__when tnum">
                        {when(version.taken_at_unix, lang)}
                      </span>
                      <span className="version__facts tnum">
                        {pages !== null ? `${strings.versionsPages(pages)} · ` : ''}
                        {size(version.bytes)}
                        {version.notes
                          ? ` · ${strings.versionsWithNotes} (${size(version.notes.bytes)})`
                          : ` · ${strings.versionsNoNotes}`}
                        {notesCount !== null ? ` · ${strings.versionsNotes(notesCount)}` : ''}
                      </span>
                    </div>
                    {index === 0 ? (
                      /* The newest copy is the file as it is on disk right now,
                         so there is nothing to put back: a Restore button here
                         would offer to undo the present. */
                      <span className="version__now">{strings.versionsCurrent}</span>
                    ) : (
                      <button
                        type="button"
                        className="btn btn--sm"
                        disabled={busy}
                        onClick={() => onAsk(version)}
                        aria-label={`${strings.versionsRestore} · ${when(version.taken_at_unix, lang)}`}
                      >
                        <Icon name="rotate" />
                        <span>{strings.versionsRestore}</span>
                      </button>
                    )}
                  </li>
                );
              })}
            </ul>
          )}

          {pending && (
            <div className="result" role="alertdialog" aria-live="assertive">
              <span className="result__title">
                {strings.versionsConfirmTitle(when(pending.taken_at_unix, lang))}
              </span>
              <span className="result__line">{strings.versionsConfirmBody}</span>
              <div className="version__confirm">
                <button
                  type="button"
                  className="btn btn--sm"
                  onClick={() => onAsk(null)}
                  disabled={busy}
                >
                  {strings.cancel}
                </button>
                <button
                  ref={keepRef}
                  type="button"
                  className="btn btn--primary btn--sm"
                  onClick={() => onRestore(pending)}
                  disabled={busy}
                >
                  <Icon name={busy ? 'spinner' : 'check'} className={busy ? 'spin' : undefined} />
                  <span>{busy ? strings.versionsRestoring : strings.versionsConfirmGo}</span>
                </button>
              </div>
            </div>
          )}

          {!busy && last && (
            <div className="result" role="status">
              <span className="result__title">{strings.versionsDone}</span>
              <span className="result__line">
                {strings.versionsEngineLead}
                <EngineRun text={last.structure} className="tnum" />
              </span>
              <span className="result__line">{strings.versionsChecks(last.checks.length)}</span>
              {last.checks.length > 0 && (
                <details className="result__more">
                  <summary>{strings.versionsChecked}</summary>
                  <ul>
                    {last.checks.map((check) => (
                      <li key={check}>
                    <EngineRun text={check} />
                  </li>
                    ))}
                  </ul>
                </details>
              )}
            </div>
          )}
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note">{strings.versionsFootNote}</span>
          <button type="button" className="btn btn--sm" onClick={onClose} disabled={busy}>
            {strings.versionsClose}
          </button>
        </div>
      </div>
    </div>
  );
}
