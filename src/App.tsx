import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  api,
  exportWithPlan,
  nowSeconds,
  pickExportPath,
  pickFolder,
  pickTextPath,
  pickImage,
  pickPdf,
  pickPdfs,
  runningInTauri,
} from './bridge';
import type {
  PagePicture,
  Note,
  NoteKind,
  OpenResult,
  PageChar,
  PageWords,
  Word,
  OcrDocumentReport,
  OcrLanguage,
  OcrPageReport,
  OcrReadiness,
  FileVersion,
  RestoreReport,
  OcrStatusReport,
  RangeExportReport,
  RangeNotesMode,
  SearchReport,
  LibraryReport,
} from './bridge';
import { getStrings } from './i18n/translations';
import { onOcrPage, onPptInstall } from './bridge';
import type { PptInstallEvent, PptStatus } from './bridge';
import { loadPrefs, savePrefs } from './prefs';
import type { Prefs, ThemeId } from './prefs';
import { applyTheme } from './theme';
import { TopBar } from './components/TopBar';
import { ViewControls } from './components/ViewControls';
import { PageStage } from './components/PageStage';
import { refusalText } from './refusals';
import { NotesPanel } from './components/NotesPanel';
import { BoxPanel } from './components/BoxPanel';
import type { PageFace } from './components/BoxPanel';
import type { EditorModel } from './components/NotesPanel';
import { SettingsScreen } from './components/SettingsScreen';
import { ExportSheet } from './components/ExportSheet';
import { CompressSheet, COMPRESS_PRESETS } from './components/CompressSheet';
import { PicturesPanel } from './components/PicturesPanel';
import { PageToolsSheet } from './components/PageToolsSheet';
import { OcrSheet } from './components/OcrSheet';
import { PptxSheet } from './components/PptxSheet';
import { VersionsSheet } from './components/VersionsSheet';
import { EngineRun } from './components/EngineRun';
import { CommandPalette } from './components/CommandPalette';
import { RangeExportSheet } from './components/RangeExportSheet';
import { ElementsSheet } from './components/ElementsSheet';
import { StudySheet } from './components/StudySheet';
import { NO_FILTER, entriesFromMarks, entriesFromNotes } from './study';
import type { PageMarks, StudyEntry, StudyFilter } from './study';
import type { ElementGroup, ElementRow } from './components/ElementsSheet';
import type { ElementStripSpec } from './components/ElementStrip';
import type { Command } from './components/CommandPalette';
import { readSpot, writeSpot } from './viewState';
import type { ViewSpot } from './viewState';
import { deviceMemoryGb, tabBudgetBytes } from './tabLoad';
import type { TabLoadMode } from './tabLoad';
import type { OcrProgress } from './components/OcrSheet';
import type { PageToolId, PageToolOutcome } from './components/PageToolsSheet';
import type { CompressOutcome } from './components/CompressSheet';
import type { CloudState, CompressPreset } from './bridge';
import { StatusBar } from './components/StatusBar';
import { useAppVersion } from './version';
import { documentCommands } from './registry/commands';
import { ResizeHandles } from './components/ResizeHandles';
import { Palette } from './components/Palette';
import { LibraryScreen } from './components/LibraryScreen';
import { ContextMenu } from './components/ContextMenu';
import type { MenuItem } from './components/ContextMenu';
import { boxBetween, charRange, charRanges, deleteRanges, lineBox, selectionBands, selectionText, spaceWidthOf, wordsOfBand } from './selection';
import { growPlan, growWidth, pageLines, rewrap } from './box';
import type { TextBand } from './selection';
import { objectAt } from './geometry';
import type { PageObject } from './bridge';
import { applyCalls, boxRange, cssFont, emptyBoxRanges, lineModel, nudgeOverlap, pageColours, planBoxEdit, planSteps, rangesMatchPage, runSummary, sanitizeChars, textRuns } from './textstyle';
import { charactersUnder, marksForNudge, movedBox } from './nudge';
import type { Markish } from './nudge';
import type { EditBand, TextRun } from './textstyle';
import { createWriteQueue } from './textwrite';
import type { WriteQueue, WriteRequest } from './textwrite';
import { TextStyleBar } from './components/TextStyleBar';
import type { TextSelection } from './selection';
import { SelectionBar } from './components/SelectionBar';
import type { SelectionAnchor } from './components/SelectionBar';
import { caretSpot, charAtX, neighbourWord, textBoxInRange } from './textnav';
import { FavouritesBar } from './components/FavouritesBar';
import { Sidebar } from './components/Sidebar';
import { Tabs } from './components/Tabs';
import { SearchPanel } from './components/SearchPanel';
import { ThumbRail } from './components/ThumbRail';
import { PageActions } from './components/PageActions';
import {
  EMPTY_PLAN,
  PlanPagesUnknown,
  loadPlan,
  pendingCountFor,
  planCount,
  planExportPayload,
  projectPlan,
  savePlan,
} from './plan';
import { loadRecents, readRecentCache, writeRecentCache } from './recents';
import { emptyPage } from './pageData';
import type { PageData } from './pageData';
import type { PageOp as PlanOp, Plan, PlanSource } from './plan';
import type { PageOp } from './components/EditRail';
import {
  MAX_RECENT_COLOURS,
  clampSize,
  hexToRgb,
  presetId,
  samePreset,
} from './pens';
import type { PenKind, Preset } from './pens';
import type { Selection } from './components/InkLayer';
import type { BBox, Point, SearchHit } from './bridge';
import { TEXT_FONT_SIZE } from './marks';
import type { Tool } from './marks';
import {
  DocumentHistory,
  boxAdded,
  boxChanged,
  boxRemoved,
  imageAdded,
  imageMoved,
  imageRemoved,
  noteAdded,
  noteEdited,
  noteRemoved,
  rectAdded,
  rectRemoved,
  strokeAdded,
  strokeRemoved,
} from './history';
import type { HistoryEntry } from './history';
import { Icon } from './components/Icon';
import type { UiLang } from './i18n/translations';
import type { LibraryFolderNode, RecentEntry } from './bridge';
import type { RecentRow } from './recents';

/** A size in the units a person reads, with Latin digits in both languages. */
function cloudSize(bytes: number): string {
  if (!bytes) return '0 MB';
  const mb = bytes / (1024 * 1024);
  if (mb < 1) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  if (mb < 10) return `${mb.toFixed(1)} MB`;
  return `${Math.round(mb)} MB`;
}

/** Where a picture was placed from, per file: two handouts number their
    pictures apart, so the file the picture belongs to is part of the key. */
function imageKey(path: string, id: number): string {
  return `${path}#${id}`;
}

const MIN_ZOOM = 0.5;
const MAX_ZOOM = 3;
const ZOOM_STEP = 0.1;

type Flash = { text: string; tone: 'ok' | 'error' };
export type Mode = 'read' | 'annotate' | 'edit';

/** The inline text editor's box: the run of characters he is editing, where it sits,
    and how the last attempt went. */
type TextEditState = {
  page: number;
  /** The run itself, in page points, so the editor can sit on the glyphs. */
  rect: BBox;
  /** The run's own font size, from its characters. */
  fontPoints: number;
  /** The run's own face, so the caret matches the page. */
  fontFamily: string;
  /** The page behind the box with the line's own characters removed, and where it sits
      as percentages of the page box. Absent until the strip arrives, and on a page whose
      strip could not be drawn. */
  patchUrl?: string;
  patchBox?: { left: number; top: number; width: number; height: number };
  fontWeight: number;
  fontStyle: 'italic' | 'normal';
  /** The runs the editor covers, in order, with their share of the text. */
  runs: TextRun[];
  /** One entry per line of the box: its runs, its own text, and where it sits. */
  bands: { runs: TextRun[]; value: string; rect: BBox; line: number }[];
  /** True when the box has more than one line, so Enter types instead of saving. */
  multiline: boolean;
  /** Where the caret starts, in characters of `value`. */
  caret: number;
  /** Which box this is, so stepping to another one puts the caret down in it. */
  serial: number;
  value: string;
  busy: boolean;
  clearing?: boolean;
  staleRanges?: boolean;
  error: string | null;
  /** The mode to go back to when the editor closes. */
  cameFrom: Mode;
};

const MODE_KEY = 'rustynotes.mode';
/* Set the one time the memory budget pushes the app back to the light mode, so
   the notice is shown once in a session rather than on every switch. */
const TAB_FELL_BACK_KEY = 'rustynotes.tabfallback';

function loadMode(): Mode {
  try {
    const raw = window.sessionStorage.getItem(MODE_KEY);
    if (raw === 'read' || raw === 'edit') return raw;
  } catch {
    /* session storage unavailable */
  }
  return 'annotate';
}

export default function App() {
  /* The installer's number, read from the running app rather than a constant
     that drifts from it. */
  const appVersion = useAppVersion();
  const [prefs, setPrefs] = useState<Prefs>(loadPrefs);
  const lang: UiLang = prefs.lang;
  const strings = useMemo(() => getStrings(lang), [lang]);

  const [doc, setDoc] = useState<OpenResult | null>(null);
  /* One history per open file, kept by path: a tab switch leaves the history of
     the tab it leaves and finds it again on the way back, and two open files
     never share a stack. */
  const histories = useRef(new Map<string, DocumentHistory>());
  /* The file each placed picture was read from, so a picture that is deleted can
     be put back: the engine places a picture by path, not by bytes. Keyed by the
     file it was placed in, because two handouts number their pictures apart. */
  const imageSources = useRef(new Map<string, string>());
  const [page, setPage] = useState(0);
  const [zoom, setZoom] = useState(1);
  const [allNotes, setAllNotes] = useState<Note[]>([]);
  /* Every page the stage is holding: fetched when it comes near the viewport,
     released when it goes far away, so a long handout stays cheap. */
  const [pageCache, setPageCache] = useState<Record<number, PageData>>({});
  const pageCacheRef = useRef<Record<number, PageData>>({});
  pageCacheRef.current = pageCache;
  const loadingPages = useRef<Set<number>>(new Set());
  /* The rendered width of a page, reported up from PageStage. */
  const [pagePixelWidth, setPagePixelWidth] = useState(0);
  const [scrollTo, setScrollTo] = useState<{ index: number; nonce: number } | null>(null);

  const [selectedWord, setSelectedWord] = useState<Word | null>(null);
  /* The page object he picked in Edit mode: the shape, picture or text run the
     click landed on when it landed on no character. */
  const [objectSel, setObjectSel] = useState<{
    page: number;
    index: number;
    bbox: BBox;
    anchor: { x: number; y: number };
  } | null>(null);
  const [objectBusy, setObjectBusy] = useState(false);
  const [objectNudge, setObjectNudge] = useState(false);
  const deleteObjectRef = useRef<() => void>(() => {});
  const [selectedNoteId, setSelectedNoteId] = useState<number | null>(null);
  const [editor, setEditor] = useState<EditorModel | null>(null);
  const [busy, setBusy] = useState(false);
  /* A deck that needs the converter: the path that asked, and what the offer says. */
  const [pptAsk, setPptAsk] = useState<{ path: string; status: PptStatus | null } | null>(null);
  const [pptProgress, setPptProgress] = useState<PptInstallEvent | null>(null);
  const [pptError, setPptError] = useState<string | null>(null);
  const [error, setErrorRaw] = useState<string | null>(null);
  /* The engine's own words, kept apart from ours so they can be set as their
     own LTR run. An English clause inline in an Arabic sentence reorders the
     sentence around it, full stop and all. */
  const [errorEngine, setErrorEngine] = useState<{ lead: string; text: string } | null>(null);
  const setError = useCallback(
    (text: string | null, engine?: string | null, lead?: string | null) => {
      setErrorRaw(text);
      setErrorEngine(engine ? { lead: lead ?? '', text: engine } : null);
    },
    [],
  );
  const [flash, setFlash] = useState<Flash | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [recentEntries, setRecentEntries] =
    useState<RecentEntry[]>(readRecentCache);
  const [missingPaths, setMissingPaths] = useState<string[]>([]);
  const [thumbs, setThumbs] = useState<Record<number, string>>({});
  const thumbsRef = useRef<Record<number, string>>({});
  const [plan, setPlan] = useState<Plan>(EMPTY_PLAN);
  const [planConfirm, setPlanConfirm] = useState(false);
  /* Set only when a plan export comes back with an error: the Export button
     then falls back to disabled with the reason on the strip. */
  const [planExportFailed, setPlanExportFailed] = useState(false);
  /* Slot indices picked in the rail for a page operation. */
  const [pageSel, setPageSel] = useState<number[]>([]);
  const [selAnchor, setSelAnchor] = useState<number | null>(null);
  const [dropActive, setDropActive] = useState(false);
  const [mode, setMode] = useState<Mode>(loadMode);
  const [editOp, setEditOp] = useState<PageOp | null>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState('');
  const [searchHits, setSearchHits] = useState<SearchHit[]>([]);
  const [searchScope, setSearchScope] = useState<'document' | 'library'>('document');
  const [searchReport, setSearchReport] = useState<SearchReport | null>(null);
  const [libraryReport, setLibraryReport] = useState<LibraryReport | null>(null);
  const [libraryBusy, setLibraryBusy] = useState(false);
  const [libraryFolder, setLibraryFolder] = useState<string | null>(null);
  const [libraryState, setLibraryState] = useState<{
    status: 'unset' | 'ok' | 'missing' | 'not_a_folder' | 'unreadable';
    imported: number;
    known: number;
    skipped: number;
    message: string | null;
  } | null>(null);
  const [libraryFolderBusy, setLibraryFolderBusy] = useState(false);
  const libraryRequest = useRef(0);
  const [searching, setSearching] = useState(false);
  const [activeHit, setActiveHit] = useState(0);
  const [searchHit, setSearchHit] = useState<SearchHit | null>(null);
  const [tool, setTool] = useState<Tool>('select');
  /* What a click on the page can find. Text mode selects words and ignores pictures
     and shapes entirely; objects mode selects pictures and shapes and ignores words.
     The two never mix, which is the rule he asked for: the Duplicate/Delete bar
     belongs to objects mode and must not appear in text mode at all. */
  const [target, setTarget] = useState<'text' | 'objects'>('text');
  const [penKind, setPenKind] = useState<PenKind>('pen');
  const [view, setView] = useState<'library' | 'document'>('library');
  const [libraryFiles, setLibraryFiles] = useState<RecentEntry[]>([]);
  /* When each handout last changed on disk, from the folder watcher. Only the files
     named here ask for a new cover; every other card keeps the one it has. */
  const [libraryTouch, setLibraryTouch] = useState<Record<string, number>>({});
  const [folders, setFolders] = useState<LibraryFolderNode[]>([]);
  /* The Drive folder the library reads from the cloud: null until it answers. */
  const [cloud, setCloud] = useState<CloudState | null>(null);
  /* What the cloud side is doing: `refresh`, `all`, `connect`, or one file id. */
  const [cloudBusy, setCloudBusy] = useState<string | null>(null);
  const [cloudNotice, setCloudNotice] = useState<string | null>(null);
  const [cloudError, setCloudError] = useState<string | null>(null);
  /* The link he is typing in Settings, so the field survives a repaint. */
  const [driveLink, setDriveLink] = useState('');
  /* The Drive key he is typing. It is never read back from the app once saved. */
  const [driveKey, setDriveKey] = useState('');
  /* Handouts hidden from the library, so Settings can offer them back. */
  const [removedFiles, setRemovedFiles] = useState<RecentEntry[]>([]);
  const [tabs, setTabs] = useState<string[]>([]);
  const [selection, setSelection] = useState<Selection>(null);
  const [textSel, setTextSel] = useState<TextSelection | null>(null);
  /* Where each tab was left. A tab kept loaded comes back to that spot without
     the file being read again; a reloaded one would read it off disk. */
  const tabSpots = useRef<Map<string, ViewSpot>>(new Map());
  /* The tab whose file is being opened right now, so the switch shows it. */
  const [tabBusy, setTabBusy] = useState<string | null>(null);
  /* The memory budget pushed us back to the light mode, this session. */
  const [tabFellBack, setTabFellBack] = useState(false);
  /* How much kept tabs may hold, from what the machine reports about itself. */
  const tabBudget = useMemo(() => tabBudgetBytes(deviceMemoryGb()), []);
  /* Where the action bar opens, or null when it should stay shut: a
     right-click opens the menu, a drag opens the bar, never both. */
  const [barAt, setBarAt] = useState<{ x: number; y: number } | null>(null);
  /* The inline text editor: a run of characters, where it opens, and how the
     last attempt went. */
  const [textEdit, setTextEditState] = useState<TextEditState | null>(null);
  /* The same box, held in a ref as well as in state. A write reads the box after an
     await, and the state it started with is a picture of the editor from before the
     keystroke being written: the ref is what lets the second delete of a fast
     Backspace plan against the page the first one left. */
  const editWrites = useRef<WriteQueue | null>(null);
  if (!editWrites.current) editWrites.current = createWriteQueue();
  const editBox = useRef<TextEditState | null>(null);
  const setTextEdit = useCallback(
    (
      next:
        | TextEditState
        | null
        | ((current: TextEditState | null) => TextEditState | null),
    ) => {
      const value = typeof next === 'function' ? next(editBox.current) : next;
      editBox.current = value;
      setTextEditState(value);
    },
    [],
  );
  /* Counts the boxes opened, so the editor knows a new one was put in front of him
     even when the caret happens to land at the same character as before. */
  const editSerial = useRef(0);
  /* A refused edit is shown at the window edge, never over the page. */
  const editError = textEdit?.error ?? null;
  const [menu, setMenu] = useState<{
    x: number;
    y: number;
    page: number;
    word: number | null;
  } | null>(null);
  /* The characters of the page under the selection, with their own fonts,
     sizes and colours: the style control reads them, and the caret borrows the
     run's face instead of guessing one. */
  const [pageChars, setPageChars] = useState<PageChar[] | null>(null);
  /* Study mode takes the chrome away and puts it back exactly as it was. */
  const [study, setStudy] = useState(false);
  const [compressOpen, setCompressOpen] = useState(false);
  const [compressPreset, setCompressPreset] = useState<CompressPreset>('balanced');
  const [compressBusy, setCompressBusy] = useState(false);
  const [compressOutcome, setCompressOutcome] = useState<CompressOutcome | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [elementsOpen, setElementsOpen] = useState(false);
  /* The whole document as one list: every note and every mark, with the filters
     it was last read with. */
  const [studyOpen, setStudyOpen] = useState(false);
  const [studyEntries, setStudyEntries] = useState<StudyEntry[]>([]);
  const [studyLoading, setStudyLoading] = useState<{ done: number; total: number } | null>(null);
  const [studyFilter, setStudyFilter] = useState<StudyFilter>(NO_FILTER);
  const [studyExportBusy, setStudyExportBusy] = useState(false);
  const [studyExportNote, setStudyExportNote] = useState<
    { text: string; path?: string; tone: 'ok' | 'error' } | null
  >(null);
  /* Bumped whenever the list is closed or the document changes, so a walk that
     is still reading pages stops filling a list nobody is looking at. */
  const studyWalk = useRef(0);
  const [elementGroups, setElementGroups] = useState<ElementGroup[]>([]);
  const [elementLoading, setElementLoading] = useState<{ done: number; total: number } | null>(null);
  /* A picture picked in the list, waiting for its page's pictures to load. A ref,
     not state: as state, clearing it re-ran the effect that reads it and reset
     the selection to the first picture. */
  const pendingPicturePick = useRef<{ page: number; ordinal: number } | null>(null);
  /* A page to land on as soon as the file being opened has loaded. */
  const pendingOpenPage = useRef<number | null>(null);
  const [compressBefore, setCompressBefore] = useState<number | null>(null);
  /* Arrow keys move the selected picture by points, for the last millimetre a
     drag cannot give. */
  const [pictureNudge, setPictureNudge] = useState(false);
  /* The other two kinds he places himself: his pictures and his text boxes. */
  const [selectedImageId, setSelectedImageId] = useState<number | null>(null);
  const [selectedBoxId, setSelectedBoxId] = useState<number | null>(null);
  /* A box the strip asked to retype. The page that holds it opens the editor
     and clears this, so the request is spent once. */
  const [boxToEdit, setBoxToEdit] = useState<number | null>(null);
  /* The box the caret is in. Its strip stands down while he types, so no
     control can be clicked out from under the editor. */
  const [editingBoxId, setEditingBoxId] = useState<number | null>(null);
  const [rangeOpen, setRangeOpen] = useState(false);
  const [rangeFirst, setRangeFirst] = useState(1);
  const [rangeLast, setRangeLast] = useState(1);
  const [rangeNotes, setRangeNotes] = useState<RangeNotesMode>('embedded');
  const [rangeNotesPath, setRangeNotesPath] = useState<string | null>(null);
  const [rangeBusy, setRangeBusy] = useState(false);
  const [rangeReport, setRangeReport] = useState<RangeExportReport | null>(null);
  const [rangeError, setRangeError] = useState<string | null>(null);
  const [rangeNotesFailed, setRangeNotesFailed] = useState<string | null>(null);
  const [versionsOpen, setVersionsOpen] = useState(false);
  const [versions, setVersions] = useState<FileVersion[] | null>(null);
  const [versionPending, setVersionPending] = useState<FileVersion | null>(null);
  const [versionBusy, setVersionBusy] = useState(false);
  const [versionLast, setVersionLast] = useState<RestoreReport | null>(null);
  const [ocrOpen, setOcrOpen] = useState(false);
  const [ocrStatus, setOcrStatus] = useState<OcrStatusReport | null>(null);
  /* null is both shipped language packs, which is what the engine defaults to. */
  const [ocrLanguages, setOcrLanguages] = useState<OcrLanguage[] | null>(null);
  const [ocrBusy, setOcrBusy] = useState(false);
  const [ocrProgress, setOcrProgress] = useState<OcrProgress | null>(null);
  const [ocrLast, setOcrLast] = useState<OcrDocumentReport | null>(null);
  const [ocrLastPage, setOcrLastPage] = useState<OcrPageReport | null>(null);
  const [toolsOpen, setToolsOpen] = useState(false);
  const [toolsBusy, setToolsBusy] = useState(false);
  const [toolsOutcome, setToolsOutcome] = useState<PageToolOutcome | null>(null);
  const [toolsSource, setToolsSource] = useState<string | null>(null);
  const [picturesOpen, setPicturesOpen] = useState(false);
  const [pictures, setPictures] = useState<PagePicture[]>([]);
  const [picturePick, setPicturePick] = useState<number | null>(null);
  const [pictureBusy, setPictureBusy] = useState(false);
  const modeBeforeStudy = useRef<Mode>('read');
  const [styleBusy, setStyleBusy] = useState(false);
  /* Word-pick mode: armed from the notes panel, cleared by the next word. */
  const [picking, setPicking] = useState(false);
  const [hoverNoteId, setHoverNoteId] = useState<number | null>(null);
  /* One page of characters is 270-320 KB of JSON, so it is pulled once per page
     and kept until that page is written to. */
  const charsCache = useRef<{ key: string; pages: Map<number, PageChar[]> }>({
    key: '',
    pages: new Map(),
  });
  const loadChars = useCallback(
    async (page: number): Promise<PageChar[]> => {
      const key = doc?.path ?? '';
      if (charsCache.current.key !== key) {
        charsCache.current = { key, pages: new Map() };
      }
      const hit = charsCache.current.pages.get(page);
      if (hit) return hit;
      const chars = sanitizeChars(await api.pageChars(page));
      charsCache.current.pages.set(page, chars);
      return chars;
    },
    [doc?.path],
  );
  const forgetChars = useCallback((page?: number) => {
    if (typeof page === 'number') charsCache.current.pages.delete(page);
    else charsCache.current.pages.clear();
  }, []);
  /* Which box a click opens: the line under the pointer, and nothing else.
     It opened the paragraph until now, and the paragraph joins lines while the gap
     between them is under 1.8 times the text height - which on a slide title is
     every line in the block. One click then selected the whole title as six bands,
     and because a batch is all-or-nothing, one refused band took typing, colour,
     delete and save with it. A line is one band and one range: the shape the edit
     path was serving all along. */
  const boxAt = useCallback(
    (words: Word[], page: number, word: number) => lineBox(words, page, word),
    [],
  );

  /* The faces the page's own text uses, for the box panel. Read once per page and
     kept by the chars cache, so opening the panel costs nothing on a page already
     open. */
  const [faces, setFaces] = useState<PageFace[]>([]);
  useEffect(() => {
    const page = textSel?.page;
    if (page === undefined) {
      setFaces([]);
      return;
    }
    let live = true;
    void (async () => {
      try {
        const chars = await loadChars(page);
        const seen = new Map<string, { sizes: Set<number>; chars: number }>();
        for (const character of chars) {
          if (!character.font) continue;
          const entry = seen.get(character.font) ?? { sizes: new Set<number>(), chars: 0 };
          if (character.font_size) entry.sizes.add(Math.round(character.font_size * 10) / 10);
          if (character.text.trim()) entry.chars += 1;
          seen.set(character.font, entry);
        }
        if (!live) return;
        setFaces(
          [...seen.entries()]
            .map(([name, entry]) => ({
              name,
              sizes: [...entry.sizes].sort((a, b) => a - b),
              chars: entry.chars,
            }))
            .sort((a, b) => b.chars - a.chars),
        );
      } catch {
        if (live) setFaces([]);
      }
    })();
    return () => {
      live = false;
    };
  }, [loadChars, textSel?.page]);

  const [pendingImage, setPendingImage] = useState<string | null>(null);
  const [selectedRectId, setSelectedRectId] = useState<number | null>(null);

  const scrollerRef = useRef<HTMLDivElement | null>(null);
  const modeRef = useRef<Mode>('annotate');
  const turnPageRef = useRef<(delta: number) => void>(() => undefined);

  /* ------------------------------------------------------------ preferences */

  useEffect(() => {
    savePrefs(prefs);
  }, [prefs]);

  /* The mode is a session choice, not a saved preference. */
  useEffect(() => {
    try {
      window.sessionStorage.setItem(MODE_KEY, mode);
    } catch {
      /* ignore */
    }
    if (mode !== 'annotate') setSelection(null);
  }, [mode]);

  useEffect(() => {
    const root = document.documentElement;
    root.dir = strings.dir;
    root.lang = lang;
    /* One call paints the whole preset: every token, the scheme, the id. */
    applyTheme(prefs.theme);
  }, [lang, strings.dir, prefs.theme]);

  const togglePanel = useCallback(() => {
    setPrefs((current) => ({
      ...current,
      notesPanelOpen: !current.notesPanelOpen,
    }));
  }, []);

  const setLang = useCallback((next: UiLang) => {
    setPrefs((current) => ({ ...current, lang: next }));
  }, []);

  const setTheme = useCallback((next: ThemeId) => {
    setPrefs((current) => ({ ...current, theme: next }));
  }, []);

  /* -------------------------------------------------------------- geometry */

  const pageSize = doc ? doc.pages[page] ?? null : null;
  const zoomPercent = Math.round(zoom * 100);

  const current = pageCache[page];
  const notes = current?.notes ?? [];
  const pageWords: PageWords | null = current
    ? {
        page_index: page,
        has_text_layer: current.hasTextLayer,
        width: pageSize?.width ?? 0,
        height: pageSize?.height ?? 0,
        words: current.words,
      }
    : null;

  /* ------------------------------------------------------------- page data */

  /* Everything on the stage belongs to one file. This key changes when the
     open document changes, and late answers from the previous file are
     dropped rather than painted over the new one. */
  const docKey = doc ? `${doc.path}:${doc.file_hash}` : '';
  const docKeyRef = useRef(docKey);
  docKeyRef.current = docKey;
  /* The page as it stands right now, for the reopen that keeps the reader
     where he was rather than where the file was last left. */
  const pageNow = useRef(page);
  pageNow.current = page;
  const zoomNow = useRef(zoom);
  zoomNow.current = zoom;
  const modeNow = useRef(mode);
  modeNow.current = mode;
  const docRef = useRef(doc);
  docRef.current = doc;
  const prefsRef = useRef(prefs);
  prefsRef.current = prefs;
  const lastOpenPath = useRef<string | null>(null);
  /* The spot a kept tab hands back, read by the effect that runs when the
     document changes instead of the one stored on disk. */
  const pendingSpot = useRef<ViewSpot | null>(null);

  const patchPage = useCallback(
    (index: number, patch: (data: PageData) => PageData) => {
      setPageCache((cache) => {
        const base = cache[index];
        if (!base) return cache;
        return { ...cache, [index]: patch(base) };
      });
    },
    [],
  );

  /* One page's whole state in one round trip: its rendered image, its words,
     and the marks anchored to it. Called for the pages around the viewport. */
  /* The width a page is rendered at, in its own pixels. The tile is cut on that grid,
     so both sides of the write have to agree on it to the pixel. */
  const renderWidthFor = useCallback(
    () =>
      Math.min(
        4000,
        Math.max(320, Math.round((pagePixelWidth || 800) * Math.min(2, window.devicePixelRatio || 1))),
      ),
    [pagePixelWidth],
  );

  const loadPage = useCallback(
    async (index: number, force = false) => {
      if (!doc) return;
      if (index < 0 || index >= doc.page_count) return;
      const forFile = docKeyRef.current;
      if (loadingPages.current.has(index)) return;
      loadingPages.current.add(index);
      if (!force) {
        setPageCache((cache) =>
          cache[index] ? cache : { ...cache, [index]: emptyPage() },
        );
      }
      try {
        const renderWidth = renderWidthFor();
        const [url, words, pageNotes, pageStrokes, pageBoxes, pageRects, pageImages] =
          await Promise.all([
            api.pageUrl(index, renderWidth),
            api.pageWords(index),
            api.notesForPage(index),
            api.strokesForPage(index),
            api.boxesForPage(index),
            api.rectsForPage(index),
            api.imagesForPage(index),
          ]);
        const urls: Record<number, string> = {};
        await Promise.all(
          pageImages.map(async (image) => {
            try {
              const bytes = await api.imageData(image.id);
              if (bytes.length < 12) return;
              const png = bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e;
              const jpeg = bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff;
              const type = png ? 'image/png' : jpeg ? 'image/jpeg' : '';
              if (!type) return;
              const blob = new Blob([new Uint8Array(bytes)], { type });
              urls[image.id] = URL.createObjectURL(blob);
            } catch {
              /* A mark we cannot read still keeps its box. */
            }
          }),
        );
        if (docKeyRef.current !== forFile) {
          for (const objectUrl of Object.values(urls)) URL.revokeObjectURL(objectUrl);
          return;
        }
        setPageCache((cache) => ({
          ...cache,
          [index]: {
            status: 'ready',
            url,
            words: words.words,
            hasTextLayer: words.has_text_layer,
            notes: pageNotes,
            strokes: pageStrokes,
            boxes: pageBoxes,
            rects: pageRects,
            images: pageImages,
            imageUrls: urls,
            /* A fresh page carries no tile: it is the page as it is now. */
            tile: null,
          },
        }));
      } catch (reason) {
        setError(String(reason));
      } finally {
        loadingPages.current.delete(index);
      }
    },
    [doc, renderWidthFor],
  );

  /* The page's own pixels, redrawn only where the write landed.
     The page is still rendered whole behind it; only the box that changed is encoded
     and sent back, and it is painted over the page it came from, so everything outside
     the box is the picture that was already there. When the tile cannot be trusted - no
     box, no page, a refused request - the page is loaded again in full, which is what
     every edit did before this. */
  const refreshPageTile = useCallback(
    async (page: number, box: BBox | null) => {
      const size = doc?.pages?.[page];
      const entry = pageCacheRef.current[page];
      /* A page that already carries a patched tile is re-rendered whole rather than
         patched again: the cached picture is the page as it was before any patch, so a
         second patch leaves the first patch's region showing the page as it was then.
         That is how a second save on one line put the old text back on screen while the
         file itself was right. */
      if (!box || !size || !entry || entry.status !== 'ready' || entry.tile) {
        await loadPage(page, true);
        return;
      }
      const width = renderWidthFor();
      const heightPx = Math.max(1, Math.round((width * size.height) / size.width));
      const scale = width / size.width;
      /* Page points are y up and the bitmap is y down, so the top edge is the box's
         y1. Two points of margin take in the kerning the engine may shift beside the
         run, which is not part of the box but is part of the change. */
      const pad = 2;
      const x = Math.max(0, Math.floor((box.x0 - pad) * scale));
      const y = Math.max(0, Math.floor((size.height - box.y1 - pad) * scale));
      const right = Math.min(width, Math.ceil((box.x1 + pad) * scale));
      const bottom = Math.min(heightPx, Math.ceil((size.height - box.y0 + pad) * scale));
      const tileWidth = right - x;
      const tileHeight = bottom - y;
      if (tileWidth <= 0 || tileHeight <= 0) {
        await loadPage(page, true);
        return;
      }
      try {
        const url = await api.pageTileUrl(page, width, x, y, tileWidth, tileHeight);
        if (!url) throw new Error('no tile');
        /* The picture and the words are the same page, so they are read together. The
           words are what a click resolves against: left at the pre-edit ones, the next
           click lands on the word that used to be there, and the text he just wrote
           cannot be edited. */
        const words = await api.pageWords(page).catch(() => null);
        setPageCache((cache) => {
          const current = cache[page];
          if (!current) return cache;
          return {
            ...cache,
            [page]: {
              ...current,
              ...(words ? { words: words.words, hasTextLayer: words.has_text_layer } : {}),
              tile: {
                url,
                left: (x / width) * 100,
                top: (y / heightPx) * 100,
                width: (tileWidth / width) * 100,
                height: (tileHeight / heightPx) * 100,
              },
            },
          };
        });
      } catch {
        await loadPage(page, true);
      }
    },
    [doc, loadPage, renderWidthFor],
  );

  const [pageRange, setPageRange] = useState({ from: 0, to: 1 });

  const handleRange = useCallback((from: number, to: number) => {
    setPageRange((currentRange) =>
      currentRange.from === from && currentRange.to === to
        ? currentRange
        : { from, to },
    );
  }, []);

  useEffect(() => {
    if (!doc) return;
    for (let index = pageRange.from; index <= pageRange.to; index += 1) {
      void loadPage(index);
    }
  }, [doc, pageRange, loadPage]);

  /* Release the pages that are far from the viewport, bytes and all. */
  useEffect(() => {
    if (!doc) return;
    setPageCache((cache) => {
      let changed = false;
      const kept: Record<number, PageData> = {};
      for (const [key, value] of Object.entries(cache)) {
        const index = Number(key);
        if (index >= pageRange.from - 2 && index <= pageRange.to + 2) {
          kept[index] = value;
        } else {
          changed = true;
          for (const url of Object.values(value.imageUrls)) URL.revokeObjectURL(url);
        }
      }
      return changed ? kept : cache;
    });
  }, [doc, pageRange]);

  /* A different rendered width (zoom, panel, window) means the pages in view
     have to be rendered again at the new size. The old pictures stay on screen
     while that happens, and the width is allowed to settle first, so a zoom
     gesture does not re-render the same page five times. */
  const appliedWidth = useRef(0);
  useEffect(() => {
    if (pagePixelWidth < 1) return;
    if (Math.abs(pagePixelWidth - appliedWidth.current) < 2) return;
    const timer = window.setTimeout(() => {
      appliedWidth.current = pagePixelWidth;
      loadingPages.current.clear();
      for (let index = pageRange.from; index <= pageRange.to; index += 1) {
        void loadPage(index, true);
      }
    }, 220);
    return () => window.clearTimeout(timer);
  }, [pagePixelWidth, pageRange, loadPage]);

  const reload = useCallback(async () => {
    if (!doc) return;
    try {
      const [forPage, everything] = await Promise.all([
        api.notesForPage(page),
        api.allNotes(),
      ]);
      setAllNotes(everything);
      patchPage(page, (data) => ({ ...data, notes: forPage }));
    } catch (reason) {
      setError(String(reason));
    }
  }, [doc, page, patchPage]);

  /* ------------------------------------------------------------- history */

  const historyFor = useCallback((path: string): DocumentHistory => {
    const kept = histories.current.get(path);
    if (kept) return kept;
    const made = new DocumentHistory(api);
    histories.current.set(path, made);
    return made;
  }, []);

  /* Records a step the engine has already accepted. Called after the write,
     never before: a refused write is reported and nothing is remembered. */
  const recordStep = useCallback(
    (entry: HistoryEntry | null) => {
      if (!doc || !entry) return;
      historyFor(doc.path).record(entry);
    },
    [doc, historyFor],
  );

  /* Re-reads the pages a step touched, and the notes the panel lists. */
  const reloadAfterStep = useCallback(
    async (pages: number[]): Promise<Note[]> => {
      const last = (doc?.page_count ?? 0) - 1;
      for (const index of pages) {
        if (index >= 0 && index <= last) await loadPage(index, true);
      }
      try {
        const notes = await api.allNotes();
        setAllNotes(notes);
        return notes;
      } catch (reason) {
        setError(String(reason));
        return [];
      }
    },
    [doc, loadPage, setError],
  );

  /* The last nudge, so undo can put it back. A nudge is exact and reversible: the
     block moved by (dx, dy), so the same ranges moved by (-dx, -dy) are where it was.
     It is the most recent write on the page, so it is what undo takes first. */
  const lastNudge = useRef<{
    page: number;
    ranges: { start: number; end: number }[];
    dx: number;
    dy: number;
    marks: Markish[];
  } | null>(null);

  /* Ctrl+Z, Ctrl+Shift+Z and Ctrl+Y all come through here. */
  const stepHistory = useCallback(
    async (direction: 'undo' | 'redo') => {
      if (!doc) return;
      /* A nudge is handled where the keys are, and it has to go first. */
      if (direction === 'undo' && lastNudge.current) return;
      const history = historyFor(doc.path);
      try {
        const step = direction === 'undo' ? await history.undo() : await history.redo();
        if (!step) {
          setFlash({
            text:
              direction === 'undo' ? strings.toastNothingToUndo : strings.toastNothingToRedo,
            tone: 'ok',
          });
          return;
        }
        /* A mark the step took away cannot stay picked, and a text box the step
           put back is not being retyped. */
        setSelection(null);
        setSelectedRectId(null);
        setSelectedImageId(null);
        setSelectedBoxId(null);
        setBoxToEdit(null);
        /* A picture that came back has a new row id: the file it was placed from
           follows it, so a later undo or redo still knows where it came from. */
        if (step.revived?.kind === 'image' && step.revived.source) {
          imageSources.current.set(imageKey(doc.path, step.revived.id), step.revived.source);
        }
        const notes = await reloadAfterStep(step.pages);
        /* An editor left open on a note the step removed closes itself. */
        setEditor((current) =>
          current && current.noteId != null && !notes.some((note) => note.id === current.noteId)
            ? null
            : current,
        );
        setSelectedNoteId((current) =>
          current != null && !notes.some((note) => note.id === current) ? null : current,
        );
        setFlash({
          text: direction === 'undo' ? strings.toastUndone : strings.toastRedone,
          tone: 'ok',
        });
      } catch (reason) {
        setError(String(reason));
      }
    },
    [doc, historyFor, reloadAfterStep, setError, strings],
  );

  const undoStep = useCallback(() => stepHistory('undo'), [stepHistory]);
  const redoStep = useCallback(() => stepHistory('redo'), [stepHistory]);

  /* Opening a document, or switching to another one, starts from scratch:
     the page cache, the thumbnails and the in-flight queue all belong to the
     file that was open, so nothing from it may survive the switch. */
  useEffect(() => {
    for (const page of Object.values(pageCacheRef.current)) {
      if (page.url) URL.revokeObjectURL(page.url);
      for (const objectUrl of Object.values(page.imageUrls)) {
        URL.revokeObjectURL(objectUrl);
      }
    }
    pageCacheRef.current = {};
    setPageCache({});
    for (const url of Object.values(thumbsRef.current)) URL.revokeObjectURL(url);
    thumbsRef.current = {};
    setThumbs({});
    thumbQueue.current.clear();
    loadingPages.current.clear();
    appliedWidth.current = 0;
    setSelection(null);
    setSelectedRectId(null);
    setStudyOpen(false);
    setStudyLoading(null);
    setStudyEntries([]);
    studyWalk.current += 1;
    setPage(0);
    setPageRange({ from: 0, to: 1 });
    setAllNotes([]);
    if (!doc) {
      lastOpenPath.current = null;
      return;
    }
    /* A file he has read before comes back where he left it. The exception is
       the same file reopening under a new hash, which is what a restore does:
       there the reader stays on the page he was on, not on a remembered one. */
    const sameFile = lastOpenPath.current === doc.path;
    lastOpenPath.current = doc.path;
    /* A tab kept loaded hands back the spot it was left at, which is fresher
       than the stored one and needs no second read of the file. */
    const handed = pendingSpot.current;
    pendingSpot.current = null;
    const saved = handed ?? (sameFile ? null : readSpot(doc.path));
    /* A hit from the library search names the page it wants; it wins over both
       the remembered spot and the page the reader was on. */
    const wanted = pendingOpenPage.current;
    pendingOpenPage.current = null;
    const startPage = Math.min(
      doc.page_count - 1,
      Math.max(
        0,
        wanted ?? (sameFile ? pageNow.current : saved ? saved.page : 0),
      ),
    );
    if (saved) {
      setZoom(Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, saved.zoom)));
      setMode(saved.mode);
    } else if (!sameFile) {
      /* No memory of this file: it opens at 100%, not at whatever the last
         file happened to be zoomed to. */
      setZoom(1);
    }
    setPage(startPage);
    setPageRange({ from: startPage, to: startPage + 1 });
    if (startPage > 0) setScrollTo({ index: startPage, nonce: Date.now() });
    void loadPage(startPage);
    void api
      .allNotes()
      .then(setAllNotes)
      .catch((reason: unknown) => setError(String(reason)));
  }, [docKey]);

  /* Where he is in the open file, written back once it stops moving: a scroll
     through ten pages should not write ten times. */
  const spotPath = doc?.path ?? null;
  /* The values as they stand, for the write that happens when a file closes
     before the debounce below has fired - closing inside the same second as a
     scroll must not lose the page he was on. */
  const lastSpot = useRef({ page, zoom, mode });
  lastSpot.current = { page, zoom, mode };
  useEffect(() => {
    if (!spotPath) return;
    const timer = window.setTimeout(() => {
      writeSpot(spotPath, lastSpot.current);
    }, 400);
    return () => window.clearTimeout(timer);
  }, [spotPath, page, zoom, mode]);
  useEffect(() => {
    if (!spotPath) return;
    /* Leaving this file: write where he was, whatever the timer was doing.
       Two files opened in a row therefore both keep their own page. */
    return () => writeSpot(spotPath, lastSpot.current);
  }, [spotPath]);

  /* Which pages have text, which need it, which this feature wrote. Cheap
     enough to ask every time a document opens. */
  useEffect(() => {
    if (!doc) {
      setOcrStatus(null);
      setOcrLast(null);
      setOcrLastPage(null);
      return;
    }
    let cancelled = false;
    void api
      .ocrStatus()
      .then((next) => {
        if (!cancelled) setOcrStatus(next);
      })
      .catch(() => {
        /* No OCR in this build: the surface stays shut rather than guessing. */
        if (!cancelled) setOcrStatus(null);
      });
    return () => {
      cancelled = true;
    };
  }, [doc]);

  /* ---------------------------------------------------------------- actions */

  /* The budget ran out: keep the reader working rather than let the machine
     strain. The choice is written to the prefs, so it still holds after a
     relaunch, and the notice says what happened, once in the session. */
  const fallBackToLight = useCallback(() => {
    setPrefs((current) =>
      current.tabLoad === 'light' ? current : { ...current, tabLoad: 'light' },
    );
    tabSpots.current.clear();
    void api.dropParked(null).catch(() => undefined);
    try {
      if (window.sessionStorage.getItem(TAB_FELL_BACK_KEY)) return;
      window.sessionStorage.setItem(TAB_FELL_BACK_KEY, '1');
    } catch {
      /* Storage unavailable: the notice still shows, once per window. */
    }
    setTabFellBack(true);
  }, []);

  /* Choosing the mode applies at once: the light way lets go of every session
     being kept warm, the instant way starts keeping them from the next switch. */
  const chooseTabLoad = useCallback((next: TabLoadMode) => {
    setPrefs((current) => ({ ...current, tabLoad: next }));
    if (next === 'light') {
      tabSpots.current.clear();
      void api.dropParked(null).catch(() => undefined);
    }
  }, []);

  /* One switch, in whichever way the setting says: from a session kept warm,
     or by opening the file again. */
  const openPath = useCallback(
    async (path: string) => {
      setError(null);
      if (docRef.current?.path === path) {
        /* The file on screen already: a click on its own tab is not a switch. */
        setView('document');
        return;
      }
      await editWrites.current?.idle();
      setTextEdit(null);
      const keep = prefsRef.current.tabLoad === 'instant';
      const leaving = docRef.current;
      if (leaving) {
        tabSpots.current.set(leaving.path, {
          page: pageNow.current,
          zoom: zoomNow.current,
          mode: modeNow.current,
        });
      }
      setBusy(true);
      setTabBusy(path);
      try {
        let opened: OpenResult;
        if (keep) {
          const swap = await api.activatePdf(path, true, tabBudget);
          pendingSpot.current = tabSpots.current.get(path) ?? null;
          opened = {
            path: swap.path,
            render_path: swap.render_path ?? swap.path,
            file_hash: swap.file_hash,
            page_count: swap.page_count,
            pages: swap.pages,
            hash_warning: swap.hash_warning,
          };
          /* The tab we left did not fit: from here on, tabs load light. */
          if (swap.refused) fallBackToLight();
        } else {
          pendingSpot.current = null;
          opened = await api.openDocument(path);
        }
        setDoc(opened);
        setView('document');
        setTabs((current) =>
          current.includes(path) ? current : [...current, path],
        );
        /* The page and the zoom come from the file's own spot, in the effect
           that runs when the document changes. */
        setSelectedWord(null);
        setSelectedNoteId(null);
        setEditor(null);
        setMissingPaths((current) => current.filter((entry) => entry !== path));
      } catch (reason) {
        const text = String(reason);
        /* A deck needs the one-time converter before it can be shown. That is not a
           failure to report as one: the offer opens on the file he picked, and the
           rest of the app stays exactly as it is. */
        if (text.startsWith('ppt-needs-engine') || text.startsWith('ppt-conversion-failed|')) {
          if (text.startsWith('ppt-conversion-failed|')) {
            setPptError(text.slice('ppt-conversion-failed|'.length));
          } else {
            setPptError(null);
          }
          setPptProgress(null);
          const status = await api.pptStatus().catch(() => null);
          setPptAsk({ path, status });
          setView('document');
          return;
        }
        setError(text);
        setMissingPaths((current) =>
          current.includes(path) ? current : [...current, path],
        );
      } finally {
        setBusy(false);
        setTabBusy(null);
      }
    },
    [fallBackToLight, setTextEdit, tabBudget],
  );

  const openFile = useCallback(async () => {
    setError(null);
    try {
      const path = await pickPdf();
      if (!path) return;
      await openPath(path);
    } catch (reason) {
      setError(String(reason));
    }
  }, [openPath]);

  /* ------------------------------------------------- the PowerPoint converter */

  /* The deck that asked for the converter, readable from the download's own
     callback, which is created once and must not close over stale state. */
  const pptAskRef = useRef(pptAsk);
  useEffect(() => {
    pptAskRef.current = pptAsk;
  }, [pptAsk]);
  const openPathRef = useRef(openPath);
  useEffect(() => {
    openPathRef.current = openPath;
  }, [openPath]);

  const startPptInstall = useCallback(() => {
    setPptError(null);
    setPptProgress({ phase: 'downloading', received: 0, total: 0, error: null });
    void api.pptInstall().catch((reason: unknown) => {
      setPptProgress(null);
      setPptError(String(reason));
    });
  }, []);

  const cancelPptInstall = useCallback(() => {
    void api.pptCancel().catch(() => undefined);
  }, []);

  const closePptAsk = useCallback(() => {
    setPptAsk(null);
    setPptProgress(null);
    setPptError(null);
  }, []);

  /* One subscription for the download's life: the sheet shows it, and the deck that
     asked opens by itself once the converter is in place. */
  useEffect(() => {
    let stop: (() => void) | null = null;
    let cancelled = false;
    void onPptInstall((event) => {
      setPptProgress(event);
      if (event.phase === 'failed') {
        setPptError(event.error ?? strings.pptxFailed);
        return;
      }
      if (event.phase !== 'done') return;
      setPptProgress(null);
      const asked = pptAskRef.current;
      setPptAsk(null);
      if (asked) void openPathRef.current(asked.path);
    })
      .then((unlisten) => {
        if (cancelled) unlisten();
        else stop = unlisten;
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
      stop?.();
    };
  }, [strings.pptxFailed]);

  const forget = useCallback(async (path: string) => {
    try {
      await api.removeRecent(path);
      setRecentEntries((current) => current.filter((entry) => entry.path !== path));
    } catch (reason) {
      setError(String(reason));
    }
  }, []);

  const goToPage = useCallback(
    (target: number) => {
      if (!doc) return;
      const clamped = Math.min(doc.page_count - 1, Math.max(0, target));
      setPage(clamped);
      setSelectedWord(null);
      setSelectedNoteId(null);
      setEditor(null);
      setScrollTo({ index: clamped, nonce: Date.now() });
    },
    [doc],
  );

  /* The scroller decides which page he is on; App follows it. */
  const handleCurrentPage = useCallback((index: number) => {
    setPage((currentPage) => {
      if (currentPage === index) return currentPage;
      setSelectedWord(null);
      setSelectedNoteId(null);
      setEditor(null);
      return index;
    });
  }, []);

  const zoomBy = useCallback((delta: number) => {
    setZoom((current) =>
      Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, Math.round((current + delta) * 100) / 100)),
    );
  }, []);

  const resetZoom = useCallback(() => setZoom(1), []);

  const closeSearch = useCallback(() => {
    setSearchOpen(false);
    setSearchQuery('');
    setSearchHits([]);
    setSearchHit(null);
  }, []);

  /* Search the whole handout, debounced, capped at 50 hits. */
  useEffect(() => {
    if (!searchOpen || !doc) return;
    const needle = searchQuery.trim();
    if (needle.length < 2) {
      setSearchHits([]);
      setSearching(false);
      return;
    }
    let cancelled = false;
    setSearching(true);
    const timer = window.setTimeout(() => {
      api
        .searchReport(needle, 50, false)
        .then((report) => {
          if (!cancelled) {
            setSearchReport(report);
            setSearchHits(report.hits);
            setActiveHit(0);
          }
        })
        .catch((reason: unknown) => {
          if (!cancelled) setError(String(reason));
        })
        .finally(() => {
          if (!cancelled) setSearching(false);
        });
    }, 220);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [doc, searchOpen, searchQuery]);

  /* The handouts folder, once, so a library search knows where to look, and the watch
     that makes a handout added to it appear without him doing anything. */
  useEffect(() => {
    void api
      .libraryFolderGet()
      .then((folder) => {
        setLibraryFolder(folder);
        return api.libraryWatch(folder);
      })
      .catch(() => setLibraryFolder(null));
  }, []);

  /* Search every handout: the library root when one is set, otherwise the
     folder the open file came from. A late answer whose token is stale is
     dropped rather than replacing a newer one. */
  useEffect(() => {
    if (!searchOpen || searchScope !== 'library') return;
    const needle = searchQuery.trim();
    if (needle.length < 2) {
      setLibraryReport(null);
      setLibraryBusy(false);
      return;
    }
    const folder =
      libraryFolder ?? (doc ? doc.path.slice(0, Math.max(0, doc.path.lastIndexOf('/'))) : '');
    if (!folder) return;
    const token = libraryRequest.current + 1;
    libraryRequest.current = token;
    let cancelled = false;
    setLibraryBusy(true);
    const timer = window.setTimeout(() => {
      api
        .searchLibrary(folder, needle, true, 0, false, 50, String(token))
        .then((report) => {
          if (!cancelled && report.request_id === String(libraryRequest.current)) {
            setLibraryReport(report);
          }
        })
        .catch((reason: unknown) => {
          if (!cancelled) setError(String(reason));
        })
        .finally(() => {
          if (!cancelled) setLibraryBusy(false);
        });
    }, 260);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [doc, libraryFolder, searchOpen, searchQuery, searchScope]);

  /* A library hit opens its own file at the hit's page and highlights it. */
  const pickLibraryHit = useCallback(
    async (file: LibraryReport['matches'][number], hit: SearchHit) => {
      if (doc?.path !== file.path) {
        /* The page is applied by the effect that runs when the file opens, so it
           is not overwritten by the remembered spot. */
        pendingOpenPage.current = hit.page_index;
        await openPath(file.path);
      } else {
        goToPage(hit.page_index);
      }
      setSearchHit(hit);
    },
    [doc?.path, goToPage, openPath],
  );

  const pickHit = useCallback(
    (hit: SearchHit, index: number) => {
      setSearchHit(hit);
      setActiveHit(index);
      goToPage(hit.page_index);
    },
    [goToPage],
  );

  const turnPage = useCallback(
    (delta: number) => {
      if (!doc) return;
      goToPage(page + delta);
    },
    [doc, goToPage, page],
  );

  useEffect(() => {
    modeRef.current = mode;
    turnPageRef.current = turnPage;
  }, [mode, turnPage]);

  /* ---------------------------------------------------------- page objects */
  /* A click in Edit mode that lands on no word asks the page's own objects what
     is under it. The engine's list is the source of truth for what can be
     edited; the pick itself is made here with the same rule it uses. */
  const pickObject = useCallback(
    async (page: number, x: number, y: number) => {
      if (!doc || objectBusy) return;
      try {
        const objects = await api.pageObjects(page);
        const hit = objectAt(objects, x, y);
        setObjectSel(hit ? { page, index: hit.index, bbox: hit.bbox, anchor: { x, y } } : null);
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      }
    },
    [doc, objectBusy],
  );

  /* After a write the index may have shifted, so the object he is working on is
     found again by the point it should now cover, not by the number it had. */
  const applyObjects = useCallback(
    (page: number, objects: PageObject[], anchor: { x: number; y: number }) => {
      const hit = objectAt(objects, anchor.x, anchor.y);
      setObjectSel(hit ? { page, index: hit.index, bbox: hit.bbox, anchor } : null);
    },
    [],
  );

  const moveObject = useCallback(
    async (dx: number, dy: number) => {
      if (!objectSel || objectBusy) return;
      const { page, index, anchor } = objectSel;
      const to = { x: anchor.x + dx, y: anchor.y + dy };
      setObjectBusy(true);
      try {
        const objects = await api.movePageObject(
          page,
          index,
          anchor,
          dx,
          dy,
          prefs.pictureMove === 'framed',
        );
        await loadPage(page, true);
        applyObjects(page, objects, to);
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      } finally {
        setObjectBusy(false);
      }
    },
    [applyObjects, loadPage, objectBusy, objectSel, prefs.pictureMove],
  );

  const deleteObject = useCallback(async () => {
    if (!objectSel || objectBusy) return;
    const { page, index, anchor } = objectSel;
    setObjectBusy(true);
    try {
      await api.deletePageObject(page, index, anchor);
      setObjectSel(null);
      await loadPage(page, true);
      setFlash({ text: strings.objectDeleted, tone: 'ok' });
    } catch (reason) {
      setFlash({ text: String(reason), tone: 'error' });
    } finally {
      setObjectBusy(false);
    }
  }, [loadPage, objectBusy, objectSel, strings.objectDeleted]);

  deleteObjectRef.current = () => void deleteObject();

  const duplicateObject = useCallback(async () => {
    if (!objectSel || objectBusy) return;
    const { page, index, anchor } = objectSel;
    /* The copy lands a little below and right of the original, so it is visibly
       a second thing he can drag away rather than a no-op he cannot see. */
    const dx = 12;
    const dy = -12;
    const to = { x: anchor.x + dx, y: anchor.y + dy };
    setObjectBusy(true);
    try {
      const objects = await api.duplicatePageObject(page, index, anchor, dx, dy);
      await loadPage(page, true);
      applyObjects(page, objects, to);
      setFlash({ text: strings.objectCopied, tone: 'ok' });
    } catch (reason) {
      setFlash({ text: String(reason), tone: 'error' });
    } finally {
      setObjectBusy(false);
    }
  }, [applyObjects, loadPage, objectBusy, objectSel, strings.objectCopied]);

  const nudgeObject = useCallback(
    async (dx: number, dy: number) => {
      if (!objectSel || objectBusy) return;
      const { page, index, anchor } = objectSel;
      const to = { x: anchor.x + dx, y: anchor.y + dy };
      setObjectBusy(true);
      try {
        const objects = await api.movePageObject(
          page,
          index,
          anchor,
          dx,
          dy,
          prefs.pictureMove === 'framed',
        );
        await loadPage(page, true);
        applyObjects(page, objects, to);
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      } finally {
        setObjectBusy(false);
      }
    },
    [applyObjects, loadPage, objectBusy, objectSel, prefs.pictureMove],
  );

  const handleWordClick = useCallback((index: number, word: Word | null) => {
    if (!word) return;
    setPicking(false);
    if (mode === 'edit') {
      /* In Edit mode a click anchors the line: the editor opens on it, and
         Delete acts on it without him having to drag a selection first. */
      const words = pageCache[index]?.words ?? [];
      const at = words.findIndex((entry) => entry === word);
      if (at >= 0) {
        setPage(index);
        setTextSel(boxAt(words, index, at));
      }
      return;
    }
    setPage(index);
    setSelectedWord(word);
    setSelectedNoteId(null);
    /* Switching the anchor never throws away what he already typed. */
    setEditor((current) =>
      current
        ? {
            mode: 'create',
            noteId: null,
            anchorText: word.text,
            kind: current.kind,
            body: current.body,
            tag: current.tag,
            error: null,
          }
        : {
            mode: 'create',
            noteId: null,
            anchorText: word.text,
            kind: 'note',
            body: '',
            tag: '',
            error: null,
          },
    );
  }, []);

  const startEdit = useCallback((note: Note) => {
    setSelectedWord(null);
    setSelectedNoteId(note.id);
    setEditor({
      mode: 'edit',
      noteId: note.id,
      anchorText: note.anchor.word_text,
      kind: note.kind,
      body: note.body,
      tag: note.tag ?? '',
      error: null,
    });
  }, []);

  const handleMarkerClick = useCallback(
    (note: Note) => {
      startEdit(note);
      /* A marker click has to show its note, even when the panel was hidden. */
      setPrefs((current) =>
        current.notesPanelOpen ? current : { ...current, notesPanelOpen: true },
      );
    },
    [startEdit],
  );

  const cancelEditor = useCallback(() => {
    setEditor(null);
    setSelectedWord(null);
  }, []);

  const saveEditor = useCallback(async () => {
    if (!editor) return;
    const body = editor.body.trim();
    if (body.length === 0) {
      setEditor((current) =>
        current ? { ...current, error: strings.emptyBodyError } : current,
      );
      return;
    }
    const tag = editor.tag.trim().length > 0 ? editor.tag.trim() : null;

    setBusy(true);
    setError(null);
    try {
      if (editor.mode === 'create') {
        if (!selectedWord) return;
        const created = await api.insertNote(
          {
            page_index: page,
            word_index: selectedWord.word_index,
            line_index: selectedWord.line_index,
            bbox: selectedWord.bbox,
            word_text: selectedWord.text,
            context_before: '',
            context_after: '',
            kind: editor.kind,
            tag,
            body,
          },
          nowSeconds(),
        );
        recordStep(noteAdded(created));
        setFlash({ text: strings.toastSaved, tone: 'ok' });
      } else {
        if (editor.noteId == null) return;
        /* The note as it stands before the edit is what undo puts back. */
        const before = allNotes.find((note) => note.id === editor.noteId) ?? null;
        const after = await api.updateNote(editor.noteId, body, tag, nowSeconds());
        if (before) recordStep(noteEdited(before, after));
        setFlash({ text: strings.toastUpdated, tone: 'ok' });
      }
      setEditor(null);
      setSelectedWord(null);
      await reload();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }, [allNotes, editor, page, recordStep, reload, selectedWord, strings]);

  const removeNote = useCallback(
    async (note: Note) => {
      try {
        const gone = await api.deleteNote(note.id);
        if (gone) recordStep(noteRemoved(note));
        if (selectedNoteId === note.id) setSelectedNoteId(null);
        setEditor((current) =>
          current && current.noteId === note.id ? null : current,
        );
        setFlash({ text: strings.toastRemoved, tone: 'ok' });
        await reload();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [recordStep, reload, selectedNoteId, strings],
  );

  const confirmExport = useCallback(async () => {
    if (!doc) return;
    try {
      const suggested = doc.path.replace(/\.pdf$/i, '') + '-annotated.pdf';
      const output = await pickExportPath(suggested);
      if (!output) return;
      setBusy(true);
      if (planCount(plan) > 0) {
        /* The plan is sent as the final page order, so the PDF that comes back
           is the document the strip has been describing all along. */
        const planned = await exportWithPlan(
          output,
          planExportPayload(doc.page_count, plan),
        );
        setExportOpen(false);
        setPlanExportFailed(false);
        const skipped =
          planned.skipped_notes +
          planned.skipped_strokes +
          planned.skipped_boxes +
          planned.skipped_rects +
          planned.skipped_images;
        const parts = [strings.exportedPlan(planned.pages_written)];
        if (skipped > 0) parts.push(strings.exportSkipped(skipped));
        if (planned.image_failures > 0) {
          parts.push(
            strings.exportImageFailures(
              planned.image_failures,
              planned.image_failure_pages.join('، '),
            ),
          );
        }
        setFlash({
          text: parts.join(' · '),
          tone: skipped > 0 || planned.image_failures > 0 ? 'error' : 'ok',
        });
        return;
      }
      const result = await api.exportPdf(output);
      setExportOpen(false);
      setFlash({
        text: strings.toastExported(
          result.annotations_written,
          result.pages_touched,
        ),
        tone: 'ok',
      });
    } catch (reason) {
      if (planCount(plan) > 0) {
        setExportOpen(false);
        setPlanExportFailed(true);
        setError(
          reason instanceof PlanPagesUnknown
            ? strings.planNeedsPageCount(reason.paths.join(', '))
            : String(reason),
        );
        return;
      }
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }, [doc, plan, strings]);

  /* Swap the image behind the selected picture. The engine keeps the page, the
     rectangle and the place in the stack; only the image changes. */
  const replacePicture = useCallback(async () => {
    if (!doc || pictureBusy || picturePick === null) return;
    const picture = pictures[picturePick];
    if (!picture) return;
    try {
      const path = await pickImage();
      if (!path) return;
      setPictureBusy(true);
      await api.replacePagePicture(
        page,
        picture.object_number,
        picture.object_generation,
        picture.draw,
        path,
      );
      setPictures(await api.pagePictures(page));
      setFlash({ text: strings.picturesReplaced, tone: 'ok' });
    } catch (reason) {
      setError(String(reason));
    } finally {
      setPictureBusy(false);
    }
  }, [doc, page, pictureBusy, picturePick, pictures, strings]);

  /* ------------------------------------------------------- everything placed */
  const openElements = useCallback(async () => {
    if (!doc) return;
    setElementsOpen(true);
    setElementGroups([]);
    const total = doc.page_count;
    setElementLoading({ done: 0, total });
    const groups: ElementGroup[] = [];
    try {
      /* The engine has no document-wide listing for these, so the pages are
         walked one at a time and the list fills as they come. */
      for (let index = 0; index < total; index += 1) {
        const [pics, images, boxes, rects] = await Promise.all([
          api.pagePictures(index).catch(() => []),
          api.imagesForPage(index).catch(() => []),
          api.boxesForPage(index).catch(() => []),
          api.rectsForPage(index).catch(() => []),
        ]);
        const size = doc.pages[index];
        /* Where a thing sits on its page, in words: two pictures can be the same
           size, and a made-up name would be worse than no name. */
        const spot = (box: { x0: number; y0: number; x1: number; y1: number }) => {
          if (!size || size.width <= 0 || size.height <= 0) return '';
          const across = (box.x0 + box.x1) / 2 / size.width;
          const up = (box.y0 + box.y1) / 2 / size.height;
          const vertical = up > 2 / 3 ? strings.spotTop : up < 1 / 3 ? strings.spotBottom : strings.spotMiddle;
          const acrossWord =
            across < 1 / 3 ? strings.spotLeft : across > 2 / 3 ? strings.spotRight : strings.spotCentre;
          return `${vertical} ${acrossWord}`;
        };
        const rows: ElementRow[] = [
          ...pics.map((picture, at) => ({
            kind: 'picture' as const,
            id: `picture-${index}-${picture.draw}-${at}`,
            page: index,
            ordinal: at,
            label: strings.elementPicture(at + 1),
            meta: [
              `${picture.width_px} × ${picture.height_px} px`,
              spot(picture.bbox),
              picture.in_form ? strings.picturesInForm : '',
            ]
              .filter(Boolean)
              .join(' · '),
          })),
          ...images.map((image, at) => ({
            kind: 'image' as const,
            id: `image-${index}-${image.id}`,
            page: index,
            ordinal: at,
            ref: image.id,
            label: strings.elementImage(at + 1),
            meta: [spot(image.bbox), strings.elementPlaced].filter(Boolean).join(' · '),
          })),
          ...boxes.map((box, at) => ({
            kind: 'box' as const,
            id: `box-${index}-${box.id}`,
            page: index,
            ordinal: at,
            ref: box.id,
            label: box.text.trim() ? box.text.trim().slice(0, 60) : strings.elementTextBox(at + 1),
            meta: '',
          })),
          ...rects.map((rect, at) => ({
            kind: 'cover' as const,
            id: `cover-${index}-${rect.id}`,
            page: index,
            ordinal: at,
            ref: rect.id,
            label: strings.elementCover(at + 1),
            meta: '',
          })),
        ];
        if (rows.length > 0) groups.push({ page: index, rows });
        setElementGroups([...groups]);
        setElementLoading({ done: index + 1, total });
      }
    } catch (reason) {
      setError(String(reason));
    } finally {
      setElementLoading(null);
    }
  }, [doc, strings]);

  const jumpToElement = useCallback(
    (row: ElementRow) => {
      setElementsOpen(false);
      goToPage(row.page);
      /* A picture can be selected straight away: the panel knows its own list.
         The others are found on their page; selecting them needs the editor's
         selection, which this list does not own yet. */
      if (row.kind === 'picture') {
        setPicturesOpen(true);
        pendingPicturePick.current = { page: row.page, ordinal: row.ordinal };
      } else if (row.kind === 'image' && row.ref !== undefined) {
        setSelectedImageId(row.ref);
        setSelectedBoxId(null);
        setSelectedRectId(null);
      } else if (row.kind === 'box' && row.ref !== undefined) {
        /* A box is drawn and retyped in the annotate layer, so picking one here
           also puts it under the editor's own selection and outlines it. */
        setMode('annotate');
        setSelection({ type: 'box', id: row.ref });
        setSelectedBoxId(row.ref);
        setSelectedImageId(null);
        setSelectedRectId(null);
      } else if (row.kind === 'cover' && row.ref !== undefined) {
        /* A cover is selected by its id in edit mode, where its handles live. */
        setMode('edit');
        setSelectedRectId(row.ref);
      }
    },
    [goToPage],
  );

  /* ------------------------------------------------- the whole document */
  const openStudy = useCallback(async () => {
    if (!doc) return;
    const run = studyWalk.current + 1;
    studyWalk.current = run;
    setStudyOpen(true);
    setStudyExportNote(null);
    setStudyFilter((current) => current);
    let notes: Note[] = allNotes;
    if (notes.length === 0) {
      try {
        notes = await api.allNotes();
      } catch (reason) {
        setError(String(reason));
        return;
      }
    }
    if (studyWalk.current !== run) return;
    /* The notes come in one call; the marks have no document-wide listing, so
       the pages are walked and the list fills as they arrive. */
    setStudyEntries(entriesFromNotes(notes));
    setStudyLoading({ done: 0, total: doc.page_count });
    const pages: PageMarks[] = [];
    try {
      for (let index = 0; index < doc.page_count; index += 1) {
        const [strokes, boxes, rects, images] = await Promise.all([
          api.strokesForPage(index).catch(() => []),
          api.boxesForPage(index).catch(() => []),
          api.rectsForPage(index).catch(() => []),
          api.imagesForPage(index).catch(() => []),
        ]);
        if (studyWalk.current !== run) return;
        if (strokes.length + boxes.length + rects.length + images.length > 0) {
          pages.push({ page: index, strokes, boxes, rects, images });
          setStudyEntries([...entriesFromNotes(notes), ...entriesFromMarks(pages)]);
        }
        setStudyLoading({ done: index + 1, total: doc.page_count });
      }
    } catch (reason) {
      setError(String(reason));
    } finally {
      if (studyWalk.current === run) setStudyLoading(null);
    }
  }, [allNotes, doc, setError]);

  const closeStudy = useCallback(() => {
    studyWalk.current += 1;
    setStudyOpen(false);
    setStudyLoading(null);
  }, []);

  /* A row takes him to its page with the thing itself picked out, so the list is
     a way back into the handout rather than a copy of it. */
  const jumpToStudy = useCallback(
    (entry: StudyEntry) => {
      closeStudy();
      goToPage(entry.page);
      if (entry.kind === 'note' || entry.kind === 'highlight' || entry.kind === 'question') {
        const note = allNotes.find((row) => row.id === entry.ref);
        if (note) {
          startEdit(note);
          setPrefs((current) =>
            current.notesPanelOpen ? current : { ...current, notesPanelOpen: true },
          );
        }
        return;
      }
      if (entry.kind === 'ink') {
        setMode('annotate');
        setSelection({ type: 'stroke', id: entry.ref });
        return;
      }
      if (entry.kind === 'box') {
        setMode('annotate');
        setSelection({ type: 'box', id: entry.ref });
        setSelectedBoxId(entry.ref);
        setSelectedImageId(null);
        setSelectedRectId(null);
        return;
      }
      if (entry.kind === 'cover') {
        setMode('edit');
        setSelectedRectId(entry.ref);
        return;
      }
      setSelectedImageId(entry.ref);
      setSelectedBoxId(null);
      setSelectedRectId(null);
    },
    [allNotes, closeStudy, goToPage, startEdit],
  );

  /* The engine already writes a document's notes as text beside an exported PDF;
     this is that same text on its own, so the list can be read or printed. */
  const exportStudy = useCallback(async () => {
    if (!doc || studyExportBusy) return;
    setStudyExportNote(null);
    try {
      const suggested = doc.path.replace(/\.pdf$/i, '') + '-notes.txt';
      const path = await pickTextPath(suggested);
      if (!path) return;
      setStudyExportBusy(true);
      const report = await api.exportNotesText(path, 0, doc.page_count - 1);
      setStudyExportNote({ text: strings.studyExportDone(report.notes), path: report.path, tone: 'ok' });
    } catch (reason) {
      setStudyExportNote({ text: String(reason), tone: 'error' });
    } finally {
      setStudyExportBusy(false);
    }
  }, [doc, strings, studyExportBusy]);

  /* The size on disk before anything runs, so a before_bytes that disagrees
     later tells us the file changed under the sheet. */
  useEffect(() => {
    if (!compressOpen || !doc) {
      setCompressBefore(null);
      return;
    }
    let alive = true;
    void api
      .fileFacts(doc.path)
      .then((facts) => {
        if (alive) setCompressBefore(facts.size_bytes);
      })
      .catch(() => {
        if (alive) setCompressBefore(null);
      });
    return () => {
      alive = false;
    };
  }, [compressOpen, doc]);

  /* A smaller copy, through the same save picker the export uses. */
  const runCompress = useCallback(async () => {
    if (!doc || compressBusy) return;
    try {
      const suggested = doc.path.replace(/\.pdf$/i, '') + '-smaller.pdf';
      const output = await pickExportPath(suggested);
      if (!output) return;
      setCompressBusy(true);
      setCompressOutcome(null);
      const preset = COMPRESS_PRESETS[compressPreset];
      const readout = await api.compressWithReadout(doc.path, output, preset.dpi, preset.quality);
      setCompressOutcome({ kind: 'done', readout, output });
      /* The engine's sentence, as it wrote it. */
      setFlash({ text: readout.summary, tone: 'ok' });
    } catch (reason) {
      /* The engine only refuses when there is nothing to gain; say so plainly. */
      setCompressOutcome({ kind: 'refused', message: String(reason) });
    } finally {
      setCompressBusy(false);
    }
  }, [compressBusy, compressPreset, doc, strings]);

  useEffect(() => {
    if (!picturesOpen || !doc) {
      setPictures([]);
      setPicturePick(null);
      return;
    }
    let alive = true;
    void (async () => {
      try {
        const found = await api.pagePictures(page);
        if (alive) {
          setPictures(found);
          /* A jump from the list picks the picture it named, not the first. It
             waits for its own page: the panel opens a beat before the page
             changes, and taking it early picked the wrong page's picture. */
          /* Held until its own page arrives, and not cleared on use: the page
             can settle a beat later than the list loads, and clearing early
             left the first picture selected instead of the one he picked. */
          const wanted =
            pendingPicturePick.current && pendingPicturePick.current.page === page
              ? pendingPicturePick.current.ordinal
              : null;
          setPicturePick(
            wanted !== null && found.length > 0
              ? Math.min(wanted, found.length - 1)
              : found.length > 0
                ? 0
                : null,
          );
        }
      } catch {
        if (alive) setPictures([]);
      }
    })();
    return () => {
      alive = false;
    };
  }, [picturesOpen, page, doc]);

  const selectedImage =
    selectedImageId !== null
      ? (pageCache[page]?.images ?? []).find((image) => image.id === selectedImageId) ?? null
      : null;
  const selectedBox =
    selectedBoxId !== null
      ? (pageCache[page]?.boxes ?? []).find((box) => box.id === selectedBoxId) ?? null
      : null;

  /* The selected cover, so it gets the same strip its pictures have. */
  const selectedCover =
    selectedRectId !== null
      ? (pageCache[page]?.rects ?? []).find((rect) => rect.id === selectedRectId) ?? null
      : null;

  const currentPicture =
    picturePick !== null && pictures[picturePick] ? pictures[picturePick] : null;

  /* One strip for every kind. Whichever thing is selected decides what it
     offers; the strip itself decides where it goes and on which page. */
  const elementStrip: ElementStripSpec | null = (() => {
    const nudge = { label: strings.picturesNudge, on: pictureNudge, onToggle: () => setPictureNudge((current) => !current) };
    /* A page object he picked: drag its box to move it, and the two things he
       would reach for next are one tap away. */
    if (objectSel && objectSel.page === page) {
      return {
        page,
        bbox: objectSel.bbox,
        nudge: {
          label: strings.picturesNudge,
          on: objectNudge,
          onToggle: () => setObjectNudge((current) => !current),
        },
        actions: [
          {
            id: 'duplicate',
            label: strings.objectDuplicate,
            icon: 'image',
            onClick: () => void duplicateObject(),
          },
          { id: 'delete', label: strings.delete, icon: 'trash', tone: 'danger', onClick: () => void deleteObject() },
        ],
      };
    }
    if (picturesOpen && currentPicture) {
      return {
        page,
        bbox: currentPicture.bbox,
        nudge,
        actions: [
          { id: 'replace', label: strings.picturesReplace, icon: 'image', onClick: () => void replacePicture() },
          { id: 'delete', label: strings.delete, icon: 'trash', tone: 'danger', onClick: () => void deletePicture() },
        ],
      };
    }
    if (selectedImage) {
      return {
        page,
        bbox: selectedImage.bbox,
        nudge,
        actions: [
          {
            id: 'delete',
            label: strings.delete,
            icon: 'trash',
            tone: 'danger',
            onClick: () => {
              void (async () => {
                try {
                  const source = doc
                    ? imageSources.current.get(imageKey(doc.path, selectedImage.id))
                    : undefined;
                  await api.deleteImage(selectedImage.id);
                  recordStep(imageRemoved(selectedImage, source ?? ''));
                  if (doc) imageSources.current.delete(imageKey(doc.path, selectedImage.id));
                  const images = await api.imagesForPage(page);
                  patchPage(page, (data) => ({ ...data, images }));
                  setSelectedImageId(null);
                } catch (reason) {
                  setError(String(reason));
                }
              })();
            },
          },
        ],
      };
    }
    if (selectedBox && editingBoxId !== selectedBox.id) {
      return {
        page,
        bbox: selectedBox.bbox,
        nudge,
        actions: [
          {
            id: 'edit',
            label: strings.editText,
            icon: 'pencil',
            onClick: () => {
              /* Retyping lives in the annotate layer, where the box is drawn. */
              if (mode !== 'annotate') setMode('annotate');
              setBoxToEdit(selectedBox.id);
            },
          },
          {
            id: 'delete',
            label: strings.delete,
            icon: 'trash',
            tone: 'danger',
            onClick: () => {
              void (async () => {
                try {
                  await api.deleteBox(selectedBox.id);
                  recordStep(boxRemoved(selectedBox));
                  const boxes = await api.boxesForPage(page);
                  patchPage(page, (data) => ({ ...data, boxes }));
                  setSelectedBoxId(null);
                } catch (reason) {
                  setError(String(reason));
                }
              })();
            },
          },
        ],
      };
    }
    if (selectedCover) {
      return {
        page,
        bbox: selectedCover.bbox,
        actions: [
          { id: 'delete', label: strings.delete, icon: 'trash', tone: 'danger', onClick: () => void deleteSelectedRect() },
        ],
      };
    }
    return null;
  })();


  /* One nudge, for every kind that can move: the picture's own move command,
     move_image for his pictures, move_box for his text boxes. */
  const nudgeMark = useCallback(
    async (kind: 'image' | 'box', id: number, box: { x0: number; y0: number; x1: number; y1: number }, dx: number, dy: number) => {
      const to = { x0: box.x0 + dx, y0: box.y0 + dy, x1: box.x1 + dx, y1: box.y1 + dy };
      try {
        if (kind === 'image') {
          const before = (pageCache[page]?.images ?? []).find((row) => row.id === id);
          const after = await api.moveImage(id, page, to, nowSeconds());
          if (before) recordStep(imageMoved(before, after));
        } else {
          const before = (pageCache[page]?.boxes ?? []).find((row) => row.id === id);
          const after = await api.moveBox(id, page, to, nowSeconds());
          if (before) recordStep(boxChanged(before, after));
        }
        const [images, boxes] = await Promise.all([api.imagesForPage(page), api.boxesForPage(page)]);
        patchPage(page, (data) => ({ ...data, images, boxes }));
      } catch (reason) {
        /* A move off the page is refused with the page's size in the message. */
        setError(String(reason));
      }
    },
    [page, pageCache, patchPage, recordStep],
  );

  const nudgePicture = useCallback(
    async (dx: number, dy: number) => {
      if (!doc || !currentPicture || pictureBusy) return;
      const box = currentPicture.bbox;
      /* PDF y runs upwards from the bottom of the page, so a nudge up is +y. */
      const to = { x0: box.x0 + dx, y0: box.y0 + dy, x1: box.x1 + dx, y1: box.y1 + dy };
      try {
        setPictureBusy(true);
        await api.movePagePicture(
          page,
          currentPicture.object_number,
          currentPicture.object_generation,
          currentPicture.draw,
          page,
          to,
        );
        setPictures(await api.pagePictures(page));
      } catch (reason) {
        setError(String(reason));
      } finally {
        setPictureBusy(false);
      }
    },
    [currentPicture, doc, page, pictureBusy],
  );

    picturePick !== null && pictures[picturePick] ? pictures[picturePick] : null;

  const deletePicture = useCallback(async () => {
    if (!doc || !currentPicture || pictureBusy) return;
    setPictureBusy(true);
    try {
      const report = await api.deletePagePicture(
        page,
        currentPicture.object_number,
        currentPicture.object_generation,
        currentPicture.draw,
      );
      setFlash({
        text: report.method === 'cover' ? strings.pictureCovered : strings.pictureDeleted,
        tone: 'ok',
      });
      await loadPage(page, true);
      const found = await api.pagePictures(page);
      setPictures(found);
      setPicturePick(found.length > 0 ? 0 : null);
    } catch (reason) {
      setFlash({ text: String(reason), tone: 'error' });
    } finally {
      setPictureBusy(false);
    }
  }, [currentPicture, doc, loadPage, page, pictureBusy, strings]);

  const movePicture = useCallback(
    async (dx: number, dy: number) => {
      if (!doc || !currentPicture || pictureBusy) return;
      const box = currentPicture.bbox;
      const to = { x0: box.x0 + dx, y0: box.y0 + dy, x1: box.x1 + dx, y1: box.y1 + dy };
      setPictureBusy(true);
      try {
        const report = await api.movePagePicture(
          page,
          currentPicture.object_number,
          currentPicture.object_generation,
          currentPicture.draw,
          page,
          to,
        );
        setFlash({
          text: report.method === 'cover' ? strings.pictureCovered : strings.pictureMoved,
          tone: 'ok',
        });
        await loadPage(page, true);
        const found = await api.pagePictures(page);
        setPictures(found);
      } catch (reason) {
        /* Inline pictures refuse a move today; that refusal is the answer. */
        setFlash({ text: String(reason), tone: 'error' });
      } finally {
        setPictureBusy(false);
      }
    },
    [currentPicture, doc, loadPage, page, pictureBusy, strings],
  );

  /* Page tools: every one writes a new file and leaves the open document alone. */
  /* -------------------------------------------------------------- versions */
  const openVersions = useCallback(async () => {
    setVersionsOpen(true);
    setVersionPending(null);
    setVersionLast(null);
    if (!doc) return;
    try {
      /* The engine's Version carries time, size, digest and the notes pair, and
         nothing else. Page and note counts arrive with the .meta beside each copy;
         the rows already have a place for them. */
      setVersions(await api.fileVersions(doc.path));
    } catch (reason) {
      setError(String(reason));
    }
  }, [doc]);

  const restoreVersion = useCallback(
    async (version: FileVersion) => {
      if (!doc || versionBusy) return;
      setVersionBusy(true);
      try {
        const report = await api.restoreFileVersion(doc.path, version.id);
        setVersionLast(report);
        setVersionPending(null);
        setFlash({ text: strings.versionsDone, tone: 'ok' });
        /* The Rust side closed and reopened the session around the restore, so the
           window re-reads the file to show what is on the disk now. */
        const wasPage = page;
        const reopened = await api.openPdf(doc.path);
        /* The restore put back the notes that belonged to that version, so the
           steps recorded against the file it replaced no longer describe rows
           that are there. The history starts again from the restored file. */
        historyFor(doc.path).clear();
        setDoc(reopened);
        /* The session was closed and reopened under the window: stay on the page he
           was reading, or on the last one the restored file has. */
        setPage(Math.max(0, Math.min(wasPage, reopened.page_count - 1)));
        setPageCache({});
        setTextSel(null);
        setSelectedWord(null);
        setVersions(await api.fileVersions(doc.path));
      } catch (reason) {
        const message = String(reason);
        /* Two different truths: a copy that could not be kept leaves the file
           alone, a check that failed after the write does not. The engine's own
           sentence decides which, and its own words follow ours. */
        if (message.includes('could not keep a copy of')) {
          setError(strings.versionsNoRoom, message, strings.versionsEngineLead);
        } else if (message.includes('was left as it was')) {
          setError(null, message, strings.versionsEngineLead);
        } else {
          /* The engine's own sentence, verbatim: it names the file and the
             version it kept for undo. Nothing is prefixed to it and nothing is
             parsed out of it - the undo button offers the newest copy instead. */
          setError(null, message, '');
        }
      } finally {
        setVersionBusy(false);
      }
    },
    [doc, historyFor, versionBusy, page, strings],
  );

  /* ------------------------------------------------------------------- OCR */
  const refreshOcr = useCallback(async () => {
    try {
      setOcrStatus(await api.ocrStatus());
    } catch (reason) {
      setError(String(reason));
    }
  }, []);

  const ocrReadiness: OcrReadiness | null = ocrStatus?.readiness ?? null;
  /* Arabic missing greys Arabic only: the engine can still read the English
     pages, so the whole feature stays on. */
  const ocrHasEng = ocrReadiness?.languages.find((entry) => entry.code === 'eng')?.present ?? false;
  const ocrHasAra = ocrReadiness?.languages.find((entry) => entry.code === 'ara')?.present ?? false;

  const ocrRecognisedPages = useMemo(
    () =>
      new Set(
        (ocrStatus?.pages ?? [])
          .filter((entry) => entry.state === 'Recognised')
          .map((entry) => entry.page_index),
      ),
    [ocrStatus],
  );

  /* If the chosen language file is not installed, move the choice to one that
     is, rather than leaving a disabled option looking selected. */
  useEffect(() => {
    if (!ocrReadiness?.available) return;
    const blocked =
      ocrLanguages === null
        ? !(ocrHasEng && ocrHasAra)
        : ocrLanguages.some((code) => (code === 'eng' ? !ocrHasEng : !ocrHasAra));
    if (!blocked) return;
    setOcrLanguages(ocrHasEng ? ['eng'] : ocrHasAra ? ['ara'] : null);
  }, [ocrReadiness, ocrLanguages, ocrHasEng, ocrHasAra]);

  const effectiveOcrLanguages: OcrLanguage[] | null = useMemo(() => {
    const wanted = ocrLanguages ?? ['eng', 'ara'];
    const usable = wanted.filter((code) => (code === 'eng' ? ocrHasEng : ocrHasAra));
    if (usable.length === 0) return null;
    return usable.length === 2 ? null : usable;
  }, [ocrLanguages, ocrHasEng, ocrHasAra]);

  const runOcrPage = useCallback(async () => {
    if (!doc || ocrBusy) return;
    setOcrBusy(true);
    setOcrLast(null);
    setOcrLastPage(null);
    try {
      const report = await api.ocrPage(page, effectiveOcrLanguages);
      setOcrLastPage(report);
      if (report.outcome === 'Failed') {
        setFlash({ text: strings.ocrPageFailed, tone: 'error' });
      } else if (report.outcome === 'Recognised') {
        setFlash({ text: strings.ocrPageDone(report.words), tone: 'ok' });
      }
    } catch (reason) {
      setError(null, String(reason), strings.ocrEngineLead);
    } finally {
      setOcrBusy(false);
      await refreshOcr();
    }
  }, [doc, ocrBusy, page, effectiveOcrLanguages, refreshOcr, strings]);

  const runOcrDocument = useCallback(async () => {
    if (!doc || ocrBusy) return;
    /* The run visits every page, including the ones it skips, so the count is
       the document's pages, not the pages that need work. */
    const total = doc.page_count;
    setOcrBusy(true);
    setOcrLast(null);
    setOcrLastPage(null);
    setOcrProgress({ page: 1, done: 0, total: Math.max(1, total), recognised: 0, failed: 0 });
    /* The command holds the document for the whole run, so the per-page event
       is the only thing that moves while it works. */
    let drop = () => {};
    try {
      drop = await onOcrPage((report) => {
        setOcrProgress((current) => {
          const base = current ?? { page: 1, done: 0, total: Math.max(1, total), recognised: 0, failed: 0 };
          return {
            page: report.page_index + 1,
            done: base.done + 1,
            total: base.total,
            recognised: base.recognised + (report.outcome === 'Recognised' ? 1 : 0),
            failed: base.failed + (report.outcome === 'Failed' ? 1 : 0),
          };
        });
      });
      const report = await api.ocrDocument(effectiveOcrLanguages, null);
      setOcrLast(report);
      setFlash({
        text: strings.ocrSummary(report.recognised, report.skipped, report.failed),
        tone: report.failed > 0 ? 'error' : 'ok',
      });
    } catch (reason) {
      setError(null, String(reason), strings.ocrEngineLead);
    } finally {
      drop();
      setOcrBusy(false);
      setOcrProgress(null);
      await refreshOcr();
    }
  }, [doc, ocrBusy, effectiveOcrLanguages, refreshOcr, strings]);

  const runPageTool = useCallback(
    async (
      tool: PageToolId,
      input: { pages: number[]; order: number[]; degrees: number; at: number; source: string | null },
    ) => {
      if (!doc || toolsBusy) return;
      const base = doc.path.replace(/\.pdf$/i, '');
      const suffix: Record<PageToolId, string> = {
        rotate: '-rotated',
        delete: '-pages-removed',
        reorder: '-reordered',
        extract: '-extracted',
        split: '-part1',
        insert: '-with-inserted',
      };
      try {
        setToolsBusy(true);
        setToolsOutcome(null);
        if (tool === 'split') {
          const first = await pickExportPath(`${base}${suffix.split}.pdf`);
          if (!first) return;
          const second = `${first.replace(/\.pdf$/i, '')}-part2.pdf`;
          const report = await api.splitPdf(doc.path, first, second, input.at);
          setToolsOutcome({ kind: 'done', tool, report, outputs: [first, second] });
          setFlash({ text: strings.toolDone(report.pages_written ?? 0, first), tone: 'ok' });
          return;
        }
        const output = await pickExportPath(`${base}${suffix[tool]}.pdf`);
        if (!output) return;
        const report =
          tool === 'rotate'
            ? await api.rotatePages(doc.path, output, input.pages, input.degrees)
            : tool === 'delete'
              ? await api.deletePages(doc.path, output, input.pages)
              : tool === 'reorder'
                ? await api.reorderPages(doc.path, output, input.order)
                : tool === 'extract'
                  ? await api.extractPages(doc.path, output, input.pages)
                  : await api.insertPages(
                      doc.path,
                      input.source ?? '',
                      input.pages,
                      input.at,
                      output,
                    );
        /* A turn changes how the page's words are read, so say it where he will
           see it, in his language, naming the pages. */
        /* Ours first, then the engine's own lines: replacing them would hide
           anything else the engine learns to warn about on that page. */
        const ours =
          tool === 'rotate' && input.pages.length > 0
            ? [
                strings.rotateWordsWarning(
                  input.pages.map((index) => index + 1).join('، '),
                ),
              ]
            : [];
        const warnings = [...ours, ...(report.warnings ?? [])];
        setToolsOutcome({
          kind: 'done',
          tool,
          report: { ...report, warnings },
          outputs: [output],
        });
        setFlash({ text: strings.toolDone(report.pages_written ?? 0, output), tone: 'ok' });
      } catch (reason) {
        setToolsOutcome({ kind: 'refused', message: String(reason) });
      } finally {
        setToolsBusy(false);
      }
    },
    [doc, strings, toolsBusy],
  );

  const selectNote = useCallback((note: Note) => {
    setSelectedNoteId(note.id);
  }, []);

  const setEditorKind = useCallback((kind: NoteKind) => {
    setEditor((current) => (current ? { ...current, kind, error: null } : current));
  }, []);

  const setEditorBody = useCallback((body: string) => {
    setEditor((current) => (current ? { ...current, body, error: null } : current));
  }, []);

  const setEditorTag = useCallback((tag: string) => {
    setEditor((current) => (current ? { ...current, tag } : current));
  }, []);

  /* ------------------------------------------------------- ink and boxes */

  const activePen = prefs.pens[penKind];
  const inkColour = { rgb: hexToRgb(activePen.colour) };
  const inkWidth = activePen.size;

  /* --------------------------------------------------------------- library */

  /* One call for the whole tree: folders in drawing order, files newest first.
     The sidebar never walks it folder by folder. */
  const loadLibrary = useCallback(async () => {
    try {
      const tree = await api.libraryTree(200);
      setLibraryFiles(tree.files);
      setFolders(tree.folders);
    } catch {
      /* The library commands work without a document; if they are missing the
         shell simply shows what it already had. */
    }
  }, []);

  useEffect(() => {
    void loadLibrary();
  }, [loadLibrary]);

  /* The handouts folder changed under us: a file landed, was replaced or was deleted.
     Rust already debounced the burst and named the files, so the list is re-read once
     and only those cards ask for a new cover. Nothing is polled and nothing else moves. */
  useEffect(() => {
    let stop: (() => void) | null = null;
    let live = true;
    void api
      .onLibraryChanged((paths) => {
        void loadLibrary();
        const at = Date.now();
        setLibraryTouch((current) => {
          const next = { ...current };
          for (const path of paths) next[path] = at;
          return next;
        });
      })
      .then((unlisten) => {
        if (live) stop = unlisten;
        else unlisten();
      })
      .catch(() => {
        /* No watcher in this build: the list still loads, it just does not follow. */
      });
    return () => {
      live = false;
      stop?.();
    };
  }, [loadLibrary]);

  const refreshLibrary = useCallback(async () => {
    setLibraryFolderBusy(true);
    try {
      const state = await api.libraryRefresh();
      setLibraryFolder(state.folder);
      setLibraryState({
        status: state.status,
        imported: state.imported,
        known: state.known,
        skipped: state.skipped,
        message: state.message,
      });
      void loadLibrary();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setLibraryFolderBusy(false);
    }
  }, [loadLibrary]);

  const chooseLibraryFolder = useCallback(async () => {
    try {
      const picked = await pickFolder();
      if (!picked) return;
      await api.libraryFolderSet(picked);
      setLibraryFolder(picked);
      await refreshLibrary();
    } catch (reason) {
      setError(String(reason));
    }
  }, [refreshLibrary]);

  const clearLibraryFolder = useCallback(async () => {
    try {
      await api.libraryFolderSet('');
      setLibraryFolder(null);
      setLibraryState(null);
    } catch (reason) {
      setError(String(reason));
    }
  }, []);

  /* Every folder call refreshes the tree rather than patching it here: counts
     and places are the engine's to compute, and a second source of truth in
     the sidebar is how a list starts lying. */
  const loadRemoved = useCallback(async () => {
    try {
      setRemovedFiles(await api.libraryRemoved(100));
    } catch {
      /* An engine without the list simply shows nothing here. */
    }
  }, []);

  useEffect(() => {
    void loadRemoved();
  }, [loadRemoved]);

  /* Putting one back is the same flag, cleared. The engine keeps the folder it
     came from, so it returns to that folder, or unfiled if the folder is gone. */
  const restoreFile = useCallback(
    async (path: string) => {
      try {
        await api.fileSetRemoved(path, false);
        await Promise.all([loadRemoved(), loadLibrary()]);
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadRemoved, loadLibrary],
  );

  /* What the last pull from the handouts folder said, in plain words. */
  const libraryNote = (() => {
    if (!libraryFolder || !libraryState) return null;
    if (
      libraryState.status === 'missing' ||
      libraryState.status === 'not_a_folder' ||
      libraryState.status === 'unreadable'
    ) {
      return strings.refreshFailed;
    }
    return libraryState.imported === 0
      ? strings.refreshNothingNew(libraryState.known)
      : strings.refreshCame(libraryState.imported, libraryState.known);
  })();

  const createFolder = useCallback(
    async (parentId: number | null, name: string) => {
      try {
        await api.folderAdd(parentId, name, nowSeconds());
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  const renameFolder = useCallback(
    async (id: number, name: string) => {
      try {
        await api.folderRenameId(id, name);
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  const deleteFolder = useCallback(
    async (id: number) => {
      try {
        await api.folderDeleteId(id);
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  /* The second choice in the confirm: the folder and every file under it leave
     the library listing. Nothing on disk is touched, so this removes library
     rows with the same command the app already uses to forget a file. If one
     row will not go, it stops and says how far it got rather than ploughing
     through the rest. */
  const deleteFolderWithFiles = useCallback(
    async (id: number) => {
      const paths: { path: string; name: string }[] = [];
      const collect = (parent: number) => {
        for (const file of libraryFiles) {
          if ((file.folder_id ?? null) === parent) {
            paths.push({ path: file.path, name: file.display_name });
          }
        }
        for (const child of folders) if (child.parent_id === parent) collect(child.id);
      };
      collect(id);
      let removed = 0;
      try {
        for (const file of paths) {
          /* Hides the library row. The handout itself is untouched: the engine
             writes one flag, and Settings can clear it again. */
          await api.fileSetRemoved(file.path, true);
          removed += 1;
        }
        await api.folderDeleteId(id);
        await Promise.all([loadLibrary(), loadRemoved()]);
      } catch (reason) {
        /* What went, what stayed, and the engine's own reason beside it. The
           file that stopped it is named, not its path. */
        setError(
          strings.folderDeleteStopped(removed, paths.length, paths[removed]?.name ?? ''),
          String(reason),
          ' ',
        );
        await Promise.all([loadLibrary(), loadRemoved()]);
      }
    },
    [folders, libraryFiles, loadLibrary, loadRemoved, strings],
  );

  const setFileFolder = useCallback(
    async (path: string, folderId: number | null) => {
      try {
        await api.fileSetFolderId(path, folderId);
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  const moveFolder = useCallback(
    async (id: number, parentId: number | null) => {
      try {
        await api.folderMove(id, parentId, null);
        await loadLibrary();
      } catch (reason) {
        /* Into itself, or into something inside it, is refused by the engine
           with its own sentence. Nothing moved, so the tree is unchanged. */
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  /* Its place among its siblings. The order lives in the app's own list, so
     nothing on disk changes and the rows keep their paths. */
  const positionFolder = useCallback(
    async (id: number, position: number) => {
      try {
        await api.folderSetPosition(id, position);
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  const styleFolder = useCallback(
    async (id: number, colour: string | null, shape: string | null) => {
      try {
        await api.folderSetStyle(id, colour, shape);
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  const favouriteFolder = useCallback(
    async (id: number, favourite: boolean) => {
      try {
        await api.folderSetFavourite(id, favourite);
        await loadLibrary();
      } catch (reason) {
        setError(String(reason));
      }
    },
    [loadLibrary],
  );

  const backToLibrary = useCallback(async () => {
    setView('library');
    setSelectedWord(null);
    setSelectedNoteId(null);
    setEditor(null);
    /* Which document this is closing. Closing takes a round trip, and a file
       opened while it is in flight must not be wiped when it returns. */
    const closing = doc?.path ?? null;
    if (closing) {
      /* A closed file starts over: its steps name rows of a session that is gone. */
      histories.current.delete(closing);
      for (const key of [...imageSources.current.keys()]) {
        if (key.startsWith(`${closing}#`)) imageSources.current.delete(key);
      }
    }
    try {
      await editWrites.current?.idle();
      setTextEdit(null);
      await api.closePdf();
    } catch {
      /* No session to close is fine. */
    }
    setDoc((current) => (current && current.path !== closing ? current : null));
    void loadLibrary();
  }, [doc?.path, loadLibrary, setTextEdit]);

  /* ------------------------------------------------- the folder in the cloud */

  const readCloud = useCallback(async () => {
    try {
      setCloud(await api.driveState());
    } catch {
      /* A build without the Drive commands simply has no cloud side. */
    }
  }, []);

  useEffect(() => {
    void readCloud();
  }, [readCloud]);

  const refreshCloud = useCallback(async () => {
    setCloudBusy('refresh');
    setCloudError(null);
    try {
      const report = await api.driveList();
      setCloud(report.state);
      setCloudNotice(report.status === 'ok' ? null : report.message);
      if (report.status !== 'ok') setCloudError(report.message);
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, []);

  const connectDrive = useCallback(async () => {
    const link = driveLink.trim();
    if (!link) return;
    setCloudBusy('connect');
    setCloudError(null);
    setCloudNotice(null);
    try {
      setCloud(await api.driveConnect(link));
      const report = await api.driveList();
      setCloud(report.state);
      if (report.status !== 'ok') setCloudError(report.message);
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, [driveLink]);

  const disconnectDrive = useCallback(async () => {
    setCloudBusy('connect');
    setCloudError(null);
    setCloudNotice(null);
    try {
      setCloud(await api.driveDisconnect());
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, []);

  const setDriveAuto = useCallback(async (on: boolean) => {
    setCloudBusy('auto');
    setCloudError(null);
    try {
      setCloud(await api.driveAutoSet(on));
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, []);

  const saveDriveKey = useCallback(async () => {
    const key = driveKey.trim();
    if (!key) return;
    setCloudBusy('key');
    setCloudError(null);
    try {
      setCloud(await api.driveKeySet(key));
      setDriveKey('');
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, [driveKey]);

  const clearDriveKey = useCallback(async () => {
    setCloudBusy('key');
    setCloudError(null);
    try {
      setCloud(await api.driveKeyClear());
      setDriveKey('');
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, []);

  const downloadCloudFile = useCallback(async (fileId: string) => {
    setCloudBusy(fileId);
    setCloudError(null);
    setCloudNotice(null);
    try {
      await api.driveDownload(fileId);
      setCloud(await api.driveState());
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, []);

  const downloadAllCloud = useCallback(async () => {
    setCloudBusy('all');
    setCloudError(null);
    setCloudNotice(null);
    try {
      const report = await api.driveDownloadAll();
      setCloud(report.state);
      setCloudNotice(
        report.downloaded > 0
          ? strings.driveBulkDone(report.downloaded, cloudSize(report.bytes))
          : strings.driveBulkNothing,
      );
      if (report.message) setCloudError(report.message);
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, [strings]);

  const forgetCloudFile = useCallback(async (fileId: string) => {
    setCloudBusy(fileId);
    setCloudError(null);
    try {
      setCloud(await api.driveForget(fileId));
    } catch (reason) {
      setCloudError(String(reason));
    } finally {
      setCloudBusy(null);
    }
  }, []);

  /* ---------------------------------------------------------- pen presets */

  const setPen = useCallback(
    (kind: PenKind, patch: Partial<{ colour: string; size: number; opacity: number }>) => {
      setPrefs((current) => ({
        ...current,
        pens: { ...current.pens, [kind]: { ...current.pens[kind], ...patch, kind } },
      }));
    },
    [],
  );

  /* Changing colour, size or opacity with a stroke selected restyles that
     stroke on the page instead of only moving the tool. */
  const restyleSelected = useCallback(
    (colour: string, size: number, opacity: number) => {
      if (selection?.type !== 'stroke') return;
      const id = selection.id;
      void api
        .restyleStroke(id, hexToRgb(colour), size, opacity, nowSeconds())
        .then((stroke) => {
          patchPage(stroke.page_index, (data) => ({
            ...data,
            strokes: data.strokes.map((item) =>
              item.id === stroke.id ? stroke : item,
            ),
          }));
        })
        .catch((reason: unknown) => {
          setFlash({ text: String(reason), tone: 'error' });
        });
    },
    [patchPage, selection],
  );

  const rememberColour = useCallback((hex: string) => {
    setPrefs((current) => {
      const next = [
        hex,
        ...current.recentColours.filter((item) => item.toLowerCase() !== hex.toLowerCase()),
      ];
      return { ...current, recentColours: next.slice(0, MAX_RECENT_COLOURS) };
    });
  }, []);

  const pickColour = useCallback(
    (hex: string) => {
      /* Choosing a colour moves the live tool and drops the slot badge: the
         tool is never locked to the colour its slot was saved with. */
      setPen(penKind, { colour: hex });
      rememberColour(hex);
      setPrefs((current) => ({ ...current, activeSlot: null }));
      restyleSelected(hex, activePen.size, activePen.opacity);
    },
    [activePen.opacity, activePen.size, penKind, rememberColour, restyleSelected, setPen],
  );

  const currentPreset = useCallback(
    (): Preset => ({
      id: presetId(),
      kind: penKind,
      colour: activePen.colour,
      size: activePen.size,
      opacity: activePen.opacity,
    }),
    [activePen, penKind],
  );

  const applyPreset = useCallback(
    (preset: Preset) => {
      setPenKind(preset.kind);
      setPrefs((current) => ({
        ...current,
        pens: {
          ...current.pens,
          [preset.kind]: {
            kind: preset.kind,
            colour: preset.colour,
            size: preset.size,
            opacity: preset.opacity,
          },
        },
      }));
      setTool('pen');
      setEditOp(null);
      rememberColour(preset.colour);
    },
    [rememberColour],
  );

  const useSlot = useCallback(
    (index: number) => {
      const preset = prefs.slots[index];
      if (!preset) return;
      applyPreset(preset);
      setPrefs((current) => ({ ...current, activeSlot: index }));
    },
    [applyPreset, prefs.slots],
  );

  const assignSlot = useCallback(
    (index: number) => {
      const preset = currentPreset();
      setPrefs((current) => {
        const slots = [...current.slots];
        slots[index] = preset;
        return { ...current, slots, activeSlot: index };
      });
      setFlash({ text: strings.slotAssigned, tone: 'ok' });
    },
    [currentPreset, strings.slotAssigned],
  );

  const saveFavourite = useCallback(() => {
    const preset = currentPreset();
    setPrefs((current) => {
      if (current.favourites.some((item) => samePreset(item, preset))) return current;
      return { ...current, favourites: [...current.favourites, preset] };
    });
    setFlash({ text: strings.favouriteSaved, tone: 'ok' });
  }, [currentPreset, strings.favouriteSaved]);

  const loadFavourite = useCallback(
    (preset: Preset) => applyPreset(preset),
    [applyPreset],
  );

  const deleteFavourite = useCallback((id: string) => {
    setPrefs((current) => ({
      ...current,
      favourites: current.favourites.filter((item) => item.id !== id),
    }));
  }, []);

  const movePalette = useCallback((spot: { x: number; y: number }) => {
    setPrefs((current) => ({ ...current, palette: spot }));
  }, []);

  const moveFavourites = useCallback((spot: { x: number; y: number }) => {
    setPrefs((current) => ({ ...current, favouritesSpot: spot }));
  }, []);

  const hideFavourites = useCallback(() => {
    setPrefs((current) => ({ ...current, favouritesOpen: false }));
  }, []);

  /* ---- text selection over the word map ------------------------------- */

  /* The editor used to be reachable only from the right-click menu, and a way in that
     has to be looked for is a way in he does not have. A second click on the same word
     opens it. */
  const lastClick = useRef<{ page: number; word: number; at: number } | null>(null);
  const openTextEditRef = useRef<() => void>(() => {});
  /* The word the press started on, and whether the press ever travelled. A box that
     covers more than one line without a drag is a box the pointer stretched by
     accident, and it is cut back to the line under the pointer before it is used. */
  const boxAnchor = useRef<number | null>(null);
  const boxDragged = useRef(false);

  const selectStart = useCallback((index: number, word: number, x: number, y: number) => {
    setPage(index);
    /* One click selects the box the word sits in, not the word. */
    const words = pageCache[index]?.words ?? [];
    setTextSel(boxAt(words, index, word));
    setBarAt({ x, y });
    boxAnchor.current = word;
    boxDragged.current = false;
    const now = Date.now();
    const last = lastClick.current;
    lastClick.current = { page: index, word, at: now };
    if (last && last.page === index && last.word === word && now - last.at < 400) {
      lastClick.current = null;
      openTextEditRef.current();
    }
  }, [pageCache]);

  const openMenu = useCallback(
    (index: number, x: number, y: number, word: number | null) => {
      setPage(index);
      setMenu({ x, y, page: index, word });
      if (word != null) {
        const words = pageCache[index]?.words ?? [];
        setTextSel(boxAt(words, index, word));
      }
      /* The menu carries the actions here, so the bar stays out of its way. */
      setBarAt(null);
    },
    [],
  );

  /* The width grip on the box's right edge. Every move re-flows the words inside the
     lines the box already has; the page is written once, when the drag ends. */
  const boxDrag = useRef<{ bands: TextBand[]; words: Word[]; space: number } | null>(null);
  const boxWidthRefused = useRef(false);

  const onBoxWidthDrag = useCallback(
    (page: number, widthPt: number) => {
      if (!textSel || textSel.page !== page) return;
      const words = pageCache[page]?.words ?? [];
      if (!boxDrag.current) {
        boxDrag.current = { bands: textSel.bands, words, space: spaceWidthOf(words, textSel.bands) };
        boxWidthRefused.current = false;
      }
      const { bands, space } = boxDrag.current;
      const result = rewrap(words, bands, widthPt, space);
      if (result.ok) {
        setTextSel({ page, bands: result.bands });
        boxWidthRefused.current = false;
      } else if (!boxWidthRefused.current) {
        /* Said once per drag, not on every pixel: the box cannot take another line. */
        boxWidthRefused.current = true;
        setFlash({
          text: result.reason === 'needs-more-lines' ? strings.boxWidthNeedsLine : strings.boxWidthNeedsFewer,
          tone: 'error',
        });
      }
    },
    [pageCache, strings.boxWidthNeedsFewer, strings.boxWidthNeedsLine, textSel],
  );

  /* The write a width change makes, whichever way the width changed: every band that
     still sits on a run is written back where it now sits, and a band the page has not
     drawn yet is carried as a new line of the run above it. A drag and a Grow both end
     here, so a box that grew is saved exactly as a box that was dragged is. */
  const writeBoxWidth = useCallback(
    (page: number, words: Word[], original: TextBand[], now: TextBand[]) => {
      void (async () => {
        try {
          const chars = await loadChars(page);
          /* A width that needs more lines than the box has is what the engine writes:
             every band keeps its own run except the last, which carries the new lines as
             text objects of its own. The bands that still sit on a run are measured
             against the page as it is now, before anything is written. */
          const extra = now.length - original.length;
          const owned = extra > 0 ? original.length - 1 : now.length;
          const after = charRanges(chars, words, { page, bands: now.slice(0, owned) });
          const before = charRanges(chars, words, { page, bands: original });
          if (after.length !== owned || before.length !== original.length) {
            setFlash({ text: strings.editTextNoRange, tone: 'error' });
            return;
          }
          const edits = now
            .slice(0, owned)
            .map((band, at) => ({
              start: after[at].start,
              end: after[at].end,
              new_text: wordsOfBand(words, band).join(' '),
              was: wordsOfBand(words, original[at]).join(' '),
            }))
            .filter((edit) => edit.new_text !== edit.was)
            .map(({ start, end, new_text }) => ({ start, end, new_text }));
          /* The new lines go first: they are addressed by the page's own character
             indices, which only the text before them could move, and that text is
             written second. */
          let wroteLines = false;
          if (extra > 0) {
            const extraBands = now.slice(owned);
            const lines = extraBands.map((band) => wordsOfBand(words, band).join(' '));
            /* Which page characters draw each new line's words. The engine takes the
               glyphs from those runs and from no other, so a line that carries a word
               set in a second run keeps that run's font, size and codes. */
            const spans = charRanges(chars, words, { page, bands: extraBands });
            const sources: [number, number][][] = extraBands.map((_, at) => {
              const span = spans[at];
              return span ? [[span.start, span.end] as [number, number]] : [];
            });
            const carried = before[owned];
            if (!carried) {
              setFlash({ text: strings.editTextNoRange, tone: 'error' });
              return;
            }
            const wrapped = await api.wrapPageLines(page, carried.start, carried.end, lines, sources);
            wroteLines = wrapped.added.length > 0;
            forgetChars(page);
          }
          if (edits.length === 0 && extra <= 0) return;
          const written = edits.length > 0 ? await api.editPageTextBatch(page, edits) : [];
          forgetChars(page);
          await loadPage(page, true);
          /* The engine answers with what it was asked to change and what it left. When
             every range came back as the text it already had, nothing was written, and
             saying "written back" would be the one thing a writer must never do. */
          const reports = Array.isArray(written) ? written : [written];
          const changed = wroteLines || reports.some((row) => row.old_text !== row.new_text);
          setFlash({
            text: changed ? strings.boxWidthDone : strings.boxWidthNothing,
            tone: changed ? 'ok' : 'error',
          });
        } catch (reason) {
          setFlash({ text: String(reason), tone: 'error' });
        }
      })();
    },
    [
      forgetChars,
      loadChars,
      loadPage,
      strings.boxWidthDone,
      strings.boxWidthNothing,
      strings.editTextNoRange,
    ],
  );

  const onBoxWidthRelease = useCallback(() => {
    const drag = boxDrag.current;
    boxDrag.current = null;
    if (!drag || !textSel) return;
    const original = drag.bands;
    const now = textSel.bands;
    const moved = now.some(
      (band, at) => band.from !== original[at]?.from || band.to !== original[at]?.to,
    );
    if (!moved) return;
    writeBoxWidth(textSel.page, drag.words, original, now);
  }, [textSel, writeBoxWidth]);

  /* Grow, pressed rather than dragged: the box takes the free space to its right and
     the words after it come up into the room that makes. The width comes from the page
     itself - the furthest its own text reaches, and the nearest text sharing the box's
     lines - so a grown box stops where the page says the room stops instead of being
     refused later for running past the edge.
     Each line is written on its own: the page draws lines, so a line is what gets new
     text, and a line the grow leaves with no words at all is deleted and the page below
     it closed up. Nothing is written across a line break, which is the write the engine
     cannot place. */
  /* Grow, pressed rather than dragged: the box takes the free space to its right and the
     words after it come up into the room that makes. The width comes from the page, and
     the engine has the last word on it: it measures the page's own type wider than the
     page's word boxes do, so a line that looks like it has room can still be refused -
     565.1pt measured by the engine against 516.7pt from the boxes, on the same line of a
     real handout. A refusal writes nothing, so the answer to it is to put one word back
     and ask again, which is exact rather than a guess.
     The write goes first and the emptied line second: a line is only taken out once the
     words that came up are known to be on the page, so a refusal can never leave a page
     shorter with nothing written into the gap. */
  const growBox = useCallback(() => {
    if (!textSel) return;
    const page = textSel.page;
    const words = pageCache[page]?.words ?? [];
    const bands = textSel.bands;
    if (bands.length === 0 || words.length === 0) return;
    const target = growWidth(words, bands, doc?.pages[page]?.width ?? 0);
    const left = Math.min(...bands.map((band) => band.bbox?.x0 ?? 0));
    const right = Math.max(...bands.map((band) => band.bbox?.x1 ?? 0));
    if (target <= right - left + 0.5) {
      setFlash({ text: strings.boxWidthNoRoom, tone: 'error' });
      return;
    }
    const space = spaceWidthOf(words, bands);
    const lineText = (page: number, members: number[]) =>
      members
        .map((index) => (page === textSel.page ? words[index]?.text ?? '' : ''))
        .filter((text) => text !== '')
        .join(' ');
    const textsOf = (list: Word[], members: number[]) =>
      members
        .map((index) => list[index]?.text ?? '')
        .filter((text) => text !== '')
        .join(' ');
    /* The words the first line took from the line below: the plan's first line holds the
       box's own words and then what came up, so what came up is the rest. */
    const takenOf = (plan: ReturnType<typeof growPlan>) => {
      if (!plan) return [];
      const own = new Set(plan.rows[0] ?? []);
      return (plan.lines[0] ?? []).filter((index) => !own.has(index));
    };
    const writesOf = (plan: NonNullable<ReturnType<typeof growPlan>>) =>
      plan.rows.map((row, at) => ({
        band: { line: at, from: row[0] ?? 0, to: row[row.length - 1] ?? 0 },
        was: lineText(textSel.page, row),
        now: lineText(textSel.page, plan.lines[at] ?? []),
      }));
    void (async () => {
      try {
        const chars = await loadChars(page);
        let width = target;
        let plan = growPlan(words, bands, width, space);
        let taken = takenOf(plan);
        let wrote = false;
        while (plan && taken.length > 0) {
          const writes = writesOf(plan);
          const ranges = charRanges(chars, words, {
            page,
            bands: writes.map((write) => write.band),
          });
          if (ranges.length !== writes.length) {
            setFlash({ text: strings.editTextNoRange, tone: 'error' });
            return;
          }
          const kept = writes
            .map((write, at) => ({ write, range: ranges[at] }))
            .filter(({ write }) => write.now !== '' && write.now !== write.was)
            .map(({ write, range }) => ({ start: range.start, end: range.end, new_text: write.now }));
          if (kept.length === 0) break;
          try {
            await api.editPageTextBatch(page, kept);
            wrote = true;
            break;
          } catch (reason) {
            if (!String(reason).includes('no_room')) throw reason;
            const last = words[taken[taken.length - 1] ?? -1];
            width -= (last ? last.bbox.x1 - last.bbox.x0 : 0) + space;
            plan = growPlan(words, bands, width, space);
            taken = takenOf(plan);
          }
        }
        if (!wrote) {
          setFlash({ text: strings.boxWidthNoRoom, tone: 'error' });
          return;
        }
        if (plan) {
          setTextSel({
            page,
            bands: plan.lines.map((members, at) => ({
              line: at,
              from: members[0] ?? 0,
              to: members[members.length - 1] ?? 0,
            })),
          });
        }
        /* The lines the grow emptied go last, addressed from the page as it is now: the
           write above moved every character after it. */
        const emptied = plan ? writesOf(plan).filter((write) => write.now === '' && write.was !== '') : [];
        if (emptied.length > 0) {
          forgetChars(page);
          const freshChars = await loadChars(page);
          const freshWords = (await api.pageWords(page)).words;
          const freshLines = pageLines(freshWords);
          const targets: { start: number; end: number }[] = [];
          for (const write of emptied) {
            const line = freshLines.find((members) => textsOf(freshWords, members) === write.was);
            if (!line) continue;
            const range = charRanges(freshChars, freshWords, {
              page,
              bands: [{ line: 0, from: line[0] ?? 0, to: line[line.length - 1] ?? 0 }],
            })[0];
            if (range) targets.push({ start: range.start, end: range.end });
          }
          if (targets.length > 0) await api.deletePageText(page, targets, true);
          forgetChars(page);
        }
        await loadPage(page, true);
        setFlash({ text: strings.boxWidthDone, tone: 'ok' });
      } catch (reason) {
        setFlash({ text: refusalText(reason, strings), tone: 'error' });
      }
    })();
  }, [doc, forgetChars, loadChars, loadPage, pageCache, strings, textSel]);

  const selectExtend = useCallback((index: number, word: number) => {
    boxDragged.current = true;
    setTextSel((current) => {
      if (!current || current.page !== index) return current;
      const anchorBand = current.bands[0];
      if (!anchorBand) return current;
      const words = pageCache[index]?.words ?? [];
      /* From the word he pressed, not from the start of its line: anchoring at the
         line's first word selected the whole line the moment he dragged a word. */
      const anchor = boxAnchor.current ?? anchorBand.from;
      return boxBetween(words, index, anchor, word);
    });
  }, [pageCache]);

  const selectClear = useCallback(() => setTextSel(null), []);

  const selectedText = useCallback((): string => {
    if (!textSel) return '';
    const words = pageCache[textSel.page]?.words ?? [];
    return selectionText(words, textSel);
  }, [pageCache, textSel]);

  const copySelection = useCallback(() => {
    const text = selectedText();
    if (!text) return;
    void navigator.clipboard
      .writeText(text)
      .then(() => setFlash({ text: strings.selectionCopied, tone: 'ok' }))
      .catch((reason: unknown) => setError(String(reason)));
  }, [selectedText, strings.selectionCopied]);

  /* The selection is what the note actions act on: they anchor on its first
     word and start from the selected words. */
  const anchorOfSelection = useCallback((): Word | null => {
    if (!textSel) return null;
    const words = pageCache[textSel.page]?.words ?? [];
    const first = textSel.bands[0];
    if (!first) return null;
    return words[Math.min(first.from, first.to)] ?? null;
  }, [pageCache, textSel]);

  /* The band the bar must stay off, in page points: the union of the lines he selected,
     with the page's own size so it can be turned into pixels against the page on screen. */
  const selectionAnchor = useMemo((): SelectionAnchor | null => {
    if (!textSel) return null;
    const words = pageCache[textSel.page]?.words ?? [];
    const size = doc?.pages?.[textSel.page];
    if (!size) return null;
    const bands = selectionBands(words, textSel);
    if (bands.length === 0) return null;
    const bbox = bands.reduce(
      (box, band) => ({
        x0: Math.min(box.x0, band.bbox.x0),
        y0: Math.min(box.y0, band.bbox.y0),
        x1: Math.max(box.x1, band.bbox.x1),
        y1: Math.max(box.y1, band.bbox.y1),
      }),
      { ...bands[0].bbox },
    );
    return { page: textSel.page, bbox, pageWidth: size.width, pageHeight: size.height };
  }, [doc, pageCache, textSel]);

  const noteFromSelection = useCallback(
    (kind: NoteKind) => {
      const anchor = anchorOfSelection();
      if (!anchor || !textSel) return;
      setPage(textSel.page);
      setSelectedWord(anchor);
      setSelectedNoteId(null);
      setEditor({
        mode: 'create',
        noteId: null,
        anchorText: anchor.text,
        kind,
        body: '',
        tag: '',
        error: null,
      });
      setPrefs((current) =>
        current.notesPanelOpen ? current : { ...current, notesPanelOpen: true },
      );
    },
    [anchorOfSelection, textSel],
  );

  const highlightSelection = useCallback(async () => {
    const anchor = anchorOfSelection();
    if (!anchor || !textSel) return;
    try {
      const created = await api.insertNote(
        {
          page_index: textSel.page,
          word_index: anchor.word_index,
          line_index: anchor.line_index,
          bbox: anchor.bbox,
          word_text: anchor.text,
          context_before: '',
          context_after: '',
          kind: 'highlight',
          tag: null,
          body: selectedText(),
        },
        nowSeconds(),
      );
      recordStep(noteAdded(created));
      setTextSel(null);
      setFlash({ text: strings.toastSaved, tone: 'ok' });
      await reload();
    } catch (reason) {
      setError(String(reason));
    }
  }, [anchorOfSelection, recordStep, reload, selectedText, strings.toastSaved, textSel]);

  /* The webview's own menu (Reload, Save as, Print, Share) has no place in an
     app that draws its own. Fields keep theirs, so paste still works. */
  useEffect(() => {
    const block = (event: MouseEvent) => {
      const target = event.target as HTMLElement | null;
      const field =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.isContentEditable);
      if (field) return;
      event.preventDefault();
    };
    document.addEventListener('contextmenu', block);
    return () => document.removeEventListener('contextmenu', block);
  }, []);

  /* Ctrl/Cmd+C copies our own selection while it exists and no field is focused. */
  useEffect(() => {
    if (!textSel) return;
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing =
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.isContentEditable);
      if (typing) return;
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'c') {
        event.preventDefault();
        copySelection();
      }
      if (event.key === 'Escape') setTextSel(null);
      if (
        mode === 'edit' &&
        (event.key === 'Delete' || event.key === 'Backspace') &&
        !textEdit
      ) {
        event.preventDefault();
        /* An object he picked is what Delete acts on; otherwise it is the line
           the caret is in. */
        if (objectSel) {
          void deleteObjectRef.current();
          return;
        }
        /* Close-gap is out of the build: it moves text but not graphics, which
           drags body text into a header bar on a real handout. Plain delete
           leaves the gap where the words were. */
        void deleteTextRef.current();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [copySelection, objectSel, textSel, mode, textEdit]);

  const enterStudy = useCallback(() => {
    modeBeforeStudy.current = mode;
    setStudy(true);
    setMode('read');
    setTextSel(null);
    setBarAt(null);
    setMenu(null);
  }, [mode]);

  const leaveStudy = useCallback(() => {
    setStudy(false);
    setMode(modeBeforeStudy.current);
  }, []);

  /* Escape is the way out, and it works from anywhere in study mode. */
  useEffect(() => {
    if (!study) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        leaveStudy();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [study, leaveStudy]);

  useEffect(() => {
    if (!textSel || !doc) {
      setPageChars(null);
      return;
    }
    let alive = true;
    void (async () => {
      try {
        const chars = await loadChars(textSel.page);
        if (alive) setPageChars(chars);
      } catch {
        if (alive) setPageChars(null);
      }
    })();
    return () => {
      alive = false;
    };
  }, [textSel, doc, loadChars]);

  /* The runs the selection crosses, and what they agree on. */
  const selRuns = useMemo(() => {
    if (!textSel || !pageChars) return [];
    try {
      const words = pageCache[textSel.page]?.words ?? [];
      const range = charRange(pageChars, words, textSel);
      return range ? textRuns(pageChars, range.start, range.end) : [];
    } catch {
      /* A character payload we cannot read costs the style control, not the app. */
      return [];
    }
  }, [textSel, pageChars, pageCache]);
  const selStyle = useMemo(() => {
    try {
      return runSummary(selRuns);
    } catch {
      return { color: null, fontSize: null };
    }
  }, [selRuns]);
  const docSwatches = useMemo(() => {
    try {
      return pageChars ? pageColours(pageChars) : [];
    } catch {
      return [];
    }
  }, [pageChars]);

  /* One call per run: a selection that crosses a bold term keeps that term
     bold, because only the run being restyled is sent. */
  const applyTextStyle = useCallback(
    async (patch: { colorHex?: string; fontSize?: number }) => {
      if (!textSel || styleBusy) return;
      const page = textSel.page;
      const words = pageCache[page]?.words ?? [];
      setStyleBusy(true);
      try {
        const chars = await loadChars(page);
        const range = charRange(chars, words, textSel);
        if (!range) {
          setFlash({ text: strings.editTextNoRange, tone: 'error' });
          return;
        }
        const runs = textRuns(chars, range.start, range.end);
        for (const run of runs) {
          await api.editPageText(page, run.start, run.end, run.text, patch);
        }
        setFlash({ text: strings.textStyleDone(runs.length), tone: 'ok' });
        await loadPage(page, true);
        forgetChars(page);
        setPageChars(await loadChars(page));
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      } finally {
        setStyleBusy(false);
      }
    },
    [loadPage, pageCache, strings.editTextNoRange, strings.textStyleDone, styleBusy, textSel],
  );

  openTextEditRef.current = () => void openTextEdit();

  /* Open the inline editor on the words he selected or right-clicked. The
     character range comes from the backend's own page characters, so the two
     sides agree on what a run is.

     The box comes in as an argument rather than being read from `textSel`. A step
     from one box to the next sets the selection and opens in the same tick, and the
     state read back there is still the old box: passing the selection is what lets
     the arrow land on the line it chose. `caretX`, when it is given, is the place on
     the page the caret should keep, which is how a step up or down lands in its
     column instead of at the start of the line. */
  const openTextEditFor = useCallback(async (sel: TextSelection, caretX?: number | null) => {
    if (sel.bands.length === 0) return;
    /* A delete he has already made belongs to the box he made it in: it goes to the
       page before another box is put in front of him, or the queue would find a box
       that is not the one it was asked to write. */
    await editWrites.current?.idle();
    /* The guard, before the editor is built: a box that covers more than one line but
       was never dragged is a selection the pointer stretched. Editing it would plan a
       range per line for an all-or-nothing batch. It is cut back to the line under the
       pointer and he is told, rather than left with a box that refuses to write. */
    if (sel.bands.length > 1 && !boxDragged.current && boxAnchor.current != null) {
      const line = lineBox(pageCache[sel.page]?.words ?? [], sel.page, boxAnchor.current);
      if (line.bands.length === 1) {
        setTextSel(line);
        setFlash({ text: strings.editOneLineOnly, tone: 'ok' });
        return;
      }
    }
    const words = pageCache[sel.page]?.words ?? [];
    const firstBand = sel.bands[0];
    const anchor = words[Math.min(firstBand.from, firstBand.to)] ?? null;
    if (!anchor) return;
    try {
      const chars = await loadChars(sel.page);
      const range = charRange(chars, words, sel);
      if (!range) {
        setFlash({ text: strings.editTextNoRange, tone: 'error' });
        return;
      }
      /* One click, one line: the editor covers the run he touched and carries on
         to the end of the line, so every word after the caret is editable. */
      /* The editor holds the whole box: one entry per line it covers, each with its
         own runs and its own share of the text. Committing sends every line, so a box
         that is several lines is written as a box or not at all. */
      const bands: { runs: TextRun[]; value: string; rect: BBox; line: number }[] = [];
      let caret = 0;
      let runRect: BBox | null = null;
      for (const band of sel.bands) {
        const bandRange = charRanges(chars, words, { page: sel.page, bands: [band] })[0];
        if (!bandRange) {
          setFlash({ text: strings.editTextNoRange, tone: 'error' });
          return;
        }
        const model = lineModel(chars, words, Math.min(band.from, band.to));
        if (!model) {
          setFlash({ text: strings.editTextNoRange, tone: 'error' });
          return;
        }
        const primary = Math.max(0, model.runs.findIndex((run) => run.end > bandRange.start));
        const bandRuns = model.runs.slice(primary);
        if (bandRuns.length === 0) {
          setFlash({ text: strings.editTextNoRange, tone: 'error' });
          return;
        }
        const before = model.runs.slice(0, primary).reduce((sum, run) => sum + run.text.length, 0);
        const bandValue = bandRuns.map((run) => run.text).join('');
        /* A caret that keeps its column: the page character nearest the x he was at,
           found among the ones this band covers, so the caret lands in the same place
           on the line above or below rather than at its first character. */
        const wanted =
          caretX != null && bands.length === 0
            ? charAtX(
                chars,
                bandRuns[0].start,
                bandRuns[bandRuns.length - 1].end,
                caretX,
              )
            : null;
        const inModel = wanted
          ? model.charAt.indexOf(wanted.index) + (wanted.after ? 1 : 0)
          : model.charAt.findIndex((index) => index >= bandRange.start);
        const localCaret = Math.max(
          0,
          Math.min(bandValue.length, (inModel === -1 ? before : inModel) - before),
        );
        const tail = chars.filter(
          (char) =>
            char.text !== '\r\n' &&
            char.index >= bandRuns[0].start &&
            char.index < bandRuns[bandRuns.length - 1].end,
        );
        const rect = tail.reduce<BBox>(
          (box, char) => ({
            x0: Math.min(box.x0, char.bbox[0]),
            y0: Math.min(box.y0, char.bbox[1]),
            x1: Math.max(box.x1, char.bbox[2]),
            y1: Math.max(box.y1, char.bbox[3]),
          }),
          {
            x0: tail[0]?.bbox[0] ?? model.rect.x0,
            y0: tail[0]?.bbox[1] ?? model.rect.y0,
            x1: tail[0]?.bbox[2] ?? model.rect.x1,
            y1: tail[0]?.bbox[3] ?? model.rect.y1,
          },
        );
        caret += bands.reduce((sum, entry) => sum + entry.value.length + 1, 0) + localCaret;
        bands.push({ runs: bandRuns, value: bandValue, rect, line: band.line });
        runRect = runRect
          ? {
              x0: Math.min(runRect.x0, rect.x0),
              y0: Math.min(runRect.y0, rect.y0),
              x1: Math.max(runRect.x1, rect.x1),
              y1: Math.max(runRect.y1, rect.y1),
            }
          : rect;
      }
      if (!runRect || bands.length === 0) {
        setFlash({ text: strings.editTextNoRange, tone: 'error' });
        return;
      }
      const runs = bands.flatMap((entry) => entry.runs);
      const value = bands.map((entry) => entry.value).join('\n');
      const firstRuns = bands[0].runs;
      const lastRuns = bands[bands.length - 1].runs;
      const tail = chars.filter(
        (char) =>
          char.text !== '\r\n' &&
          char.index >= firstRuns[0].start &&
          char.index < lastRuns[lastRuns.length - 1].end,
      );
      if (mode !== 'edit') {
        /* Say it out loud when the edit flow moves him into Edit mode. */
        setFlash({ text: strings.editTextModeSwitch, tone: 'ok' });
      }
      setMode('edit');
      const lead = tail[0];
      const fontPoints =
        lead && typeof lead.font_size === 'number' && lead.font_size > 0
          ? lead.font_size
          : runRect.y1 - runRect.y0;
      const face = cssFont(lead?.font ?? 'Helvetica');
      editSerial.current += 1;
      setTextEdit({
        page: sel.page,
        rect: runRect,
        fontPoints,
        fontFamily: face.family,
        fontWeight: face.weight,
        fontStyle: face.italic ? 'italic' : 'normal',
        runs,
        bands,
        multiline: bands.length > 1,
        caret,
        serial: editSerial.current,
        value,
        busy: false,
        error: null,
        cameFrom: mode,
      });
      /* The page behind the box, drawn again with the line's own characters cut out of a
         scratch copy. Without it the page's glyphs stay visible under the editor and the
         line is drawn twice; a sampled colour cannot cover them on paper that is not one
         flat colour, and this can, because it is the page. */
      {
        const serial = editSerial.current;
        const size = doc?.pages?.[sel.page];
        const firstRun = runs[0];
        const lastRun = runs[runs.length - 1];
        if (size && firstRun && lastRun) {
          const width = renderWidthFor();
          const heightPx = Math.max(1, Math.round((width * size.height) / size.width));
          const scale = width / size.width;
          const pad = 2;
          const x = Math.max(0, Math.floor((runRect.x0 - pad) * scale));
          const y = Math.max(0, Math.floor((size.height - runRect.y1 - pad) * scale));
          const right = Math.min(width, Math.ceil((runRect.x1 + pad) * scale));
          const bottom = Math.min(heightPx, Math.ceil((size.height - runRect.y0 + pad) * scale));
          if (right > x && bottom > y) {
            void api
              .suppressedTileUrl(
                sel.page,
                firstRun.start,
                lastRun.end,
                width,
                x,
                y,
                right - x,
                bottom - y,
              )
              .then((url) =>
                setTextEdit((current) =>
                  current && current.serial === serial
                    ? {
                        ...current,
                        patchUrl: url,
                        patchBox: {
                          left: (x / width) * 100,
                          top: (y / heightPx) * 100,
                          width: ((right - x) / width) * 100,
                          height: ((bottom - y) / heightPx) * 100,
                        },
                      }
                    : current,
                ),
              )
              .catch(() => {
                /* No strip: the editor keeps the sampled paper colour it had before, and
                   the line is still editable. */
              });
          }
        }
      }
      setBarAt(null);
    } catch (reason) {
      setFlash({ text: String(reason), tone: 'error' });
    }
  }, [
    barAt,
    mode,
    pageCache,
    loadChars,
    renderWidthFor,
    doc,
    strings.editTextModeSwitch,
    strings.editTextNoRange,
  ]);

  /* The click path: the box he has selected is the one that opens. */
  const openTextEdit = useCallback(async () => {
    if (!textSel) return;
    await openTextEditFor(textSel);
  }, [openTextEditFor, textSel]);

  /* A step out of the open box, from the arrows. The line above or below comes from
     the page's own words, and the caret keeps the x it had. The top box of the page
     has nothing above it and the bottom nothing below, and there the press does
     nothing at all: the page does not turn under him. */
  const stepTextEdit = useCallback(
    async (step: 'up' | 'down', caret: number) => {
      const initial = editBox.current;
      if (!initial) return;
      /* Whatever he deleted is written before the caret leaves the line: the box he
         steps out of is the page's, not a buffer nobody will look at again. */
      await editWrites.current?.idle();
      const box = editBox.current;
      if (!box || box.serial !== initial.serial || box.staleRanges || box.error) return;
      const words = pageCache[box.page]?.words ?? [];
      if (words.length === 0) return;
      try {
        const chars = await loadChars(box.page);
        const spot = caretSpot(box.bands, caret, chars);
        if (!spot) return;
        const next = neighbourWord(words, spot.line, step, spot.x);
        if (next == null) return;
        const selection = lineBox(words, box.page, next);
        if (selection.bands.length === 0) return;
        setTextSel(selection);
        await openTextEditFor(selection, spot.x);
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      }
    },
    [loadChars, openTextEditFor, pageCache],
  );

/* What a person calls a face, from the name the PDF records. A subset name carries a
   six-letter tag and a PostScript spelling; the short list is the handful of faces
   that actually turn up in an exported deck. Anything else keeps its own name with
   the tag stripped, and a wrong-looking name is one line to add here. */
const friendlyFontName = (base: string): string => {
  const bare = base.replace(/^[A-Z]{6}\+/, '');
  const known: Record<string, string> = {
    ArialMT: 'Arial',
    'Arial-BoldMT': 'Arial Bold',
    TimesNewRomanPSMT: 'Times New Roman',
    'TimesNewRomanPS-BoldMT': 'Times New Roman Bold',
    CourierNewPSMT: 'Courier New',
    Century: 'Century',
  };
  return known[bare] ?? bare;
};

  const deleteTextRef = useRef<() => void>(() => {});

  /* Delete the selected run. The gap stays where the words were: closing it
     moves text without moving graphics, which breaks a page that has a diagram
     on it. */
  const deleteTextRun = useCallback(
    async () => {
      if (!textSel || busy) return;
      const page = textSel.page;
      const words = pageCache[page]?.words ?? [];
      try {
        const chars = await api.pageChars(page);
        /* The selection plus the bullet that opens any line it covers whole: a deck's
           bullets are characters, so they used to stay behind when their line went. */
        const ranges = deleteRanges(chars, words, textSel);
        if (ranges.length === 0) {
          setFlash({ text: strings.editTextNoRange, tone: 'error' });
          return;
        }
        const reports = await api.deletePageText(page, ranges, false);
        setTextSel(null);
        forgetChars(page);
        await loadPage(page, true);
        /* One report per range, and `old_text` is the span the engine actually cut:
           showing it is what tells him (and us) when the wrong words went. */
        const report = reports[0] ?? null;
        const removed = report?.old_text.trim() ?? '';
        setFlash({
          text: report?.covered
            ? strings.deleteCovered
            : removed.length > 0
              ? strings.deleteRemoved(removed)
              : strings.deleteLeftGap,
          tone: 'ok',
        });
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      }
    },
    [
      busy,
      charRange,
      doc,
      forgetChars,
      loadChars,
      loadPage,
      pageCache,
      pagePixelWidth,
      strings.deleteCovered,
      strings.deleteLeftGap,
      strings.deleteRemoved,
      strings.editTextNoRange,
      textSel,
    ],
  );

  deleteTextRef.current = () => void deleteTextRun();

  /* Arrows on a text selection move what he picked, by a step, and nothing else.
     The landing is checked first: a move that puts the selection on another line is
     legal and his, but it costs the page its text order, so he is told before it is
     written rather than after. */
  const nudgeSelection = useCallback(
    async (dx: number, dy: number) => {
      if (!textSel || busy) return;
      const page = textSel.page;
      const words = pageCache[page]?.words ?? [];
      try {
        const chars = await loadChars(page);
        const range = charRange(chars, words, textSel);
        if (!range) {
          setFlash({ text: strings.editTextNoRange, tone: 'error' });
          return;
        }
        const picked = chars.filter((char) => char.index >= range.start && char.index < range.end);
        const rect = picked.reduce(
          (box, char) => ({
            x0: Math.min(box.x0, char.bbox[0]),
            y0: Math.min(box.y0, char.bbox[1]),
            x1: Math.max(box.x1, char.bbox[2]),
            y1: Math.max(box.y1, char.bbox[3]),
          }),
          { x0: picked[0]?.bbox[0] ?? 0, y0: picked[0]?.bbox[1] ?? 0, x1: picked[0]?.bbox[2] ?? 0, y1: picked[0]?.bbox[3] ?? 0 },
        );
        const hits = nudgeOverlap(words, rect, dx, dy);

        /* The marks the move carries: a highlight or a picture entirely inside the box
           travels with it, and one that only crosses it stays where it is. Ink has no
           move of its own yet, so a stroke that would travel is reported as staying
           rather than silently left behind. */
        const data = pageCache[page];
        const strokeBox = (stroke: { points: { x: number; y: number }[] }) => {
          const xs = stroke.points.map((p) => p.x);
          const ys = stroke.points.map((p) => p.y);
          return { x0: Math.min(...xs), y0: Math.min(...ys), x1: Math.max(...xs), y1: Math.max(...ys) };
        };
        const marks: Markish[] = [
          ...(data?.boxes ?? []).map((row) => ({ id: row.id, kind: 'box' as const, bbox: row.bbox })),
          ...(data?.images ?? []).map((row) => ({ id: row.id, kind: 'image' as const, bbox: row.bbox })),
          ...(data?.strokes ?? []).map((row) => ({ id: row.id, kind: 'stroke' as const, bbox: strokeBox(row) })),
        ];
        const { moving, staying } = marksForNudge(marks, rect);

        const report = await api.nudgeText(page, [range], dx, dy);

        /* The marks that moved have to still sit on the letters they were drawn over.
           If one does not, the write is put back rather than kept: that is the page
           disagreeing with us, and the same standard as every other check here. */
        const before = new Map<number, string>();
        for (const mark of moving) before.set(mark.id, charactersUnder(chars, mark.bbox));
        let moved: Markish[] = [];
        for (const mark of moving) {
          const to = movedBox(mark.bbox, dx, dy);
          try {
            if (mark.kind === 'box') await api.moveBox(mark.id, page, to, nowSeconds());
            else if (mark.kind === 'image') await api.moveImage(mark.id, page, to, nowSeconds());
            else await api.moveStroke(mark.id, page, dx, dy, nowSeconds());
            moved.push(mark);
          } catch {
            /* A mark that cannot be moved stays where it is; the text still moved and
               he is told how many marks did not come with it. */
            continue;
          }
        }
        forgetChars(page);
        await loadPage(page, true);
        const fresh = await loadChars(page).catch(() => null);
        if (fresh) {
          const wrong = moved.find((mark) => {
            const was = before.get(mark.id) ?? '';
            const now = charactersUnder(fresh, movedBox(mark.bbox, dx, dy));
            if ((globalThis as { __nudgeProbe?: boolean }).__nudgeProbe) {
              ((globalThis as { __nudgeMarks?: unknown[] }).__nudgeMarks ??= []).push({
                id: mark.id,
                kind: mark.kind,
                bbox: mark.bbox,
                was,
                now,
                same: was === now,
              });
            }
            return was !== '' && now !== was;
          });
          if (wrong) {
            /* Put it all back: the text, then the marks. */
            await api.nudgeText(page, [range], -dx, -dy).catch(() => undefined);
            for (const mark of moved) {
              const to = mark.bbox;
              if (mark.kind === 'box') await api.moveBox(mark.id, page, to, nowSeconds()).catch(() => undefined);
              else if (mark.kind === 'image') await api.moveImage(mark.id, page, to, nowSeconds()).catch(() => undefined);
              else await api.moveStroke(mark.id, page, -dx, -dy, nowSeconds()).catch(() => undefined);
            }
            forgetChars(page);
            await loadPage(page, true);
            setFlash({ text: strings.nudgeMarksDisagree, tone: 'error' });
            return;
          }
        }

        lastNudge.current = { page, ranges: [range], dx, dy, marks: moved };
        const [boxes, images] = await Promise.all([api.boxesForPage(page), api.imagesForPage(page)]);
        patchPage(page, (current) => ({ ...current, boxes, images }));
        setFlash({
          text: hits > 0
            ? strings.nudgeOverlap(hits)
            : strings.nudgeMoved(report.blocks, Math.abs(dy) || Math.abs(dx), moved.length, staying),
          tone: hits > 0 ? 'error' : 'ok',
        });
      } catch (reason) {
        setFlash({ text: String(reason), tone: 'error' });
      }
    },
    [
      busy,
      charRange,
      charactersUnder,
      forgetChars,
      loadChars,
      loadPage,
      marksForNudge,
      movedBox,
      nudgeOverlap,
      pageCache,
      patchPage,
      strings.editTextNoRange,
      strings.nudgeMarksDisagree,
      strings.nudgeMoved,
      strings.nudgeOverlap,
      textSel,
    ],
  );
  const nudgeSelectionRef = useRef(nudgeSelection);
  nudgeSelectionRef.current = nudgeSelection;

  /* Closing the box: back to the mode he came from, and no selection band left
     behind. The selection does not come back - that is what it did before. */
  const closeTextEdit = useCallback(
    (box: TextEditState) => {
      if (editBox.current?.serial !== box.serial) return;
      setTextEdit(null);
      setTextSel(null);
      setMode(box.cameFrom);
    },
    [setTextEdit],
  );

  /* One write, from the box as it stands now to the buffer he is asking for. The box
     is read from the ref, not from this render's state: it runs after an await, and
     by then the page has moved. */
  const writeTextEdit = useCallback(
    async (request: WriteRequest) => {
      const box = editBox.current;
      /* The box this write was for is gone: he stepped to another line, or closed the
         editor, while it waited. Its own last write already landed, and aiming this
         one at whatever is open now would write one line's words into another. */
      if (!box || box.serial !== request.serial) return;
      const next = request.value;
      if (box.staleRanges) return;
      const keepOpen = request.keepOpen;
      if (!next.trim()) {
        if (!box.clearing) {
          setTextEdit({ ...box, error: strings.editTextUseDelete });
          return;
        }
        // A keyboard deletion that emptied the box is deliberate. A blank paste is not.
        /* One range per line, not one per word. A batch of one range per word is
           refused as overlapping ranges - each takes the page's trailing space with
           it, so two consecutive words end up touching - and the box then showed the
           error over a line it had already cleared, one keystroke at a time. A line
           whose words are already gone needs no call at all. */
        const ranges = emptyBoxRanges(box.bands);
        if (ranges.length === 0) {
          closeTextEdit(box);
          return;
        }
        setTextEdit({ ...box, busy: true, error: null });
        try {
          await api.deletePageText(box.page, ranges, false);
          forgetChars(box.page);
          await refreshPageTile(box.page, box.rect);
          closeTextEdit(box);
        } catch (reason) {
          setTextEdit((current) => current?.serial === box.serial
            ? { ...current, busy: false, clearing: false, error: refusalText(reason, strings) }
            : current);
        }
        return;
      }
      /* Typing is not the width drag. The line-count rule belongs to dragging a box
         narrower - there the page must not move, so a box that would need another line
         refuses. Applied to typing it refused every ordinary edit that carried a line
         break, which is how "he cannot write" happened: the gate said no before the
         engine ever saw the words. What refuses now is the engine, when the new text
         does not fit the space the old text left, and it says which.
         A box is several lines and each line is its own set of runs, so every line is
         still planned before anything is sent: one refusal anywhere refuses the box. */
      /* A shorter buffer is a deletion: taking a word out from between two words
         leaves a space on either side of it, and the page holds one gap there. */
      /* A box that has had a word deleted from it shows the gap that word left as a
         run of two spaces. The page holds one gap there, so a run of spaces in this
         box is one gap and not something he typed. */
      const hole = box.bands.some((band) =>
        band.runs.some((run) => run.spans.some((span) => span.hole === true)),
      );
      const plan = planBoxEdit(
        box.bands,
        next,
        strings.editAcrossRuns,
        request.deleting === true || hole,
      );
      if (plan.refusal) {
        setTextEdit((current) =>
          current ? { ...current, error: plan.refusal } : current,
        );
        return;
      }
      if (plan.calls.length === 0) {
        /* The page already says what the box says: a delete that was written needs
           nothing more, and Enter has nothing to save, so it closes the editor. */
        if (!keepOpen) closeTextEdit(box);
        return;
      }
      setTextEdit((current) => (current ? { ...current, busy: true, error: null } : current));
      try {
        /* One call per word, in page order. Each call covers one word and carries
           that word's own new text, so every character after it moves by exactly the
           length difference and the next call's range is counted from that. A word
           whose new text is empty is a removal: the engine takes no empty text, so it
           goes through the delete path, which leaves the gap where the word was. */
        const reports: {
          used_fallback?: boolean;
          missing_char?: string | null;
          fallback_face?: 'not_in_file' | 'subset_missing' | null;
          font_base?: string;
          covered?: boolean;
        }[] = [];
        /* One call per changed span, in page order. The ranges are counted forward
           by exactly what the previous call added or took away, which is sound only
           because the plan gives each span its own text: two words inside one TJ
           share one operator in the stream, and the engine refuses two edits over
           the same bytes, so a single call carrying several spans would be refused
           on most real handouts. */
        /* One plan, one write. A delete and the write that follows it are one action
           here - the box lost a word and gained another - and two calls were two
           writes with a window between them: the delete landed, the write was refused,
           and the line kept the hole. The engine applies every step on a scratch copy
           and replaces the file once, so a refusal leaves the file as it was. */
        /* From the last call on the line to the first, with the ranges each call covers in
           the page as it is now. The engine takes a space with a word it deletes - a
           six-letter word leaves seven characters off the page - so counting a later
           range forward from an earlier call's length is one short for every deleted
           word: one deletion still lands, two drift, and the drift is stray letters.
           Applied from the end, nothing that has not been used yet can be moved. */
        const outcome = await api.applyPlan(
          box.page,
          planSteps(
            [...plan.calls]
              .sort((left, right) => right.start - left.start)
              .map((call) => ({ ...call, remove: Boolean(call.remove) })),
          ),
        );
        for (const step of outcome) {
          if (step.kind === 'edited') reports.push(...(step.reports as typeof reports));
        }
        /* Where the page's own characters are now: `applyCalls` moves them by the
           same amounts the engine did, so the next keystroke is planned against the
           page as it is, not as it was. */
        forgetChars(box.page);
        const bands: EditBand[] = applyCalls(box.bands, plan.calls);
        const value = bands.map((band) => band.value).join('\n');
        const range = boxRange(bands);
        const fresh = await loadChars(box.page).catch(() => null);
        const after = fresh && range ? textBoxInRange(fresh, range.start, range.end) : null;
        const current = editBox.current;
        if (current?.serial !== box.serial) return;
        if (keepOpen || current.value !== next) {
          const verified = fresh !== null && rangesMatchPage(bands, fresh);
          setTextEdit({
            ...current,
            bands,
            runs: bands.flatMap((band) => band.runs),
            value,
            busy: false,
            clearing: verified && current.clearing,
            staleRanges: !verified,
            error: verified ? null : strings.editTextNoRange,
          });
          await refreshPageTile(box.page, box.rect);
          return;
        }
        closeTextEdit(box);
        /* The engine answers with one report per run it rewrote, and a run whose
           characters the page's own font cannot draw is written with a bundled face:
           the words are right and the typeface is not. He cannot see that until he
           looks, so it is said here, in one line, while he is still on the page. */
        const substitute = reports.find((report) => report.used_fallback);
        if (substitute) {
          const missing = substitute.missing_char;
          const face = substitute.fallback_face;
          /* Two different problems, said differently: a file that never carried the
             font is his to fix by exporting again, a subset missing one letter is not. */
          const text =
            face === 'not_in_file'
              ? strings.editSubstituteNoFont(friendlyFontName(substitute.font_base ?? ''))
              : face === 'subset_missing' && missing
                ? strings.editSubstituteMissingLetter(missing)
                : missing
                  ? strings.editSubstituteFace(missing)
                  : strings.editSubstituteFaceUnknown;
          setFlash({ text, tone: 'ok' });
        } else if (reports.some((report) => report.covered)) {
          const arabic = /[\u0600-\u06FF]/.test(next);
          setFlash({
            text: arabic ? strings.editCoveredArabic : strings.editCovered,
            tone: 'ok',
          });
        } else {
          setFlash({ text: strings.editTextDone, tone: 'ok' });
        }
        /* What changed is the run that was rewritten: the box it used to fill, and the
           box its new words fill now. Everything else on the page is untouched, so only
           that strip is encoded and painted back. */
        const before = box.rect;
        await refreshPageTile(
          box.page,
          after
            ? {
                x0: Math.min(before.x0, after.x0),
                y0: Math.min(before.y0, after.y0),
                x1: Math.max(before.x1, after.x1),
                y1: Math.max(before.y1, after.y1),
              }
            : before,
        );
      } catch (reason) {
        setTextEdit((current) =>
          current && current.serial === box.serial
            ? { ...current, busy: false, error: refusalText(reason, strings) }
            : current,
        );
      }
    },
    [
      closeTextEdit,
      forgetChars,
      loadChars,
      refreshPageTile,
      setTextEdit,
      strings.editAcrossRuns,
      strings.editCovered,
      strings.editCoveredArabic,
      strings.editTextDone,
      strings.editTextNoRange,
      strings.editTextUseDelete,
      strings.editSubstituteFace,
      strings.editSubstituteFaceUnknown,
      strings.editSubstituteNoFont,
      strings.editSubstituteMissingLetter,
    ],
  );

  /* Escape. A delete that is still waiting goes to the page before the editor goes:
     the page has already lost the characters of the writes that landed, so leaving
     the rest of the buffer unwritten would leave a half-deleted word behind. Then he
     is back in the mode he came from, never in Edit mode. */
  const cancelTextEdit = useCallback(async () => {
    const box = editBox.current;
    if (!box) return;
    await editWrites.current?.idle();
    closeTextEdit(box);
  }, [closeTextEdit]);

  /* Every write goes through the queue: written now when nothing is being written,
     and otherwise written as the newest state the moment the wire frees. Nothing is
     dropped, and a held Backspace is one write per round trip rather than one per
     character. */
  const commitTextEdit = useCallback(
    (keepOpen = false, typed?: string, deleting = false) => {
      const box = editBox.current;
      if (!box) return;
      editWrites.current?.push(
        { serial: box.serial, value: typed ?? box.value, keepOpen, deleting },
        writeTextEdit,
      );
      /* Enter is not a keystroke to be spaced out: what is waiting goes now, so the
         page is written before the box closes. */
      if (!keepOpen) void editWrites.current?.flush();
    },
    [writeTextEdit],
  );

  /* The document's own context menu. On a word it offers what the selection
     bar offers; on bare paper it offers the paper-level actions. */
  const menuItems = useCallback(
    (onWord: boolean): MenuItem[] => {
      if (onWord) {
        return [
          { id: 'copy', label: strings.copySelection, icon: 'note', shortcut: 'Ctrl C', onSelect: copySelection },
          { id: 'highlight', label: strings.highlightSelection, icon: 'highlight', onSelect: () => void highlightSelection() },
          { id: 'note', label: strings.noteSelection, icon: 'note', onSelect: () => noteFromSelection('note') },
          { id: 'question', label: strings.questionSelection, icon: 'question', onSelect: () => noteFromSelection('question') },
          { id: 'edit-text', label: strings.editText, icon: 'text', onSelect: () => void openTextEdit() },
        ];
      }
      return [
        { id: 'fit', label: strings.zoomReset, icon: 'panel', onSelect: resetZoom },
        { id: 'notes', label: strings.notesPanelTitle, icon: 'note', onSelect: togglePanel },
        {
          id: 'library',
          label: strings.libraryTitle,
          icon: 'book',
          onSelect: () =>
            setPrefs((current) => ({ ...current, libraryPanelOpen: !current.libraryPanelOpen })),
        },
        { id: 'open', label: strings.openPdf, icon: 'folder', onSelect: () => void openFile() },
      ];
    },
    [
      copySelection,
      highlightSelection,
      noteFromSelection,
      openFile,
      openTextEdit,
      resetZoom,
      strings,
      togglePanel,
    ],
  );

  const addStroke = useCallback(
    async (index: number, points: Point[]) => {
      setTextSel(null);
      try {
        const stroke = await api.addStroke(
          index,
          points,
          inkColour.rgb,
          inkWidth,
          penKind,
          penKind === 'highlighter' ? activePen.opacity : 1,
          nowSeconds(),
        );
        recordStep(strokeAdded(stroke));
        patchPage(index, (data) => ({
          ...data,
          strokes: [...data.strokes, stroke],
        }));
      } catch (reason) {
        setError(String(reason));
      }
    },
    [activePen.opacity, inkColour.rgb, inkWidth, patchPage, penKind, recordStep],
  );

  const addBox = useCallback(
    async (index: number, bbox: BBox, text: string) => {
      try {
        const box = await api.addBox(
          index,
          bbox,
          text,
          inkColour.rgb,
          TEXT_FONT_SIZE,
          nowSeconds(),
        );
        recordStep(boxAdded(box));
        patchPage(index, (data) => ({ ...data, boxes: [...data.boxes, box] }));
        setSelection({ type: 'box', id: box.id });
      } catch (reason) {
        setError(String(reason));
      }
    },
    [inkColour.rgb, patchPage, recordStep],
  );

  const updateBox = useCallback(
    async (index: number, id: number, text: string, bbox: BBox) => {
      try {
        const before = (pageCache[index]?.boxes ?? []).find((row) => row.id === id);
        const box = await api.updateBox(id, bbox, text, nowSeconds());
        if (before) recordStep(boxChanged(before, box));
        patchPage(index, (data) => ({
          ...data,
          boxes: data.boxes.map((item) => (item.id === id ? box : item)),
        }));
      } catch (reason) {
        setError(String(reason));
      }
    },
    [pageCache, patchPage, recordStep],
  );

  const addRect = useCallback(
    async (index: number, bbox: BBox) => {
      try {
        const rect = await api.addRect(index, bbox, [255, 255, 255], nowSeconds());
        recordStep(rectAdded(rect));
        patchPage(index, (data) => ({ ...data, rects: [...data.rects, rect] }));
        setSelectedRectId(rect.id);
      } catch (reason) {
        setError(String(reason));
      }
    },
    [patchPage, recordStep],
  );

  const addImage = useCallback(
    async (index: number, bbox: BBox) => {
      if (!pendingImage) return;
      try {
        const image = await api.addImage(index, bbox, pendingImage, nowSeconds());
        /* Remembered so the picture can be put back if it is deleted: the engine
           places a picture from a file, not from bytes. */
        if (doc) imageSources.current.set(imageKey(doc.path, image.id), pendingImage);
        recordStep(imageAdded(image, pendingImage));
        setFlash({ text: strings.imagePlaced, tone: 'ok' });
        /* The placed picture has bytes only Rust can hand back, so the page
           is reloaded rather than patched by hand. */
        await loadPage(index);
      } catch (reason) {
        setError(String(reason));
      }
    },
    [doc, loadPage, pendingImage, recordStep, strings.imagePlaced],
  );

  const deleteSelectedRect = useCallback(async () => {
    if (selectedRectId == null) return;
    try {
      const before = (pageCache[page]?.rects ?? []).find((row) => row.id === selectedRectId);
      await api.deleteRect(selectedRectId);
      if (before) recordStep(rectRemoved(before));
      patchPage(page, (data) => ({
        ...data,
        rects: data.rects.filter((rect) => rect.id !== selectedRectId),
      }));
      setSelectedRectId(null);
      setFlash({ text: strings.toastMarkDeleted, tone: 'ok' });
    } catch (reason) {
      setError(String(reason));
    }
  }, [page, pageCache, patchPage, recordStep, selectedRectId, strings.toastMarkDeleted]);

  const deleteSelection = useCallback(async () => {
    if (!selection) return;
    try {
      if (selection.type === 'stroke') {
        /* The row as the page still holds it: undo puts this back, points and all. */
        const before = (pageCache[page]?.strokes ?? []).find((row) => row.id === selection.id);
        await api.deleteStroke(selection.id);
        if (before) recordStep(strokeRemoved(before));
        patchPage(page, (data) => ({
          ...data,
          strokes: data.strokes.filter((stroke) => stroke.id !== selection.id),
        }));
      } else {
        const before = (pageCache[page]?.boxes ?? []).find((row) => row.id === selection.id);
        await api.deleteBox(selection.id);
        if (before) recordStep(boxRemoved(before));
        patchPage(page, (data) => ({
          ...data,
          boxes: data.boxes.filter((box) => box.id !== selection.id),
        }));
      }
      setSelection(null);
      setFlash({ text: strings.toastMarkDeleted, tone: 'ok' });
    } catch (reason) {
      setError(String(reason));
    }
  }, [page, pageCache, patchPage, recordStep, selection, strings.toastMarkDeleted]);

  /* ------------------------------------------------------------------ flash */

  useEffect(() => {
    if (!flash) return;
    const timer = window.setTimeout(() => setFlash(null), 2800);
    return () => window.clearTimeout(timer);
  }, [flash]);

  /* -------------------------------------------------------- page range export */
  const openRange = useCallback(() => {
    if (!doc) return;
    setRangeOpen(true);
    setRangeFirst(page + 1);
    setRangeLast(doc.page_count);
    setRangeReport(null);
    setRangeError(null);
    setRangeNotesFailed(null);
  }, [doc, page]);

  const runRangeExport = useCallback(async () => {
    if (!doc || rangeBusy) return;
    setRangeBusy(true);
    setRangeReport(null);
    setRangeError(null);
    setRangeNotesFailed(null);
    try {
      const suggested = `${doc.path.replace(/\.pdf$/i, '')}-pages-${rangeFirst}-${rangeLast}.pdf`;
      const output = await pickExportPath(suggested);
      if (!output) return;
      /* The command counts pages from zero; the sheet counts them from one. */
      const report = await api.exportPdfRange(
        output,
        rangeFirst - 1,
        rangeLast - 1,
        rangeNotes,
        rangeNotes === 'separate' ? rangeNotesPath ?? undefined : undefined,
      );
      setRangeReport(report);
      setFlash({ text: strings.rangeDone(report.pages_written), tone: 'ok' });
    } catch (reason) {
      const message = String(reason);
      /* One failure is not a refusal: the PDF is already on disk and only the
         notes file is missing. It gets its own block, and it never says the
         export did not happen. */
      if (message.includes('but its notes file could not be written')) {
        setRangeNotesFailed(message);
      } else {
        setRangeError(message);
      }
    } finally {
      setRangeBusy(false);
    }
  }, [doc, page, rangeBusy, rangeFirst, rangeLast, rangeNotes, rangeNotesPath, strings]);

  /* The palette offers only what the app already does: each row calls the same
     function its button or its key calls, so there is one behaviour to keep. */
  const commands = useMemo<Command[]>(() => {
    const list: Command[] = [
      { id: 'open', label: strings.openPdfAria, hint: 'Ctrl O', run: () => void openFile() },
      { id: 'library', label: strings.libraryTitle, run: () => void backToLibrary() },
    ];
    if (!doc) return list;
    list.push(
      { id: 'search', label: strings.searchTitle, hint: 'Ctrl F', run: () => setSearchOpen(true) },
      { id: 'prev', label: strings.previousPage, hint: 'PgUp', run: () => goToPage(page - 1) },
      { id: 'next', label: strings.nextPage, hint: 'PgDn', run: () => goToPage(page + 1) },
      { id: 'zoomin', label: strings.zoomIn, hint: '+', run: () => zoomBy(ZOOM_STEP) },
      { id: 'zoomout', label: strings.zoomOut, hint: '-', run: () => zoomBy(-ZOOM_STEP) },
      { id: 'zoomreset', label: strings.zoomReset, hint: '0', run: resetZoom },
      { id: 'read', label: strings.modeRead, hint: 'Shift 1', run: () => setMode('read') },
      { id: 'annotate', label: strings.modeAnnotate, hint: 'Shift 2', run: () => setMode('annotate') },
      { id: 'edit', label: strings.modeEdit, hint: 'Shift 3', run: () => setMode('edit') },
      { id: 'pictures', label: strings.picturesAction, run: () => setPicturesOpen(true) },
      { id: 'versions', label: strings.versionsAction, hint: 'Ctrl Shift V', run: () => void openVersions() },
      { id: 'ocr', label: strings.ocrAction, run: () => setOcrOpen(true) },
      { id: 'pagetools', label: strings.pageToolsAction, run: () => setToolsOpen(true) },
      { id: 'compress', label: strings.compressAction, run: () => setCompressOpen(true) },
      { id: 'export', label: strings.commandExport, hint: 'Ctrl Shift E', run: () => setExportOpen(true) },
      { id: 'range', label: strings.rangeTitle, run: openRange },
      { id: 'elements', label: strings.elementsTitle, run: () => void openElements() },
      { id: 'study', label: strings.studyAction, run: () => void openStudy() },
      {
        id: 'nudge',
        label: strings.picturesNudge,
        hint: 'Arrows',
        run: () => setPictureNudge((current) => !current),
      },
    );
    return list;
  }, [
    backToLibrary,
    doc,
    goToPage,
    currentPicture,
    nudgeMark,
    nudgePicture,
    openElements,
    openFile,
    openRange,
    openStudy,
    pictureNudge,
    selectedBox,
    selectedImage,
    openVersions,
    page,
    resetZoom,
    strings,
    zoomBy,
  ]);

  /* Test-only mirror of the selection and the mode, read by the browser harness
     when it sets globalThis.__nudgeProbe before the app loads. */
  useEffect(() => {
    if (!(globalThis as { __nudgeProbe?: boolean }).__nudgeProbe) return;
    (globalThis as { __nudgeLive?: unknown }).__nudgeLive = {
      mode,
      selection: textSel,
      editing: Boolean(textEdit),
    };
  }, [mode, textSel, textEdit]);

  /* --------------------------------------------------------------- keyboard */

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing =
        !!target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.isContentEditable);
      /* Test-only: the harness sets globalThis.__nudgeProbe before the app loads, and
         reads back what the arrow gate saw. Off unless that flag is set. */
      if ((globalThis as { __nudgeProbe?: boolean }).__nudgeProbe) {
        ((globalThis as { __nudgeKeys?: unknown[] }).__nudgeKeys ??= []).push({
          key: event.key,
          typing,
          target: target?.tagName ?? null,
          hasDoc: Boolean(doc),
          hasSelection: Boolean(textSel),
          editing: Boolean(textEdit),
          hasLastNudge: Boolean(lastNudge.current),
          ctrl: event.ctrlKey,
          shift: event.shiftKey,
          mode,
        });
      }

      if (event.key === 'Escape') {
        if (paletteOpen) {
          setPaletteOpen(false);
          return;
        }
        if (searchOpen) {
          closeSearch();
          return;
        }
        if (settingsOpen) {
          setSettingsOpen(false);
          return;
        }
        if (exportOpen) {
          setExportOpen(false);
          return;
        }
        /* The sheets that carry their own scrim: each one closes the way its
           own Close button does, so Escape never leaves a scrim over the page
           swallowing clicks. */
        if (toolsOpen) {
          setToolsOpen(false);
          return;
        }
        if (ocrOpen) {
          setOcrOpen(false);
          return;
        }
        if (compressOpen) {
          setCompressOpen(false);
          return;
        }
        if (versionsOpen) {
          setVersionsOpen(false);
          setVersionPending(null);
          return;
        }
        if (rangeOpen) {
          setRangeOpen(false);
          return;
        }
        if (elementsOpen) {
          setElementsOpen(false);
          return;
        }
        if (studyOpen) {
          closeStudy();
          return;
        }
        if (picturesOpen) {
          setPicturesOpen(false);
          return;
        }
        if (editor) {
          cancelEditor();
          return;
        }
        if (selection) {
          setSelection(null);
          return;
        }
        if (selectedWord) setSelectedWord(null);
        return;
      }

      /* Undo and redo belong to the document, not to a field: a caret in the
         inline editor keeps the browser's own undo, and the library has no
         document to undo. */
      if (
        (event.ctrlKey || event.metaKey) &&
        !typing &&
        !settingsOpen &&
        doc &&
        view === 'document' &&
        /* A nudge in flight owns Ctrl+Z: this block used to take it first, so the
           nudge's own undo below could never run. */
        !lastNudge.current
      ) {
        const chord = event.key.toLowerCase();
        if (chord === 'z' || chord === 'y') {
          event.preventDefault();
          if (chord === 'y' || event.shiftKey) void redoStep();
          else void undoStep();
          return;
        }
      }

      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault();
        setPaletteOpen((current) => !current);
        return;
      }
      if ((event.ctrlKey || event.metaKey) && !event.shiftKey && event.key.toLowerCase() === 'o') {
        event.preventDefault();
        void openFile();
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.shiftKey && event.key.toLowerCase() === 'v') {
        event.preventDefault();
        void openVersions();
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.shiftKey && event.key.toLowerCase() === 'e') {
        event.preventDefault();
        setExportOpen(true);
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
        event.preventDefault();
        setSearchOpen(true);
        return;
      }
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'b') {
        event.preventDefault();
        togglePanel();
        return;
      }

      /* In library scope the arrows would move the document behind the panel,
         which he cannot see. They do nothing there rather than something
         invisible. */
      if (searchOpen && searchScope === 'library' && event.key.startsWith('Arrow')) {
        return;
      }

      if (typing || !doc) return;

      /* Undo of the last nudge, before anything else claims Ctrl+Z: the block moved
         by a delta, so the same ranges moved back by the opposite one are where they
         were, and the page's characters are read again with it. */
      if (
        (event.ctrlKey || event.metaKey) &&
        !event.shiftKey &&
        event.key.toLowerCase() === 'z' &&
        lastNudge.current
      ) {
        event.preventDefault();
        const step = lastNudge.current;
        lastNudge.current = null;
        void (async () => {
          try {
            await api.nudgeText(step.page, step.ranges, -step.dx, -step.dy);
            /* The marks that travelled with the text come back with it. */
            for (const mark of step.marks) {
              if (mark.kind === 'box') await api.moveBox(mark.id, step.page, mark.bbox, nowSeconds()).catch(() => undefined);
              else if (mark.kind === 'image') await api.moveImage(mark.id, step.page, mark.bbox, nowSeconds()).catch(() => undefined);
              else await api.moveStroke(mark.id, step.page, -step.dx, -step.dy, nowSeconds()).catch(() => undefined);
            }
            forgetChars(step.page);
            await loadPage(step.page, true);
            const [boxes, images] = await Promise.all([api.boxesForPage(step.page), api.imagesForPage(step.page)]);
            patchPage(step.page, (current) => ({ ...current, boxes, images }));
            setFlash({ text: strings.toastUndone, tone: 'ok' });
          } catch (reason) {
            setFlash({ text: String(reason), tone: 'error' });
          }
        })();
        return;
      }
      if (event.ctrlKey || event.metaKey || event.altKey) return;

      /* With the nudge handle on, the arrows belong to the selected picture
         rather than to page navigation. */
      if (objectNudge && objectSel && !currentPicture) {
        const step = event.shiftKey ? 10 : 2;
        const moves: Record<string, [number, number]> = {
          ArrowLeft: [-step, 0],
          ArrowRight: [step, 0],
          ArrowUp: [0, step],
          ArrowDown: [0, -step],
        };
        const move = moves[event.key];
        if (move) {
          event.preventDefault();
          void nudgeObject(move[0], move[1]);
          return;
        }
      }
      if (pictureNudge && (currentPicture || selectedImage || selectedBox)) {
        const step = event.shiftKey ? 10 : 2;
        const moves: Record<string, [number, number]> = {
          ArrowLeft: [-step, 0],
          ArrowRight: [step, 0],
          ArrowUp: [0, step],
          ArrowDown: [0, -step],
        };
        const move = moves[event.key];
        if (move) {
          event.preventDefault();
          if (currentPicture) {
            void nudgePicture(move[0], move[1]);
          } else if (selectedImage) {
            void nudgeMark('image', selectedImage.id, selectedImage.bbox, move[0], move[1]);
          } else if (selectedBox) {
            void nudgeMark('box', selectedBox.id, selectedBox.bbox, move[0], move[1]);
          }
          return;
        }
      }

      const key = event.key.toLowerCase();
      /* Shift+3 sends "#" on most layouts, so the mode digits are read from the
         physical key too: the palette advertises Shift 1/2/3, and a shortcut that
         does nothing is worse than no shortcut. */
      const digit = /^Digit[123]$/.test(event.code)
        ? event.code.slice(5)
        : key === '1' || key === '2' || key === '3'
          ? key
          : '';
      if (digit) {
        event.preventDefault();
        const slot = Number(digit) - 1;
        /* The digits belong to the pen slots now; the modes moved to Shift. */
        if (event.shiftKey) {
          setMode(slot === 0 ? 'read' : slot === 1 ? 'annotate' : 'edit');
          return;
        }
        useSlot(slot);
        return;
      }
      if (key === 'v' || key === 'p' || key === 't') {
        event.preventDefault();
        setTool(key === 'v' ? 'select' : key === 'p' ? 'pen' : 'text');
        return;
      }
      if (event.key === 'Delete' || event.key === 'Backspace') {
        if (mode === 'edit' && selectedRectId != null) {
          event.preventDefault();
          void deleteSelectedRect();
          return;
        }
        if (selection) {
          event.preventDefault();
          void deleteSelection();
        }
        return;
      }

      /* A field owns its keys. While the inline editor is open the arrows move the
         caret and the page keys belong to the field, not to the document: turning the
         page out from under him on an arrow press is what made the editor unusable
         for anything longer than one line. */
      if (typing) return;

      /* A text selection owns the arrows: he picked what should move, and the arrows
         move that by a step instead of turning the page. Shift is the coarse step. */
      if (textSel && !textEdit && mode === 'edit') {
        const step = event.shiftKey ? 10 : 2;
        const moves: Record<string, [number, number]> = {
          ArrowLeft: [-step, 0],
          ArrowRight: [step, 0],
          ArrowUp: [0, step],
          ArrowDown: [0, -step],
        };
        const move = moves[event.key];
        if (move) {
          event.preventDefault();
          void nudgeSelectionRef.current(move[0], move[1]);
          return;
        }
      }

      /* Shift+O switches what a click can find: words, or pictures and shapes. It is a
         keyboard control until the rail carries a button for it, and it is the one
         switch the two target modes have. */
      if (event.shiftKey && event.key.toLowerCase() === 'o') {
        event.preventDefault();
        setTarget((current) => (current === 'objects' ? 'text' : 'objects'));
        return;
      }

      const rtl = strings.dir === 'rtl';

      switch (event.key) {
        case 'PageDown':
          event.preventDefault();
          goToPage(page + 1);
          break;
        case 'PageUp':
          event.preventDefault();
          goToPage(page - 1);
          break;
        case 'ArrowRight':
          event.preventDefault();
          goToPage(rtl ? page - 1 : page + 1);
          break;
        case 'ArrowLeft':
          event.preventDefault();
          goToPage(rtl ? page + 1 : page - 1);
          break;
        case 'Home':
          event.preventDefault();
          goToPage(0);
          break;
        case 'End':
          event.preventDefault();
          goToPage(doc.page_count - 1);
          break;
        case '+':
        case '=':
          event.preventDefault();
          zoomBy(ZOOM_STEP);
          break;
        case '-':
        case '_':
          event.preventDefault();
          zoomBy(-ZOOM_STEP);
          break;
        case '0':
          event.preventDefault();
          resetZoom();
          break;
        default:
          break;
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    cancelEditor,
    closeSearch,
    compressOpen,
    currentPicture,
    closeStudy,
    elementsOpen,
    studyOpen,
    nudgeMark,
    nudgePicture,
    ocrOpen,
    openFile,
    openVersions,
    paletteOpen,
    pictureNudge,
    picturesOpen,
    rangeOpen,
    selectedBox,
    selectedImage,
    deleteSelectedRect,
    mode,
    selectedRectId,
    deleteSelection,
    doc,
    toolsOpen,
    versionsOpen,
    editor,
    exportOpen,
    /* textSel and textEdit belong here: the arrow branch reads them, and a
       listener bound before the drag was made kept the empty selection it was
       bound with, so the press did nothing. */
    textSel,
    textEdit,
    selection,
    goToPage,
    page,
    resetZoom,
    searchOpen,
    selectedWord,
    settingsOpen,
    strings.dir,
    redoStep,
    togglePanel,
    undoStep,
    useSlot,
    view,
    zoomBy,
  ]);

  /* Ctrl+wheel zooms. The wheel itself never turns a page: scrolling stays
     continuous, and a page boundary just passes by. Turning pages stays on the
     page buttons, PageUp/PageDown and the arrow keys. */
  useEffect(() => {
    const element = scrollerRef.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      zoomBy(event.deltaY > 0 ? -ZOOM_STEP : ZOOM_STEP);
    };
    element.addEventListener('wheel', onWheel, { passive: false });
    return () => element.removeEventListener('wheel', onWheel);
  }, [zoomBy]);

  /* Outside Tauri the mock serves a sample handout, so the browser build can
     be opened and screenshotted without Rust. `?home=1` holds it on the home
     screen instead, for previewing that state. */
  const previewHome = useMemo(
    () => new URLSearchParams(window.location.search).get('home') === '1',
    [],
  );

  useEffect(() => {
    if (!runningInTauri() && !previewHome) void openFile();
  }, [openFile, previewHome]);

  /* ------------------------------------------- pending plan, recents, thumbs */

  /* The plan belongs to a file, not to the session. */
  useEffect(() => {
    setPlan(doc ? loadPlan(doc.file_hash) : EMPTY_PLAN);
    setPlanConfirm(false);
    setPlanExportFailed(false);
    setPageSel([]);
    setSelAnchor(null);
  }, [doc]);

  const planCountNow = planCount(plan);

  const discardPlan = useCallback(() => {
    if (!doc) return;
    savePlan(doc.file_hash, doc.path, EMPTY_PLAN);
    setPlan(EMPTY_PLAN);
    setPlanConfirm(false);
    setPlanExportFailed(false);
    setPageSel([]);
    setSelAnchor(null);
    setFlash({ text: strings.planCleared, tone: 'ok' });
  }, [doc, strings.planCleared]);

  /* Every page operation is one more instruction in the plan; the document on
     screen never changes, and the rail redraws from the projected layout. */
  const commitPlan = useCallback(
    (ops: PlanOp[], sources: PlanSource[]) => {
      if (!doc) return;
      const next: Plan = {
        ops: [...plan.ops, ...ops],
        sources: [...plan.sources, ...sources],
      };
      savePlan(doc.file_hash, doc.path, next);
      setPlan(next);
      setPlanExportFailed(false);
    },
    [doc, plan],
  );

  const slots = useMemo(
    () => (doc ? projectPlan(doc.page_count, plan) : []),
    [doc, plan],
  );

  const slotClick = useCallback(
    (index: number, event: React.MouseEvent<HTMLElement>) => {
      const additive = event.metaKey || event.ctrlKey;
      if (event.shiftKey && selAnchor !== null) {
        const from = Math.min(selAnchor, index);
        const to = Math.max(selAnchor, index);
        const range: number[] = [];
        for (let at = from; at <= to; at += 1) range.push(at);
        setPageSel(range);
        return;
      }
      if (additive) {
        setPageSel((current) =>
          current.includes(index)
            ? current.filter((item) => item !== index)
            : [...current, index].sort((a, b) => a - b),
        );
        setSelAnchor(index);
        return;
      }
      setPageSel([index]);
      setSelAnchor(index);
    },
    [selAnchor],
  );

  const rotateSelection = useCallback(
    (delta: 90 | -90) => {
      if (pageSel.length === 0) return;
      commitPlan(
        pageSel.map((at) => ({ kind: 'rotate' as const, at, delta })),
        [],
      );
    },
    [commitPlan, pageSel],
  );

  const moveSelection = useCallback(
    (delta: -1 | 1) => {
      if (pageSel.length === 0 || !doc) return;
      const last = slots.length - 1;
      /* Walk in the direction of travel so a block of pages keeps its order
         and no page is moved twice. */
      const order = delta === -1 ? [...pageSel] : [...pageSel].reverse();
      const ops: PlanOp[] = [];
      const moved: number[] = [];
      for (const at of order) {
        const to = at + delta;
        if (to < 0 || to > last) {
          moved.push(at);
          continue;
        }
        ops.push({ kind: 'move', from: at, to });
        moved.push(to);
      }
      if (ops.length === 0) return;
      commitPlan(ops, []);
      setPageSel([...new Set(moved)].sort((a, b) => a - b));
    },
    [commitPlan, doc, pageSel, slots.length],
  );

  const deletePages = useCallback(() => {
    if (pageSel.length === 0) return;
    const ops: PlanOp[] = [...pageSel]
      .sort((a, b) => b - a)
      .map((at) => ({ kind: 'delete' as const, at }));
    commitPlan(ops, []);
    setPageSel([]);
    setSelAnchor(null);
  }, [commitPlan, pageSel]);

  const insertBlank = useCallback(() => {
    if (pageSel.length === 0) return;
    const after = Math.max(...pageSel);
    commitPlan([{ kind: 'insert', after }], []);
    setPageSel([after + 1]);
    setSelAnchor(after + 1);
  }, [commitPlan, pageSel]);

  /* Merging is plan state only: the paths and their page counts are recorded
     here, and nothing is read from the files until export. */
  const mergePdfs = useCallback(async () => {
    if (!doc) return;
    try {
      const paths = await pickPdfs();
      if (paths.length === 0) return;
      const sources: PlanSource[] = [];
      const broken: string[] = [];
      for (const [index, path] of paths.entries()) {
        const name = path.split(/[\\/]/).pop() ?? path;
        try {
          const pages = await api.pdfPageCount(path);
          if (!pages || pages < 1) {
            broken.push(name);
            continue;
          }
          sources.push({
            id: `merge-${nowSeconds()}-${index}-${path.length}`,
            path,
            name,
            pages,
          });
        } catch {
          broken.push(name);
        }
      }
      if (broken.length > 0) {
        setError(strings.mergeFailed(broken.join(', ')));
      }
      if (sources.length === 0) return;
      commitPlan(
        sources.map((source) => ({
          kind: 'merge' as const,
          sourceId: source.id,
        })),
        sources,
      );
      setPageSel([]);
      setSelAnchor(null);
      setFlash({ text: strings.mergedFlash(sources.length), tone: 'ok' });
    } catch (reason) {
      setError(String(reason));
    }
  }, [commitPlan, doc, strings.mergeFailed, strings.mergedFlash]);

  /* Rust owns the recent list, but only answers while a document is open, so
     the last answer is cached and shown on a cold start. TODO(recents): a
     session-free `recent_files` would make this cache unnecessary. */
  useEffect(() => {
    if (!doc) return;
    let cancelled = false;
    api
      .recentFiles(8)
      .then((entries) => {
        if (cancelled) return;
        setRecentEntries(entries);
        writeRecentCache(entries);
      })
      .catch(() => {
        /* No session: the cached list stays on screen. */
      });
    return () => {
      cancelled = true;
    };
  }, [doc]);

  /* Remember where he stopped reading, quietly. */
  useEffect(() => {
    if (!doc) return;
    const timer = window.setTimeout(() => {
      void api
        .recordRecent(page, nowSeconds())
        .then(() => api.recentFiles(8))
        .then((entries) => {
          setRecentEntries(entries);
          writeRecentCache(entries);
        })
        .catch(() => undefined);
    }, 700);
    return () => window.clearTimeout(timer);
  }, [doc, page]);

  /* Thumbnails: one request per page, cached by index, thrown away when the
     document changes. The rail asks for a page when it scrolls into view. */
  const thumbQueue = useRef<Set<number>>(new Set());
  const thumbHash = useRef<string>('');

  const requestThumb = useCallback(
    (index: number) => {
      if (!doc) return;
      if (index < 0 || index >= doc.page_count) return;
      if (thumbsRef.current[index] || thumbQueue.current.has(index)) return;
      thumbHash.current = doc.file_hash;
      thumbQueue.current.add(index);
      void api
        .pageThumbnail(index, 120)
        .then((bytes) => {
          if (thumbHash.current !== doc.file_hash) return;
          if (bytes.length < 12) return;
          const blob = new Blob([new Uint8Array(bytes)], { type: 'image/png' });
          thumbsRef.current[index] = URL.createObjectURL(blob);
          setThumbs({ ...thumbsRef.current });
        })
        .catch(() => undefined)
        .finally(() => thumbQueue.current.delete(index));
    },
    [doc],
  );

  useEffect(() => {
    if (!doc) {
      for (const url of Object.values(thumbsRef.current)) {
        URL.revokeObjectURL(url);
      }
      thumbsRef.current = {};
      thumbQueue.current.clear();
      setThumbs({});
      return;
    }
    for (let index = page - 2; index <= page + 2; index += 1) {
      requestThumb(index);
    }
  }, [doc, page, requestThumb]);

  /* ------------------------------------------------------- drag and drop */

  useEffect(() => {
    if (runningInTauri()) {
      let stop: (() => void) | undefined;
      let cancelled = false;
      void import('@tauri-apps/api/webview')
        .then(({ getCurrentWebview }) =>
          getCurrentWebview().onDragDropEvent((event) => {
            const payload = event.payload;
            if (payload.type === 'enter' || payload.type === 'over') {
              setDropActive(true);
              return;
            }
            setDropActive(false);
            if (payload.type === 'drop') {
              const path = payload.paths[0];
              if (path) void openPath(path);
            }
          }),
        )
        .then((unlisten) => {
          if (cancelled) unlisten();
          else stop = unlisten;
        })
        .catch(() => {
          /* No native drag events: the Open button still works. */
        });
      return () => {
        cancelled = true;
        stop?.();
      };
    }

    /* Browser preview: keep the page from navigating to the dropped file.
       Only a drag carrying files is a file being dropped: a folder row dragged
       inside the app is not one, and must not raise the "drop to open" veil or
       open anything. */
    const carriesFiles = (event: DragEvent) =>
      Array.from(event.dataTransfer?.types ?? []).includes('Files');
    const onDragOver = (event: DragEvent) => {
      if (!carriesFiles(event)) return;
      event.preventDefault();
      setDropActive(true);
    };
    const onDragLeave = (event: DragEvent) => {
      if (event.relatedTarget === null) setDropActive(false);
    };
    const onDrop = (event: DragEvent) => {
      if (!carriesFiles(event)) return;
      event.preventDefault();
      setDropActive(false);
      void openPath('mock://handout.pdf');
    };
    window.addEventListener('dragover', onDragOver);
    window.addEventListener('dragleave', onDragLeave);
    window.addEventListener('drop', onDrop);
    return () => {
      window.removeEventListener('dragover', onDragOver);
      window.removeEventListener('dragleave', onDragLeave);
      window.removeEventListener('drop', onDrop);
    };
  }, [openPath]);

  /* --------------------------------------------------------------- derived */

  const notesByPage = useMemo(() => {
    const counts: Record<number, number> = {};
    for (const note of allNotes) {
      const index = note.anchor.page_index;
      counts[index] = (counts[index] ?? 0) + 1;
    }
    return counts;
  }, [allNotes]);

  const tagSuggestions = useMemo(() => {
    const seen = new Set<string>();
    for (const note of allNotes) {
      const tag = note.tag?.trim();
      if (tag) seen.add(tag);
    }
    return [...seen].sort((a, b) => a.localeCompare(b));
  }, [allNotes]);

  const fileName = doc ? doc.path.split(/[\\/]/).pop() ?? doc.path : '';

  /* Recent rows carry their pending count and whether the file is still there.
     A thumbnail is only possible for the open document: page_thumbnail renders
     the current session, not an arbitrary file. TODO(recents): a command that
     renders a closed file's first page, if he wants real thumbnails there. */
  const recentRows: RecentRow[] = recentEntries.map((entry) => ({
    path: entry.path,
    name: entry.display_name,
    pageCount: entry.page_count,
    lastPage: entry.last_page,
    openedAt: entry.last_opened,
    pending: pendingCountFor(entry.path),
    missing: missingPaths.includes(entry.path),
    thumb: doc && entry.path === doc.path ? thumbs[0] : undefined,
  }));
  const hasTextLayer = pageWords ? pageWords.has_text_layer : true;
  const notesOnPage = notes.length;

  return (
    <div
      className="app"
      data-study={study ? 'true' : 'false'}
      data-notes-over={study && prefs.studyNotes === 'over' ? 'true' : 'false'}
      data-notes-side={prefs.notesPanelSide}
    >
      <ResizeHandles />
      {!study && (
      <TopBar
        strings={strings}
        fileName={fileName}
        page={doc ? page + 1 : 0}
        pageCount={doc?.page_count ?? 0}
        notesTotal={allNotes.length}
        zoomPercent={zoomPercent}
        hasDocument={Boolean(doc)}
        busy={busy}
        canZoomIn={zoom < MAX_ZOOM - 0.001}
        canZoomOut={zoom > MIN_ZOOM + 0.001}
        railOpen={prefs.railOpen}
        onToggleRail={() =>
          setPrefs((current) => ({ ...current, railOpen: !current.railOpen }))
        }
        onOpen={() => void openFile()}
        onPrevPage={() => goToPage(page - 1)}
        onNextPage={() => goToPage(page + 1)}
        onZoomIn={() => zoomBy(ZOOM_STEP)}
        onZoomOut={() => zoomBy(-ZOOM_STEP)}
        onZoomReset={resetZoom}
        onOpenSettings={() => setSettingsOpen(true)}
        onStudy={enterStudy}
        canStudy={Boolean(doc)}
        mode={mode}
        onMode={setMode}
      />
      )}

      {!study && planCountNow > 0 && (
        <div className="plan-strip" role="status">
          <Icon name="rotate" />
          <span className="plan-strip__count">
            {strings.pendingChanges(planCountNow)}
          </span>
          <span className="plan-strip__note">{strings.pendingNote}</span>
          {planExportFailed && (
            <span className="plan-strip__warn">{strings.planExportFailed}</span>
          )}
          <span className="spacer" />
          {planConfirm ? (
            <>
              <span className="plan-strip__ask">{strings.discardConfirm}</span>
              <button
                type="button"
                className="btn btn--sm btn--danger"
                onClick={discardPlan}
              >
                {strings.discardPlan}
              </button>
              <button
                type="button"
                className="btn btn--ghost btn--sm"
                onClick={() => setPlanConfirm(false)}
              >
                {strings.discardNo}
              </button>
            </>
          ) : (
            <button
              type="button"
              className="btn btn--sm"
              onClick={() => setPlanConfirm(true)}
            >
              {strings.discardPlan}
            </button>
          )}
        </div>
      )}

      {(error || errorEngine || editError || doc?.hash_warning || tabFellBack) && (
        <div className="notices">
          {editError && (
            <div className="notice-bar" data-tone="error" data-testid="edit-error">
              <Icon name="info" />
              <span className="notice-bar__text">
                <EngineRun text={editError} />
              </span>
              <button
                type="button"
                className="btn btn--ghost btn--sm btn--icon"
                onClick={() =>
                  setTextEdit((current) => (current ? { ...current, error: null } : current))
                }
                aria-label={strings.closeEditor}
              >
                <Icon name="close" />
              </button>
            </div>
          )}
          {(error || errorEngine) && (
            <div className="notice-bar" data-tone="error">
              <Icon name="info" />
              <span className="notice-bar__text">
                {/* Every one of these is the engine's own English sentence, so
                    it is set as its own LTR run inside an Arabic notice. */}
                {error && <EngineRun text={error} />}
                {errorEngine && (
                  <>
                    {error ? ' ' : ''}
                    {errorEngine.lead}
                    <EngineRun text={errorEngine.text} />
                  </>
                )}
              </span>
              <button
                type="button"
                className="btn btn--ghost btn--sm btn--icon"
                onClick={() => setError(null)}
                aria-label={strings.closeEditor}
              >
                <Icon name="close" />
              </button>
            </div>
          )}
          {doc?.hash_warning && (
            <div className="notice-bar" data-tone="warn">
              <Icon name="info" />
              <span className="notice-bar__text">{strings.hashWarning}</span>
              <button
                type="button"
                className="btn btn--ghost btn--sm"
                data-testid="hash-accept"
                onClick={() => {
                  api
                    .hashAccept()
                    .then(() => setDoc((d) => (d ? { ...d, hash_warning: null } : d)))
                    .catch((reason: unknown) => setError(String(reason)));
                }}
              >
                {strings.hashAcceptAction}
              </button>
            </div>
          )}
          {tabFellBack && (
            <div className="notice-bar" data-tone="warn" data-testid="tab-fallback">
              <Icon name="info" />
              <span className="notice-bar__text">{strings.tabLoadFellBack}</span>
              <button
                type="button"
                className="btn btn--ghost btn--sm btn--icon"
                onClick={() => setTabFellBack(false)}
                aria-label={strings.tabLoadDismiss}
                title={strings.tabLoadDismiss}
              >
                <Icon name="close" />
              </button>
            </div>
          )}
        </div>
      )}

      <div className="shell">
        {!study && prefs.railOpen && (
        <Sidebar
          strings={strings}
          lang={lang}
          view={view}
          files={libraryFiles}
          folders={folders}
          openPaths={tabs}
          busy={busy}
          onView={(next) => setView(next)}
          searchOpen={searchOpen}
          panelOpen={prefs.libraryPanelOpen}
          onOpenFile={() => void openFile()}
          onOpenPath={(path) => void openPath(path)}
          onNewFolder={(parentId, name) => void createFolder(parentId, name)}
          onRenameFolder={(id, name) => void renameFolder(id, name)}
          onDeleteFolder={(id) => void deleteFolder(id)}
          onDeleteFolderWithFiles={(id) => void deleteFolderWithFiles(id)}
          onSetFileFolder={(path, folderId) => void setFileFolder(path, folderId)}
          onMoveFolder={(id, parentId) => void moveFolder(id, parentId)}
          onSetFolderPosition={(id, position) => void positionFolder(id, position)}
          onSetFolderStyle={(id, colour, shape) => void styleFolder(id, colour, shape)}
          onSetFolderFavourite={(id, favourite) => void favouriteFolder(id, favourite)}
          noteCounts={Object.fromEntries(
            loadRecents().map((entry) => [entry.path, entry.noteCount]),
          )}
          onRefreshLibrary={() => void refreshLibrary()}
          libraryBusy={libraryFolderBusy}
          libraryNote={libraryNote}
          onPanel={(open) =>
            setPrefs((current) => ({ ...current, libraryPanelOpen: open }))
          }
          onSearch={() => setSearchOpen(true)}
        />
        )}
        <div className="shell__main">
          {view === 'library' && (
            <LibraryScreen
              strings={strings}
              files={libraryFiles}
              touch={libraryTouch}
              folders={folders}
              openPaths={tabs}
              busy={busy}
              onOpenPath={(path) => void openPath(path)}
              onOpenFile={() => void openFile()}
              cloud={cloud}
              cloudBusy={cloudBusy}
              cloudNotice={cloudNotice}
              onCloudRefresh={() => void refreshCloud()}
              onCloudDownloadAll={() => void downloadAllCloud()}
              onCloudDownload={(fileId) => void downloadCloudFile(fileId)}
              onCloudForget={(fileId) => void forgetCloudFile(fileId)}
              onCloudOpen={(path) => void openPath(path)}
              onOpenSettings={() => setSettingsOpen(true)}
            />
          )}
          {!study && tabs.length > 0 && (
            <Tabs
              strings={strings}
              tabs={tabs}
              active={doc?.path ?? null}
              busyPath={tabBusy}
              onSelect={(path) => void openPath(path)}
              onClose={(path) => {
                setTabs((current) => current.filter((item) => item !== path));
                tabSpots.current.delete(path);
                /* A closed tab gives its memory back at once, whichever mode
                   kept it. */
                void api.dropParked(path).catch(() => undefined);
                if (doc?.path === path) void backToLibrary();
              }}
              onOpen={() => void openFile()}
            />
          )}
      <div
        className="body"
        data-ink={Boolean(doc) && mode !== 'read'}
        data-rail={Boolean(doc) && mode !== 'read' && !study}
      >
        {tabBusy && (
          <div className="tab-loading" role="status" aria-live="polite">
            <span className="tab-loading__pill">
              <Icon name="spinner" className="spin" />
              <span>{strings.tabLoadWorking}</span>
            </span>
          </div>
        )}
        {doc && mode !== 'read' && !study && (
          <ThumbRail
            strings={strings}
            doc={doc}
            page={page + 1}
            notesByPage={notesByPage}
            thumbs={thumbs}
            slots={slots}
            sources={plan.sources}
            editing={mode === 'edit'}
            selection={mode === 'edit' ? pageSel : []}
            onNavigate={goToPage}
            onSlotClick={slotClick}
            onNeed={requestThumb}
            onMerge={() => void mergePdfs()}
          />
        )}

        {doc && mode === 'edit' && pageSel.length > 0 && (
          <PageActions
            strings={strings}
            count={pageSel.length}
            onRotate={rotateSelection}
            onMove={moveSelection}
            onInsert={insertBlank}
            onDelete={deletePages}
            onClear={() => {
              setPageSel([]);
              setSelAnchor(null);
            }}
          />
        )}
        {doc && mode !== 'read' && view === 'document' && !settingsOpen && !study && (
          <Palette
            strings={strings}
            tool={tool}
            penKind={penKind}
            pens={prefs.pens}
            slots={prefs.slots}
            recentColours={prefs.recentColours}
            activeSlot={prefs.activeSlot}
            spot={prefs.palette}
            target={target}
            onTarget={setTarget}
            coverArmed={mode === 'edit' && editOp === 'cover'}
            imageArmed={mode === 'edit' && editOp === 'image' && pendingImage !== null}
            onTool={(next) => {
              setTool(next);
              if (next === 'select') setEditOp(null);
            }}
            onKind={(kind) => setPenKind(kind)}
            onColour={pickColour}
            onSize={(size) => {
              const next = clampSize(penKind, size);
              setPen(penKind, { size: next });
              restyleSelected(activePen.colour, next, activePen.opacity);
            }}
            onOpacity={(opacity) => {
              setPen(penKind, { opacity });
              restyleSelected(activePen.colour, activePen.size, opacity);
            }}
            onTip={(tip) => {
              /* One update, with the tip's own kind: the tip sets the kind,
                 the width and the transparency together. */
              setPenKind(tip.kind);
              setPen(tip.kind, {
                size: clampSize(tip.kind, tip.size),
                opacity: tip.opacity,
              });
              setTool('pen');
              setPrefs((current) => ({ ...current, activeSlot: null }));
            }}
            onSlot={useSlot}
            onAssignSlot={assignSlot}
            onMove={movePalette}
            onNote={() => {
              setTool('select');
              setEditOp(null);
              setPrefs((current) =>
                current.notesPanelOpen ? current : { ...current, notesPanelOpen: true },
              );
              setFlash({ text: strings.toolPenHint, tone: 'ok' });
            }}
            onCover={() => {
              if (mode !== 'edit') setMode('edit');
              setEditOp('cover');
              setTool('select');
            }}
            onImage={() => {
              if (mode !== 'edit') setMode('edit');
              setEditOp('image');
              setTool('select');
              void pickImage().then((path) => {
                setPendingImage(path);
              });
            }}
          />
        )}

        <PageStage
          strings={strings}
          lang={lang}
          doc={doc}
          page={page + 1}
          zoom={zoom}
          pages={pageCache}
          recents={recentRows}
          dropActive={dropActive}
          busy={busy}
          scrollRef={scrollerRef}
          scrollTo={scrollTo}
          onCurrentPage={handleCurrentPage}
          onRange={handleRange}
          onPageWidth={setPagePixelWidth}
          onWordClick={handleWordClick}
          target={target}
          onObjectClick={
            target === 'objects' ? (index, x, y) => void pickObject(index, x, y) : undefined
          }
          onMarkerClick={handleMarkerClick}
          onOpen={() => void openFile()}
          onOpenRecent={(recent) => void openPath(recent.path)}
          onForgetRecent={(recent) => void forget(recent.path)}
          mode={mode}
          searchHit={searchHit}
          coverArmed={mode === 'edit' && editOp === 'cover'}
          imageArmed={mode === 'edit' && editOp === 'image' && pendingImage !== null}
          selectedRectId={selectedRectId}
          wordPickArmed={picking}
          onAddRect={(index, bbox) => void addRect(index, bbox)}
          onAddImage={(index, bbox) => void addImage(index, bbox)}
          onSelectRect={(index, id) => {
            setPage(index);
            setSelectedRectId(id);
          }}
          tool={tool}
          selection={selection}
          textSel={textSel}
          onSelectStart={selectStart}
          onContextMenu={openMenu}
          edit={
            textEdit
              ? {
                  page: textEdit.page,
                  rect: textEdit.rect,
                  fontPoints: textEdit.fontPoints,
                  fontFamily: textEdit.fontFamily,
                  fontWeight: textEdit.fontWeight,
                  fontStyle: textEdit.fontStyle,
                  caret: textEdit.caret,
                  focusKey: textEdit.serial,
                  value: textEdit.value,
                  busy: textEdit.busy,
                  clearing: textEdit.clearing,
                  multiline: textEdit.multiline,
                  patchUrl: textEdit.patchUrl,
                  patchBox: textEdit.patchBox,
                }
              : null
          }
          onEditEdgeArrow={(step, caret) => void stepTextEdit(step, caret)}
          onEditChange={(value, deleting) => {
            const box = editBox.current;
            if (!box || box.clearing) return;
            const shrink = value.length < box.value.length;
            const clearing = deleting && shrink && value === '' && !box.staleRanges;
            setTextEdit({ ...box, value, clearing });
            /* Only a deletion is written as it happens. A shorter value is not a
               deletion: replacing a whole word with one letter is shorter, and writing
               that letter over the word mid-word left the old letters on the page with
               the new text written around them. A replacement is composed and written
               when he finishes it. */
            if (deleting && shrink && (value.trim() || clearing)) commitTextEdit(true, value, true);
          }}
          onEditCommit={() => void commitTextEdit()}
          onEditCancel={() => void cancelTextEdit()}
          onSelectExtend={selectExtend}
          onBoxWidthDrag={onBoxWidthDrag}
          onBoxWidthRelease={onBoxWidthRelease}
          onSelectClear={selectClear}
          inkColour={inkColour.rgb}
          inkWidth={inkWidth}
          selectedWord={selectedWord}
          selectedNoteId={selectedNoteId}
          hoveredNoteId={hoverNoteId}
          pictureBox={
            target === 'objects'
              ? picturesOpen && currentPicture
                ? currentPicture.bbox
                : objectSel && objectSel.page === page
                  ? objectSel.bbox
                  : null
              : null
          }
          picturePage={
            target === 'objects'
              ? picturesOpen && currentPicture
                ? page
                : objectSel && objectSel.page === page
                  ? page
                  : null
              : null
          }
          elementStrip={elementStrip}
          onPictureMove={(dx, dy) => {
            /* The drag arrives in screen space, where y runs down; the engine
               moves in page space, where y runs up. Handing the screen delta
               straight over moved every object the opposite way to the mouse. */
            if (picturesOpen && currentPicture) void movePicture(dx, dy);
            else if (objectSel) void moveObject(dx, -dy);
          }}
          onSelectMark={(index, next) => {
            setPage(index);
            setSelection(next);
          }}
          onAddStroke={(index, points) => void addStroke(index, points)}
          onAddBox={(index, bbox, text) => void addBox(index, bbox, text)}
          onUpdateBox={(index, id, text, bbox) => void updateBox(index, id, text, bbox)}
          openBoxId={boxToEdit}
          onOpenedBox={() => setBoxToEdit(null)}
          onEditingChange={setEditingBoxId}
          ocrRecognised={ocrRecognisedPages}
        />

        {doc && mode !== 'read' && !prefs.notesPanelOpen && (
          <button
            type="button"
            className="panel-handle"
            data-side={prefs.notesPanelSide}
            onClick={togglePanel}
            aria-label={strings.toggleNotesPanel(false)}
            title={strings.toggleNotesPanel(false)}
          >
            <Icon name="note" />
          </button>
        )}

        {picturesOpen && doc && (
          <PicturesPanel
            strings={strings}
            pictures={pictures}
            selected={picturePick}
            busy={pictureBusy}
            onSelect={setPicturePick}
            onReplace={() => void replacePicture()}
            sharedFormNote={
              picturesOpen && currentPicture?.in_form ? strings.picturesSharedForm : null
            }
            onDelete={() => void deletePicture()}
            onClose={() => setPicturesOpen(false)}
          />
        )}

        <div
          className="panel-col"
          data-open={(prefs.notesPanelOpen || study) && Boolean(doc)}
          data-side={prefs.notesPanelSide}
          data-over={study && prefs.studyNotes === 'over' ? 'true' : 'false'}
        >
          <div className="panel-col__inner">
            <NotesPanel
              strings={strings}
              lang={lang}
              page={doc ? page + 1 : 1}
              notes={notes}
              selectedNoteId={selectedNoteId}
              hasTextLayer={hasTextLayer}
              editor={editor}
              tagSuggestions={tagSuggestions}
              busy={busy}
              onSelectNote={selectNote}
              onStartEdit={startEdit}
              onDeleteNote={(note) => void removeNote(note)}
              onOpenStudy={() => void openStudy()}
              onKindChange={setEditorKind}
              onBodyChange={setEditorBody}
              onTagChange={setEditorTag}
              onSave={() => void saveEditor()}
              onCancelEditor={cancelEditor}
              onClose={togglePanel}
              studyMode={study}
              studyNotes={prefs.studyNotes}
              onStudyNotes={(where) =>
                setPrefs((current) => ({ ...current, studyNotes: where }))
              }
              picking={picking}
              onHover={setHoverNoteId}
              onPickWord={() => {
                setPicking(true);
                if (!prefs.notesPanelOpen) {
                  setPrefs((current) => ({ ...current, notesPanelOpen: true }));
                }
              }}
            />
          </div>
        </div>
      </div>
        </div>
      </div>

      {searchOpen && (
        <SearchPanel
          strings={strings}
          query={searchQuery}
          hits={searchHits}
          scope={searchScope}
          onScope={setSearchScope}
          report={searchReport}
          library={libraryReport}
          libraryBusy={libraryBusy}
          onPickLibrary={(file, hit) => void pickLibraryHit(file, hit)}
          searching={searching}
          activeIndex={activeHit}
          onQuery={setSearchQuery}
          onPick={pickHit}
          onClose={closeSearch}
        />
      )}

      {prefs.favouritesOpen && view === 'document' && !settingsOpen && mode !== 'read' && (
        <FavouritesBar
          strings={strings}
          favourites={prefs.favourites}
          spot={prefs.favouritesSpot}
          onLoad={loadFavourite}
          onSave={saveFavourite}
          onDelete={deleteFavourite}
          onMove={moveFavourites}
          onHide={hideFavourites}
        />
      )}

      {menu && (
        <ContextMenu
          x={menu.x}
          y={menu.y}
          label={strings.selectionActions}
          onClose={() => setMenu(null)}
          items={menuItems(menu.word != null)}
        />
      )}

      {textSel && mode === 'edit' && !textEdit && (
        <TextStyleBar
          strings={strings}
          colour={selStyle.color}
          size={selStyle.fontSize}
          sizeBase={selRuns.length > 0 ? selRuns[0].style.fontSize : 10.3}
          docColours={docSwatches}
          busy={styleBusy}
          anchorX={barAt ? barAt.x : 320}
          anchorY={barAt ? barAt.y : 96}
          onColour={(hex) => void applyTextStyle({ colorHex: hex })}
          onSize={(points) => void applyTextStyle({ fontSize: points })}
          onClose={() => setTextSel(null)}
        />
      )}

      {textSel ? (
        <BoxPanel
          strings={strings}
          lang={prefs.lang}
          text={selectionText(pageCache[textSel.page]?.words ?? [], textSel)}
          lines={textSel.bands.length}
          faces={faces}
          facesKnown={false}
          growth={prefs.boxGrowth}
          onGrowth={(next) => {
            setPrefs((current) => ({ ...current, boxGrowth: next }));
            if (next === 'grow') growBox();
          }}
          onAddText={() => {
            setMode('annotate');
            setTool('text');
            setTextSel(null);
          }}
          tableReason={strings.boxPanelTableMissing}
          imageReason={strings.boxPanelImageMissing}
          onSave={onBoxWidthRelease}
          busy={false}
          onClose={() => setTextSel(null)}
        />
      ) : null}

      {textSel && barAt && mode !== 'edit' && (
        <SelectionBar anchor={selectionAnchor} label={strings.selectionActions}>
          <button type="button" className="selbar__btn" onClick={copySelection}>
            {strings.copySelection}
          </button>
          <button
            type="button"
            className="selbar__btn"
            onClick={() => void highlightSelection()}
          >
            {strings.highlightSelection}
          </button>
          <button
            type="button"
            className="selbar__btn"
            onClick={() => noteFromSelection('note')}
          >
            {strings.noteSelection}
          </button>
          <button
            type="button"
            className="selbar__btn"
            onClick={() => noteFromSelection('question')}
          >
            {strings.questionSelection}
          </button>
          {(
            <>
              <span className="selbar__label">{strings.boxWidthRule}</span>
              {/* Grow comes back with the write that lands; see the note in BoxPanel. */}
              <button
                type="button"
                className="selbar__btn"
                aria-pressed={prefs.boxGrowth === 'wrap'}
                onClick={() => setPrefs((current) => ({ ...current, boxGrowth: 'wrap' }))}
              >
                {strings.boxWrap}
              </button>
            </>
          )}
          <button
            type="button"
            className="selbar__btn selbar__btn--ghost"
            onClick={() => setTextSel(null)}
            aria-label={strings.clearSelection}
          >
            <Icon name="close" />
          </button>
        </SelectionBar>
      )}

      {!study && (
      <StatusBar
        strings={strings}
        hasDocument={Boolean(doc)}
        busy={busy}
        hashWarning={Boolean(doc?.hash_warning)}
        flash={compressOpen ? null : flash}
        hint={
          mode === 'read'
            ? strings.modeReadHint
            : mode === 'edit'
              ? strings.modeEditHint
              : tool === 'pen'
                ? strings.toolPenHint
                : tool === 'text'
                  ? strings.toolTextHint
                  : strings.toolSelectHint
        }
        commands={documentCommands({
          strings,
          busy,
          exportBlocked: planCountNow > 0 && planExportFailed,
          exportBlockedReason: strings.planExportFailed,
          picturesOpen,
          versionsOpen,
          ocrOpen,
          ocrNeedsHere: ocrStatus?.pages[page]?.state === 'NeedsOcr',
          ocrAvailable: ocrReadiness?.available ?? false,
          ocrReason: ocrReadiness?.reason ?? null,
          onPictures: () => setPicturesOpen((open) => !open),
          onVersions: () => void openVersions(),
          onOcr: () => setOcrOpen(true),
          onPageTools: () => {
            setToolsOutcome(null);
            setToolsOpen(true);
          },
          onCompress: () => {
            setCompressOutcome(null);
            setCompressOpen(true);
          },
          onExport: () => setExportOpen(true),
        })}
      />
      )}

      {study && (
        <div className="study-controls" role="toolbar" aria-label={strings.studyMode}>
          <ViewControls
            strings={strings}
            page={doc ? page + 1 : 0}
            pageCount={doc?.page_count ?? 0}
            zoomPercent={zoomPercent}
            hasDocument={Boolean(doc)}
            mode={mode}
            onMode={setMode}
            showModes={false}
            canZoomIn={zoom < MAX_ZOOM - 0.001}
            canZoomOut={zoom > MIN_ZOOM + 0.001}
            onPrevPage={() => goToPage(page - 1)}
            onNextPage={() => goToPage(page + 1)}
            onZoomIn={() => zoomBy(ZOOM_STEP)}
            onZoomOut={() => zoomBy(-ZOOM_STEP)}
            onZoomReset={resetZoom}
          />
          <button
            type="button"
            className="study-controls__exit"
            onClick={leaveStudy}
            aria-label={strings.studyExit}
            title={strings.studyExit}
          >
            <Icon name="close" />
          </button>
        </div>
      )}

      {dropActive && (
        <div className="drop-veil" aria-hidden="true">
          <div className="drop-veil__card">
            <Icon name="folder" />
            <span className="drop-veil__title">{strings.dropVeilTitle}</span>
          </div>
        </div>
      )}

      <VersionsSheet
        open={versionsOpen}
        strings={strings}
        lang={lang}
        fileName={fileName}
        versions={versions}
        busy={versionBusy}
        pending={versionPending}
        last={versionLast}
        onClose={() => {
          setVersionsOpen(false);
          setVersionPending(null);
        }}
        onAsk={setVersionPending}
        onRestore={(version) => void restoreVersion(version)}
      />

      <StudySheet
        open={studyOpen}
        strings={strings}
        entries={studyEntries}
        loading={studyLoading}
        filter={studyFilter}
        onFilter={setStudyFilter}
        onJump={jumpToStudy}
        onExport={() => void exportStudy()}
        exportBusy={studyExportBusy}
        exportNote={studyExportNote}
        onClose={closeStudy}
      />

      <ElementsSheet
        open={elementsOpen}
        strings={strings}
        groups={elementGroups}
        loading={elementLoading}
        onJump={jumpToElement}
        onClose={() => setElementsOpen(false)}
      />

      <RangeExportSheet
        open={rangeOpen}
        strings={strings}
        fileName={fileName}
        pageCount={doc?.page_count ?? 0}
        first={rangeFirst}
        last={rangeLast}
        notes={rangeNotes}
        notesPath={rangeNotesPath}
        busy={rangeBusy}
        report={rangeReport}
        notesFailed={rangeNotesFailed}
        error={rangeError}
        onFirst={(value) => setRangeFirst(Number.isFinite(value) ? Math.max(1, value) : 1)}
        onLast={(value) =>
          setRangeLast(
            Number.isFinite(value) ? Math.min(doc?.page_count ?? 1, Math.max(1, value)) : 1,
          )
        }
        onNotes={setRangeNotes}
        onPickNotesPath={() => {
          void (async () => {
            const picked = await pickExportPath(
              `${doc?.path.replace(/\.pdf$/i, '') ?? 'handout'}-notes.txt`,
            );
            if (picked) setRangeNotesPath(picked);
          })();
        }}
        onRun={() => void runRangeExport()}
        onClose={() => setRangeOpen(false)}
      />

      <CommandPalette
        open={paletteOpen}
        strings={strings}
        commands={commands}
        onClose={() => setPaletteOpen(false)}
      />

      <PptxSheet
        open={pptAsk !== null}
        strings={strings}
        fileName={pptAsk ? (pptAsk.path.split(/[\\/]/).pop() ?? pptAsk.path) : ''}
        status={pptAsk?.status ?? null}
        progress={pptProgress}
        error={pptError}
        onInstall={startPptInstall}
        onCancel={cancelPptInstall}
        onClose={closePptAsk}
      />

      <OcrSheet
        open={ocrOpen}
        strings={strings}
        fileName={fileName}
        pageCount={doc?.page_count ?? 0}
        currentPage={page}
        busy={ocrBusy}
        status={ocrStatus?.pages ?? null}
        readiness={ocrReadiness}
        languages={ocrLanguages}
        progress={ocrProgress}
        last={ocrLast}
        lastPage={ocrLastPage}
        onLanguages={setOcrLanguages}
        onRunPage={() => void runOcrPage()}
        onRunDocument={() => void runOcrDocument()}
        onClose={() => setOcrOpen(false)}
      />

      <PageToolsSheet
        open={toolsOpen}
        strings={strings}
        fileName={fileName}
        pageCount={doc?.page_count ?? 0}
        currentPage={page + 1}
        busy={toolsBusy}
        outcome={toolsOutcome}
        source={toolsSource}
        onPickSource={() => {
          void (async () => {
            const picked = await pickPdfs();
            if (picked.length > 0) setToolsSource(picked[0]);
          })();
        }}
        onClose={() => setToolsOpen(false)}
        onRun={(tool, input) => void runPageTool(tool, input)}
      />

      <CompressSheet
        open={compressOpen}
        strings={strings}
        fileName={fileName}
        preset={compressPreset}
        busy={compressBusy}
        outcome={compressOutcome}
        onPreset={setCompressPreset}
        onClose={() => setCompressOpen(false)}
        onConfirm={() => void runCompress()}
        before={compressBefore}
        onRestore={() => {
          setCompressOpen(false);
          void openVersions();
        }}
      />

      {settingsOpen && (
        <SettingsScreen
          removedFiles={removedFiles}
          missingPaths={missingPaths}
          onRestoreFile={(path) => void restoreFile(path)}
          libraryFolder={libraryFolder}
          libraryState={libraryState}
          libraryBusy={libraryFolderBusy}
          onPickFolder={() => void chooseLibraryFolder()}
          onClearFolder={() => void clearLibraryFolder()}
          onRefreshFolder={() => void refreshLibrary()}
          strings={strings}
          lang={lang}
          theme={prefs.theme}
          version={appVersion}
          onBack={() => setSettingsOpen(false)}
          onLangChange={setLang}
          onThemeChange={setTheme}
          notesPanelSide={prefs.notesPanelSide}
          onNotesPanelSide={(side) =>
            setPrefs((current) => ({ ...current, notesPanelSide: side }))
          }
          favouritesOpen={prefs.favouritesOpen}
          onFavouritesOpen={(open) =>
            setPrefs((current) => ({ ...current, favouritesOpen: open }))
          }
          tabLoad={prefs.tabLoad}
          onTabLoad={chooseTabLoad}
          pictureMove={prefs.pictureMove}
          onPictureMove={(mode) => setPrefs((current) => ({ ...current, pictureMove: mode }))}
          cloud={cloud}
          cloudBusy={cloudBusy !== null}
          cloudError={cloudError}
          driveLink={driveLink}
          onDriveLinkChange={setDriveLink}
          onDriveConnect={() => void connectDrive()}
          onDriveDisconnect={() => {
            setDriveLink('');
            void disconnectDrive();
          }}
          onDriveAuto={(on) => void setDriveAuto(on)}
          driveKey={driveKey}
          onDriveKeyChange={setDriveKey}
          onDriveKeySave={() => void saveDriveKey()}
          onDriveKeyClear={() => void clearDriveKey()}
        />
      )}

      <ExportSheet
        open={exportOpen}
        strings={strings}
        fileName={fileName}
        notesOnPage={notesOnPage}
        notesTotal={allNotes.length}
        busy={busy}
        blocked={planCountNow > 0 && planExportFailed}
        blockedReason={strings.planExportFailed}
        onClose={() => setExportOpen(false)}
        onConfirm={() => void confirmExport()}
      />
    </div>
  );
}
