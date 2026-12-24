import { useEffect, useRef } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';
import { EngineRun } from './EngineRun';
import type { CompressPreset, CompressReport, CompressReadout } from '../bridge';

/** The engine's own settings behind each choice, sent with the call. */
export const COMPRESS_PRESETS: Record<CompressPreset, { dpi: number; quality: number }> = {
  smallest: { dpi: 150, quality: 65 },
  balanced: { dpi: 200, quality: 75 },
  quality: { dpi: 300, quality: 85 },
};

export type CompressOutcome =
  | { kind: 'done'; readout: CompressReadout; output: string }
  | { kind: 'refused'; message: string };

export interface CompressSheetProps {
  open: boolean;
  strings: UiStrings;
  fileName: string;
  preset: CompressPreset;
  busy: boolean;
  outcome: CompressOutcome | null;
  onPreset: (preset: CompressPreset) => void;
  onClose: () => void;
  onConfirm: () => void;
  /** Where to go to put the original back, when the engine kept a copy. */
  onRestore: () => void;
  /** The file's size on disk now, read before the pass runs. */
  before: number | null;
}

/** Bytes as a short size a person reads at a glance. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 KB';
  const mb = bytes / (1024 * 1024);
  if (mb >= 1) return `${mb.toFixed(1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

const PRESETS: {
  id: CompressPreset;
  title: keyof UiStrings;
  hint: string;
  trade: keyof UiStrings;
}[] = [
  { id: 'smallest', title: 'compressSmallest', hint: '150 dpi · quality 65', trade: 'compressTradeSmallest' },
  { id: 'balanced', title: 'compressBalanced', hint: '200 dpi · quality 75', trade: 'compressTradeBalanced' },
  { id: 'quality', title: 'compressQuality', hint: '300 dpi · quality 85', trade: 'compressTradeQuality' },
];

/** The saving, from the report's own numbers. */
export function savedPercent(report: CompressReport): number {
  if (!report.original_bytes) return 0;
  return Math.round((report.saved_bytes / report.original_bytes) * 100);
}

/**
 * Compress a copy of the open PDF. The engine writes only when the copy is
 * smaller and page for page the same; a refusal is a plain answer, not a
 * failure, so it reads as one.
 */
export function CompressSheet({
  open,
  strings,
  fileName,
  preset,
  busy,
  outcome,
  onPreset,
  onClose,
  onConfirm,
  onRestore,
  before,
}: CompressSheetProps) {
  const confirmRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (open) confirmRef.current?.focus();
  }, [open]);

  if (!open) return null;

  const readout = outcome && outcome.kind === 'done' ? outcome.readout : null;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.compressTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.compressTitle}</h2>
            <p className="sheet__subtitle">{strings.compressSubtitle}</p>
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
          <div className="file" dir="ltr">
            <span className="file__name">{fileName}</span>
          </div>

          <p className="modal__line">{strings.compressActualSize}</p>

          <div className="opts" role="radiogroup" aria-label={strings.compressTitle}>
            {PRESETS.map((entry) => (
              <button
                key={entry.id}
                type="button"
                className="opt"
                role="radio"
                aria-checked={preset === entry.id}
                data-active={preset === entry.id ? 'true' : 'false'}
                data-dim={outcome && preset !== entry.id ? 'true' : 'false'}
                disabled={busy}
                onClick={() => onPreset(entry.id)}
              >
                <span className="opt__dot" aria-hidden="true" />
                <span className="opt__body">
                  <span className="opt__title">
                    {String(strings[entry.title])}
                    {entry.id === 'balanced' && (
                      <span className="opt__badge">{strings.compressDefault}</span>
                    )}
                  </span>
                  <span className="opt__hint" dir="ltr">
                    {entry.hint}
                  </span>
                  <span className="opt__trade">{String(strings[entry.trade])}</span>
                </span>
              </button>
            ))}
          </div>

          {before !== null && !readout && (
            <span className="result__line result__line--muted tnum">
              {strings.compressCurrentSize(formatBytes(before))}
            </span>
          )}

          {readout && (
            <div className="result" role="status">
              {/* The engine's own sentence, as written: it decides whether the
                  saving counts, so the sheet does not compute a verdict. */}
              <span className="result__title">
                <EngineRun text={readout.summary} />
              </span>
              <div className="result__sizes tnum" dir="ltr">
                <span className="result__from">{formatBytes(readout.before_bytes)}</span>
                <Icon name="chevron" className="icon--flip" />
                <span className="result__to">{formatBytes(readout.after_bytes)}</span>
              </div>
              <span className="result__line result__line--muted">
                {strings.compressSettingRan(
                  String(strings[PRESETS.find((entry) => entry.id === preset)?.title ?? 'compressBalanced']),
                  COMPRESS_PRESETS[preset].dpi,
                  COMPRESS_PRESETS[preset].quality,
                )}
              </span>
              <span className="result__line result__line--muted">
                {strings.compressSavedTo} <span dir="ltr">{readout.output}</span>
              </span>
              {readout.changes.length > 0 && (
                <details className="result__more">
                  <summary>{strings.compressChanges}</summary>
                  <ul>
                    {readout.changes.map((change) => (
                      <li key={change}>
                        <EngineRun text={change} />
                      </li>
                    ))}
                  </ul>
                </details>
              )}
              {readout.snapshot && (
                <div className="version__confirm">
                  <span className="result__line result__line--muted">
                    {strings.compressKeptOriginal}
                  </span>
                  <button type="button" className="btn btn--sm" onClick={onRestore}>
                    <Icon name="clock" />
                    <span>{strings.compressRestoreOriginal}</span>
                  </button>
                </div>
              )}
            </div>
          )}

          {outcome?.kind === 'refused' && (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.compressRefusedTitle}</span>
              <span className="result__line">{strings.compressRefusedHint}</span>
              <span className="result__path" dir="ltr">
                {outcome.message}
              </span>
            </div>
          )}
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note">{strings.compressKeeps}</span>
          <button type="button" className="btn btn--sm" onClick={onClose}>
            {outcome?.kind === 'done' ? strings.compressBack : strings.cancel}
          </button>
          <button
            ref={confirmRef}
            type="button"
            className="btn btn--primary btn--sm"
            onClick={onConfirm}
            disabled={busy}
          >
            <Icon name={busy ? 'spinner' : 'export'} className={busy ? 'spin' : undefined} />
            <span>
              {busy
                ? strings.compressWorking
                : outcome?.kind === 'done'
                  ? strings.compressAgain
                  : strings.compressRun}
            </span>
          </button>
        </div>
      </div>
    </div>
  );
}
