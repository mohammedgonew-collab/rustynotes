import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';
import { Icon } from './Icon';
import { PageView } from './PageView';
import type { TextSelection } from '../selection';
import type { Selection } from './InkLayer';
import type { BBox, Note, Point, Rgb, SearchHit, Word } from '../bridge';
import type { Tool } from '../marks';
import type { Mode } from '../App';
import type { PageData } from '../pageData';
import type { ElementStripSpec } from './ElementStrip';
import { pageHeight } from '../pageData';
import type { UiStrings } from '../i18n/translations';
import type { RecentRow } from '../recents';
import { formatRelative } from '../recents';

/** Space between two pages, so a page break reads as a break, not a seam. */
export const PAGE_GAP = 28;

export interface PageStageProps {
  strings: UiStrings;
  lang: 'en' | 'ar';
  doc: import('../bridge').OpenResult | null;
  /** Current page, 1-based from App; the scroller reports its own. */
  page: number;
  zoom: number;
  pages: Record<number, PageData>;
  recents: RecentRow[];
  dropActive: boolean;
  busy: boolean;
  scrollRef: RefObject<HTMLDivElement | null>;
  /** Bumped by App when it wants the scroller to land on a page. */
  scrollTo: { index: number; nonce: number } | null;
  onCurrentPage: (index: number) => void;
  /** The pages worth keeping in memory: first and last of the render window. */
  onRange: (from: number, to: number) => void;
  onPageWidth: (width: number) => void;
  onWordClick: (page: number, word: Word | null) => void;
  onObjectClick?: (page: number, x: number, y: number) => void;
  target?: 'text' | 'objects';
  onMarkerClick: (note: Note) => void;
  onOpen: () => void;
  onOpenRecent: (recent: RecentRow) => void;
  onForgetRecent: (recent: RecentRow) => void;

  mode: Mode;
  searchHit: SearchHit | null;
  coverArmed: boolean;
  imageArmed: boolean;
  selectedRectId: number | null;
  /** The notes panel is waiting for a word to anchor the next note to. */
  wordPickArmed?: boolean;
  onAddRect: (page: number, bbox: BBox) => void;
  onAddImage: (page: number, bbox: BBox) => void;
  onSelectRect: (page: number, id: number) => void;
  tool: Tool;
  selection: Selection;
  textSel: TextSelection | null;
  onSelectStart: (page: number, index: number, x: number, y: number) => void;
  onSelectExtend: (page: number, index: number) => void;
  onBoxWidthDrag: (page: number, widthPt: number) => void;
  onBoxWidthRelease: () => void;
  onSelectClear: () => void;
  onContextMenu: (page: number, x: number, y: number, word: number | null) => void;
  edit: {
    page: number;
    rect: BBox;
    fontPoints: number;
    fontFamily: string;
    fontWeight: number;
    fontStyle: 'italic' | 'normal';
    caret: number;
    /** Which box this is, so the caret is put down again when he steps to another. */
    focusKey?: number;
    value: string;
    busy: boolean;
    clearing?: boolean;
    multiline?: boolean;
    /** The page behind the box with the line's own characters removed, and where it
        sits as percentages of the page box. */
    patchUrl?: string;
    patchBox?: { left: number; top: number; width: number; height: number };
  } | null;
  onEditChange: (value: string, deleting: boolean) => void;
  onEditCommit: () => void;
  /** Up on the first line or Down on the last leaves the box for the one above or below. */
  onEditEdgeArrow?: (step: 'up' | 'down', caret: number) => void;
  onEditCancel: () => void;
  inkColour: Rgb;
  inkWidth: number;
  selectedWord: Word | null;
  selectedNoteId: number | null;
  hoveredNoteId?: number | null;
  pictureBox?: { x0: number; y0: number; x1: number; y1: number } | null;
  picturePage?: number | null;
  /** The controls for whatever is selected on the page, for any kind. */
  elementStrip?: ElementStripSpec | null;
  onPictureMove?: (dx: number, dy: number) => void;
  onSelectMark: (page: number, selection: Selection) => void;
  onAddStroke: (page: number, points: Point[]) => void;
  onAddBox: (page: number, bbox: BBox, text: string) => void;
  /** Pages whose text layer this feature wrote, by zero-based index. */
  ocrRecognised?: Set<number>;
  onUpdateBox: (page: number, id: number, text: string, bbox: BBox) => void;
  /** A text box to open for retyping, named from outside the page. */
  openBoxId?: number | null;
  onOpenedBox?: () => void;
  onEditingChange?: (id: number | null) => void;
}

/**
 * The stage is one vertical scroller holding every page in order. Only the
 * pages around the viewport are mounted, and the rest keep their exact height
 * so the scrollbar never jumps; a page's data is fetched when it comes near
 * and released when it goes far away.
 */
export function PageStage({
  strings,
  lang,
  doc,
  page,
  zoom,
  pages,
  recents,
  dropActive,
  busy,
  scrollRef,
  scrollTo,
  onCurrentPage,
  onRange,
  onPageWidth,
  onWordClick,
  onObjectClick,
  target,
  onMarkerClick,
  onOpen,
  onOpenRecent,
  onForgetRecent,
  mode,
  searchHit,
  coverArmed,
  imageArmed,
  selectedRectId,
  wordPickArmed = false,
  hoveredNoteId,
  pictureBox,
  picturePage,
  elementStrip,
  onPictureMove,
  onAddRect,
  onAddImage,
  onSelectRect,
  tool,
  selection,
  textSel,
  onSelectStart,
  onSelectExtend,
  onBoxWidthDrag,
  onBoxWidthRelease,
  onSelectClear,
  onContextMenu,
  edit,
  onEditChange,
  onEditCommit,
  onEditEdgeArrow,
  onEditCancel,
  inkColour,
  inkWidth,
  selectedWord,
  selectedNoteId,
  onSelectMark,
  onAddStroke,
  onAddBox,
  onUpdateBox,
  openBoxId = null,
  onOpenedBox,
  onEditingChange,
  ocrRecognised,
}: PageStageProps) {
  const innerRef = useRef<HTMLDivElement | null>(null);
  const anchor = useRef<{ index: number; fraction: number } | null>(null);
  const [innerWidth, setInnerWidth] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);

  const pageCount = doc?.page_count ?? 0;
  const sizes = doc?.pages ?? [];
  const width = Math.max(160, Math.round(innerWidth * zoom));

  const heights = sizes.map((size) => pageHeight(size, width));
  const offsets: number[] = [];
  let running = 0;
  for (const height of heights) {
    offsets.push(running);
    running += height + PAGE_GAP;
  }

  /* Measure the column and the viewport; both change with the panel and zoom. */
  useEffect(() => {
    const scroller = scrollRef.current;
    const inner = innerRef.current;
    if (!scroller || !inner) return;
    const sync = () => {
      setViewportHeight(scroller.clientHeight);
      setScrollTop(scroller.scrollTop);
      setInnerWidth(inner.clientWidth);
    };
    sync();
    const observer = new ResizeObserver(sync);
    observer.observe(scroller);
    observer.observe(inner);
    return () => observer.disconnect();
  }, [scrollRef, doc]);

  useEffect(() => {
    onPageWidth(width);
  }, [width, onPageWidth]);

  /* The geometry the scroll handler needs, kept fresh without re-binding it. */
  const geometry = useRef({ offsets, heights });
  geometry.current = { offsets, heights };

  /* Scroll position, coalesced to one update per frame, and the spot the
     reader is on, so a zoom can come back to the same words. */
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!scroller) return;
    let frame = 0;
    const onScroll = () => {
      if (frame) return;
      frame = window.requestAnimationFrame(() => {
        frame = 0;
        const top = scroller.scrollTop;
        setScrollTop(top);
        const { offsets: tops, heights: sizes } = geometry.current;
        let index = 0;
        for (let at = 0; at < tops.length; at += 1) {
          if (top >= tops[at]) index = at;
        }
        const height = sizes[index] ?? 0;
        const fraction =
          height > 0 ? Math.min(1, Math.max(0, (top - tops[index]) / height)) : 0;
        anchor.current = { index, fraction };
      });
    };
    scroller.addEventListener('scroll', onScroll, { passive: true });
    return () => {
      scroller.removeEventListener('scroll', onScroll);
      if (frame) window.cancelAnimationFrame(frame);
    };
  }, [scrollRef]);

  /* Which page the reader is on: the one under the probe line, a third of the
     way down the viewport. */
  const probe = scrollTop + Math.max(1, viewportHeight * 0.35);
  let current = 0;
  for (let index = 0; index < pageCount; index += 1) {
    if (probe >= offsets[index]) current = index;
  }

  const firstVisible = (() => {
    for (let index = 0; index < pageCount; index += 1) {
      if (offsets[index] + heights[index] > scrollTop) return index;
    }
    return Math.max(0, pageCount - 1);
  })();
  const lastVisible = (() => {
    const limit = scrollTop + viewportHeight;
    let found = firstVisible;
    for (let index = 0; index < pageCount; index += 1) {
      if (offsets[index] < limit) found = index;
    }
    return found;
  })();

  const from = Math.max(0, firstVisible - 1);
  const to = Math.min(pageCount - 1, lastVisible + 1);

  useEffect(() => {
    if (!doc) return;
    /* While a jump is landing, the page under the probe is whatever the old
       geometry says. Reporting it made the app flap between the target page and
       the one before it, so the landing decides first and the scroller speaks
       once it is there. */
    if (wanted.current !== null) return;
    onCurrentPage(current);
  }, [current, doc, onCurrentPage]);

  useEffect(() => {
    if (!doc) return;
    onRange(from, to);
  }, [from, to, doc, onRange]);

  /* Land on a page when App asks: its top, just under the top bar. A document
     that has only just opened has no page geometry yet, and the geometry moves
     again when the width settles, so the target is re-applied over the next
     second. Without that a restored page can land two pages away and the
     reader is then reported as being on the wrong one. */
  const lastNonce = useRef<number | null>(null);
  const wanted = useRef<number | null>(null);
  useEffect(() => {
    if (!scrollTo || !doc) return;
    if (lastNonce.current === scrollTo.nonce) return;
    lastNonce.current = scrollTo.nonce;
    wanted.current = Math.min(scrollTo.index, pageCount - 1);
    const scroller = scrollRef.current;
    if (!scroller) return;
    const land = () => {
      const want = wanted.current;
      if (want === null) return;
      const tops = geometry.current.offsets;
      const index = Math.min(want, Math.max(0, tops.length - 1));
      const top = tops[index] ?? 0;
      /* A page that has not been laid out yet has no offset: scrolling to zero
         would land at the top of the document and report page one, so this beat
         waits for the next one instead. */
      if (index > 0 && top === 0) return;
      scroller.scrollTo({ top });
      setScrollTop(top);
    };
    land();
    const beats = [90, 220, 420, 700, 1000, 1400].map((ms) => window.setTimeout(land, ms));
    const done = window.setTimeout(() => {
      wanted.current = null;
    }, 1150);
    return () => {
      for (const beat of beats) window.clearTimeout(beat);
      window.clearTimeout(done);
    };
  }, [scrollTo, doc, pageCount, scrollRef]);

  /* Zoom keeps the reader on the same content, not the same pixel offset. */
  const previousZoom = useRef(zoom);
  useLayoutEffect(() => {
    if (previousZoom.current === zoom) return;
    previousZoom.current = zoom;
    const scroller = scrollRef.current;
    const spot = anchor.current;
    if (!scroller || !spot || pageCount === 0) return;
    const index = Math.min(spot.index, pageCount - 1);
    const top = (offsets[index] ?? 0) + spot.fraction * (heights[index] ?? 0);
    scroller.scrollTop = top;
    setScrollTop(top);
  }, [zoom, width, pageCount, scrollRef]);

  return (
    <div
      className="stage"
      ref={scrollRef}
      data-mode={mode}
      role="region"
      aria-label={doc ? strings.pageOf(page, doc.page_count) : strings.homeTitle}
    >
      <div className="stage__inner" ref={innerRef}>
        {!doc && (
          <div className="home">
            <div className="home__hero">
              <span className="home__mark">
                <Icon name="book" />
              </span>
              <h1 className="home__title">{strings.homeTitle}</h1>
              <p className="home__body">{strings.homeBody}</p>
            </div>

            <button
              type="button"
              className="drop-zone"
              data-active={dropActive}
              onClick={onOpen}
              disabled={busy}
            >
              <span className="drop-zone__glyph">
                <Icon
                  name={busy ? 'spinner' : 'folder'}
                  className={busy ? 'spin' : undefined}
                />
              </span>
              <span className="drop-zone__title">{strings.dropTitle}</span>
              <span className="drop-zone__hint">{strings.dropHint}</span>
            </button>

            {recents.length > 0 && (
              <div className="recents">
                <div className="recents__head">
                  <span>{strings.recentsTitle}</span>
                </div>
                <ul className="stack" style={{ gap: 'var(--sp-6)' }}>
                  {recents.map((recent) => (
                    <li
                      key={recent.path}
                      className="recent"
                      data-missing={recent.missing}
                    >
                      <button
                        type="button"
                        className="recent__open"
                        onClick={() => onOpenRecent(recent)}
                      >
                        <span className="recent__glyph">
                          {recent.thumb ? (
                            <img src={recent.thumb} alt="" draggable={false} />
                          ) : (
                            <Icon name="note" />
                          )}
                        </span>
                        <span className="recent__main">
                          <span className="recent__name" dir="auto">
                            {recent.name}
                          </span>
                          <span className="recent__meta">
                            <span className="tnum">
                              {strings.recentPages(recent.pageCount)}
                            </span>
                            {recent.pending > 0 && (
                              <>
                                <span
                                  className="statusbar__dot"
                                  aria-hidden="true"
                                />
                                <span className="pending-chip tnum">
                                  {strings.pendingChanges(recent.pending)}
                                </span>
                              </>
                            )}
                            {recent.missing && (
                              <>
                                <span
                                  className="statusbar__dot"
                                  aria-hidden="true"
                                />
                                <span className="recent__missing">
                                  {strings.recentMissing}
                                </span>
                              </>
                            )}
                          </span>
                        </span>
                      </button>
                      <span className="recent__when">
                        {formatRelative(recent.openedAt, lang)}
                      </span>
                      <button
                        type="button"
                        className="btn btn--ghost btn--sm btn--icon recent__remove"
                        onClick={() => onForgetRecent(recent)}
                        aria-label={strings.forgetRecent}
                        title={strings.forgetRecent}
                      >
                        <Icon name="close" />
                      </button>
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </div>
        )}

        {doc && (
          <div className="stage__pages">
            {Array.from({ length: pageCount }, (_, index) => {
              const size = sizes[index];
              const height = heights[index];
              const near = index >= from && index <= to;
              return (
                <div
                  key={index}
                  className="page-slot"
                  data-page={index + 1}
                  style={{ height: `${height}px` }}
                >
                  {near ? (
                    <PageView
                      key={doc.file_hash + "-" + index}
                      strings={strings}
                      pageIndex={index}
                      pageSize={size}
                      width={width}
                      data={pages[index] ?? null}
                      mode={mode}
                      tool={tool}
                      searchHit={searchHit}
                      selectedWord={selectedWord}
                      selectedNoteId={selectedNoteId}
                      hoveredNoteId={hoveredNoteId}
                      pictureBox={pictureBox}
                      picturePage={picturePage}
                      elementStrip={elementStrip}
                      onPictureMove={onPictureMove}
                      selection={selection}
                      textSel={textSel}
                      onSelectStart={onSelectStart}
                      onSelectExtend={onSelectExtend}
                      onBoxWidthDrag={onBoxWidthDrag}
                      onBoxWidthRelease={onBoxWidthRelease}
                      onSelectClear={onSelectClear}
                      onContextMenu={onContextMenu}
                      edit={edit}
                      onEditChange={onEditChange}
                      onEditCommit={onEditCommit}
                      onEditEdgeArrow={onEditEdgeArrow}
                      onEditCancel={onEditCancel}
                      inkColour={inkColour}
                      inkWidth={inkWidth}
                      coverArmed={coverArmed}
                      imageArmed={imageArmed}
                      selectedRectId={selectedRectId}
                      wordPickArmed={wordPickArmed}
                      onWordClick={onWordClick}
                      onObjectClick={onObjectClick}
                      target={target}
                      onMarkerClick={onMarkerClick}
                      onAddRect={onAddRect}
                      onAddImage={onAddImage}
                      onSelectRect={onSelectRect}
                      onSelectMark={onSelectMark}
                      onAddStroke={onAddStroke}
                      onAddBox={onAddBox}
                      onUpdateBox={onUpdateBox}
                      openBoxId={openBoxId}
                      onOpenedBox={onOpenedBox}
                      onEditingChange={onEditingChange}
                      ocrRecognised={ocrRecognised?.has(index) ?? false}
                    />
                  ) : (
                    <div
                      className="page page--ghost"
                      style={{ width: `${width}px`, height: `${height}px` }}
                      aria-hidden="true"
                    />
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
