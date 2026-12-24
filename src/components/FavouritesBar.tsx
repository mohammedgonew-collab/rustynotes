import { useEffect, useRef, useState } from 'react';
import type { PointerEvent as ReactPointerEvent } from 'react';
import { Icon } from './Icon';
import type { UiStrings } from '../i18n/translations';
import type { Preset } from '../pens';
import type { PaletteSpot } from '../prefs';

export interface FavouritesBarProps {
  strings: UiStrings;
  favourites: Preset[];
  spot: PaletteSpot | null;
  onLoad: (preset: Preset) => void;
  onSave: () => void;
  onDelete: (id: string) => void;
  onMove: (spot: PaletteSpot) => void;
  onHide: () => void;
}

/**
 * The custom pens, on their own floating strip. It drags by its grip, remembers
 * where it was left, and sits clear of the tool rail by default. Clicking a chip
 * loads that pen; the plus saves the current one; the minus takes one away.
 */
export function FavouritesBar({
  strings,
  favourites,
  spot,
  onLoad,
  onSave,
  onDelete,
  onMove,
  onHide,
}: FavouritesBarProps) {
  const [drag, setDrag] = useState<PaletteSpot | null>(null);
  const [removing, setRemoving] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const start = useRef<{ x: number; y: number; spot: PaletteSpot } | null>(null);

  const here = drag ?? spot ?? defaultSpot(strings.dir === 'rtl');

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
    const from = box ? { x: box.left, y: box.top } : here;
    start.current = { x: event.clientX, y: event.clientY, spot: from };
    setDrag(from);
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const onDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    const origin = start.current;
    if (!origin) return;
    const width = rootRef.current?.offsetWidth ?? 120;
    const height = rootRef.current?.offsetHeight ?? 40;
    setDrag({
      x: Math.min(
        Math.max(4, origin.spot.x + (event.clientX - origin.x)),
        window.innerWidth - width - 4,
      ),
      y: Math.min(
        Math.max(4, origin.spot.y + (event.clientY - origin.y)),
        window.innerHeight - height - 4,
      ),
    });
  };

  const endDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    start.current = null;
    event.currentTarget.releasePointerCapture(event.pointerId);
    if (drag) onMove(drag);
    setDrag(null);
  };

  return (
    <div
      className="favbar"
      ref={rootRef}
      role="toolbar"
      aria-label={strings.favourites}
      data-dragging={Boolean(drag)}
      style={{ left: `${here.x}px`, top: `${here.y}px` }}
    >
      <div
        className="favbar__grip"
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

      {favourites.length === 0 ? (
        <span className="favbar__empty">{strings.noFavourites}</span>
      ) : (
        <div className="favbar__chips" role="group" aria-label={strings.favourites}>
          {favourites.map((preset) => (
            <button
              key={preset.id}
              type="button"
              className="favbar__chip"
              aria-label={strings.loadFavourite}
              title={`${strings.loadFavourite} · ${preset.size} pt`}
              onClick={() => {
                if (removing) {
                  onDelete(preset.id);
                  return;
                }
                onLoad(preset);
              }}
            >
              <span
                className="favbar__dot"
                style={{
                  background: preset.colour,
                  opacity: preset.kind === 'highlighter' ? preset.opacity : 1,
                  width: `${Math.min(14, 6 + preset.size)}px`,
                  height: `${Math.min(14, 6 + preset.size)}px`,
                }}
              />
              {removing && <Icon name="close" className="favbar__x" />}
            </button>
          ))}
        </div>
      )}

      <span className="favbar__rule" aria-hidden="true" />

      <button
        type="button"
        className="favbar__act"
        aria-label={strings.saveFavourite}
        title={strings.saveFavourite}
        onClick={onSave}
      >
        <Icon name="plus" />
      </button>
      <button
        type="button"
        className="favbar__act"
        data-active={removing}
        aria-pressed={removing}
        aria-label={strings.deleteFavourite}
        title={strings.deleteFavourite}
        onClick={() => setRemoving(!removing)}
      >
        <Icon name="minus" />
      </button>
      <button
        type="button"
        className="favbar__act"
        aria-label={strings.hideFavourites}
        title={strings.hideFavourites}
        onClick={onHide}
      >
        <Icon name="close" />
      </button>
    </div>
  );
}

/**
 * Docked low in the left column, clear of the page, the tool rail and the
 * selection bar: a shelf of saved pens, not something over the paper.
 */
function defaultSpot(rtl: boolean): PaletteSpot {
  const width = typeof window === 'undefined' ? 1280 : window.innerWidth;
  const height = typeof window === 'undefined' ? 900 : window.innerHeight;
  const x = 62;
  return { x: rtl ? width - x - 220 : x, y: height - 108 };
}
