/**
 * Where he left each file.
 *
 * A handout gets opened, read a few pages in, zoomed until the print is
 * comfortable, and closed. Next time it should come back the way it was left,
 * not at the front page at 100%. Rust keeps a last page in its own recent
 * list, but it answers nothing before a document is open and it knows nothing
 * about the zoom or the mode, so this sits beside the other interface prefs.
 *
 * Keyed by path, like the version store: a renamed file starts a new entry.
 */

export type SpotMode = 'read' | 'annotate' | 'edit';

export interface ViewSpot {
  /** Zero-based, as the app counts pages. */
  page: number;
  /** 1 is 100%. */
  zoom: number;
  mode: SpotMode;
}

const STORAGE_KEY = 'rustynotes.view.v1';
/** Enough for a term's handouts; the oldest entry goes when it fills. */
const LIMIT = 200;

type Book = Record<string, ViewSpot>;

function isMode(value: unknown): value is SpotMode {
  return value === 'read' || value === 'annotate' || value === 'edit';
}

function isSpot(value: unknown): value is ViewSpot {
  if (!value || typeof value !== 'object') return false;
  const spot = value as Partial<ViewSpot>;
  return (
    typeof spot.page === 'number' &&
    Number.isInteger(spot.page) &&
    spot.page >= 0 &&
    typeof spot.zoom === 'number' &&
    Number.isFinite(spot.zoom) &&
    spot.zoom > 0 &&
    isMode(spot.mode)
  );
}

function readBook(): Book {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const book: Book = {};
    for (const [path, value] of Object.entries(parsed as Record<string, unknown>)) {
      if (isSpot(value)) book[path] = value;
    }
    return book;
  } catch {
    return {};
  }
}

function writeBook(book: Book): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(book));
  } catch {
    /* Storage unavailable: files just open at the front page. */
  }
}

/** The spot for this path, or null when it has never been left anywhere. */
export function readSpot(path: string): ViewSpot | null {
  return readBook()[path] ?? null;
}

export function writeSpot(path: string, spot: ViewSpot): void {
  if (!path || !isSpot(spot)) return;
  const book = readBook();
  /* Re-insert so the newest write is the last to be dropped. */
  delete book[path];
  book[path] = spot;
  const paths = Object.keys(book);
  for (const stale of paths.slice(0, Math.max(0, paths.length - LIMIT))) {
    delete book[stale];
  }
  writeBook(book);
}

export function forgetSpot(path: string): void {
  const book = readBook();
  if (!(path in book)) return;
  delete book[path];
  writeBook(book);
}
