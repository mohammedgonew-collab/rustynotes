import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';
import type { Mode } from '../App';

const MODES: { mode: Mode; key: string }[] = [
  { mode: 'read', key: '1' },
  { mode: 'annotate', key: '2' },
  { mode: 'edit', key: '3' },
];

export interface ViewControlsProps {
  strings: UiStrings;
  page: number;
  pageCount: number;
  zoomPercent: number;
  hasDocument: boolean;
  mode: Mode;
  onMode: (mode: Mode) => void;
  /** Study mode keeps the pager and the zoom but has no mode switch. */
  showModes?: boolean;
  canZoomIn: boolean;
  canZoomOut: boolean;
  onPrevPage: () => void;
  onNextPage: () => void;
  onZoomIn: () => void;
  onZoomOut: () => void;
  onZoomReset: () => void;
}

/**
 * Page navigation and zoom, as one block. Where it sits is still open between
 * the top bar and a bottom bar, so it lives here on its own: moving it later is
 * a change of placement, not a rewrite.
 */
export function ViewControls({
  strings,
  page,
  pageCount,
  zoomPercent,
  hasDocument,
  mode,
  onMode,
  showModes = true,
  canZoomIn,
  canZoomOut,
  onPrevPage,
  onNextPage,
  onZoomIn,
  onZoomOut,
  onZoomReset,
}: ViewControlsProps) {
  const label = {
    read: strings.modeRead,
    annotate: strings.modeAnnotate,
    edit: strings.modeEdit,
  } as const;
  const atFirstPage = !hasDocument || page <= 1;
  const atLastPage = !hasDocument || page >= pageCount;

  return (
    <div className="viewctl">
      <div
        className="cluster cluster--page"
        role="group"
        aria-label={strings.pageOf(page, pageCount)}
        hidden={!hasDocument}
      >
        <button
          type="button"
          className="cluster__btn"
          onClick={onPrevPage}
          disabled={atFirstPage}
          aria-label={strings.previousPage}
          title={strings.previousPage}
        >
          <Icon name="chevron" className="icon--mirror" />
        </button>
        <span className="cluster__value tnum" aria-live="polite">
          {hasDocument ? strings.pageOf(page, pageCount) : strings.pageShort(0, 0)}
        </span>
        <button
          type="button"
          className="cluster__btn"
          onClick={onNextPage}
          disabled={atLastPage}
          aria-label={strings.nextPage}
          title={strings.nextPage}
        >
          <Icon name="chevron" className="icon--flip" />
        </button>
      </div>

      {showModes && (
      <div className="seg" role="group" aria-label={strings.modeAnnotate}>
        {MODES.map((entry) => (
          <button
            key={entry.mode}
            type="button"
            className="seg__btn"
            aria-pressed={mode === entry.mode}
            aria-label={`${label[entry.mode]} (${entry.key})`}
            title={`${label[entry.mode]} · ${entry.key}`}
            onClick={() => onMode(entry.mode)}
          >
            {label[entry.mode]}
          </button>
        ))}
      </div>
      )}

      <div
        className="cluster cluster--zoom"
        dir="ltr"
        role="group"
        aria-label={strings.zoomReset}
        hidden={!hasDocument}
      >
        <button
          type="button"
          className="cluster__btn"
          onClick={onZoomOut}
          disabled={!hasDocument || !canZoomOut}
          aria-label={strings.zoomOut}
          title={strings.zoomOut}
        >
          <Icon name="minus" />
        </button>
        <button
          type="button"
          className="cluster__value tnum"
          onClick={onZoomReset}
          disabled={!hasDocument}
          aria-label={strings.zoomAria(zoomPercent)}
          title={strings.zoomReset}
        >
          {strings.statusZoom(zoomPercent)}
        </button>
        <button
          type="button"
          className="cluster__btn"
          onClick={onZoomIn}
          disabled={!hasDocument || !canZoomIn}
          aria-label={strings.zoomIn}
          title={strings.zoomIn}
        >
          <Icon name="plus" />
        </button>
      </div>
    </div>
  );
}
