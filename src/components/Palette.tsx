import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { CSSProperties } from 'react';
import type { PointerEvent as ReactPointerEvent } from 'react';
import { Icon } from './Icon';
import type { IconName } from './Icon';
import type { UiStrings } from '../i18n/translations';
import type { Tool } from '../marks';
import { SIZE_LIMITS, TIPS, clampSize, tipOf } from '../pens';
import type { PenBook, PenKind, Preset, TipId } from '../pens';
import type { PaletteSpot } from '../prefs';

export interface PaletteProps {
  strings: UiStrings;
  tool: Tool;
  penKind: PenKind;
  pens: PenBook;
  slots: (Preset | null)[];
  recentColours: string[];
  activeSlot: number | null;
  spot: PaletteSpot | null;
  coverArmed: boolean;
  imageArmed: boolean;
  /* What a click on the page can find: words, or pictures and shapes. */
  target: 'text' | 'objects';
  onTarget: (target: 'text' | 'objects') => void;
  onTool: (tool: Tool) => void;
  onKind: (kind: PenKind) => void;
  onColour: (hex: string) => void;
  onSize: (size: number) => void;
  onOpacity: (opacity: number) => void;
  onTip: (tip: { kind: PenKind; size: number; opacity: number }) => void;
  onSlot: (index: number) => void;
  onAssignSlot: (index: number) => void;
  onMove: (spot: PaletteSpot) => void;
  onNote: () => void;
  onCover: () => void;
  onImage: () => void;
}

type Panel = 'ink' | null;

/** Ready-made colours, in the order the palette shows them. */
const SWATCHES = [
  { hex: '#1d2430', name: 'Black' },
  { hex: '#2f6db5', name: 'Blue' },
  { hex: '#e08a2e', name: 'Orange' },
  { hex: '#2aa8b5', name: 'Cyan' },
  { hex: '#3f9d52', name: 'Green' },
  { hex: '#7a5cc0', name: 'Purple' },
];

/** The percentages the opacity menu offers. */
const OPACITIES = [100, 75, 50, 38, 25, 10];

function penSizeText(size: number): string {
  return size.toFixed(1);
}

/** One drawing per tip, so the choice reads as a picture and not a label. */
function TipPicture({ id, colour }: { id: TipId; colour: string }) {
  if (id === 'pencil') {
    return (
      <svg className="tip-art" viewBox="0 0 40 24" aria-hidden="true">
        <path d="M6 18 30 6" stroke={colour} strokeWidth="1" strokeLinecap="round" />
        <path d="M6 18l4-1.4L8.6 14Z" fill={colour} />
      </svg>
    );
  }
  if (id === 'pen') {
    return (
      <svg className="tip-art" viewBox="0 0 40 24" aria-hidden="true">
        <path d="M6 18 30 6" stroke={colour} strokeWidth="3" strokeLinecap="round" />
      </svg>
    );
  }
  return (
    <svg className="tip-art" viewBox="0 0 40 24" aria-hidden="true">
      <path
        d="M6 18 30 6"
        stroke={colour}
        strokeWidth="10"
        strokeLinecap="round"
        opacity="0.45"
      />
    </svg>
  );
}

/** Where the palette waits before he drags it: inside the stage's own start
 * edge, clear of the tool strip when that strip is on screen.
 *
 * The shell's widths belong to the stylesheet, so they are measured from the
 * elements that draw them instead of being written here a second time. A
 * sidebar that opens, a page rail that appears or a breakpoint that moves the
 * notes panel all move the palette with them, because the stage moves first. */
function restingSpot(
  host: HTMLElement | null,
  width: number,
  rtl: boolean,
): PaletteSpot | null {
  const body = host?.parentElement;
  if (!body) return null;
  const stage = body.querySelector('.stage');
  if (!stage) return null;
  const stageBox = stage.getBoundingClientRect();
  const rail = body.querySelector('.tool-rail');
  const railBox = rail ? rail.getBoundingClientRect() : null;
  const page = body.querySelector('.page');
  const pageBox = page ? page.getBoundingClientRect() : null;
  const gap = 12;
  const low = stageBox.left + 8;
  const high = stageBox.right - width - 8;
  const clamp = (x: number) => Math.round(high < low ? low : Math.min(Math.max(x, low), high));
  /* Clear of the paper, with a hair of air either side of it. */
  const clear = (x: number) =>
    !pageBox || x + width <= pageBox.left - 4 || x >= pageBox.right + 4;
  const startEdge = rtl
    ? railBox
      ? railBox.left
      : stageBox.right
    : railBox
      ? railBox.right
      : stageBox.left;
  const start = clamp(rtl ? startEdge - width - gap : startEdge + gap);
  const y = Math.round(stageBox.top + 12);
  if (clear(start)) return { x: start, y };
  /* A gutter too narrow for the palette at this window size: take the far edge
     of the stage, which is empty whenever the page is not filling it. */
  const far = clamp(rtl ? stageBox.left + 8 : stageBox.right - width - 8);
  return { x: clear(far) ? far : start, y };
}

/** Before the first measurement, and only for that one paint. */
const FIRST_SPOT: PaletteSpot = { x: 16, y: 150 };

/**
 * The pen palette: what draws on the page, the three quick slots, the colour
 * and the size. It floats, it can be dragged anywhere, and the app remembers
 * where it was left.
 */
export function Palette({
  strings,
  tool,
  penKind,
  pens,
  slots,
  recentColours,
  activeSlot,
  spot,
  coverArmed,
  imageArmed,
  target,
  onTarget,
  onTool,
  onKind,
  onColour,
  onSize,
  onOpacity,
  onTip,
  onSlot,
  onAssignSlot,
  onMove,
  onNote,
  onCover,
  onImage,
}: PaletteProps) {
  const [panel, setPanel] = useState<Panel>(null);
  const pen = pens[penKind];
  const [widthText, setWidthText] = useState(penSizeText(pen.size));
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [drag, setDrag] = useState<PaletteSpot | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const start = useRef<{ x: number; y: number; spot: PaletteSpot } | null>(null);

  const [rest, setRest] = useState<PaletteSpot | null>(null);
  const here = drag ?? spot ?? rest;

  /* Place it from the layout, and follow the layout while he has not moved it
     himself. The stage is the element that owns the edge, so it is the one
     observed: it moves when the sidebar, the page rail or the notes panel do. */
  useLayoutEffect(() => {
    if (spot) return;
    const root = rootRef.current;
    if (!root) return;
    const stage = root.parentElement?.querySelector('.stage') ?? null;
    if (!stage) return;
    const place = () => {
      /* Never leave it unplaced: a layout it cannot read still gets a spot. */
      const next = restingSpot(root, root.offsetWidth, strings.dir === 'rtl') ?? FIRST_SPOT;
      setRest((current) =>
        current && current.x === next.x && current.y === next.y ? current : next,
      );
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(stage);
    window.addEventListener('resize', place);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', place);
    };
  }, [spot, strings.dir]);
  const limit = SIZE_LIMITS[penKind];
  const drawing = tool === 'pen';
  const activeTip = tipOf(penKind, pen.size);
  const opacityPct = Math.round(pen.opacity * 100);
  const widthFill = Math.round(
    ((pen.size - limit.min) / Math.max(0.0001, limit.max - limit.min)) * 100,
  );

  /* The opacity menu closes on an outside click or Escape, like a real menu. */
  useEffect(() => {
    if (!menuOpen) return;
    const away = (event: MouseEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setMenuOpen(false);
    };
    const esc = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setMenuOpen(false);
    };
    document.addEventListener('mousedown', away);
    document.addEventListener('keydown', esc);
    return () => {
      document.removeEventListener('mousedown', away);
      document.removeEventListener('keydown', esc);
    };
  }, [menuOpen]);

  /* The number field follows the slider, but not while he is typing in it. */
  useEffect(() => {
    setWidthText(penSizeText(pen.size));
  }, [pen.size]);

  /* Keep the palette on screen when the window shrinks under it. */
  useEffect(() => {
    if (!spot) return;
    const width = window.innerWidth;
    const height = window.innerHeight;
    if (spot.x > width - 60 || spot.y > height - 60) {
      onMove({ x: Math.min(spot.x, width - 80), y: Math.min(spot.y, height - 80) });
    }
  }, [spot, onMove]);

  const beginDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    const box = rootRef.current?.getBoundingClientRect();
    const from = box ? { x: box.left, y: box.top } : (here ?? FIRST_SPOT);
    start.current = { x: event.clientX, y: event.clientY, spot: from };
    setDrag(from);
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const onDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    const origin = start.current;
    if (!origin) return;
    const width = rootRef.current?.offsetWidth ?? 60;
    const height = rootRef.current?.offsetHeight ?? 200;
    const next = {
      x: Math.min(
        Math.max(4, origin.spot.x + (event.clientX - origin.x)),
        window.innerWidth - width - 4,
      ),
      y: Math.min(
        Math.max(4, origin.spot.y + (event.clientY - origin.y)),
        window.innerHeight - height - 4,
      ),
    };
    setDrag(next);
  };

  const endDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    start.current = null;
    event.currentTarget.releasePointerCapture(event.pointerId);
    if (drag) onMove(drag);
    setDrag(null);
  };

  const tools: {
    id: string;
    icon: IconName;
    label: string;
    active: boolean;
    onClick: () => void;
  }[] = [
    {
      id: 'select',
      icon: 'cursor',
      label: strings.toolSelect,
      active: tool === 'select' && !coverArmed && !imageArmed,
      onClick: () => onTool('select'),
    },
    {
      id: 'note',
      icon: 'note',
      label: strings.toolNote,
      active: false,
      onClick: onNote,
    },
    {
      id: 'pen',
      icon: 'pen',
      label: strings.toolPen,
      active: drawing && penKind === 'pen',
      onClick: () => {
        onKind('pen');
        onTool('pen');
      },
    },
    {
      id: 'highlighter',
      icon: 'highlight',
      label: strings.toolHighlighter,
      active: drawing && penKind === 'highlighter',
      onClick: () => {
        onKind('highlighter');
        onTool('pen');
      },
    },
    {
      id: 'text',
      icon: 'text',
      label: strings.toolText,
      active: tool === 'text',
      onClick: () => onTool('text'),
    },
    {
      id: 'cover',
      icon: 'cover',
      label: strings.opCover,
      active: coverArmed,
      onClick: onCover,
    },
    {
      id: 'image',
      icon: 'image',
      label: strings.opImage,
      active: imageArmed,
      onClick: onImage,
    },
  ];

  return (
    <div
      className="palette"
      ref={rootRef}
      role="toolbar"
      aria-label={strings.paletteAria}
      data-dragging={Boolean(drag)}
      style={{
        left: `${(here ?? FIRST_SPOT).x}px`,
        top: `${(here ?? FIRST_SPOT).y}px`,
        /* One paint at most, until the layout has been measured. */
        visibility: here ? undefined : 'hidden',
      }}
    >
      <div
        className="palette__grip"
        role="button"
        tabIndex={0}
        aria-label={strings.paletteDrag}
        title={strings.paletteDrag}
        onPointerDown={beginDrag}
        onPointerMove={onDrag}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
      >
        <Icon name="grip" />
      </div>

      {tools.map((entry) => (
        <button
          key={entry.id}
          type="button"
          className="rail-btn"
          data-active={entry.active}
          aria-pressed={entry.active}
          aria-label={entry.label}
          title={entry.label}
          onClick={entry.onClick}
        >
          <Icon name={entry.icon} />
        </button>
      ))}
      {/* What a click can find. Text selects words and ignores pictures and shapes;
          Objects selects pictures and shapes and ignores words. The Duplicate/Delete
          bar belongs to Objects and cannot appear in Text. */}
      <span className="rail-sep" aria-hidden="true" />
      <button
        type="button"
        className="rail-btn rail-btn--target"
        data-testid="target-text"
        data-active={target === 'text'}
        aria-pressed={target === 'text'}
        aria-label="Select text only"
        title="Text: clicks select words only"
        onClick={() => onTarget('text')}
      >
        <Icon name="text" />
        <span className="rail-btn__tag">Text</span>
      </button>
      <button
        type="button"
        className="rail-btn rail-btn--target"
        data-testid="target-objects"
        data-active={target === 'objects'}
        aria-pressed={target === 'objects'}
        aria-label="Select pictures and shapes only"
        title="Objects: clicks select pictures and shapes only"
        onClick={() => onTarget('objects')}
      >
        <Icon name="image" />
        <span className="rail-btn__tag">Objects</span>
      </button>

      <span className="palette__rule" aria-hidden="true" />

      <div className="palette__slots" role="group" aria-label={strings.quickSlots}>
        {slots.map((slot, index) => (
          <button
            key={index}
            type="button"
            className="slot"
            data-filled={Boolean(slot)}
            data-active={activeSlot === index}
            style={slot ? { borderColor: slot.colour } : undefined}
            aria-pressed={activeSlot === index}
            aria-label={
              slot
                ? strings.slotFilled(index + 1, slot.kind === 'pen' ? strings.toolPen : strings.toolHighlighter)
                : strings.slotEmpty(index + 1)
            }
            title={
              slot
                ? strings.slotHint(index + 1)
                : strings.slotAssignHint(index + 1)
            }
            onClick={(event) => {
              if (!slot || event.shiftKey) {
                onAssignSlot(index);
                return;
              }
              onSlot(index);
            }}
          >
            {slot ? (
              <span
                className="slot__dot"
                style={{
                  background: slot.colour,
                  width: `${Math.min(16, 6 + slot.size)}px`,
                  height: `${Math.min(16, 6 + slot.size)}px`,
                }}
              />
            ) : (
              <span className="slot__num tnum">{index + 1}</span>
            )}
          </button>
        ))}
      </div>

      <button
        type="button"
        className="palette__swatch"
        data-open={panel === 'ink'}
        aria-label={strings.penColour}
        title={strings.penColour}
        onClick={() => setPanel(panel === 'ink' ? null : 'ink')}
      >
        <span className="palette__chip" style={{ background: pen.colour }} />
      </button>

      <button
        type="button"
        className="palette__size"
        data-open={panel === 'ink'}
        aria-label={strings.penSize}
        title={`${strings.penSize} · ${pen.size} pt`}
        onClick={() => setPanel(panel === 'ink' ? null : 'ink')}
      >
        <span
          className="palette__size-dot"
          style={{
            background: pen.colour,
            width: `${Math.min(16, 6 + pen.size)}px`,
            height: `${Math.min(16, 6 + pen.size)}px`,
          }}
        />
      </button>

      {panel === 'ink' && (
        <div className="ink" role="group" aria-label={strings.inkTitle}>
          {/* 1. Ready-made colours, then the full picker. */}
          <div className="ink__swatches" role="group" aria-label={strings.penColour}>
            {SWATCHES.map((swatch) => (
              <button
                key={swatch.hex}
                type="button"
                className="ink__swatch"
                data-active={swatch.hex.toLowerCase() === pen.colour.toLowerCase()}
                style={{ background: swatch.hex }}
                aria-pressed={swatch.hex.toLowerCase() === pen.colour.toLowerCase()}
                aria-label={swatch.name}
                title={swatch.name}
                onClick={() => onColour(swatch.hex)}
              />
            ))}
            <label className="ink__swatch ink__swatch--rainbow" title={strings.penColourPick}>
              <input
                type="color"
                value={pen.colour}
                aria-label={strings.penColourPick}
                onChange={(event) => onColour(event.target.value)}
              />
            </label>
          </div>

          {/* 2. Width: slider, then the live dot beside the value. */}
          <div className="ink__block">
            <div className="ink__head">
              <span className="ink__label">{strings.penSize}</span>
            </div>
            <div className="ink__row">
              <input
                className="ink__slider"
                type="range"
                dir="ltr"
                min={limit.min}
                max={limit.max}
                step={limit.step}
                value={pen.size}
                aria-label={strings.penSize}
                style={{ '--fill': `${widthFill}%` } as CSSProperties}
                onChange={(event) => onSize(clampSize(penKind, Number(event.target.value)))}
              />
              <span className="ink__dot-wrap" aria-hidden="true">
                <span
                  className="ink__dot"
                  style={{
                    background: pen.colour,
                    opacity: pen.opacity,
                    width: `${Math.min(18, 4 + pen.size)}px`,
                    height: `${Math.min(18, 4 + pen.size)}px`,
                  }}
                />
              </span>
              <label className="ink__number">
                <input
                  type="number"
                  dir="ltr"
                  min={limit.min}
                  max={limit.max}
                  step={limit.step}
                  value={widthText}
                  aria-label={`${strings.penSize} pt`}
                  onChange={(event) => {
                    setWidthText(event.target.value);
                    const next = Number(event.target.value);
                    if (Number.isFinite(next) && next > 0) {
                      onSize(clampSize(penKind, next));
                    }
                  }}
                  onBlur={() => setWidthText(penSizeText(pen.size))}
                />
                <span className="ink__unit">pt</span>
              </label>
            </div>
          </div>

          {/* 3. Opacity over a checkerboard, with its own menu. */}
          <div className="ink__block">
            <div className="ink__head">
              <span className="ink__label">{strings.penOpacity}</span>
              <div className="ink__menu-wrap" ref={menuRef}>
                <button
                  type="button"
                  className="ink__value"
                  aria-haspopup="listbox"
                  aria-expanded={menuOpen}
                  aria-label={strings.penOpacity}
                  onClick={() => setMenuOpen(!menuOpen)}
                >
                  <span className="tnum">{opacityPct}%</span>
                  <svg className="ink__chevron" viewBox="0 0 12 12" aria-hidden="true">
                    <path
                      d="M3 4.5 6 7.5 9 4.5"
                      fill="none"
                      stroke="currentColor"
                      strokeWidth="1.4"
                      strokeLinecap="round"
                      strokeLinejoin="round"
                    />
                  </svg>
                </button>
                {menuOpen && (
                  <ul className="ink__menu" role="listbox" aria-label={strings.penOpacity}>
                    {OPACITIES.map((pct) => (
                      <li key={pct}>
                        <button
                          type="button"
                          className="ink__option"
                          role="option"
                          aria-selected={pct === opacityPct}
                          data-active={pct === opacityPct}
                          onClick={() => {
                            onOpacity(pct / 100);
                            setMenuOpen(false);
                          }}
                        >
                          <span className="tnum">{pct}%</span>
                          {pct === opacityPct && <Icon name="check" />}
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
            <div className="ink__alpha">
              <span
                className="ink__alpha-fill"
                aria-hidden="true"
                style={{
                  width: `${opacityPct}%`,
                  background: pen.colour,
                  opacity: pen.opacity,
                }}
              />
              <input
                className="ink__slider ink__slider--alpha"
                type="range"
                dir="ltr"
                min={5}
                max={100}
                step={1}
                value={opacityPct}
                aria-label={strings.penOpacity}
                onChange={(event) => onOpacity(Number(event.target.value) / 100)}
              />
            </div>
          </div>

          {/* 4. The three tips. Each one draws differently. */}
          <div className="ink__tips" role="group" aria-label={strings.toolPen}>
            {TIPS.map((tip) => (
              <button
                key={tip.id}
                type="button"
                className="ink__tip"
                data-active={activeTip === tip.id}
                aria-pressed={activeTip === tip.id}
                aria-label={
                  tip.id === 'pencil'
                    ? strings.tipPencil
                    : tip.id === 'pen'
                      ? strings.tipPen
                      : strings.tipMarker
                }
                title={
                  tip.id === 'pencil'
                    ? strings.tipPencil
                    : tip.id === 'pen'
                      ? strings.tipPen
                      : strings.tipMarker
                }
                onClick={() => onTip(tip)}
              >
                <TipPicture id={tip.id} colour={pen.colour} />
              </button>
            ))}
          </div>

          {recentColours.length > 0 && (
            <div className="ink__recents" role="group" aria-label={strings.penColourPick}>
              {recentColours.map((hex) => (
                <button
                  key={hex}
                  type="button"
                  className="ink__recent"
                  data-active={hex.toLowerCase() === pen.colour.toLowerCase()}
                  style={{ background: hex }}
                  aria-label={hex}
                  title={hex}
                  onClick={() => onColour(hex)}
                />
              ))}
            </div>
          )}
        </div>
      )}

    </div>
  );
}
