import { useEffect, useRef, useState } from 'react';
import { Icon, KIND_ICON } from './Icon';
import { ElementStrip } from './ElementStrip';
import type { ElementStripSpec } from './ElementStrip';
import { InkLayer } from './InkLayer';
import type { Selection } from './InkLayer';
import { CoverLayer } from './CoverLayer';
import type {
  BBox,
  Note,
  PageSize,
  Point,
  Rgb,
  SearchHit,
  Word,
} from '../bridge';
import type { Tool } from '../marks';
import type { Mode } from '../App';
import type { UiStrings } from '../i18n/translations';
import { bboxToScreen, screenToPdf, wordAt } from '../geometry';
import type { View } from '../geometry';
import type { PageData } from '../pageData';
import { selectionBands, wordIndexAt } from '../selection';
import { InlineTextEditor } from './InlineTextEditor';
import { paperAround } from '../paper';
import type { TextSelection } from '../selection';
import { pageHeight } from '../pageData';

/** How far a press may travel and still count as a click, in pixels. */
const CLICK_SLOP = 4;

export interface PageViewProps {
  strings: UiStrings;
  pageIndex: number;
  pageSize: PageSize;
  /** Rendered width in pixels; the height follows the page's own ratio. */
  width: number;
  data: PageData | null;
  mode: Mode;
  tool: Tool;
  target?: 'text' | 'objects';
  searchHit: SearchHit | null;
  selectedWord: Word | null;
  selectedNoteId: number | null;
  hoveredNoteId?: number | null;
  /** The picture being worked on, in page points, and where a drag took it. */
  pictureBox?: { x0: number; y0: number; x1: number; y1: number } | null;
  /** The page the picture is on: the box belongs to that page only. */
  picturePage?: number | null;
  /** The strip beside the selected picture: what can be done to it, and the one
   *  case worth a sentence (a picture drawn by a form several pages share). */
  /** The controls for whatever is selected on the page, for any kind. */
  elementStrip?: ElementStripSpec | null;
  onPictureMove?: (dx: number, dy: number) => void;
  selection: Selection;
  textSel: TextSelection | null;
  onSelectStart: (page: number, index: number, x: number, y: number) => void;
  onSelectExtend: (page: number, index: number) => void;
  /** A drag on the box's right edge, in page points, and the end of that drag. */
  onBoxWidthDrag?: (page: number, widthPt: number) => void;
  onBoxWidthRelease?: () => void;
  /** True when this page carries a text layer this feature wrote. */
  ocrRecognised?: boolean;
  onSelectClear: () => void;
  onContextMenu: (page: number, x: number, y: number, word: number | null) => void;
  edit: {
    page: number;
    rect: BBox;
    fontPoints: number;
    fontFamily: string;
    fontWeight: number;
    fontStyle: 'italic' | 'normal';
    /** True when the box has several lines, so Enter types instead of saving. */
    multiline?: boolean;
    /** The page behind the box with the line's own characters removed, and where it
        sits as percentages of the page box. */
    patchUrl?: string;
    patchBox?: { left: number; top: number; width: number; height: number };
    caret: number;
    /** Which box this is, so the caret is put down again when he steps to another. */
    focusKey?: number;
    value: string;
    busy: boolean;
    clearing?: boolean;
  } | null;
  onEditChange: (value: string, deleting: boolean) => void;
  onEditCommit: () => void;
  onEditCancel: () => void;
  /** Up on the first line or Down on the last leaves the box for the one above or below. */
  onEditEdgeArrow?: (step: 'up' | 'down', caret: number) => void;
  inkColour: Rgb;
  inkWidth: number;
  coverArmed: boolean;
  imageArmed: boolean;
  selectedRectId: number | null;
  /** The notes panel is waiting for a word: a click that did not drag picks one. */
  wordPickArmed?: boolean;
  onWordClick: (page: number, word: Word | null) => void;
  /** A click in Edit mode that landed on no character: the page's own objects
   *  answer instead, in page points. */
  onObjectClick?: (page: number, x: number, y: number) => void;
  onMarkerClick: (note: Note) => void;
  onAddRect: (page: number, bbox: BBox) => void;
  onAddImage: (page: number, bbox: BBox) => void;
  onSelectRect: (page: number, id: number) => void;
  onSelectMark: (page: number, selection: Selection) => void;
  onAddStroke: (page: number, points: Point[]) => void;
  onAddBox: (page: number, bbox: BBox, text: string) => void;
  onUpdateBox: (page: number, id: number, text: string, bbox: BBox) => void;
  /** A text box to open for retyping, named from outside the page. */
  openBoxId?: number | null;
  onOpenedBox?: () => void;
  onEditingChange?: (id: number | null) => void;
}

/**
 * One page of the scrolling stage: the rendered page plus everything that is
 * anchored to it. Coordinates are page-local throughout, so a page can sit
 * anywhere in the scroll and its marks stay on their words.
 */
export function PageView({
  strings,
  pageIndex,
  pageSize,
  width,
  data,
  mode,
  tool,
  target = 'text',
  searchHit,
  selectedWord,
  selectedNoteId,
  hoveredNoteId = null,
  pictureBox = null,
  picturePage = null,
  elementStrip = null,
  onPictureMove,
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
  onEditCancel,
  onEditEdgeArrow,
  inkColour,
  inkWidth,
  coverArmed,
  imageArmed,
  selectedRectId,
  wordPickArmed = false,
  onWordClick,
  onObjectClick,
  onMarkerClick,
  onAddRect,
  onAddImage,
  onSelectRect,
  onSelectMark,
  onAddStroke,
  onAddBox,
  onUpdateBox,
  openBoxId = null,
  onOpenedBox,
  onEditingChange,
  ocrRecognised = false,
}: PageViewProps) {
  const view: View = { scale: width / pageSize.width, pageHeight: pageSize.height };

  /* The image is decoded off-screen and only then swapped in, so a page is
     never painted blank: while bytes are on their way the old picture (or the
     veil) stays, and the new one appears already decoded. */
  const [shown, setShown] = useState<string | null>(null);
  /* The editor covers the glyphs it replaces with paper taken from the page itself.
     A fixed paper colour is wrong on every page that is not white, and a patch that
     spills past the box covers the neighbour he is not editing. */
  const pageImageRef = useRef<HTMLImageElement | null>(null);
  const [patchColour, setPatchColour] = useState<string | null>(null);
  const editRect = edit && edit.page === pageIndex ? edit.rect : null;
  useEffect(() => {
    setPatchColour(null);
    if (!editRect) return;
    const image = pageImageRef.current;
    if (!image || !image.complete || image.naturalWidth === 0 || image.clientWidth === 0) return;
    const screen = bboxToScreen(editRect, view);
    /* The image is the page rendered at its own size; the box is in CSS pixels. */
    const ratio = image.naturalWidth / image.clientWidth;
    const pad = 8;
    const x0 = Math.max(0, Math.floor(screen.left * ratio) - pad);
    const y0 = Math.max(0, Math.floor(screen.top * ratio) - pad);
    const x1 = Math.min(image.naturalWidth, Math.ceil((screen.left + screen.width) * ratio) + pad);
    const y1 = Math.min(image.naturalHeight, Math.ceil((screen.top + screen.height) * ratio) + pad);
    if (x1 <= x0 || y1 <= y0) return;
    const canvas = document.createElement('canvas');
    canvas.width = x1 - x0;
    canvas.height = y1 - y0;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    if (!context) return;
    try {
      context.drawImage(image, x0, y0, x1 - x0, y1 - y0, 0, 0, x1 - x0, y1 - y0);
      const pixels = context.getImageData(0, 0, x1 - x0, y1 - y0);
      const box = {
        x0: Math.floor(screen.left * ratio) - x0,
        y0: Math.floor(screen.top * ratio) - y0,
        x1: Math.ceil((screen.left + screen.width) * ratio) - x0,
        y1: Math.ceil((screen.top + screen.height) * ratio) - y0,
      };
      setPatchColour(paperAround(pixels.data, pixels.width, pixels.height, box));
    } catch {
      /* A page image that cannot be read back leaves no patch, which is the safe
         answer: the old glyphs show through for the few seconds the editor is open. */
      setPatchColour(null);
    }
  }, [editRect, view, shown]);
  const url = data?.url ?? null;
  useEffect(() => {
    if (!url) {
      setShown(null);
      return;
    }
    let cancelled = false;
    const probe = new Image();
    probe.onload = () => {
      if (!cancelled) setShown(url);
    };
    probe.src = url;
    if (probe.complete && probe.naturalWidth > 0) setShown(url);
    return () => {
      cancelled = true;
    };
  }, [url]);
  const loading = !data || !shown;

  /* Markers that share a word stack upward instead of sitting on top of each
     other, so two notes on the same word both stay clickable. */
  const stack = new Map<number, number>();

  /* Our own text selection over the word map. The browser's native selection
     is off on purpose: dragging it over a rendered page was what froze the
     webview. */
  const surfaceRef = useRef<HTMLDivElement | null>(null);
  const dragging = useRef(false);
  /* Where the press landed, so a press that never travelled can be treated as
     the click it is: a pointermove of one pixel is not a drag, and the distance
     between the press and the release is what tells the two apart. */
  const pressedAt = useRef<{ x: number; y: number } | null>(null);
  /* One selection update per frame: a fast drag must not queue a React render
     for every pixel it crosses. */
  const pending = useRef<{ x: number; y: number } | null>(null);
  const frame = useRef(0);
  /* Selection works in every mode with the select tool: in Edit mode only the
     armed cover/image drags take precedence, and they set their own cursor. */
  const selecting =
    (mode === 'read' || tool === 'select') && !coverArmed && !imageArmed;
  /* The editor replaces the selection band on its page. */
  const editing = edit !== null && edit.page === pageIndex;
  const bands = !editing && textSel && textSel.page === pageIndex && data
    ? selectionBands(data.words, textSel)
    : [];

  const atPointer = (clientX: number, clientY: number) => {
    const box = surfaceRef.current?.getBoundingClientRect();
    if (!box || !data) return null;
    return wordIndexAt(data.words, clientX - box.left, clientY - box.top, view);
  };

  return (
    <div
      className="page"
      data-tool={tool}
      onContextMenu={(event) => {
        event.preventDefault();
        const box = event.currentTarget.getBoundingClientRect();
        const word = data
          ? wordIndexAt(data.words, event.clientX - box.left, event.clientY - box.top, view)
          : null;
        onContextMenu(pageIndex, event.clientX, event.clientY, word);
      }}
      data-loading={loading}
      data-page={pageIndex + 1}
      style={{
        width: `${width}px`,
        height: `${pageHeight(pageSize, width)}px`,
      }}
    >
      {ocrRecognised ? (
        <span className="page__ocr">
          <Icon name="check" />
          {strings.ocrBadge}
        </span>
      ) : null}

      {shown ? (
        <img
          ref={pageImageRef}
          className="page__img"
          src={shown}
          alt=""
          draggable={false}
          onClick={(event) => {
            if (mode !== 'annotate' || !data) return;
            const rect = event.currentTarget.getBoundingClientRect();
            const x = event.clientX - rect.left;
            const y = event.clientY - rect.top;
            onWordClick(pageIndex, wordAt(data.words, x, y, view));
          }}
        />
      ) : null}

      {/* The strip of page redrawn after an edit, painted over the page it came from.
          It is placed in percentages of the page's own box, so the page and the tile
          scale together: a zoom or a scroll cannot move one without the other. */}
      {data?.tile ? (
        <img
          className="page__tile"
          src={data.tile.url}
          alt=""
          draggable={false}
          style={{
            left: `${data.tile.left}%`,
            top: `${data.tile.top}%`,
            width: `${data.tile.width}%`,
            height: `${data.tile.height}%`,
          }}
        />
      ) : null}

      {/* The page behind the line he is editing, drawn again with that line's own
          characters cut out. It comes after the tile on purpose: the tile is the page
          from the last save and still carries that line's glyphs where it overlaps the
          box, so the strip has to paint over it, and the editor paints over the strip. */}
      {edit && edit.page === pageIndex && edit.patchUrl && edit.patchBox ? (
        <img
          className="page__patch"
          src={edit.patchUrl}
          alt=""
          draggable={false}
          style={{
            left: `${edit.patchBox.left}%`,
            top: `${edit.patchBox.top}%`,
            width: `${edit.patchBox.width}%`,
            height: `${edit.patchBox.height}%`,
          }}
        />
      ) : null}

      {loading && (
        <div className="page__pending">
          <Icon name="spinner" className="spin" />
          <span>{strings.loadingPage}</span>
        </div>
      )}

      {selecting && (
        <div
          ref={surfaceRef}
          className="text-surface"
          data-selecting={dragging.current ? 'true' : 'false'}
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            /* The target mode decides what a click can find, and nothing else does.
               In objects mode the click goes to the page's objects and a word is
               never hit-tested; in text mode the word under the pointer is found and
               a click that lands on no word selects nothing - it does not fall
               through to a picture. */
            if (target === 'objects') {
              const box = event.currentTarget.getBoundingClientRect();
              const spot = screenToPdf(event.clientX - box.left, event.clientY - box.top, view);
              onSelectClear();
              onObjectClick?.(pageIndex, spot.x, spot.y);
              return;
            }
            const index = atPointer(event.clientX, event.clientY);
            pressedAt.current = { x: event.clientX, y: event.clientY };
            if (index == null) {
              /* No word here. In text mode that is the end of it. */
              onSelectClear();
              return;
            }

            dragging.current = true;
            event.currentTarget.setPointerCapture(event.pointerId);
            onSelectStart(pageIndex, index, event.clientX, event.clientY);
          }}
          onPointerMove={(event) => {
            if (!dragging.current) return;
            /* A hand is not a machine: the pointer moves a pixel or two while the
               button goes down, and taking that for a drag stretched the selection
               over the neighbouring lines before he had moved at all. */
            const from = pressedAt.current;
            if (from && Math.hypot(event.clientX - from.x, event.clientY - from.y) < CLICK_SLOP) {
              return;
            }
            pending.current = { x: event.clientX, y: event.clientY };
            if (frame.current) return;
            frame.current = window.requestAnimationFrame(() => {
              frame.current = 0;
              const spot = pending.current;
              if (!spot) return;
              const index = atPointer(spot.x, spot.y);
              if (index != null) onSelectExtend(pageIndex, index);
            });
          }}
          onPointerUp={(event) => {
            if (!dragging.current) return;
            dragging.current = false;
            if (frame.current) {
              window.cancelAnimationFrame(frame.current);
              frame.current = 0;
            }
            const spot = pending.current;
            pending.current = null;
            const from = pressedAt.current;
            pressedAt.current = null;
            const travelled = from
              ? Math.hypot(event.clientX - from.x, event.clientY - from.y)
              : 0;
            /* Only a press that travelled extends the box. A click is a click. */
            if (spot && travelled >= CLICK_SLOP) {
              const index = atPointer(spot.x, spot.y);
              if (index != null) onSelectExtend(pageIndex, index);
            }
            event.currentTarget.releasePointerCapture(event.pointerId);
            /* A press that stayed put is a click, and this surface is over the
               page image, so the image never sees it. With the notes panel
               waiting for a word, that click is the one that opens the note
               editor; a drag still only selects. */
            if (travelled > CLICK_SLOP || !wordPickArmed || !data) return;
            const box = event.currentTarget.getBoundingClientRect();
            onSelectClear();
            onWordClick(
              pageIndex,
              wordAt(data.words, event.clientX - box.left, event.clientY - box.top, view),
            );
          }}
          onPointerCancel={() => {
            dragging.current = false;
            pressedAt.current = null;
          }}
        />
      )}

      {bands.map((band) => {
        const box = bboxToScreen(band.bbox, view);
        return (
          <div
            key={`sel-${band.line}`}
            className="text-sel"
            style={{
              left: box.left,
              top: box.top,
              width: box.width,
              height: box.height,
            }}
            aria-hidden="true"
          />
        );
      })}

      {bands.length > 0 && !edit && onBoxWidthDrag ? (
        <span
          className="text-sel__handle"
          role="separator"
          aria-orientation="vertical"
          aria-label={strings.boxWidthHandle}
          style={{
            left: bboxToScreen(
              {
                x0: bands[bands.length - 1].bbox.x1,
                y0: bands[bands.length - 1].bbox.y0,
                x1: bands[bands.length - 1].bbox.x1,
                y1: bands[bands.length - 1].bbox.y1,
              },
              view,
            ).left,
            top: bboxToScreen(bands[bands.length - 1].bbox, view).top,
            height: bboxToScreen(bands[bands.length - 1].bbox, view).height,
          }}
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            event.preventDefault();
            event.stopPropagation();
            const startX = event.clientX;
            const startWidth = bands[bands.length - 1].bbox.x1 - bands[0].bbox.x0;
            const target = event.currentTarget;
            target.setPointerCapture(event.pointerId);
            const move = (moveEvent: PointerEvent) => {
              onBoxWidthDrag(
                pageIndex,
                Math.max(1, startWidth + (moveEvent.clientX - startX) / view.scale),
              );
            };
            const up = () => {
              target.removeEventListener('pointermove', move);
              target.removeEventListener('pointerup', up);
              onBoxWidthRelease?.();
            };
            target.addEventListener('pointermove', move);
            target.addEventListener('pointerup', up);
          }}
        />
      ) : null}

      {edit && edit.page === pageIndex && (
        <InlineTextEditor
          patchColour={patchColour}
          /* The strip covers the glyphs with the page's own paper; the span must not
             paint its default white over it. */
          patchVisible={!edit.patchUrl}
          left={bboxToScreen(edit.rect, view).left}
          top={bboxToScreen(edit.rect, view).top}
          width={bboxToScreen(edit.rect, view).width}
          height={bboxToScreen(edit.rect, view).height}
          fontPx={edit.fontPoints * view.scale}
          fontFamily={edit.fontFamily}
          fontWeight={edit.fontWeight}
          fontStyle={edit.fontStyle}
          multiline={edit.multiline ?? false}
          caret={edit.caret}
          focusKey={edit.focusKey}
          value={edit.value}
          busy={edit.busy}
          clearing={edit.clearing}
          onChange={onEditChange}
          onCommit={onEditCommit}
          onCancel={onEditCancel}
          onEdgeArrow={onEditEdgeArrow}
        />
      )}

      {searchHit && searchHit.page_index === pageIndex && (
        <div
          className="search-hit-box"
          style={bboxToScreen(searchHit.bbox, view)}
          aria-hidden="true"
        />
      )}

      {/* Beside the picture, not in a menu: the three things that can happen to
          it, where his eye already is. */}
      <ElementStrip strip={elementStrip} pageIndex={pageIndex} view={view} width={width} />

      {mode === 'annotate' && selectedWord && (
        <div
          className="word-select"
          style={bboxToScreen(selectedWord.bbox, view)}
          aria-hidden="true"
        />
      )}

      {pictureBox && picturePage === pageIndex && (
        <div
          className="picture-box"
          style={bboxToScreen(pictureBox, view)}
          onPointerDown={(event) => {
            if (event.button !== 0 || !onPictureMove) return;
            event.preventDefault();
            event.stopPropagation();
            const startX = event.clientX;
            const startY = event.clientY;
            const target = event.currentTarget;
            target.setPointerCapture(event.pointerId);
            const up = (end: PointerEvent) => {
              target.removeEventListener('pointerup', up);
              const dx = (end.clientX - startX) / view.scale;
              const dy = (end.clientY - startY) / view.scale;
              if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) onPictureMove(dx, dy);
            };
            target.addEventListener('pointerup', up);
          }}
          aria-hidden="true"
        />
      )}

      {mode === 'annotate' &&
        (data?.notes ?? []).map((note) => {
          const box = bboxToScreen(note.anchor.bbox, view);
          return (
            <span
              key={`mark-${note.id}`}
              className="word-mark"
              data-kind={note.kind}
              data-selected={note.id === selectedNoteId}
              data-hover={note.id === hoveredNoteId ? 'true' : 'false'}
              style={{
                left: `${box.left}px`,
                top: `${box.top + box.height - 1.5}px`,
                width: `${box.width}px`,
              }}
              aria-hidden="true"
            />
          );
        })}

      {mode === 'annotate' &&
        (data?.notes ?? []).map((note) => {
          const box = bboxToScreen(note.anchor.bbox, view);
          const depth = stack.get(note.anchor.word_index) ?? 0;
          stack.set(note.anchor.word_index, depth + 1);
          return (
            <button
              key={note.id}
              type="button"
              className="marker"
              data-kind={note.kind}
              data-selected={note.id === selectedNoteId}
              style={{ left: box.left + box.width + 11, top: box.top - depth * 13 }}
              title={note.anchor.word_text}
              aria-label={strings.editNoteAria(note.anchor.word_text)}
              onClick={() => onMarkerClick(note)}
            >
              <Icon name={KIND_ICON[note.kind]} />
              {depth > 0 && <span className="marker__count tnum">{depth + 1}</span>}
            </button>
          );
        })}

      {mode === 'edit' && (
        <CoverLayer
          pageSize={pageSize}
          view={view}
          rects={data?.rects ?? []}
          images={data?.images ?? []}
          imageUrls={data?.imageUrls ?? {}}
          armed={coverArmed}
          imageArmed={imageArmed}
          selectedId={selectedRectId}
          onAdd={(bbox) => onAddRect(pageIndex, bbox)}
          onAddImage={(bbox) => onAddImage(pageIndex, bbox)}
          onSelect={(id) => onSelectRect(pageIndex, id)}
        />
      )}

      {mode === 'annotate' && (
        <InkLayer
          strings={strings}
          pageSize={pageSize}
          view={view}
          tool={tool}
          strokes={data?.strokes ?? []}
          boxes={data?.boxes ?? []}
          selection={selection}
          colour={inkColour}
          inkWidth={inkWidth}
          onSelect={(next) => onSelectMark(pageIndex, next)}
          onAddStroke={(points) => onAddStroke(pageIndex, points)}
          onAddBox={(bbox, text) => onAddBox(pageIndex, bbox, text)}
          onUpdateBox={(id, text, bbox) => onUpdateBox(pageIndex, id, text, bbox)}
          openBoxId={openBoxId}
          onOpenedBox={onOpenedBox}
          onEditingChange={onEditingChange}
        />
      )}
    </div>
  );
}
