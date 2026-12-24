import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';
import { hexToRgb, hsvToRgb, normalizeHex, rgbToHex, rgbToHsv } from '../textstyle';

export interface TextStyleBarProps {
  strings: UiStrings;
  /** The selection's colour, or null when its runs disagree. */
  colour: string | null;
  /** The selection's size, or null when its runs disagree. */
  size: number | null;
  /** The first run's size, so the stepper has somewhere to start when mixed. */
  sizeBase: number;
  /** Colours this page already uses, most used first. */
  docColours: string[];
  busy: boolean;
  /** Where the selection sits on screen; the control never covers it. */
  anchorX: number;
  anchorY: number;
  onColour: (hex: string) => void;
  onSize: (points: number) => void;
  onClose: () => void;
}

/**
 * The style control for a text selection in Edit mode: the run's own colour and
 * size, the page's own colours, a picker for anything else, and a stepper.
 * Every change goes out per run, never for the whole selection at once.
 */
export function TextStyleBar({
  strings,
  colour,
  size,
  sizeBase,
  docColours,
  busy,
  anchorX,
  anchorY,
  onColour,
  onSize,
  onClose,
}: TextStyleBarProps) {
  const [picker, setPicker] = useState(false);
  const [hue, setHue] = useState(0);
  const [sat, setSat] = useState(0);
  const [val, setVal] = useState(0);
  const [hex, setHex] = useState('#000000');
  const self = useRef<HTMLDivElement | null>(null);
  const [place, setPlace] = useState({ left: anchorX, top: anchorY + 12 });
  const square = useRef<HTMLDivElement | null>(null);
  const strip = useRef<HTMLDivElement | null>(null);

  /* Seed the picker from the selection whenever it opens or the colour moves. */
  useEffect(() => {
    if (!colour) return;
    const { r, g, b } = hexToRgb(colour);
    const next = rgbToHsv(r, g, b);
    setHue(next.h);
    setSat(next.s);
    setVal(next.v);
    setHex(colour);
  }, [colour, picker]);

  /* Sit below the selection when there is room, above it when there is not, and
     never on top of the text it is styling. */
  useLayoutEffect(() => {
    const element = self.current;
    if (!element) return;
    const height = element.offsetHeight;
    const width = element.offsetWidth;
    const below = anchorY + 12;
    const top =
      below + height > window.innerHeight - 8
        ? Math.max(8, anchorY - height - 12)
        : below;
    const left = Math.max(8, Math.min(anchorX, window.innerWidth - width - 8));
    setPlace({ left, top });
  }, [anchorX, anchorY, picker, colour, size]);

  const preview = rgbToHex(
    ...(({ r, g, b }) => [r, g, b] as [number, number, number])(hsvToRgb(hue, sat, val)),
  );

  const dragSquare = (event: React.PointerEvent<HTMLDivElement>) => {
    const box = square.current;
    if (!box) return;
    const rect = box.getBoundingClientRect();
    const x = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
    const y = Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height));
    setSat(x);
    setVal(1 - y);
    setHex(rgbToHex(...(({ r, g, b }) => [r, g, b] as [number, number, number])(hsvToRgb(hue, x, 1 - y))));
  };

  const dragHue = (event: React.PointerEvent<HTMLDivElement>) => {
    const box = strip.current;
    if (!box) return;
    const rect = box.getBoundingClientRect();
    const x = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
    setHue(x * 360);
    setHex(rgbToHex(...(({ r, g, b }) => [r, g, b] as [number, number, number])(hsvToRgb(x * 360, sat, val))));
  };

  const step = (delta: number) => {
    const next = Math.max(1, Math.round((sizeBase + delta) * 2) / 2);
    onSize(next);
  };

  return (
    <div
      ref={self}
      className="tsbar"
      role="toolbar"
      aria-label={strings.textStyleTitle}
      style={{ left: `${place.left}px`, top: `${place.top}px` }}
      data-busy={busy ? 'true' : 'false'}
      data-flip={place.top < anchorY ? 'true' : 'false'}
    >
      <div className="tsbar__row">
        <span className="tsbar__label">{strings.textColourLabel}</span>
        <div className="tsbar__swatches">
          {docColours.map((swatch) => (
            <button
              key={swatch}
              type="button"
              className="tsbar__swatch"
              style={{ background: swatch }}
              data-active={colour === swatch ? 'true' : 'false'}
              aria-label={swatch}
              title={swatch}
              disabled={busy}
              onClick={() => onColour(swatch)}
            />
          ))}
          <button
            type="button"
            className="tsbar__swatch tsbar__swatch--more"
            aria-label={strings.textMoreColours}
            title={strings.textMoreColours}
            aria-expanded={picker}
            disabled={busy}
            onClick={() => setPicker((open) => !open)}
          >
            <Icon name="plus" />
          </button>
        </div>
      </div>

      {picker && (
        <div className="tsbar__picker">
          <div
            ref={square}
            className="tsbar__sv"
            style={{ background: `linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, hsl(${hue} 100% 50%))` }}
            onPointerDown={(event) => {
              event.currentTarget.setPointerCapture(event.pointerId);
              dragSquare(event);
            }}
            onPointerMove={(event) => {
              if (event.buttons === 1) dragSquare(event);
            }}
          >
            <span className="tsbar__sv-dot" style={{ left: `${sat * 100}%`, top: `${(1 - val) * 100}%` }} />
          </div>
          <div
            ref={strip}
            className="tsbar__hue"
            onPointerDown={(event) => {
              event.currentTarget.setPointerCapture(event.pointerId);
              dragHue(event);
            }}
            onPointerMove={(event) => {
              if (event.buttons === 1) dragHue(event);
            }}
          >
            <span className="tsbar__hue-dot" style={{ left: `${(hue / 360) * 100}%` }} />
          </div>
          <div className="tsbar__picker-row">
            <input
              className="tsbar__hex"
              dir="ltr"
              value={hex}
              aria-label={strings.textHexLabel}
              onChange={(event) => {
                const next = event.target.value;
                setHex(next);
                const fixed = normalizeHex(next);
                if (fixed) {
                  const { r, g, b } = hexToRgb(fixed);
                  const hsv = rgbToHsv(r, g, b);
                  setHue(hsv.h);
                  setSat(hsv.s);
                  setVal(hsv.v);
                }
              }}
            />
            <span className="tsbar__preview" style={{ background: preview }} aria-hidden="true" />
            <button
              type="button"
              className="btn btn--primary btn--sm"
              disabled={busy}
              onClick={() => onColour(preview)}
            >
              {strings.textApplyColour}
            </button>
          </div>
        </div>
      )}

      <div className="tsbar__row">
        <span className="tsbar__label">{strings.textSizeLabel}</span>
        <div className="tsbar__stepper" dir="ltr">
          <button
            type="button"
            onClick={() => step(-0.5)}
            disabled={busy}
            aria-label={strings.textSizeDown}
            title={strings.textSizeDown}
          >
            <Icon name="minus" />
          </button>
          <span className="tnum">{size === null ? strings.textMixed : size.toFixed(1)}</span>
          <button
            type="button"
            onClick={() => step(0.5)}
            disabled={busy}
            aria-label={strings.textSizeUp}
            title={strings.textSizeUp}
          >
            <Icon name="plus" />
          </button>
        </div>
        <button
          type="button"
          className="tsbar__close"
          onClick={onClose}
          aria-label={strings.clearSelection}
          title={strings.clearSelection}
        >
          <Icon name="close" />
        </button>
      </div>
    </div>
  );
}