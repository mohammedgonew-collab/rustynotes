import type { UiLang } from './i18n/translations';
import { DEFAULT_THEME_ID, PRESETS, isThemeId } from './theme';
import type { TabLoadMode } from './tabLoad';
import { DEFAULT_PENS, MAX_RECENT_COLOURS, isPreset } from './pens';
import type { PenBook, Preset } from './pens';

/**
 * A theme is whatever the registry holds: adding a preset to
 * src/theme/presets.ts widens this type on its own, so no list of ids is
 * repeated here.
 */
export type ThemeId = string;

/** Every preset id, in the order Settings shows them. */
export const THEME_IDS: ThemeId[] = PRESETS.map((preset) => preset.id);

export { isThemeId };

/** Where he dragged the palette to, in viewport pixels from the top-left. */
export type PaletteSpot = { x: number; y: number };

export interface Prefs {
  lang: UiLang;
  theme: ThemeId;
  /** The notes column is a workspace setting, so it survives a relaunch. */
  notesPanelOpen: boolean;
  /** Each kind keeps its own colour, size and opacity. */
  pens: PenBook;
  /** Three quick slots, in order; a slot can be empty. */
  slots: (Preset | null)[];
  /** Saved presets he can load, update or delete. */
  favourites: Preset[];
  /** Colours the pen has used, newest first. */
  recentColours: string[];
  /** Which quick slot produced the current tool, if any. */
  activeSlot: number | null;
  /** Palette position, or null while it sits in its default corner. */
  palette: PaletteSpot | null;
  /** The library side panel: shown or hidden, remembered across launches. */
  libraryPanelOpen: boolean;
  /** The whole side column, rail included. */
  railOpen: boolean;
  /** In study mode, whether the notes sit beside the page or over it. */
  studyNotes: 'side' | 'over';
  /** Which side of the page the notes column sits on. */
  notesPanelSide: 'start' | 'end';
  /** The favourites strip: shown or hidden, and where he left it. */
  favouritesOpen: boolean;
  favouritesSpot: PaletteSpot | null;
  /**
   * How a tab switch gets its file back: from a session kept warm in memory,
   * or by opening it again. The light way is the default: it is the one that
   * cannot run a small machine out of memory.
   */
  tabLoad: TabLoadMode;
  /**
   * What a picture does when he drags it and it sits in a frame the same size as
   * itself. `whole` moves the picture and draws it whole; `framed` keeps the crop
   * and moves it inside its frame instead.
   */
  pictureMove: 'whole' | 'framed';
  /**
   * How a text box takes what is typed into it. Grow widens the box to the right up
   * to the page edge and keeps its lines; Wrap keeps the box's width and lets the text
   * flow onto more lines. It is a preference because it is a habit, not a property of
   * one box: he picks it once and every box he opens follows it.
   */
  boxGrowth: 'grow' | 'wrap';
  /**
   * How a click on a word decides the box it opens. `auto` takes the whole paragraph,
   * the way a word processor selects by paragraph; `line` takes the single line under
   * the pointer. It is a preference for the same reason boxGrowth is: it is a habit.
   */
  boxGrouping: 'auto' | 'line';
}

const STORAGE_KEY = 'rustynotes.ui.v1';

export const DEFAULT_PREFS: Prefs = {
  lang: 'en',
  theme: DEFAULT_THEME_ID,
  notesPanelOpen: true,
  pens: DEFAULT_PENS,
  slots: [null, null, null],
  favourites: [],
  recentColours: ['#1d2430', '#c8862b', '#2f7d78', '#bf3b2b', '#2f6db5'],
  activeSlot: null,
  palette: null,
  libraryPanelOpen: true,
  railOpen: true,
  studyNotes: 'side',
  pictureMove: 'whole',
  boxGrowth: 'grow',
  boxGrouping: 'line',
  notesPanelSide: 'end',
  favouritesOpen: true,
  favouritesSpot: null,
  tabLoad: 'light',
};

function readPens(value: unknown): PenBook {
  if (!value || typeof value !== 'object') return DEFAULT_PENS;
  const source = value as Partial<PenBook>;
  const one = (kind: 'pen' | 'highlighter') => {
    const fallback = DEFAULT_PENS[kind];
    const raw = source[kind];
    if (!raw || typeof raw !== 'object') return fallback;
    return {
      kind,
      colour:
        typeof raw.colour === 'string' && /^#[0-9a-fA-F]{6}$/.test(raw.colour)
          ? raw.colour
          : fallback.colour,
      size:
        typeof raw.size === 'number' && raw.size > 0 ? raw.size : fallback.size,
      opacity:
        typeof raw.opacity === 'number' && raw.opacity > 0 && raw.opacity <= 1
          ? raw.opacity
          : fallback.opacity,
    };
  };
  return { pen: one('pen'), highlighter: one('highlighter') };
}

function readSlots(value: unknown): (Preset | null)[] {
  if (!Array.isArray(value)) return [null, null, null];
  const slots: (Preset | null)[] = [null, null, null];
  for (let index = 0; index < 3; index += 1) {
    const entry = value[index];
    slots[index] = isPreset(entry) ? entry : null;
  }
  return slots;
}

/** Never throws: a locked-down or full storage just means defaults. */
export function loadPrefs(): Prefs {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_PREFS;
    const parsed = JSON.parse(raw) as Partial<Prefs> & {
      inkColour?: string;
      inkWidth?: number;
    } | null;
    if (!parsed || typeof parsed !== 'object') return DEFAULT_PREFS;
    const pens = readPens(parsed.pens);
    /* Documents written before the pen system kept a palette id and a width. */
    if (!parsed.pens && typeof parsed.inkWidth === 'number') {
      pens.pen.size = parsed.inkWidth;
    }
    return {
      lang: parsed.lang === 'ar' ? 'ar' : 'en',
      pictureMove: parsed.pictureMove === 'framed' ? 'framed' : 'whole',
      boxGrowth: parsed.boxGrowth === 'wrap' ? 'wrap' : 'grow',
      boxGrouping: parsed.boxGrouping === 'auto' ? 'auto' : 'line',
      theme: isThemeId(parsed.theme) ? parsed.theme : DEFAULT_PREFS.theme,
      notesPanelOpen:
        typeof parsed.notesPanelOpen === 'boolean'
          ? parsed.notesPanelOpen
          : DEFAULT_PREFS.notesPanelOpen,
      pens,
      slots: readSlots(parsed.slots),
      favourites: Array.isArray(parsed.favourites)
        ? parsed.favourites.filter(isPreset)
        : [],
      recentColours: Array.isArray(parsed.recentColours)
        ? parsed.recentColours
            .filter((item): item is string => typeof item === 'string')
            .slice(0, MAX_RECENT_COLOURS)
        : DEFAULT_PREFS.recentColours,
      activeSlot:
        typeof parsed.activeSlot === 'number' &&
        parsed.activeSlot >= 0 &&
        parsed.activeSlot < 3
          ? parsed.activeSlot
          : null,
      palette:
        parsed.palette &&
        typeof parsed.palette.x === 'number' &&
        typeof parsed.palette.y === 'number'
          ? { x: parsed.palette.x, y: parsed.palette.y }
          : null,
      libraryPanelOpen:
        typeof parsed.libraryPanelOpen === 'boolean'
          ? parsed.libraryPanelOpen
          : DEFAULT_PREFS.libraryPanelOpen,
      railOpen:
        typeof parsed.railOpen === 'boolean'
          ? parsed.railOpen
          : DEFAULT_PREFS.railOpen,
      studyNotes: parsed.studyNotes === 'over' ? 'over' : 'side',
      notesPanelSide:
        parsed.notesPanelSide === 'start' || parsed.notesPanelSide === 'end'
          ? parsed.notesPanelSide
          : DEFAULT_PREFS.notesPanelSide,
      favouritesOpen:
        typeof parsed.favouritesOpen === 'boolean'
          ? parsed.favouritesOpen
          : DEFAULT_PREFS.favouritesOpen,
      favouritesSpot:
        parsed.favouritesSpot &&
        typeof parsed.favouritesSpot.x === 'number' &&
        typeof parsed.favouritesSpot.y === 'number'
          ? { x: parsed.favouritesSpot.x, y: parsed.favouritesSpot.y }
          : null,
      /* Anything but the one stored value falls back to the light mode: a
         hand-edited or half-written pref must never start the heavy one. */
      tabLoad: parsed.tabLoad === 'instant' ? 'instant' : 'light',
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function savePrefs(prefs: Prefs): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // Storage unavailable; the session keeps working with in-memory state.
  }
}
