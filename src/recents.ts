/**
 * Recently opened handouts.
 *
 * Rust keeps the real list, but its commands only answer while a document is
 * open (`recent_files` returns NO_DOCUMENT otherwise). So the last list we were
 * given is also cached here: a fresh launch can still show the home screen's
 * Recent list, and it refreshes the moment a file opens.
 */
import type { RecentEntry } from './bridge';
/** One row in the home screen's Recent list, ready to render. */
export type RecentRow = {
  path: string;
  name: string;
  pageCount: number;
  lastPage: number;
  openedAt: number;
  pending: number;
  missing: boolean;
  thumb?: string;
};

export interface RecentFile {
  path: string;
  name: string;
  pageCount: number;
  noteCount: number;
  /** Unix seconds. */
  openedAt: number;
}

const CACHE_KEY = 'rustynotes.recents.cache.v1';

/** The last recent list Rust gave us, for cold starts with no session. */
export function readRecentCache(): RecentEntry[] {
  try {
    const raw = window.localStorage.getItem(CACHE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is RecentEntry => {
      if (!item || typeof item !== 'object') return false;
      const candidate = item as Partial<RecentEntry>;
      return (
        typeof candidate.path === 'string' &&
        typeof candidate.display_name === 'string' &&
        typeof candidate.last_page === 'number'
      );
    });
  } catch {
    return [];
  }
}

export function writeRecentCache(entries: RecentEntry[]): void {
  try {
    window.localStorage.setItem(CACHE_KEY, JSON.stringify(entries));
  } catch {
    /* storage unavailable */
  }
}

const STORAGE_KEY = 'rustynotes.recents.v1';
const LIMIT = 5;

function read(): RecentFile[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter((item): item is RecentFile => {
        if (!item || typeof item !== 'object') return false;
        const candidate = item as Partial<RecentFile>;
        return (
          typeof candidate.path === 'string' &&
          typeof candidate.name === 'string' &&
          typeof candidate.openedAt === 'number'
        );
      })
      .map((item) => ({
        path: item.path,
        name: item.name,
        pageCount: typeof item.pageCount === 'number' ? item.pageCount : 0,
        noteCount: typeof item.noteCount === 'number' ? item.noteCount : 0,
        openedAt: item.openedAt,
      }))
      .slice(0, LIMIT);
  } catch {
    return [];
  }
}

function write(list: RecentFile[]): RecentFile[] {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(list));
  } catch {
    // Storage unavailable: the session still works, just without history.
  }
  return list;
}

export function loadRecents(): RecentFile[] {
  return read();
}

/** Put a file at the top of the list, dropping any older entry for it. */
export function rememberOpened(entry: {
  path: string;
  name: string;
  pageCount: number;
  noteCount?: number;
  openedAt: number;
}): RecentFile[] {
  const list = read();
  const previous = list.find((item) => item.path === entry.path);
  const next: RecentFile = {
    path: entry.path,
    name: entry.name,
    pageCount: entry.pageCount,
    /* Keep the count we already knew until the notes are loaded again. */
    noteCount: entry.noteCount ?? previous?.noteCount ?? 0,
    openedAt: entry.openedAt,
  };
  const rest = list.filter((item) => item.path !== entry.path);
  return write([next, ...rest].slice(0, LIMIT));
}

/** Keep the note count current without touching the open time. */
export function setRecentNoteCount(path: string, noteCount: number): RecentFile[] {
  const list = read();
  const index = list.findIndex((item) => item.path === path);
  if (index === -1 || list[index].noteCount === noteCount) return list;
  const next = [...list];
  next[index] = { ...next[index], noteCount };
  return write(next);
}

export function forgetRecent(path: string): RecentFile[] {
  return write(read().filter((item) => item.path !== path));
}

/** "Saturday" within the week, otherwise a short date, in Latin digits. */
export function formatDay(seconds: number, lang: 'en' | 'ar'): string {
  const when = new Date(seconds * 1000);
  const days = (Date.now() - when.getTime()) / 86_400_000;
  const locale = lang === 'ar' ? 'ar-EG-u-nu-latn' : 'en-GB';
  try {
    return new Intl.DateTimeFormat(locale, {
      weekday: days < 7 ? 'long' : undefined,
      day: days < 7 ? undefined : 'numeric',
      month: days < 7 ? undefined : 'short',
    }).format(when);
  } catch {
    return '';
  }
}

/** Within the last day in words, older as a date; null when never opened. */
export function formatOpened(seconds: number, lang: 'en' | 'ar'): string | null {
  if (!seconds || seconds <= 0) return null;
  const hours = (Date.now() - seconds * 1000) / 3_600_000;
  if (hours < 24) return formatRelative(seconds, lang);
  const locale = lang === 'ar' ? 'ar-EG-u-nu-latn' : 'en-GB';
  try {
    return new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short' }).format(
      new Date(seconds * 1000),
    );
  } catch {
    return null;
  }
}

/** "12 minutes ago", in the interface language, with Latin digits. */
export function formatRelative(seconds: number, lang: 'en' | 'ar'): string {
  const delta = Math.round(seconds - Date.now() / 1000);
  const locale = lang === 'ar' ? 'ar-EG-u-nu-latn' : 'en';
  const units: [Intl.RelativeTimeFormatUnit, number][] = [
    ['second', 60],
    ['minute', 60],
    ['hour', 24],
    ['day', 7],
    ['week', 4.35],
    ['month', 12],
    ['year', Number.POSITIVE_INFINITY],
  ];
  let value = delta;
  let unit: Intl.RelativeTimeFormatUnit = 'second';
  for (const [candidate, size] of units) {
    unit = candidate;
    if (Math.abs(value) < size) break;
    value = value / size;
  }
  try {
    return new Intl.RelativeTimeFormat(locale, { numeric: 'auto' }).format(
      Math.round(value),
      unit,
    );
  } catch {
    return '';
  }
}
