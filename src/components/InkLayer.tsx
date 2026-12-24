import { useEffect, useRef, useState } from 'react';
import { bboxToScreen, screenToPdf } from '../geometry';
import type { View } from '../geometry';
import type { BBox, Point, PageSize, Rgb, Stroke, TextBox } from '../bridge';
import type { UiStrings } from '../i18n/translations';
import {
  TEXT_FONT_SIZE,
  bboxFromCorners,
  clampBBox,
  rgbCss,
  smoothPoints,
  strokePath,
  thinPoints,
} from '../marks';
import type { Tool } from '../marks';

export type Selection = { type: 'stroke' | 'box'; id: number } | null;

export interface InkLayerProps {
  strings: UiStrings;
  pageSize: PageSize;
  view: View;
  tool: Tool;
  strokes: Stroke[];
  boxes: TextBox[];
  selection: Selection;
  colour: Rgb;
  inkWidth: number;
  onSelect: (selection: Selection) => void;
  onAddStroke: (points: Point[]) => void;
  onAddBox: (bbox: BBox, text: string) => void;
  onUpdateBox: (id: number, text: string, bbox: BBox) => void;
  /** A box to open the editor on, named from outside the page (the strip's
      Edit action). The page it is on picks it up and reports back. */
  openBoxId?: number | null;
  onOpenedBox?: () => void;
  /** Which box is being typed into, so the page can stand its controls down
      while the caret is in one. */
  onEditingChange?: (id: number | null) => void;
}

type BoxDraft = { id: number | null; bbox: BBox; text: string };

/** A click, not a drag, gets a usable box instead of a zero-size one. */
const DEFAULT_BOX = { width: 220, height: 34 };

export function InkLayer({
  strings,
  pageSize,
  view,
  tool,
  strokes,
  boxes,
  selection,
  colour,
  inkWidth,
  onSelect,
  onAddStroke,
  onAddBox,
  onUpdateBox,
  openBoxId = null,
  onOpenedBox,
  onEditingChange,
}: InkLayerProps) {
  const surfaceRef = useRef<HTMLDivElement | null>(null);
  const pointsRef = useRef<Point[]>([]);
  const anchorRef = useRef<Point | null>(null);
  const movingRef = useRef<{ id: number; text: string; grab: Point; bbox: BBox } | null>(
    null,
  );

  const [draft, setDraft] = useState<Point[]>([]);
  const [draftBox, setDraftBox] = useState<BBox | null>(null);
  const [editing, setEditing] = useState<BoxDraft | null>(null);
  const editorRef = useRef<HTMLTextAreaElement | null>(null);
  const editingRef = useRef<BoxDraft | null>(null);
  editingRef.current = editing;

  /* The box is created on pointer up, so the focus has to be taken once the
     textarea is in the DOM, not at the moment the state changes. */
  useEffect(() => {
    if (!editing) return;
    const field = editorRef.current;
    if (!field) return;
    const frame = window.requestAnimationFrame(() => {
      field.focus();
      const end = field.value.length;
      field.setSelectionRange(end, end);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [editing?.id, editing?.bbox.x0, editing?.bbox.y0]);

  const toPdf = (clientX: number, clientY: number): Point => {
    const rect = surfaceRef.current?.getBoundingClientRect();
    if (!rect) return { x: 0, y: 0 };
    return screenToPdf(clientX - rect.left, clientY - rect.top, view);
  };

  /* ------------------------------------------------------------- drawing */

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || tool === 'select') return;
    event.currentTarget.setPointerCapture(event.pointerId);
    const point = toPdf(event.clientX, event.clientY);

    if (tool === 'pen') {
      pointsRef.current = [point];
      setDraft([point]);
      return;
    }

    anchorRef.current = point;
    setDraftBox({ x0: point.x, y0: point.y, x1: point.x, y1: point.y });
  };

  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    if (tool === 'pen' && pointsRef.current.length > 0) {
      const point = toPdf(event.clientX, event.clientY);
      pointsRef.current = [...pointsRef.current, point];
      setDraft(pointsRef.current);
      return;
    }
    if (tool === 'text' && anchorRef.current) {
      setDraftBox(bboxFromCorners(anchorRef.current, toPdf(event.clientX, event.clientY)));
    }
  };

  const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    if (tool === 'pen' && pointsRef.current.length > 0) {
      const points = smoothPoints(thinPoints(pointsRef.current));
      pointsRef.current = [];
      setDraft([]);
      if (points.length > 1) onAddStroke(points);
      return;
    }

    if (tool === 'text' && anchorRef.current) {
      const end = toPdf(event.clientX, event.clientY);
      const start = anchorRef.current;
      anchorRef.current = null;
      setDraftBox(null);
      let bbox = bboxFromCorners(start, end);
      if (bbox.x1 - bbox.x0 < 16 || bbox.y1 - bbox.y0 < 10) {
        bbox = {
          x0: start.x,
          y0: start.y - DEFAULT_BOX.height,
          x1: start.x + DEFAULT_BOX.width,
          y1: start.y,
        };
      }
      setEditing({
        id: null,
        bbox: clampBBox(bbox, pageSize.width, pageSize.height),
        text: '',
      });
    }
  };

  useEffect(() => {
    onEditingChange?.(editing?.id ?? null);
  }, [editing?.id, onEditingChange]);

  /* A box named from outside: the strip's Edit. Its own page opens it, and if
     that page's data has not arrived yet the effect runs again when it does. */
  useEffect(() => {
    if (openBoxId == null) return;
    const box = boxes.find((item) => item.id === openBoxId);
    if (!box) return;
    setEditing({ id: box.id, bbox: box.bbox, text: box.text });
    onOpenedBox?.();
  }, [openBoxId, boxes, onOpenedBox]);

  /* ------------------------------------------------------- box interaction */

  const commitEditing = () => {
    const editing = editingRef.current;
    if (!editing) return;
    const text = editing.text.trim();
    if (text.length === 0) {
      setEditing(null);
      return;
    }
    const bbox = clampBBox(editing.bbox, pageSize.width, pageSize.height);
    if (editing.id == null) onAddBox(bbox, text);
    else onUpdateBox(editing.id, text, bbox);
    setEditing(null);
  };

  const onBoxPointerDown = (event: React.PointerEvent<HTMLDivElement>, box: TextBox) => {
    if (tool !== 'select') return;
    event.stopPropagation();
    onSelect({ type: 'box', id: box.id });
    event.currentTarget.setPointerCapture(event.pointerId);
    movingRef.current = {
      id: box.id,
      text: box.text,
      grab: toPdf(event.clientX, event.clientY),
      bbox: box.bbox,
    };
  };

  const onBoxPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const moving = movingRef.current;
    if (!moving) return;
    const now = toPdf(event.clientX, event.clientY);
    const dx = now.x - moving.grab.x;
    const dy = now.y - moving.grab.y;
    setDraftBox(
      clampBBox(
        {
          x0: moving.bbox.x0 + dx,
          y0: moving.bbox.y0 + dy,
          x1: moving.bbox.x1 + dx,
          y1: moving.bbox.y1 + dy,
        },
        pageSize.width,
        pageSize.height,
      ),
    );
  };

  const onBoxPointerUp = () => {
    const moving = movingRef.current;
    movingRef.current = null;
    if (!moving || !draftBox) {
      setDraftBox(null);
      return;
    }
    const moved = draftBox;
    setDraftBox(null);
    if (
      Math.abs(moved.x0 - moving.bbox.x0) > 0.5 ||
      Math.abs(moved.y0 - moving.bbox.y0) > 0.5
    ) {
      onUpdateBox(moving.id, moving.text, moved);
    }
  };

  const editingScreen = editing ? bboxToScreen(editing.bbox, view) : null;

  return (
    <>
      <svg
        className="ink-layer"
        viewBox={`0 0 ${pageSize.width} ${pageSize.height}`}
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        {strokes.map((stroke) => {
          const d = strokePath(stroke.points, pageSize.height);
          const selected = selection?.type === 'stroke' && selection.id === stroke.id;
          return (
            <g key={stroke.id}>
              {selected && (
                <path
                  d={d}
                  className="ink-halo"
                  strokeWidth={stroke.width + 5}
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  fill="none"
                />
              )}
              <path
                d={d}
                stroke={rgbCss(stroke.color)}
                strokeWidth={stroke.width}
                strokeOpacity={stroke.alpha}
                style={
                  stroke.kind === 'highlighter'
                    ? { mixBlendMode: 'multiply' }
                    : undefined
                }
                strokeLinecap="round"
                strokeLinejoin="round"
                fill="none"
              />
              {tool === 'select' && (
                <path
                  className="ink-hit"
                  d={d}
                  strokeWidth={Math.max(stroke.width + 8, 12)}
                  strokeLinecap="round"
                  strokeLinejoin="round"
                  fill="none"
                  onPointerDown={(event) => {
                    event.stopPropagation();
                    onSelect({ type: 'stroke', id: stroke.id });
                  }}
                />
              )}
            </g>
          );
        })}

        {draft.length > 1 && (
          <path
            d={strokePath(draft, pageSize.height)}
            stroke={rgbCss(colour)}
            strokeWidth={inkWidth}
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
          />
        )}

        {draftBox && (
          <rect
            x={draftBox.x0}
            y={pageSize.height - draftBox.y1}
            width={Math.max(1, draftBox.x1 - draftBox.x0)}
            height={Math.max(1, draftBox.y1 - draftBox.y0)}
            className="ink-draft-box"
          />
        )}
      </svg>

      {boxes.map((box) => {
        const rect = bboxToScreen(draftBox && selection?.id === box.id ? draftBox : box.bbox, view);
        const selected = selection?.type === 'box' && selection.id === box.id;
        if (editing?.id === box.id) return null;
        return (
          <div
            key={box.id}
            className="ink-box"
            data-selected={selected}
            data-tool={tool}
            style={{
              left: rect.left,
              top: rect.top,
              width: rect.width,
              height: rect.height,
              color: rgbCss(box.color),
              fontSize: box.font_size * view.scale,
            }}
            onPointerDown={(event) => onBoxPointerDown(event, box)}
            onPointerMove={onBoxPointerMove}
            onPointerUp={onBoxPointerUp}
            onDoubleClick={() => {
              if (tool !== 'select') return;
              setEditing({ id: box.id, bbox: box.bbox, text: box.text });
            }}
          >
            <span className="ink-box__text" dir="auto">
              {box.text}
            </span>
          </div>
        );
      })}

      {editing && editingScreen && (
        <textarea
          className="ink-editor"
          dir="auto"
          ref={editorRef}
          value={editing.text}
          style={{
            left: editingScreen.left,
            top: editingScreen.top,
            width: Math.max(editingScreen.width, 60),
            height: Math.max(editingScreen.height, TEXT_FONT_SIZE * view.scale * 1.5),
            color: rgbCss(colour),
            fontSize: TEXT_FONT_SIZE * view.scale,
          }}
          placeholder={strings.textPlaceholder}
          onChange={(event) => setEditing({ ...editing, text: event.target.value })}
          onBlur={commitEditing}
          onKeyDown={(event) => {
            if (event.key === 'Escape') {
              event.stopPropagation();
              setEditing(null);
              return;
            }
            if (event.key === 'Enter' && !event.shiftKey) {
              event.preventDefault();
              commitEditing();
            }
          }}
        />
      )}

      <div
        ref={surfaceRef}
        className="draw-surface"
        data-tool={tool}
        data-editing={editing ? 'true' : 'false'}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      />
    </>
  );
}