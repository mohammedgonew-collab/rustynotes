import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import { EngineRun } from './EngineRun';
import type { UiStrings } from '../i18n/translations';
import type {
  OcrDocumentReport,
  OcrLanguage,
  OcrPageReport,
  OcrPageStatus,
  OcrReadiness,
} from '../bridge';

/** What a document run has finished so far. */
export type OcrProgress = {
  /** The page the engine last reported, one-based. */
  page: number;
  done: number;
  total: number;
  recognised: number;
  failed: number;
};

export interface OcrSheetProps {
  open: boolean;
  strings: UiStrings;
  fileName: string;
  pageCount: number;
  /** Zero-based, as the rest of the app counts pages. */
  currentPage: number;
  busy: boolean;
  status: OcrPageStatus[] | null;
  /** Whether recognition can run at all, and which language files are installed. */
  readiness: OcrReadiness | null;
  /** null means both shipped languages. */
  languages: OcrLanguage[] | null;
  progress: OcrProgress | null;
  last: OcrDocumentReport | null;
  lastPage: OcrPageReport | null;
  onLanguages: (next: OcrLanguage[] | null) => void;
  onRunPage: () => void;
  onRunDocument: () => void;
  onClose: () => void;
}

const LANGS: { value: OcrLanguage[] | null; key: keyof UiStrings }[] = [
  { value: null, key: 'ocrLangBoth' },
  { value: ['eng'], key: 'ocrLangEng' },
  { value: ['ara'], key: 'ocrLangAra' },
];

/**
 * The text layer a scan is missing. Recognised text is written into the PDF
 * itself as an invisible layer, so there is nothing to insert afterwards: the
 * sheet reports state, offers the two runs, and shows the run as it goes.
 */
export function OcrSheet({
  open,
  strings,
  fileName,
  pageCount,
  currentPage,
  busy,
  status,
  readiness,
  languages,
  progress,
  last,
  lastPage,
  onLanguages,
  onRunPage,
  onRunDocument,
  onClose,
}: OcrSheetProps) {
  const runRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open || busy) return;
    runRef.current?.focus();
  }, [open, busy]);

  if (!open) return null;

  const at = status?.[currentPage] ?? null;
  const available = readiness?.available ?? false;
  const engPresent = readiness?.languages.find((entry) => entry.code === 'eng')?.present ?? false;
  const araPresent = readiness?.languages.find((entry) => entry.code === 'ara')?.present ?? false;
  const langBlocked = (value: OcrLanguage[] | null) => {
    if (!value) return !(engPresent && araPresent);
    return value.some((code) => (code === 'eng' ? !engPresent : !araPresent));
  };
  const needs = status?.filter((entry) => entry.state === 'NeedsOcr').length ?? 0;
  const has = status?.filter((entry) => entry.state === 'HasText').length ?? 0;
  const done = status?.filter((entry) => entry.state === 'Recognised').length ?? 0;
  const canPage = available && !busy && at?.state === 'NeedsOcr';
  const canDoc = available && !busy && needs > 0;
  const stateWord =
    at?.state === 'HasText'
      ? strings.ocrStateHasText
      : at?.state === 'Recognised'
        ? strings.ocrStateRecognised
        : strings.ocrStateNeeds;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.ocrTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget && !busy) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.ocrTitle}</h2>
            <p className="sheet__subtitle">{strings.ocrSubtitle}</p>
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
            <span className="file__meta">{strings.peekPages(pageCount)}</span>
          </div>

          <div className="field">
            <span className="field__label">{strings.ocrLanguage}</span>
            <div className="seg" role="group" aria-label={strings.ocrLanguage}>
              {LANGS.map((entry) => (
                <button
                  key={String(entry.value)}
                  type="button"
                  className="seg__btn"
                  aria-pressed={String(entry.value) === String(languages)}
                  disabled={busy || langBlocked(entry.value)}
                  title={langBlocked(entry.value) ? (readiness?.reason ?? '') : undefined}
                  onClick={() => onLanguages(entry.value)}
                >
                  {String(strings[entry.key])}
                </button>
              ))}
            </div>
          </div>

          {readiness && !available && (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.ocrUnavailable}</span>
              {readiness.reason && (
                <span className="result__line result__line--warn">
                  {strings.ocrEngineLead}
                  <EngineRun text={readiness.reason} />
                </span>
              )}
            </div>
          )}

          {readiness && available && readiness.reason && (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.ocrPartial}</span>
              <span className="result__line result__line--warn">
                {strings.ocrEngineLead}
                <EngineRun text={readiness.reason} />
              </span>
            </div>
          )}

          <div className="ocr-row">
            <div className="ocr-row__body">
              <span className="ocr-row__title">
                {strings.ocrPageOf(currentPage + 1)}
                <span className="ocr-state" data-state={at?.state ?? 'NeedsOcr'}>
                  {stateWord}
                </span>
              </span>
              <span className="ocr-row__hint">
                {at?.state === 'HasText'
                  ? strings.ocrPageAlreadyText
                  : at?.state === 'Recognised'
                    ? strings.ocrPageAlreadyRecognised
                    : strings.ocrHereNeeds}
              </span>
            </div>
            <button
              type="button"
              className="btn btn--sm"
              disabled={!canPage}
              onClick={onRunPage}
            >
              <Icon name={busy ? 'spinner' : 'check'} className={busy ? 'spin' : undefined} />
              <span>{strings.ocrThisPage}</span>
            </button>
          </div>

          <div className="ocr-row">
            <div className="ocr-row__body">
              <span className="ocr-row__title">{strings.ocrNeeds(needs)}</span>
              <span className="ocr-row__hint">
                {strings.ocrHas(has)}
                {done > 0 ? ` · ${strings.ocrRecognisedCount(done)}` : ''}
              </span>
            </div>
            <button
              ref={runRef}
              type="button"
              className="btn btn--primary btn--sm"
              disabled={!canDoc}
              onClick={onRunDocument}
            >
              <Icon name={busy ? 'spinner' : 'export'} className={busy ? 'spin' : undefined} />
              <span>{busy ? strings.ocrRunning : strings.ocrWholeDoc}</span>
            </button>
          </div>

          {busy && progress && (
            <div className="ocr-progress" role="status" aria-live="polite">
              <div className="ocr-progress__line">
                <span>{strings.ocrRunPage(progress.page, progress.total)}</span>
                <span className="tnum">
                  {strings.ocrRunCounts(
                    progress.done,
                    progress.total,
                    progress.recognised,
                    progress.failed,
                  )}
                </span>
              </div>
              <div
                className="ocr-progress__track"
                role="progressbar"
                aria-valuemin={0}
                aria-valuemax={progress.total}
                aria-valuenow={progress.done}
                aria-label={strings.ocrRunPage(progress.page, progress.total)}
              >
                <span
                  className="ocr-progress__fill"
                  style={{ width: `${(progress.done / Math.max(1, progress.total)) * 100}%` }}
                />
              </div>
              <span className="ocr-progress__note">{strings.ocrNoStop}</span>
            </div>
          )}

          {!busy && last && (
            <div className="result" role="status">
              <span className="result__title">
                {strings.ocrSummary(last.recognised, last.skipped, last.failed)}
              </span>
              {last.pages
                .filter((entry) => entry.outcome === 'Failed')
                .map((entry) => (
                  <span className="result__line result__line--warn" key={entry.page_index}>
                    {strings.ocrFailedPage(entry.page_index + 1)}{' '}
                    {strings.ocrEngineLead}
                    <EngineRun text={entry.error ?? ''} />
                  </span>
                ))}
            </div>
          )}

          {!busy && !last && lastPage && (
            <div className="result" role="status">
              <span className="result__title">
                {lastPage.outcome === 'Recognised'
                  ? strings.ocrPageDone(lastPage.words)
                  : lastPage.outcome === 'AlreadyHasText'
                    ? strings.ocrPageAlreadyText
                    : lastPage.outcome === 'AlreadyRecognised'
                      ? strings.ocrPageAlreadyRecognised
                      : strings.ocrPageFailed}
              </span>
              {lastPage.error && (
                <span className="result__line result__line--warn">
                  {strings.ocrEngineLead}
                  <EngineRun text={lastPage.error} />
                </span>
              )}
            </div>
          )}
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note">{strings.ocrWritesLayer}</span>
          <button type="button" className="btn btn--sm" onClick={onClose} disabled={busy}>
            {strings.cancel}
          </button>
        </div>
      </div>
    </div>
  );
}
