import { useCallback } from 'react';
import { Icon } from './Icon';
import { ViewControls } from './ViewControls';
import type { Mode } from '../App';
import type { UiStrings } from '../i18n/translations';
import { runningInTauri } from '../bridge';

export interface TopBarProps {
  strings: UiStrings;
  fileName: string;
  page: number;
  pageCount: number;
  notesTotal: number;
  zoomPercent: number;
  hasDocument: boolean;
  busy: boolean;
  canZoomIn: boolean;
  canZoomOut: boolean;
  railOpen: boolean;
  onToggleRail: () => void;
  onOpen: () => void;
  onPrevPage: () => void;
  onNextPage: () => void;
  onZoomIn: () => void;
  onZoomOut: () => void;
  onZoomReset: () => void;
  onOpenSettings: () => void;
  onStudy: () => void;
  canStudy: boolean;
  mode: Mode;
  onMode: (mode: Mode) => void;
}

type Win = {
  minimize: () => Promise<void>;
  toggleMaximize: () => Promise<void>;
  close: () => Promise<void>;
  startDragging: () => Promise<void>;
};

/** The window commands, called only where there is a real window to drive. */
async function withWindow(action: (win: Win) => void | Promise<void>) {
  if (!runningInTauri()) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await action(getCurrentWindow() as unknown as Win);
}

/**
 * The app's own window chrome, one slim strip: the mark and the wordmark, the
 * rail's chevron, Open PDF, then the open document's name with its counts.
 * Page navigation, the mode switch and zoom follow, then settings and the
 * window buttons. The gap in the middle is the drag region; a double-click
 * there maximises. Logical properties mirror the whole bar in Arabic.
 */
export function TopBar({
  strings,
  fileName,
  page,
  pageCount,
  notesTotal,
  zoomPercent,
  hasDocument,
  busy,
  canZoomIn,
  canZoomOut,
  railOpen,
  onToggleRail,
  onOpen,
  onPrevPage,
  onNextPage,
  onZoomIn,
  onZoomOut,
  onZoomReset,
  onOpenSettings,
  onStudy,
  canStudy,
  mode,
  onMode,
}: TopBarProps) {

  const drag = useCallback(() => {
    void withWindow((win) => win.startDragging());
  }, []);

  return (
    <header className="topbar" data-tauri-drag-region>
      <div className="topbar__brand" data-tauri-drag-region>
        <span className="topbar__mark" aria-hidden="true">
          <Icon name="book" />
        </span>
        <span className="topbar__wordmark" dir="ltr">
          RustyNotes
        </span>
      </div>

      <span className="topbar__rule" aria-hidden="true" />

      <button
        type="button"
        className="topbar__btn"
        onClick={onToggleRail}
        aria-pressed={railOpen}
        aria-label={strings.railToggle(railOpen)}
        title={strings.railToggle(railOpen)}
      >
        <Icon
          name="chevron"
          className={railOpen ? 'icon--mirror' : 'icon--flip'}
        />
      </button>

      <button
        type="button"
        className="btn btn--ghost btn--sm topbar__open"
        onClick={onOpen}
        disabled={busy}
        aria-label={strings.openPdfAria}
        title={strings.openPdfAria}
      >
        <Icon name={busy ? 'spinner' : 'folder'} className={busy ? 'spin' : undefined} />
        <span>{strings.openPdf}</span>
      </button>

      {hasDocument && (
        <div
          className="topbar__doc"
          title={fileName}
          data-tauri-drag-region
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            drag();
          }}
          onDoubleClick={() => void withWindow((win) => win.toggleMaximize())}
        >
          <span className="topbar__doc-name">
            <bdi>{fileName}</bdi>
          </span>
          <span className="topbar__doc-meta tnum">
            <bdi>{strings.pagesAndNotes(pageCount, notesTotal)}</bdi>
          </span>
        </div>
      )}

      <ViewControls
        strings={strings}
        page={page}
        pageCount={pageCount}
        zoomPercent={zoomPercent}
        hasDocument={hasDocument}
        mode={mode}
        onMode={onMode}
        canZoomIn={canZoomIn}
        canZoomOut={canZoomOut}
        onPrevPage={onPrevPage}
        onNextPage={onNextPage}
        onZoomIn={onZoomIn}
        onZoomOut={onZoomOut}
        onZoomReset={onZoomReset}
      />

      <button
        type="button"
        className="topbar__btn topbar__btn--lead"
        onClick={onOpenSettings}
        aria-label={strings.openSettings}
        title={strings.openSettings}
      >
        <Icon name="settings" />
      </button>

      <button
        type="button"
        className="topbar__btn"
        onClick={onStudy}
        disabled={!canStudy}
        aria-label={strings.studyMode}
        title={strings.studyMode}
      >
        <Icon name="expand" />
      </button>

      <span className="topbar__rule topbar__rule--end" aria-hidden="true" />

      <div className="topbar__winctl">
        <button
          type="button"
          className="topbar__btn"
          onClick={() => void withWindow((win) => win.minimize())}
          aria-label={strings.windowMinimize}
          title={strings.windowMinimize}
        >
          <Icon name="window-min" />
        </button>
        <button
          type="button"
          className="topbar__btn"
          onClick={() => void withWindow((win) => win.toggleMaximize())}
          aria-label={strings.windowMaximize}
          title={strings.windowMaximize}
        >
          <Icon name="window-max" />
        </button>
        <button
          type="button"
          className="topbar__btn topbar__btn--close"
          onClick={() => void withWindow((win) => win.close())}
          aria-label={strings.windowClose}
          title={strings.windowClose}
        >
          <Icon name="close" />
        </button>
      </div>
    </header>
  );
}
