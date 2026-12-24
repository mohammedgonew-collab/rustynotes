import { runningInTauri } from '../bridge';

/** The eight ways a window edge can be dragged, as the window API names them. */
type ResizeDir =
  | 'North'
  | 'South'
  | 'East'
  | 'West'
  | 'NorthEast'
  | 'NorthWest'
  | 'SouthEast'
  | 'SouthWest';

const HANDLES: { edge: string; dir: ResizeDir }[] = [
  { edge: 'n', dir: 'North' },
  { edge: 's', dir: 'South' },
  { edge: 'w', dir: 'West' },
  { edge: 'e', dir: 'East' },
  { edge: 'nw', dir: 'NorthWest' },
  { edge: 'ne', dir: 'NorthEast' },
  { edge: 'sw', dir: 'SouthWest' },
  { edge: 'se', dir: 'SouthEast' },
];

async function beginResize(direction: ResizeDir) {
  if (!runningInTauri()) return;
  const { getCurrentWindow } = await import('@tauri-apps/api/window');
  await getCurrentWindow().startResizeDragging(direction);
}

/**
 * With the native frame gone the window has no resize border, so the app draws
 * its own: eight thin hit areas along the edges and corners. They are invisible
 * and only show a cursor. The top strip is 4px, above the bar's controls, so
 * the bar still drags and every button in it still takes its click.
 */
export function ResizeHandles() {
  return (
    <div className="resizers" aria-hidden="true">
      {HANDLES.map((handle) => (
        <span
          key={handle.edge}
          className={`resizer resizer--${handle.edge}`}
          data-edge={handle.edge}
          onPointerDown={(event) => {
            if (event.button !== 0) return;
            event.preventDefault();
            void beginResize(handle.dir);
          }}
        />
      ))}
    </div>
  );
}
