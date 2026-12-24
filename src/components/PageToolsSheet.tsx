import { useEffect, useRef, useState } from 'react';
import { Icon } from './Icon';
import { EngineRun } from './EngineRun';
import type { UiStrings } from '../i18n/translations';
import type { PageToolReport } from '../bridge';

export type PageToolId =
  | 'rotate'
  | 'delete'
  | 'reorder'
  | 'extract'
  | 'split'
  | 'insert';

export type PageToolOutcome =
  | { kind: 'done'; tool: PageToolId; report: PageToolReport; outputs: string[] }
  | { kind: 'refused'; message: string };

export interface PageToolsSheetProps {
  open: boolean;
  strings: UiStrings;
  fileName: string;
  pageCount: number;
  currentPage: number;
  busy: boolean;
  outcome: PageToolOutcome | null;
  onClose: () => void;
  onRun: (tool: PageToolId, input: {
    pages: number[];
    order: number[];
    degrees: number;
    at: number;
    source: string | null;
  }) => void;
  onPickSource: () => void;
  source: string | null;
}

/** "1, 3, 5-7" as zero-based page indices; anything else is ignored. */
export function parsePageList(text: string, pageCount: number): number[] {
  const out = new Set<number>();
  for (const part of text.split(',')) {
    const piece = part.trim();
    if (!piece) continue;
    const range = piece.match(/^(\d+)\s*[-–]\s*(\d+)$/);
    if (range) {
      const from = Number(range[1]);
      const to = Number(range[2]);
      for (let at = Math.min(from, to); at <= Math.max(from, to); at += 1) {
        if (at >= 1 && at <= pageCount) out.add(at - 1);
      }
      continue;
    }
    const single = Number(piece);
    if (Number.isInteger(single) && single >= 1 && single <= pageCount) {
      out.add(single - 1);
    }
  }
  return [...out].sort((a, b) => a - b);
}

const TOOLS: { id: PageToolId; title: keyof UiStrings; hint: keyof UiStrings }[] = [
  { id: 'rotate', title: 'toolRotate', hint: 'toolRotateHint' },
  { id: 'delete', title: 'toolDelete', hint: 'toolDeleteHint' },
  { id: 'reorder', title: 'toolReorder', hint: 'toolReorderHint' },
  { id: 'extract', title: 'toolExtract', hint: 'toolExtractHint' },
  { id: 'split', title: 'toolSplit', hint: 'toolSplitHint' },
  { id: 'insert', title: 'toolInsert', hint: 'toolInsertHint' },
];

/**
 * The page tools, one sheet: pick a tool, give it pages, run it. Every one of
 * them writes a new file and leaves the open document alone.
 */
export function PageToolsSheet({
  open,
  strings,
  fileName,
  pageCount,
  currentPage,
  busy,
  outcome,
  onClose,
  onRun,
  onPickSource,
  source,
}: PageToolsSheetProps) {
  const [tool, setTool] = useState<PageToolId>('rotate');
  const [pages, setPages] = useState('');
  const [order, setOrder] = useState('');
  const [degrees, setDegrees] = useState(90);
  const [at, setAt] = useState('2');
  const confirmRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!open) return;
    setPages(String(currentPage));
    setOrder('');
    setAt(String(Math.min(pageCount, Math.max(2, currentPage + 1))));
    confirmRef.current?.focus();
  }, [open, currentPage, pageCount]);

  if (!open) return null;

  const parsedPages = parsePageList(pages, pageCount);
  const parsedOrder = parsePageList(order, pageCount);
  const needsPages = tool === 'rotate' || tool === 'delete' || tool === 'extract';
  const ready =
    tool === 'reorder'
      ? parsedOrder.length === pageCount
      : tool === 'split'
        ? Number(at) >= 1 && Number(at) <= pageCount
        : tool === 'insert'
          ? Boolean(source) && parsedPages.length > 0
          : parsedPages.length > 0;

  return (
    <div
      className="scrim scrim--modal"
      role="dialog"
      aria-modal="true"
      aria-label={strings.pageToolsTitle}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="modal">
        <div className="sheet__head">
          <div>
            <h2 className="sheet__title">{strings.pageToolsTitle}</h2>
            <p className="sheet__subtitle">{strings.pageToolsSubtitle}</p>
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
            <span className="file__meta">{strings.peekPages(pageCount)}</span>
          </div>

          <div className="opts" role="radiogroup" aria-label={strings.pageToolsTitle}>
            {TOOLS.map((entry) => (
              <button
                key={entry.id}
                type="button"
                className="opt"
                role="radio"
                aria-checked={tool === entry.id}
                data-active={tool === entry.id ? 'true' : 'false'}
                disabled={busy}
                onClick={() => setTool(entry.id)}
              >
                <span className="opt__dot" aria-hidden="true" />
                <span className="opt__body">
                  <span className="opt__title">{String(strings[entry.title])}</span>
                  <span className="opt__trade">{String(strings[entry.hint])}</span>
                </span>
              </button>
            ))}
          </div>

          {needsPages && (
            <label className="field">
              <span className="field__label">{strings.pagesLabel}</span>
              <input
                className="field__input"
                dir="ltr"
                value={pages}
                onChange={(event) => setPages(event.target.value)}
                placeholder="1, 3, 5-7"
              />
              <span className="field__hint">{strings.pagesHint}</span>
            </label>
          )}

          {tool === 'rotate' && (
            <div className="field">
              <span className="field__label">{strings.degreesLabel}</span>
              <div className="seg" role="group" aria-label={strings.degreesLabel}>
                {[90, 180, 270].map((value) => (
                  <button
                    key={value}
                    type="button"
                    className="seg__btn"
                    aria-pressed={degrees === value}
                    onClick={() => setDegrees(value)}
                  >
                    {value}°
                  </button>
                ))}
              </div>
            </div>
          )}

          {tool === 'reorder' && (
            <label className="field">
              <span className="field__label">{strings.orderLabel}</span>
              <input
                className="field__input"
                dir="ltr"
                value={order}
                onChange={(event) => setOrder(event.target.value)}
                placeholder={`3, 1, 2, ${pageCount}`}
              />
              <span className="field__hint">
                {strings.orderHint(pageCount, parsedOrder.length)}
              </span>
            </label>
          )}

          {(tool === 'split' || tool === 'insert') && (
            <label className="field">
              <span className="field__label">{strings.splitAtLabel}</span>
              <input
                className="field__input"
                dir="ltr"
                value={at}
                onChange={(event) => setAt(event.target.value.replace(/[^0-9]/g, ''))}
              />
              <span className="field__hint">{strings.splitAtHint(pageCount)}</span>
            </label>
          )}

          {tool === 'insert' && (
            <div className="field">
              <span className="field__label">{strings.sourceLabel}</span>
              <div className="field__row">
                <span className="field__value" dir="ltr">
                  {source ?? strings.sourceNone}
                </span>
                <button type="button" className="btn btn--sm" onClick={onPickSource}>
                  <Icon name="folder" />
                  <span>{strings.sourcePick}</span>
                </button>
              </div>
            </div>
          )}

          {outcome?.kind === 'done' && (() => {
            /* What followed the page and what did not. The engine counts each
               kind; the totals are summed here because carried(), dropped()
               and warnings() are methods on its side, not fields on the wire. */
            const carry = outcome.report.carry;
            const came = carry
              ? carry.notes.carried +
                carry.marks.strokes +
                carry.marks.boxes +
                carry.marks.rects +
                carry.marks.images
              : 0;
            const left = carry ? carry.notes.dropped + carry.marks.dropped : 0;
            const approximate = carry ? carry.notes.approximate : 0;
            /* The engine's own sentences: the report's, and the carry's, which
               live one level down and are the ones that explain a mark that
               could not follow its page. */
            const warnings = [
              ...(outcome.report.warnings ?? []),
              ...(carry ? [...carry.notes.warnings, ...carry.marks.warnings] : []),
            ];
            return (
              <div className="result" role="status">
                <span className="result__title">
                  {strings.toolDone(
                    outcome.report.pages_written ?? 0,
                    outcome.outputs.join(' · '),
                  )}
                </span>
                {came > 0 && (
                  <span className="result__line" data-carry="came">
                    {strings.toolCarryCame(came)}
                  </span>
                )}
                {left > 0 && (
                  <span className="result__line result__line--warn" data-carry="left">
                    {strings.toolCarryLeft(left)}
                  </span>
                )}
                {approximate > 0 && (
                  <span className="result__line" data-carry="approximate">
                    {strings.toolCarryApproximate(approximate)}
                  </span>
                )}
                {/* The engine's own sentences, each on its own line and in its
                    own LTR run: joined into one line they lose their full stops
                    and reorder inside Arabic. */}
                {warnings.map((warning, index) => (
                  <span
                    key={`${index}-${warning.slice(0, 12)}`}
                    className="result__line result__line--warn"
                    data-carry="warning"
                  >
                    <EngineRun text={warning} />
                  </span>
                ))}
              </div>
            );
          })()}

          {outcome?.kind === 'refused' && (
            <div className="result result--plain" role="status">
              <span className="result__title">{strings.toolRefused}</span>
              <span className="result__line">{outcome.message}</span>
            </div>
          )}
        </div>

        <div className="sheet__foot">
          <span className="sheet__foot-note">{strings.toolKeepsOriginal}</span>
          <button type="button" className="btn btn--sm" onClick={onClose}>
            {strings.cancel}
          </button>
          <button
            ref={confirmRef}
            type="button"
            className="btn btn--primary btn--sm"
            disabled={busy || !ready}
            onClick={() =>
              onRun(tool, {
                pages: parsedPages,
                order: parsedOrder,
                degrees,
                at: Number(at),
                source,
              })
            }
          >
            <Icon name={busy ? 'spinner' : 'export'} className={busy ? 'spin' : undefined} />
            <span>{busy ? strings.toolRunning : strings.toolRun}</span>
          </button>
        </div>
      </div>
    </div>
  );
}
