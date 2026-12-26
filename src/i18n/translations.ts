import type { NoteKind } from '../bridge';

/**
 * Every user-visible string in the app, in one table. Components never hold
 * literal copy: they read `strings.<key>`, so adding a language is one object.
 *
 * Arabic uses an Egyptian voice to match the app's voice, and plural
 * forms follow the Arabic counting rules (0 / 1 / 2 / 3-10 / 11+).
 */
export type UiLang = 'en' | 'ar';

export interface UiStrings {
  dir: 'ltr' | 'rtl';

  /* top bar */
  openPdf: string;
  openPdfAria: string;
  exportNotes: string;
  exportNotesAria: string;
  pageOf: (current: number, total: number) => string;
  pagesAndNotes: (pages: number, notes: number) => string;
  railToggle: (open: boolean) => string;
  recentHeading: string;
  railSearch: string;
  textStyleTitle: string;
  textColourLabel: string;
  textSizeLabel: string;
  textMixed: string;
  textMoreColours: string;
  textSizeUp: string;
  textSizeDown: string;
  textHexLabel: string;
  textApplyColour: string;
  textStyleDone: (runs: number) => string;
  studyMode: string;
  /* the PowerPoint converter */
  pptxTitle: string;
  pptxLead: (file: string) => string;
  pptxSizeLabel: string;
  pptxDiskLabel: string;
  pptxOnceLabel: string;
  pptxOnceValue: string;
  pptxLicenceLabel: string;
  pptxKeepsWorking: string;
  pptxDownload: string;
  pptxResumeAction: string;
  pptxResume: (size: string) => string;
  pptxNotNow: string;
  pptxCancel: string;
  pptxDownloading: string;
  pptxVerifying: string;
  pptxExtracting: string;
  pptxUnavailable: string;
  pptxFailed: string;
  pptxSizeUnknown: string;
  pptxUnitMb: string;
  pptxUnitGb: string;
  compressTitle: string;
  compressSubtitle: string;
  compressSmallest: string;
  compressBalanced: string;
  compressQuality: string;
  compressDefault: string;
  compressRewritten: (size: string) => string;
  quickLook: string;
  peekOpen: string;
  peekClose: string;
  peekPages: (pages: number) => string;
  peekNotes: (count: number) => string;
  compressRun: string;
  compressWorking: string;
  compressDone: (percent: number, pages: number) => string;
  compressRefusedTitle: string;
  compressRefusedHint: string;
  compressAction: string;
  editAcrossRuns: string;
  studyExit: string;
  studyNotesLabel: string;
  studyNotesSide: string;
  studyNotesOver: string;
  filterFiles: string;
  fileDone: string;
  filePartWay: string;
  pageShort: (current: number, total: number) => string;
  previousPage: string;
  nextPage: string;
  zoomIn: string;
  zoomOut: string;
  zoomReset: string;
  zoomAria: (percent: number) => string;
  toggleNotesPanel: (open: boolean) => string;
  toggleLibraryPanel: (open: boolean) => string;
  openSettings: string;

  /* notes panel */
  notesPanelTitle: string;
  notesPanelSubtitle: (page: number) => string;
  notesCount: (count: number) => string;
  notesEmptyTitle: (page: number) => string;
  notesEmptyBody: string;
  clickWordHint: string;
  noTextLayerNotice: string;
  closePanel: string;

  /* note cards */
  editNoteAria: (anchor: string) => string;
  deleteNoteAria: (anchor: string) => string;
  confirmRemove: string;
  confirmRemoveBody: string;
  confirmNo: string;
  edit: string;
  delete: string;

  /* editor */
  newNoteOn: string;
  editNoteOn: string;
  addNote: string;
  editNoteLabel: string;
  kindGroupAria: string;
  kindLockedHint: string;
  bodyPlaceholder: string;
  tagLabel: string;
  tagPlaceholder: string;
  tagSuggestionsAria: string;
  save: string;
  cancel: string;
  closeEditor: string;
  emptyBodyError: string;

  /* feedback */
  toastSaved: string;
  toastUpdated: string;
  toastRemoved: string;
  toastExported: (notes: number, pages: number) => string;

  /* status bar */
  statusNoDoc: string;
  statusNotesPage: (count: number) => string;
  statusNotesTotal: (count: number) => string;
  statusZoom: (percent: number) => string;
  statusHint: string;
  keyWheel: string;
  compressSettingRan: (name: string, dpi: number, quality: number) => string;
  compressKeeps: string;
  compressDetails: string;
  pageToolsTitle: string;
  pageToolsSubtitle: string;
  pageToolsAction: string;
  /* OCR: the text layer a scan is missing. */
  ocrAction: string;
  ocrTitle: string;
  ocrSubtitle: string;
  ocrLanguage: string;
  ocrLangBoth: string;
  ocrLangEng: string;
  ocrLangAra: string;
  ocrThisPage: string;
  ocrWholeDoc: string;
  ocrStateHasText: string;
  ocrStateRecognised: string;
  ocrStateNeeds: string;
  ocrBadge: string;
  ocrHereNeeds: string;
  ocrWritesLayer: string;
  ocrNoStop: string;
  ocrPageOf: (page: number) => string;
  ocrNeeds: (count: number) => string;
  ocrHas: (count: number) => string;
  ocrRecognisedCount: (count: number) => string;
  ocrRunPage: (page: number, total: number) => string;
  ocrRunCounts: (done: number, total: number, recognised: number, failed: number) => string;
  ocrSummary: (recognised: number, skipped: number, failed: number) => string;
  ocrFailedPage: (page: number) => string;
  ocrPageDone: (words: number) => string;
  ocrPageAlreadyText: string;
  ocrPageAlreadyRecognised: string;
  ocrPageFailed: string;
  ocrRunning: string;
  paletteTitle: string;
  palettePlaceholder: string;
  paletteEmpty: string;
  paletteHint: string;
  commandExport: string;
  rangeTitle: string;
  rangeSubtitle: string;
  rangeFrom: string;
  rangeTo: string;
  rangePages: (count: number) => string;
  rangeOutside: (pageCount: number) => string;
  rangeNotesTitle: string;
  rangeNotesEmbedded: string;
  rangeNotesSeparate: string;
  rangeNotesEmbeddedHint: string;
  rangeNotesSeparateHint: string;
  rangeNoNotesPath: string;
  rangePickNotesPath: string;
  rangeDone: (pages: number) => string;
  rangeWritten: (size: string, embedded: number, file: string | null) => string;
  rangeSkipped: (
    notes: number,
    strokes: number,
    boxes: number,
    rects: number,
    images: number,
  ) => string;
  rangeNotesFailedTitle: string;
  rangeNotesFailedBody: string;
  rangeRefusedTitle: string;
  rangeFootNote: string;
  rangeRun: string;
  rangeWorking: string;

  compressChanges: string;
  compressCurrentSize: (size: string) => string;
  picturesReplace: string;
  picturesSharedForm: string;
  picturesNudge: string;
  elementsTitle: string;
  elementsSubtitle: string;
  elementsEmpty: string;
  elementsLoading: (done: number, total: number) => string;
  elementsCount: (count: number) => string;
  elementKindPicture: string;
  elementKindImage: string;
  elementKindBox: string;
  elementKindCover: string;

  /* the whole document as one list */
  /** The button and the palette command that open it. */
  studyAction: string;
  studyTitle: string;
  studySubtitle: string;
  studyFilterKind: string;
  studyAllKinds: string;
  studyKindInk: string;
  studyKindBox: string;
  studyKindCover: string;
  studyKindPicture: string;
  studyTagLabel: string;
  studyTagAll: string;
  studyExamOnly: string;
  studyLoading: (done: number, total: number) => string;
  studyEmpty: string;
  studyNoMatch: string;
  studyPage: (page: number) => string;
  studyMore: (left: number) => string;
  studyCount: (shown: number, total: number) => string;
  studyExport: string;
  studyExportBusy: string;
  studyExportDone: (notes: number) => string;
  elementPicture: (n: number) => string;
  elementImage: (n: number) => string;
  elementTextBox: (n: number) => string;
  elementCover: (n: number) => string;
  elementPlaced: string;
  secLibrary: string;
  libraryFolderNone: string;
  libraryFolderChoose: string;
  libraryFolderChange: string;
  libraryFolderClear: string;
  libraryRefresh: string;
  libraryRefreshing: string;
  libraryRefreshReadout: (imported: number, known: number, skipped: number) => string;
  libraryStatusMissing: string;
  libraryStatusNotFolder: string;
  libraryStatusUnreadable: string;
  libraryHint: string;
  searchScopeTitle: string;
  searchScopeDocument: string;
  searchScopeLibrary: string;
  searchingLibrary: string;
  searchLibrarySummary: (matches: number, files: number) => string;
  searchKindNote: string;
  searchTruncated: string;
  searchTruncatedCount: (total: number) => string;
  searchFailures: (count: number) => string;
  searchNoResultsNoText: (pages: number) => string;
  spotTop: string;
  spotMiddle: string;
  spotBottom: string;
  spotLeft: string;
  spotCentre: string;
  spotRight: string;

  picturesReplaced: string;
  /** Edit mode: the page object under a click that was not on a word. */
  objectDeleted: string;
  objectCopied: string;
  objectDuplicate: string;
  compressKeptOriginal: string;
  compressRestoreOriginal: string;
  versionsAction: string;
  versionsTitle: string;
  versionsSubtitle: string;
  versionsEmpty: string;
  versionsEmptyRename: string;
  versionsCurrent: string;
  versionsNoNotes: string;
  versionsWithNotes: string;
  versionsRestore: string;
  versionsConfirmTitle: (when: string) => string;
  versionsConfirmBody: string;
  versionsConfirmGo: string;
  versionsRestoring: string;
  versionsDone: string;
  versionsEngineLead: string;
  versionsChecks: (count: number) => string;
  versionsPages: (count: number) => string;
  versionsNotes: (count: number) => string;
  versionsChecked: string;
  versionsNoRoom: string;
  versionsReplacedUnreadable: string;
  versionsClose: string;
  versionsFootNote: string;
  versionsSize: (text: string) => string;
  ocrEngineLead: string;
  ocrUnavailable: string;
  ocrPartial: string;
  toolRotate: string;
  toolRotateHint: string;
  toolDelete: string;
  toolDeleteHint: string;
  toolReorder: string;
  toolReorderHint: string;
  toolExtract: string;
  toolExtractHint: string;
  toolSplit: string;
  toolSplitHint: string;
  toolInsert: string;
  toolInsertHint: string;
  pagesLabel: string;
  pagesHint: string;
  orderLabel: string;
  orderHint: (pageCount: number, given: number) => string;
  degreesLabel: string;
  splitAtLabel: string;
  splitAtHint: (pageCount: number) => string;
  sourceLabel: string;
  sourceNone: string;
  sourcePick: string;
  toolRun: string;
  toolRunning: string;
  toolDone: (pages: number, outputs: string) => string;
  toolWarnings: (warnings: string[]) => string;
  /** What followed a page and what did not. Only the non-zero ones are shown. */
  toolCarryCame: (count: number) => string;
  toolCarryLeft: (count: number) => string;
  toolCarryApproximate: (count: number) => string;
  toolRefused: string;
  toolKeepsOriginal: string;
  rotateWordsWarning: (pages: string) => string;
  picturesTitle: string;
  picturesNone: string;
  picturesRow: (index: number) => string;
  picturesHint: string;
  picturesInForm: string;
  picturesInline: string;
  picturesAction: string;
  pictureMoved: string;
  pictureDeleted: string;
  pictureCovered: string;
  compressTradeSmallest: string;
  compressTradeBalanced: string;
  compressTradeQuality: string;
  compressActualSize: string;
  compressSaved: string;
  compressSavedTo: string;
  compressNotSmaller: string;
  compressSaves: (size: string, percent: number) => string;
  compressAgain: string;
  compressBack: string;
  peekMeta: (size: string, pages: number, notes: number) => string;
  notesAddNote: string;
  notesPickPrompt: string;
  deleteLeftGap: string;
  deleteCovered: string;
  /** The words the engine actually removed, so a wrong span is visible at once. */
  deleteRemoved: (text: string) => string;
  nudgeMoved: (blocks: number, points: number, marks: number, staying: number) => string;
  nudgeMarksDisagree: string;
  nudgeOverlap: (words: number) => string;
  nudgeNothing: string;
  editCovered: string;
  editCoveredArabic: string;

  /* home screen */
  homeTitle: string;
  homeBody: string;
  dropTitle: string;
  dropHint: string;
  recentsTitle: string;
  recentPages: (count: number) => string;
  forgetRecent: string;
  dropVeilTitle: string;

  /* document state */
  noDocumentTitle: string;
  noDocumentBody: string;
  noDocumentHint: string;
  loadingPage: string;
  hashWarning: string;
  hashAcceptAction: string;

  /* settings */
  settingsTitle: string;
  settingsSubtitle: string;
  closeSettings: string;
  tipPencil: string;
  tipPen: string;
  tipMarker: string;
  inkTitle: string;
  hideFavourites: string;
  favouritesRow: string;
  notesSideRow: string;
  notesSideRowHint: string;
  sideStart: string;
  sideEnd: string;
  favouritesRowHint: string;
  settingsBack: string;
  secAppearance: string;
  secNotes: string;
  secPerformance: string;
  tabLoadRow: string;
  pictureMoveRow: string;
  pictureMoveWhole: string;
  pictureMoveWholeHint: string;
  pictureMoveFramed: string;
  pictureMoveFramedHint: string;
  tabLoadLight: string;
  tabLoadLightHint: string;
  tabLoadInstant: string;
  tabLoadInstantHint: string;
  tabLoadFallbackNote: string;
  tabLoadFellBack: string;
  tabLoadDismiss: string;
  tabLoadWorking: string;
  tabReloading: string;
  secKeyboard: string;
  secAbout: string;
  notesPanelRow: string;
  notesPanelRowHint: string;
  aboutBody: string;
  shortcutSlots: string;
  shortcutModes: string;
  shortcutTools: string;
  shortcutSearch: string;
  shortcutDelete: string;
  shortcutUndo: string;
  shortcutRedo: string;
  themeRow: string;
  themeRowHint: string;
  languageRow: string;
  languageHint: string;
  noteColoursRow: string;
  noteColoursHint: string;
  shortcutsTitle: string;
  shortcutPages: string;
  shortcutZoom: string;
  shortcutPanel: string;
  shortcutClose: string;
  aboutRow: string;
  versionLabel: string;

  /* export */
  exportTitle: string;
  exportSubtitle: (count: number) => string;
  exportScopeNote: string;
  exportChoose: string;
  exporting: string;
  exportClose: string;
  exportStatTotal: string;
  exportStatPage: string;

  /* tools and marks */
  toolSelect: string;
  toolPen: string;
  toolText: string;
  toolSelectHint: string;
  toolPenHint: string;
  toolTextHint: string;
  inkColour: string;
  inkWidth: string;
  textPlaceholder: string;
  deleteSelection: string;
  toastMarkDeleted: string;
  toastUndone: string;
  toastRedone: string;
  toastNothingToUndo: string;
  toastNothingToRedo: string;
  exportIncludesMarks: string;

  /* modes */
  modeRead: string;
  modeAnnotate: string;
  modeEdit: string;
  modeReadHint: string;
  modeAnnotateHint: string;
  modeEditHint: string;
  opRotate: string;
  opMove: string;
  opDelete: string;
  opInsert: string;
  opMerge: string;
  opCover: string;
  opImage: string;
  imagePlaced: string;
  opPending: string;
  editEmptyTitle: string;
  editEmptyBody: string;

  /* pending page plan */
  pendingChanges: (count: number) => string;
  pendingNote: string;
  discardPlan: string;
  discardConfirm: string;
  discardNo: string;
  planCleared: string;

  /* thumbnails */
  thumbnailsAria: string;
  thumbPage: (page: number, notes: number) => string;
  mergeShort: string;
  blankPage: string;
  mergedChip: string;
  mergedSlot: (name: string) => string;
  pageActionsAria: string;
  selectionCount: (count: number) => string;
  actRotateLeft: string;
  actRotateRight: string;
  actMoveUp: string;
  actMoveDown: string;
  actInsert: string;
  actDelete: string;
  clearSelection: string;
  planExportWarn: string;
  editRailHint: string;
  planExportFailed: string;
  paletteAria: string;
  libraryTitle: string;
  sidebarDocument: string;
  shellAria: string;
  moveToFolder: string;
  noFolder: string;
  newFolder: string;
  folderName: string;
  createFolder: string;
  renameFolder: string;
  deleteFolder: string;
  folderEmpty: string;
  /** The folder's own menu, and what it can wear. */
  folderMore: string;
  folderFavourite: string;
  folderUnfavourite: string;
  folderFavouriteTitle: string;
  folderColour: string;
  folderShape: string;
  folderLookDefault: string;
  folderColourAria: (key: string) => string;
  folderShapeAria: (key: string) => string;
  /** Deleting a folder never deletes a handout, so the confirm says so. The
      name sits between these two, as its own run, so it reads right in both
      directions. */
  folderDeleteAsk: string;
  folderDeleteMark: string;
  /** The second choice: the folder and the files inside it leave the library.
      Nothing on disk is touched, so the body says so. */
  folderDeleteKeep: string;
  folderDeleteWithFiles: (count: number) => string;
  folderDeleteBodyWithFiles: (count: number) => string;
  /** Shown when a row could not be removed: what went, what stayed. */
  folderDeleteStopped: (removed: number, total: number, name: string) => string;
  /** What he took out of the library, in Settings, and putting it back. */
  removedTitle: string;
  removedBody: string;
  removedEmpty: string;
  removedReturnsTo: (folder: string) => string;
  removedRestore: string;
  removedMissing: string;
  /** The library's own refresh, in the panel head: what just happened. */
  refreshNoFolder: string;
  refreshFailed: string;
  refreshNothingNew: (known: number) => string;
  refreshCame: (imported: number, known: number) => string;
  folderDeleteBody: string;
  folderNewInside: (name: string) => string;
  folderExpand: string;
  folderCollapse: string;
  libraryEmpty: string;
  librarySubtitle: string;
  selectionCopied: string;
  editText: string;
  editTextTitle: string;
  editTextApply: string;
  editTextWorking: string;
  editTextDone: string;
  /** One line for an edit whose words were drawn in a bundled face, naming the character the page's font could not draw. */
  editSubstituteFace: (character: string) => string;
  /** The same notice when the engine did not name the character. */
  editSubstituteFaceUnknown: string;
  /** The file never carried the font; the name is what a person calls it. */
  editSubstituteNoFont: (font: string) => string;
  /** The file carries the font as a subset with no glyph for this letter. */
  editSubstituteMissingLetter: (letter: string) => string;
  editTextNoRange: string;
  /** One sentence when Grow will not take a different number of lines. */
  editBoxGrowLines: (lines: number) => string;
  /** One sentence when Wrap allows the change and the page cannot take it yet. */
  editWrapCannotAdd: string;
  editWrapCannotRemove: string;
  /** The width rule on a box: Grow widens it, Wrap flows the text onto more lines. */
  boxGrow: string;
  boxWrap: string;
  boxWidthRule: string;
  /** The grip on the box's right edge: drag to change the width, the text rewraps. */
  boxWidthHandle: string;
  /** Said once per drag when the box cannot take another line. */
  boxWidthNeedsLine: string;
  boxWidthNeedsFewer: string;
  /** Said when Grow finds no free space to take. */
  boxWidthNoRoom: string;
  /** Said when a drag finished and the words were written back. */
  boxWidthDone: string;
  boxWidthNothing: string;
  editOneLineOnly: string;
  boxPanelTitle: string;
  boxPanelEmpty: string;
  boxPanelLine: string;
  boxPanelLines: string;
  boxPanelAdd: string;
  boxPanelAddText: string;
  boxPanelAddTable: string;
  boxPanelAddImage: string;
  boxPanelFonts: string;
  boxPanelFontsPending: string;
  boxPanelFontsUnclassified: string;
  boxPanelGrouping: string;
  boxPanelGroupAuto: string;
  boxPanelGroupLine: string;
  boxPanelSave: string;
  boxPanelSaving: string;
  boxPanelTableMissing: string;
  boxPanelImageMissing: string;
  editTextUseDelete: string;
  /** One plain sentence per refusal the engine can answer with. No codes, no numbers. */
  refusalNoRoom: string;
  refusalEmpty: string;
  refusalUnsupported: string;
  refusalMultiRun: string;
  refusalAlignment: string;
  refusalUnnamed: string;
  refusalGeneric: string;
  editTextModeSwitch: string;
  windowMinimize: string;
  windowMaximize: string;
  windowClose: string;
  selectionActions: string;
  copySelection: string;
  highlightSelection: string;
  noteSelection: string;
  questionSelection: string;
  tabsAria: string;
  closeTab: string;
  backToLibrary: string;
  paletteDrag: string;
  quickSlots: string;
  slotFilled: (index: number, kind: string) => string;
  slotEmpty: (index: number) => string;
  slotHint: (index: number) => string;
  slotAssignHint: (index: number) => string;
  penColour: string;
  penColourPick: string;
  penSize: string;
  penOpacity: string;
  opacityNotExported: string;
  favourites: string;
  saveFavourite: string;
  noFavourites: string;
  loadFavourite: string;
  updateFavourite: string;
  deleteFavourite: string;
  toolNote: string;
  toolHighlighter: string;
  favouriteSaved: string;
  slotAssigned: string;
  exportedPlan: (pages: number) => string;
  exportSkipped: (count: number) => string;
  exportImageFailures: (count: number, pages: string) => string;
  mergeFailed: (names: string) => string;
  planNeedsPageCount: (names: string) => string;
  mergedFlash: (count: number) => string;

  /* recent files */
  recentMissing: string;

  /* search */
  searchTitle: string;
  searchPlaceholder: string;
  searchHint: string;
  searching: string;
  searchNoResults: string;
  searchResults: (count: number) => string;
  closeSearch: string;

  /* the folder in the cloud */
  secDrive: string;
  driveRow: string;
  driveRowHint: string;
  driveConnect: string;
  driveDisconnect: string;
  driveLinked: (folderId: string) => string;
  driveLinkedLabel: string;
  driveAutoRow: string;
  driveAutoHint: string;
  driveAutoNeedsFolder: string;
  libraryDrive: string;
  driveInCloud: string;
  driveOffline: string;
  /** Badge on a copy that is older than the file in Drive. */
  driveUpdate: string;
  /** The button that fetches that newer version. */
  driveUpdateAction: string;
  driveNotPdf: string;
  driveNotPdfWhy: string;
  driveDownload: string;
  driveDownloading: string;
  driveDownloadAll: string;
  driveRefresh: string;
  driveForget: string;
  driveEmpty: string;
  driveUnlinked: string;
  driveUnlinkedHint: string;
  driveKept: (size: string, limit: string) => string;
  driveListed: (files: number, cloud: number) => string;
  driveBulkDone: (downloaded: number, bytes: string) => string;
  driveBulkNothing: string;
  driveNoKey: string;
  driveKeyNote: string;
  driveKeyRow: string;
  driveKeyRowHint: string;
  driveKeySave: string;
  driveKeyClear: string;
  driveKeySaved: string;
  driveAdvanced: string;
  driveAdvancedHint: string;

  /* kinds */
  kinds: Record<NoteKind, string>;
}

const en: UiStrings = {
  dir: 'ltr',

  openPdf: 'Open PDF',
  openPdfAria: 'Open a PDF handout',
  exportNotes: 'Export',
  exportNotesAria: 'Export notes into a PDF',
  pageOf: (current, total) => `Page ${current} of ${total}`,
  pagesAndNotes: (pages, notes) =>
    `${pages} ${pages === 1 ? 'page' : 'pages'} · ${notes} ${notes === 1 ? 'note' : 'notes'}`,
  railToggle: (open) => (open ? 'Hide the side rail' : 'Show the side rail'),
  recentHeading: 'Recent',
  railSearch: 'Search',
  textStyleTitle: 'Text style',
  textColourLabel: 'Colour',
  textSizeLabel: 'Size',
  textMixed: 'Mixed',
  textMoreColours: 'More colours',
  textSizeUp: 'Bigger',
  textSizeDown: 'Smaller',
  textHexLabel: 'Hex colour',
  textApplyColour: 'Apply',
  textStyleDone: (runs) =>
    runs === 1 ? 'Restyled 1 run' : `Restyled ${runs} runs`,
  studyMode: 'Study mode',
  pptxTitle: 'Open PowerPoint files',
  pptxLead: (file) =>
    `“${file}” is a PowerPoint file. To show it as pages, RustyNotes converts a copy of it with a converter that is not part of the app, so it has to be downloaded once.`,
  pptxSizeLabel: 'Download',
  pptxDiskLabel: 'On disk',
  pptxOnceLabel: 'How often',
  pptxOnceValue: 'Once. After that it works offline.',
  pptxLicenceLabel: 'Converter',
  pptxKeepsWorking:
    'Nothing else changes: PDFs open exactly as they do now, and the PowerPoint file itself is never modified.',
  pptxDownload: 'Download and open',
  pptxResumeAction: 'Continue download',
  pptxResume: (size) => `${size} of it is already downloaded.`,
  pptxNotNow: 'Not now',
  pptxCancel: 'Cancel download',
  pptxDownloading: 'Downloading',
  pptxVerifying: 'Checking the download',
  pptxExtracting: 'Unpacking',
  pptxUnavailable: 'This build does not carry the converter details, so it cannot offer the download.',
  pptxFailed: 'The converter could not be installed.',
  pptxSizeUnknown: 'unknown size',
  pptxUnitMb: 'MB',
  pptxUnitGb: 'GB',
  compressTitle: 'Compress PDF',
  compressSubtitle: 'Save a smaller copy. The original stays as it is.',
  compressSmallest: 'Smallest',
  compressBalanced: 'Balanced',
  compressQuality: 'Keep quality',
  compressDefault: 'Default',
  compressRewritten: (size) => `A plain rewrite would have been ${size}.`,
  quickLook: 'Quick look',
  peekOpen: 'Open',
  peekClose: 'Close',
  peekPages: (pages) => `${pages} ${pages === 1 ? 'page' : 'pages'}`,
  peekNotes: (count) => (count === 1 ? '1 note' : `${count} notes`),
  compressRun: 'Compress…',
  compressWorking: 'Compressing…',
  compressDone: (percent, pages) =>
    `${percent}% smaller · still ${pages} ${pages === 1 ? 'page' : 'pages'}`,
  compressRefusedTitle: 'Nothing to gain',
  compressRefusedHint: 'This file is already as small as the compressor can make it.',
  compressAction: 'Compress',
  editAcrossRuns: 'That edit would empty part of a differently styled run. Shorten it and try again.',
  studyExit: 'Leave study mode',
  studyNotesLabel: 'Notes',
  studyNotesSide: 'Beside the page',
  studyNotesOver: 'Over the page',
  filterFiles: 'Filter files',
  fileDone: 'Read to the last page',
  filePartWay: 'Left part-way through',
  pageShort: (current, total) => `${current} / ${total}`,
  previousPage: 'Previous page',
  nextPage: 'Next page',
  zoomIn: 'Zoom in',
  zoomOut: 'Zoom out',
  zoomReset: 'Reset zoom',
  zoomAria: (percent) => `Zoom ${percent} percent, activate to reset`,
  toggleNotesPanel: (open) => (open ? 'Hide notes panel' : 'Show notes panel'),
  toggleLibraryPanel: (open) => (open ? 'Hide library panel' : 'Show library panel'),
  openSettings: 'Settings',

  notesPanelTitle: 'Notes on this page',
  notesPanelSubtitle: (page) => `Page ${page}`,
  notesCount: (count) =>
    count === 1 ? '1 note' : `${count} notes`,
  notesEmptyTitle: (page) => `No notes on page ${page} yet`,
  notesEmptyBody:
    'Click any word on the page, write your note, and pick what kind it is.',
  clickWordHint: 'Click a word to attach a note.',
  noTextLayerNotice:
    'This page has no text layer, so words cannot be picked on it.',
  closePanel: 'Close notes panel',

  editNoteAria: (anchor) => `Edit note on "${anchor}"`,
  deleteNoteAria: (anchor) => `Delete note on "${anchor}"`,
  confirmRemove: 'Delete',
  confirmRemoveBody: 'Delete this note?',
  confirmNo: 'Keep',
  edit: 'Edit',
  delete: 'Delete',

  newNoteOn: 'New note on',
  editNoteOn: 'Editing note on',
  addNote: 'New note',
  editNoteLabel: 'Edit note',
  kindGroupAria: 'Note kind',
  kindLockedHint: 'The kind is set when the note is created',
  bodyPlaceholder: 'Write here, in Arabic or English…',
  tagLabel: 'Tag',
  tagPlaceholder: 'e.g. exam',
  tagSuggestionsAria: 'Tags you have used before',
  save: 'Save',
  cancel: 'Cancel',
  closeEditor: 'Close editor',
  emptyBodyError: 'Write something first.',

  toastSaved: 'Note saved',
  toastUpdated: 'Note updated',
  toastRemoved: 'Note deleted',
  toastExported: (notes, pages) =>
    `Wrote ${notes} ${notes === 1 ? 'note' : 'notes'} across ${pages} ${
      pages === 1 ? 'page' : 'pages'
    }`,

  statusNoDoc: 'No handout open',
  statusNotesPage: (count) => (count === 1 ? '1 note here' : `${count} notes here`),
  statusNotesTotal: (count) =>
    count === 1 ? '1 note in total' : `${count} notes in total`,
  statusZoom: (percent) => `${percent}%`,
  statusHint: 'Arrows page · Ctrl+scroll zooms · Ctrl+B notes · Esc closes',
  keyWheel: 'wheel',
  compressSettingRan: (name, dpi, quality) => `Ran ${name} · ${dpi} dpi · ${quality}% quality`,
  compressKeeps: 'Keeps text searchable, and your notes and highlights stay attached.',
  compressDetails: 'Details',
  pageToolsTitle: 'Page tools',
  pageToolsSubtitle: 'Each one writes a new file. The document you have open is not touched.',
  pageToolsAction: 'Page tools',
  ocrAction: 'Text layer',
  ocrTitle: 'Text layer',
  ocrSubtitle:
    'Recognition writes an invisible text layer into the file. The page looks the same; its words become selectable and searchable.',
  ocrLanguage: 'Language',
  ocrLangBoth: 'English and Arabic',
  ocrLangEng: 'English',
  ocrLangAra: 'Arabic',
  ocrThisPage: 'Recognise this page',
  ocrWholeDoc: 'Recognise the document',
  ocrStateHasText: 'Has text',
  ocrStateRecognised: 'Recognised',
  ocrStateNeeds: 'Needs text',
  ocrBadge: 'Recognised',
  ocrHereNeeds: 'This page has no text yet',
  ocrWritesLayer: 'This rewrites the file in place.',
  ocrNoStop: 'A run cannot be stopped once it starts: the engine holds the file until it finishes.',
  ocrPageOf: (page) => `Page ${page}`,
  ocrNeeds: (count) => (count === 1 ? '1 page needs text' : `${count} pages need text`),
  ocrHas: (count) => (count === 1 ? '1 page already has text' : `${count} pages already have text`),
  ocrRecognisedCount: (count) => (count === 1 ? '1 recognised' : `${count} recognised`),
  ocrRunPage: (page, total) => `Page ${page} of ${total}`,
  ocrRunCounts: (done, total, recognised, failed) =>
    `${done} of ${total} · ${recognised} recognised · ${failed} failed`,
  ocrSummary: (recognised, skipped, failed) =>
    `${recognised} recognised · ${skipped} skipped · ${failed} failed`,
  ocrFailedPage: (page) => `Page ${page}.`,
  ocrPageDone: (words) => (words === 1 ? '1 word recognised' : `${words} words recognised`),
  ocrPageAlreadyText: 'This page already has text.',
  ocrPageAlreadyRecognised: 'This page was already recognised.',
  ocrPageFailed: 'Recognition failed.',
  ocrRunning: 'Recognising…',
  paletteTitle: 'Commands',
  palettePlaceholder: 'Type a command…',
  paletteEmpty: 'No command by that name.',
  paletteHint: 'Type to narrow · Enter to run · Esc to close',
  commandExport: 'Export',
  rangeTitle: 'Export a page range',
  rangeSubtitle:
    'The pages you pick go to their own file. Ink, text boxes, covers and pictures always travel inside the PDF.',
  rangeFrom: 'From',
  rangeTo: 'To',
  rangePages: (count) => (count === 1 ? '1 page' : `${count} pages`),
  rangeOutside: (pageCount) => `This document has ${pageCount} pages.`,
  rangeNotesTitle: 'Notes',
  rangeNotesEmbedded: 'Inside the PDF',
  rangeNotesSeparate: 'Their own file',
  rangeNotesEmbeddedHint: 'The notes become annotations inside the exported PDF.',
  rangeNotesSeparateHint:
    'The notes go to a plain text file beside the PDF, and the PDF carries none of them.',
  rangeNoNotesPath: 'No file chosen yet',
  rangePickNotesPath: 'Choose file',
  rangeDone: (pages) => (pages === 1 ? '1 page written.' : `${pages} pages written.`),
  rangeWritten: (size, embedded, file) =>
    embedded > 0
      ? `${size} · ${embedded} ${embedded === 1 ? 'note' : 'notes'} inside the PDF`
      : `${size} · notes in ${file ?? 'their own file'}`,
  rangeSkipped: (notes, strokes, boxes, rects, images) =>
    `Left out: ${notes} notes, ${strokes} strokes, ${boxes} boxes, ${rects} boxes with text, ${images} pictures`,
  rangeNotesFailedTitle: 'The PDF was written; its notes file was not.',
  rangeNotesFailedBody:
    'The pages are in the file. What is missing is the notes file beside it.',
  rangeRefusedTitle: 'Nothing was written.',
  rangeFootNote: 'Page numbers inside the notes file are the document\'s own.',
  rangeRun: 'Export pages',
  rangeWorking: 'Exporting…',

  compressChanges: 'What the engine did',
  compressCurrentSize: (size) => `This file is ${size} now.`,
  picturesReplace: 'Replace',
  picturesSharedForm:
    'Several pages draw this picture through a shared form, so removing it covers it with the page background rather than cutting it out.',
  picturesNudge: 'Nudge with the arrow keys',
  elementsTitle: 'Everything placed',
  elementsSubtitle:
    'Every picture in the file, every picture you put there, every text box and cover, page by page. Pick one to go to it.',
  elementsEmpty: 'Nothing is placed on this document yet.',
  elementsLoading: (done, total) => `Reading page ${Math.min(done + 1, total)} of ${total}…`,
  elementsCount: (count) => (count === 1 ? '1 thing' : `${count} things`),
  elementKindPicture: 'Picture',
  elementKindImage: 'Yours',
  elementKindBox: 'Text',
  elementKindCover: 'Cover',

  /* the whole document as one list */
  studyAction: 'All notes and marks',
  studyTitle: 'Everything in this document',
  studySubtitle:
    'Every note, highlight and question, and every mark you made, in page order.',
  studyFilterKind: 'Show',
  studyAllKinds: 'All',
  studyKindInk: 'Ink',
  studyKindBox: 'Text box',
  studyKindCover: 'Cover',
  studyKindPicture: 'Picture',
  studyTagLabel: 'Tag',
  studyTagAll: 'All tags',
  studyExamOnly: 'Exam material',
  studyLoading: (done, total) => `Reading the pages… ${done} of ${total}`,
  studyEmpty: 'Nothing in this document yet.',
  studyNoMatch: 'Nothing matches these filters.',
  studyPage: (page) => `p. ${page}`,
  studyMore: (left) => `Show ${left} more`,
  studyCount: (shown, total) => `${shown} of ${total}`,
  studyExport: 'Save as text',
  studyExportBusy: 'Writing…',
  studyExportDone: (notes) => `Wrote ${notes} notes to`,
  elementPicture: (n) => `Picture ${n}`,
  elementImage: (n) => `Picture ${n} you added`,
  elementTextBox: (n) => `Text box ${n}`,
  elementCover: (n) => `Cover ${n}`,
  elementPlaced: 'placed on the page',
  secLibrary: 'Handouts folder',
  libraryFolderNone: 'No folder chosen yet',
  libraryFolderChoose: 'Choose folder',
  libraryFolderChange: 'Change folder',
  libraryFolderClear: 'Clear',
  libraryRefresh: 'Refresh',
  libraryRefreshing: 'Reading the folder…',
  libraryRefreshReadout: (imported, known, skipped) =>
    `${imported} new, ${known} already there, ${skipped} skipped`,
  libraryStatusMissing: 'The folder is not there any more.',
  libraryStatusNotFolder: 'That path is not a folder.',
  libraryStatusUnreadable: 'The folder cannot be read.',
  libraryHint:
    'Point this at the folder your handouts live in once. New files are picked up when the app starts, and search covers everything in it.',
  searchScopeTitle: 'Where to look',
  searchScopeDocument: 'This handout',
  searchScopeLibrary: 'Whole library',
  searchingLibrary: 'Searching every handout…',
  searchLibrarySummary: (matches, files) =>
    matches === 1 ? `1 match in 1 handout` : `${matches} matches in ${files} handouts`,
  searchKindNote: 'note',
  searchTruncated: 'The list was capped. Narrow the words to see the rest.',
  searchTruncatedCount: (total) => `${total} matches in all; the list is capped.`,
  searchFailures: (count) => (count === 1 ? '1 file could not be read' : `${count} files could not be read`),
  searchNoResultsNoText: (pages) =>
    pages === 1
      ? 'No match. One page here has no text layer, so run recognition on it and search again.'
      : `No match. ${pages} pages here have no text layer, so run recognition on them and search again.`,
  spotTop: 'top',
  spotMiddle: 'middle',
  spotBottom: 'bottom',
  spotLeft: 'left',
  spotCentre: 'centre',
  spotRight: 'right',

  picturesReplaced: 'Picture replaced.',
  objectDeleted: 'Removed.',
  objectCopied: 'Copied.',
  objectDuplicate: 'Duplicate',
  compressKeptOriginal:
    'A copy of the original was kept, so this can be put back from Versions.',
  compressRestoreOriginal: 'Open Versions',
  versionsAction: 'Versions',
  versionsTitle: 'Versions',
  versionsSubtitle:
    'A copy of the file and its notes is taken before anything writes to it. The five newest are kept.',
  versionsEmpty: 'No copies under this name.',
  versionsEmptyRename:
    'One is taken before the first change. If the file was renamed, its copies stay under the old name.',
  versionsCurrent: 'Current',
  versionsNoNotes: 'file only',
  versionsWithNotes: 'with its notes',
  versionsRestore: 'Restore',
  versionsConfirmTitle: (when) => `Put the copy from ${when} back?`,
  versionsConfirmBody:
    'Restoring puts the file back exactly as it was at that moment, notes included. Everything done since then is gone from the file. It can be undone: the app keeps a copy of what is there now, at the top of the list.',
  versionsConfirmGo: 'Put it back',
  versionsRestoring: 'Putting it back…',
  versionsDone: 'Put back. The document was reopened.',
  versionsEngineLead: 'Engine: ',
  versionsChecks: (count) => (count === 1 ? '1 check passed' : `${count} checks passed`),
  versionsPages: (count) => (count === 1 ? '1 page' : `${count} pages`),
  versionsNotes: (count) => (count === 1 ? '1 note' : `${count} notes`),
  versionsChecked: 'What was checked',
  versionsNoRoom:
    'There was not enough room to keep a copy, so nothing was changed.',
  versionsReplacedUnreadable:
    'The copy was put in place but did not read back correctly. The state before the restore is kept at the top of the list.',
  versionsClose: 'Close',
  versionsFootNote: 'Restoring is never one-way: the state before it is kept as a version too.',
  versionsSize: (text) => text,
  ocrEngineLead: 'Text engine: ',
  ocrUnavailable: 'Recognition cannot run in this install.',
  ocrPartial: 'One language file is missing.',
  toolRotate: 'Rotate pages',
  toolRotateHint: 'turn pages a quarter, half or three quarters',
  toolDelete: 'Delete pages',
  toolDeleteHint: 'remove pages from a copy',
  toolReorder: 'Reorder',
  toolReorderHint: 'give the whole document a new order',
  toolExtract: 'Extract pages',
  toolExtractHint: 'keep only the pages you name',
  toolSplit: 'Split in two',
  toolSplitHint: 'write the pages before a point to one file and the rest to another',
  toolInsert: 'Insert pages',
  toolInsertHint: 'put pages from another PDF into this one',
  pagesLabel: 'Pages',
  pagesHint: 'For example 1, 3, 5-7.',
  orderLabel: 'New order',
  orderHint: (pageCount, given) => `Every page once, all ${pageCount} of them. ${given} given.`,
  degreesLabel: 'Turn',
  splitAtLabel: 'Split at page',
  splitAtHint: (pageCount) => `That page starts the second file. 1 to ${pageCount}.`,
  sourceLabel: 'Pages from',
  sourceNone: 'No file chosen',
  sourcePick: 'Choose a PDF',
  toolRun: 'Run',
  toolRunning: 'Working…',
  toolDone: (pages, outputs) => `Wrote ${pages} ${pages === 1 ? 'page' : 'pages'} · ${outputs}`,
  toolWarnings: (warnings) => warnings.join(' · '),
  toolCarryCame: (count) =>
    count === 1 ? '1 mark came with the page' : `${count} marks came with the page`,
  toolCarryLeft: (count) =>
    count === 1
      ? '1 mark was left behind with the page you removed'
      : `${count} marks were left behind with the page you removed`,
  toolCarryApproximate: (count) =>
    count === 1
      ? '1 note landed approximately: its word was not on the page it moved to'
      : `${count} notes landed approximately: their words were not on the page they moved to`,
  toolRefused: 'Refused',
  toolKeepsOriginal: 'The original file stays as it is.',
  rotateWordsWarning: (pages) =>
    `Turning a page changes how its words are read, so notes on these pages may move: ${pages}.`,
  picturesTitle: 'Pictures',
  picturesNone: 'No pictures on this page.',
  picturesRow: (index) => `Picture ${index}`,
  picturesHint: 'Click one, drag it on the page, Delete removes it.',
  picturesInForm: 'in a form',
  picturesInline: 'inline',
  picturesAction: 'Pictures',
  pictureMoved: 'Picture moved',
  pictureDeleted: 'Picture removed',
  pictureCovered: 'The picture was painted over rather than cut out, so it may still be there underneath',
  compressTradeSmallest: 'smallest file, may soften fine text and figures',
  compressTradeBalanced: 'everyday slides and text notes',
  compressTradeQuality: 'dense diagrams, scans and printing',
  compressActualSize: 'Actual size is shown after compressing. You can go back before saving.',
  compressSaved: 'Saved',
  compressSavedTo: 'Saved to',
  compressNotSmaller: 'This copy came out no smaller than the original.',
  compressSaves: (size, percent) => `${size} saved · ${percent}% smaller`,
  compressAgain: 'Compress again',
  compressBack: 'Back',
  peekMeta: (size, pages, notes) =>
    `${size} · ${pages} ${pages === 1 ? 'page' : 'pages'} · ${notes === 1 ? '1 note' : `${notes} notes`}`,
  notesAddNote: 'Add note',
  notesPickPrompt: 'Click a word on the page',
  deleteLeftGap: 'Deleted, and the gap is left in place',
  deleteCovered: 'The text was painted over rather than cut out, so the old words can still be copied',
  deleteRemoved: (text: string) => `Deleted: "${text}"`,
  nudgeMoved: (blocks: number, points: number, marks: number, staying: number) => {
    const moved = `Moved ${blocks === 1 ? 'one block' : `${blocks} blocks`} by ${points}pt`;
    const withMarks = marks > 0 ? `, and ${marks === 1 ? 'one mark' : `${marks} marks`} with it` : '';
    const left = staying > 0 ? `; ${staying === 1 ? 'one mark stays' : `${staying} marks stay`} where it is` : '';
    return moved + withMarks + left;
  },
  nudgeMarksDisagree:
    'A mark that moved no longer sits on the text it was drawn over, so the move was put back.',
  nudgeOverlap: (words: number) =>
    `This lands on ${words === 1 ? 'a line of text' : `${words} words`} already there, and the page's text order will break where they overlap. Move it again to separate them.`,
  nudgeNothing: 'Nothing to move: select the text first.',
  editCovered: 'The change was painted over the text rather than cut out, so the old words can still be copied',
  editCoveredArabic: 'النص العربي اتحفظ بالطلاء مش بالقص، يعني الكلمات القديمة لسه ينفع تتنقل بالنسخ',

  homeTitle: 'Notes live on the word they belong to',
  homeBody:
    'Open a handout and click any word to pin a note, a highlight, or a question. Everything stays on this machine.',
  dropTitle: 'Drop a PDF here',
  dropHint: 'or click to choose a file',
  recentsTitle: 'Recent',
  recentPages: (count) => (count === 1 ? '1 page' : `${count} pages`),
  forgetRecent: 'Remove from this list',
  dropVeilTitle: 'Drop to open',

  noDocumentTitle: 'Open a handout to begin',
  noDocumentBody:
    'Pick a PDF from your machine. Notes are saved beside the file, so they come back with it.',
  noDocumentHint: 'Nothing leaves your computer.',
  loadingPage: 'Rendering page…',
  hashWarning:
    'This PDF changed since the notes were saved. Your notes are still here.',
  hashAcceptAction: 'Bring the notes onto this version',

  settingsTitle: 'Settings',
  settingsSubtitle: 'Applies to the whole app',
  closeSettings: 'Close settings',
  tipPencil: 'Pencil - thin and fine',
  tipPen: 'Pen - the normal line',
  tipMarker: 'Marker - wide and see-through',
  inkTitle: 'Ink',
  hideFavourites: 'Hide the pens strip',
  favouritesRow: 'Saved pens strip',
  notesSideRow: 'Notes column side',
  notesSideRowHint: 'Which side of the page the notes sit on.',
  sideStart: 'Left',
  sideEnd: 'Right',
  favouritesRowHint: 'Keep the strip of saved pens on screen.',
  settingsBack: 'Back to library',
  secAppearance: 'Appearance',
  secNotes: 'Notes',
  secPerformance: 'Performance',
  tabLoadRow: 'Open tabs',
  pictureMoveRow: 'Moving a picture that sits in a frame',
  pictureMoveWhole: 'Move the picture',
  pictureMoveWholeHint: 'The picture follows your hand and is drawn whole; the frame it was cropped by stays where it was.',
  pictureMoveFramed: 'Move it inside its frame',
  pictureMoveFramedHint: 'The crop is kept, so the picture moves inside its frame and whatever was outside the frame stays hidden.',
  tabLoadLight: 'Save memory',
  tabLoadLightHint:
    'Files reload when you switch tabs. A little slower; best on an older or low-memory laptop.',
  tabLoadInstant: 'Instant switching',
  tabLoadInstantHint:
    'Open files stay loaded. Uses more memory; best on a newer laptop with 8 GB or more.',
  tabLoadFallbackNote: 'If memory gets tight, it switches to Save memory on its own.',
  tabLoadFellBack: 'Memory is running low — we switched to Save memory for now.',
  tabLoadDismiss: 'Dismiss this notice',
  tabLoadWorking: 'Loading the file',
  tabReloading: 'Reloading this file',
  secKeyboard: 'Keyboard',
  secAbout: 'About',
  notesPanelRow: 'Notes column',
  notesPanelRowHint: 'Keep the notes column open beside the page.',
  aboutBody: 'RustyNotes reads medical handouts on this machine only. Notes and ink stay in the local database; nothing is uploaded.',
  shortcutSlots: 'Pick a pen slot',
  shortcutModes: 'Switch mode',
  shortcutTools: 'Select, pen, text',
  shortcutSearch: 'Search the document',
  shortcutDelete: 'Delete the selection',
  shortcutUndo: 'Undo the last change',
  shortcutRedo: 'Redo the last change',
  themeRow: 'Theme',
  themeRowHint: 'Colour presets, swapped by tokens only',
  languageRow: 'Language',
  languageHint: 'Interface language and direction',
  noteColoursRow: 'Note colours',
  noteColoursHint: 'Note, highlight, question',
  shortcutsTitle: 'Keyboard',
  shortcutPages: 'Turn pages',
  shortcutZoom: 'Zoom in and out',
  shortcutPanel: 'Show or hide notes',
  shortcutClose: 'Close editor or dialog',
  aboutRow: 'RustyNotes',
  versionLabel: 'Version',

  exportTitle: 'Export notes',
  exportSubtitle: (count) =>
    count === 1
      ? '1 note will be written into the PDF'
      : `${count} notes will be written into the PDF`,
  exportScopeNote:
    'Export writes your notes onto a copy of the handout. The original file is never changed.',
  exportChoose: 'Choose where to save',
  exporting: 'Exporting…',
  exportClose: 'Close export dialog',
  exportStatTotal: 'notes in the document',
  exportStatPage: 'on this page',

  toolSelect: 'Select',
  toolPen: 'Pen',
  toolText: 'Text',
  toolSelectHint: 'Click a word for a note, or a mark to select it · Delete removes it',
  toolPenHint: 'Draw on the page · 1 2 3 for your pens, V select, T text',
  toolTextHint: 'Click or drag on the page to place a text box · Enter saves',
  inkColour: 'Ink colour',
  inkWidth: 'Pen width',
  textPlaceholder: 'Type here…',
  deleteSelection: 'Delete selection',
  toastMarkDeleted: 'Mark deleted',
  toastUndone: 'Last change undone',
  toastRedone: 'Last change back',
  toastNothingToUndo: 'Nothing to undo',
  toastNothingToRedo: 'Nothing to redo',
  exportIncludesMarks: 'Strokes and text boxes are written too.',

  modeRead: 'Read',
  modeAnnotate: 'Annotate',
  modeEdit: 'Edit',
  modeReadHint: 'Scroll reads on · arrows turn the page · Ctrl+scroll zooms',
  modeAnnotateHint: 'Click a word for a note, or draw with the pen · 1 read, 3 edit',
  modeEditHint:
    'Select pages in the rail: rotate, move, insert, delete, merge · Shift+2 to annotate',
  opRotate: 'Rotate page',
  opMove: 'Move page',
  opDelete: 'Delete page',
  opInsert: 'Insert blank page',
  opMerge: 'Merge another PDF',
  opCover: 'Cover / redact',
  opImage: 'Place an image',
  imagePlaced: 'Image placed',
  opPending: 'arrives with the Rust calls',
  editEmptyTitle: 'Select pages in the rail',
  editEmptyBody:
    'Rotate, move, insert, merge, delete and cover are built here and switch on when the Rust calls land.',

  pendingChanges: (count) =>
    count === 1 ? '1 pending change' : `${count} pending changes`,
  pendingNote: 'Nothing has changed in the file yet.',
  discardPlan: 'Discard',
  discardConfirm: 'Discard the pending plan?',
  discardNo: 'Keep',
  planCleared: 'Pending plan discarded',

  thumbnailsAria: 'Pages',
  thumbPage: (page, notes) =>
    notes === 0 ? `Page ${page}` : `Page ${page}, ${notes} notes`,
  mergeShort: 'Merge',
  blankPage: 'Blank page',
  mergedChip: 'merged',
  mergedSlot: (name) => (name ? `Merged page from ${name}` : 'Merged page'),
  pageActionsAria: 'Page actions',
  selectionCount: (count) =>
    count === 1 ? '1 page selected' : `${count} pages selected`,
  actRotateLeft: 'Rotate left',
  actRotateRight: 'Rotate right',
  actMoveUp: 'Move up',
  actMoveDown: 'Move down',
  actInsert: 'Insert a blank page after',
  actDelete: 'Delete these pages',
  clearSelection: 'Clear selection',
  planExportWarn: 'Export is not wired to the plan yet.',
  editRailHint: 'Select pages in the rail to rotate, move, delete or merge',
  planExportFailed: 'The export with the plan failed. The plan is still here.',
  paletteAria: 'Pen palette',
  libraryTitle: 'Library',
  sidebarDocument: 'Document',
  shellAria: 'Places',
  moveToFolder: 'Move to folder',
  noFolder: 'No folder',
  newFolder: 'New folder',
  folderName: 'Folder name',
  createFolder: 'Create',
  renameFolder: 'Rename folder',
  deleteFolder: 'Delete folder',
  folderEmpty: 'Nothing filed here yet.',
  folderMore: 'Folder actions',
  folderFavourite: 'Add to favourites',
  folderUnfavourite: 'Remove from favourites',
  folderFavouriteTitle: 'Favourite',
  folderColour: 'Colour',
  folderShape: 'Shape',
  folderLookDefault: 'Default look',
  folderColourAria: (key) => `${key} colour`,
  folderShapeAria: (key) => `${key} shape`,
  folderDeleteAsk: 'Delete',
  folderDeleteMark: '?',
  folderDeleteKeep: 'Delete the folder, keep the files',
  folderDeleteWithFiles: (count) =>
    `Delete the folder and its ${count} ${count === 1 ? 'file' : 'files'} from the library`,
  folderDeleteBodyWithFiles: (count) =>
    `The folder and the ${count === 1 ? 'file' : `${count} files`} inside it leave the library. Nothing on your disk is touched: the ${count === 1 ? 'file stays' : 'files stay'} where ${count === 1 ? 'it is' : 'they are'}, and ${count === 1 ? 'its link keeps' : 'their links keep'} working.`,
  folderDeleteStopped: (removed, total, name) =>
    `Stopped after ${removed} of ${total}. "${name}" is still in the library.`,
  removedTitle: 'Removed from the library',
  removedBody:
    'These handouts are hidden from the library. None of them was deleted: each one is still exactly where it was, and its link still works.',
  removedEmpty: 'Nothing has been removed.',
  removedReturnsTo: (folder) => `returns to ${folder}`,
  removedRestore: 'Put back',
  removedMissing: 'the file is not there any more',
  refreshNoFolder: 'No handouts folder is set yet.',
  refreshFailed: 'The folder could not be read.',
  refreshNothingNew: (known) =>
    `Nothing new. ${known} ${known === 1 ? 'handout was' : 'handouts were'} already here.`,
  refreshCame: (imported, known) =>
    `${imported} new ${imported === 1 ? 'handout' : 'handouts'} came in. ${known} were already here.`,
  folderDeleteBody:
    'The handouts inside stay in your library, unfiled. Folders inside move up one level. Nothing on your disk changes.',
  folderNewInside: (name) => `New folder inside ${name}`,
  folderExpand: 'Show what is inside',
  folderCollapse: 'Hide what is inside',
  libraryEmpty: 'Open a handout and it lands here.',
  librarySubtitle: 'Every handout you have opened, grouped by folder.',
  selectionCopied: 'Selection copied',
  editText: 'Edit text',
  editTextTitle: 'Replace this text',
  editTextApply: 'Apply',
  editTextWorking: 'Saving the page…',
  editTextDone: 'Text replaced',
  editSubstituteFace: (character: string) =>
    `Replaced, but in a substitute font: this page's own font has no ${character}, so the new words will look different from the rest of the line`,
  editSubstituteFaceUnknown:
    "Replaced, but in a substitute font: this page's own font cannot draw the new words, so they will look different from the rest of the line",
  editSubstituteNoFont: (font: string) =>
    `Replaced in a substitute font: this PDF does not carry ${font}, so the new words are set in a different face. Exporting the PDF with fonts embedded would keep it.`,
  editSubstituteMissingLetter: (letter: string) =>
    `Replaced in a substitute font: the letter "${letter}" is not in the embedded subset of this font, so only the new words are set in a different face.`,
  editTextNoRange: 'That text cannot be edited: no editable run here.',
  editBoxGrowLines: (lines: number) =>
    `This box keeps its ${lines} lines: Grow widens it to the right instead of adding lines. Choose Wrap to let the text flow onto more lines.`,
  editWrapCannotAdd:
    'Wrap would put this on more lines than the box has, and this page cannot take a new line yet: the words would land on the line below. Nothing was written.',
  editWrapCannotRemove:
    'Wrap would leave this on fewer lines than the box has, and this page cannot close a line up yet. Nothing was written.',
  boxGrow: 'Grow',
  boxWrap: 'Wrap',
  boxWidthRule: 'How this box takes more text',
  boxWidthHandle: 'Drag to change the width; the text rewraps',
  boxWidthNeedsLine:
    'This box cannot take another line yet, so it will not go narrower than this.',
  boxWidthNeedsFewer: 'That would leave a line of this box empty, so the width stops here.',
  boxWidthNoRoom: 'This box already reaches the edge of the page, so there is nothing to grow into',
  boxWidthDone: 'The box was re-flowed and the words written back',
  boxWidthNothing: 'Nothing was written: the page came back exactly as it was',
  editOneLineOnly: 'That box covered more than one line without a drag, so it was cut back to the line you pressed',
  boxPanelTitle: 'This text box',
  boxPanelEmpty: 'An empty box',
  boxPanelLine: 'line',
  boxPanelLines: 'lines',
  boxPanelAdd: 'Add to the page',
  boxPanelAddText: 'Text',
  boxPanelAddTable: 'Table',
  boxPanelAddImage: 'Image',
  boxPanelFonts: 'Fonts on this page',
  boxPanelFontsPending: 'The page text has not been read yet, so the faces are not counted.',
  boxPanelFontsUnclassified:
    'The count comes from the page text. Whether the file carries each face is decided with the font path, and will be shown here when it is.',
  boxPanelGrouping: 'How lines are grouped',
  boxPanelGroupAuto: 'Auto',
  boxPanelGroupLine: 'Line',
  boxPanelSave: 'Save',
  boxPanelSaving: 'Saving…',
  boxPanelTableMissing: 'Adding a table is not built yet; the button stays here so the list is whole.',
  boxPanelImageMissing: 'Adding an image from here is not built yet; the pictures panel adds them today.',
  editTextUseDelete: 'To remove this text, use Delete. Clearing the box does not delete it.',
  refusalNoRoom: 'There is not enough room on this line for the new text. Shorten it, or move it to the next line.',
  refusalEmpty: 'This line cannot be left empty. Delete the line instead of clearing it.',
  refusalUnsupported: 'This line cannot be edited yet. Your file has not been changed.',
  refusalMultiRun: 'This line mixes text styles this version cannot rewrite. Try a smaller selection.',
  refusalAlignment: 'The page and its text do not line up here, so the edit was not made. Your file has not been changed.',
  refusalUnnamed: 'A letter in this line cannot be read from the file, so it cannot be rewritten. Your file has not been changed.',
  refusalGeneric: 'That change could not be made. Your file has not been changed.',
  editTextModeSwitch: 'Edit mode: change the words, then Enter',
  windowMinimize: 'Minimise',
  windowMaximize: 'Maximise',
  windowClose: 'Close',
  selectionActions: 'Selection',
  copySelection: 'Copy',
  highlightSelection: 'Highlight',
  noteSelection: 'Note',
  questionSelection: 'Question',
  tabsAria: 'Open files',
  closeTab: 'Close',
  backToLibrary: 'Back to the library',
  paletteDrag: 'Drag the palette',
  quickSlots: 'Quick slots',
  slotFilled: (index, kind) => `Slot ${index}: ${kind}`,
  slotEmpty: (index) => `Slot ${index} is empty`,
  slotHint: (index) => `Slot ${index} · Shift-click to replace`,
  slotAssignHint: (index) => `Click to put the current pen in slot ${index}`,
  penColour: 'Colour',
  penColourPick: 'Pick any colour',
  penSize: 'Size',
  penOpacity: 'Opacity',
  opacityNotExported: 'The PDF stores no transparency, so the exported stroke is solid.',
  favourites: 'Favourites',
  saveFavourite: 'Save current to favourites',
  noFavourites: 'Nothing saved yet.',
  loadFavourite: 'Load',
  updateFavourite: 'Replace with the current pen',
  deleteFavourite: 'Delete',
  toolNote: 'Add a note',
  toolHighlighter: 'Highlighter',
  favouriteSaved: 'Saved to favourites',
  slotAssigned: 'Slot set',
  exportedPlan: (pages) =>
    pages === 1 ? 'Exported 1 page with the plan' : `Exported ${pages} pages with the plan`,
  exportSkipped: (count) =>
    count === 1
      ? '1 mark could not be applied and was skipped'
      : `${count} marks could not be applied and were skipped`,
  exportImageFailures: (count, pages) =>
    `${count === 1 ? '1 image' : `${count} images`} could not be placed (page ${pages} of the exported file)`,
  mergeFailed: (names) => `Could not read ${names}, so it was not merged.`,
  planNeedsPageCount: (names) =>
    `Page count is unknown for ${names}, so its pages cannot be listed yet.`,
  mergedFlash: (count) =>
    count === 1 ? 'Merged 1 file into the plan' : `Merged ${count} files into the plan`,

  recentMissing: 'File not found',

  searchTitle: 'Search this handout',
  searchPlaceholder: 'Search the whole document…',
  searchHint: 'Type at least two letters. Ctrl+F opens this anywhere.',
  searching: 'Searching…',
  searchNoResults: 'Nothing in this handout matches that.',
  searchResults: (count) => (count === 1 ? '1 match' : `${count} matches`),
  closeSearch: 'Close search',

  /* the folder in the cloud */
  secDrive: 'Drive folder',
  driveRow: 'Folder link',
  driveRowHint:
    'Paste the link of a folder shared by link. Its files are listed here; nothing is downloaded until you ask.',
  driveConnect: 'Link folder',
  driveDisconnect: 'Unlink',
  driveLinked: (folderId) => folderId,
  driveLinkedLabel: 'Linked folder',
  driveAutoRow: 'Download new files automatically',
  driveAutoHint:
    'Off by default. Anyone the folder is shared with can add a file, so turn this on only for a folder you trust: its new PDFs then come down and stay offline.',
  driveAutoNeedsFolder: 'Link a folder first.',
  libraryDrive: 'Drive folder',
  driveInCloud: 'In the cloud',
  driveOffline: 'Offline',
  driveUpdate: 'Update available',
  driveUpdateAction: 'Get the new version',
  driveNotPdf: 'Not a PDF',
  driveNotPdfWhy: 'The app reads PDFs only, so this file is listed and never opened.',
  driveDownload: 'Download',
  driveDownloading: 'Downloading…',
  driveDownloadAll: 'Download all',
  driveRefresh: 'Refresh the folder',
  driveForget: 'Remove the copy',
  driveEmpty: 'The folder has no files.',
  driveUnlinked: 'No Drive folder is linked.',
  driveUnlinkedHint: 'Add a folder shared by link in Settings, and its files appear here.',
  driveKept: (size, limit) => `${size} kept offline, up to ${limit}`,
  driveListed: (files, cloud) =>
    cloud === 1 ? `${files} files · one in the cloud` : `${files} files · ${cloud} in the cloud`,
  driveBulkDone: (downloaded, bytes) =>
    downloaded === 1 ? `Downloaded one file · ${bytes}` : `Downloaded ${downloaded} files · ${bytes}`,
  driveBulkNothing: 'Everything in the folder is already here.',
  driveNoKey: 'No Drive API key is set. Paste one in Settings, under Advanced, to read a shared folder.',
  driveKeyNote:
    'The link needs a free Google Cloud project with the Drive API on and an API key. No card and no billing: the project stays inside the free Drive quota. The key is kept in your settings on this machine; whoever you hand it to could spend the quota, but nothing else.',
  driveKeyRow: 'Drive API key',
  driveKeyRowHint:
    'Paste the key from the Google Cloud console, once. It is saved with your settings on this machine, never shown again, and never sent anywhere but Drive.',
  driveKeySave: 'Save key',
  driveKeyClear: 'Remove key',
  driveKeySaved: 'This copy of the app already has a Drive key.',
  driveAdvanced: 'Advanced',
  driveAdvancedHint: '(only if you use your own key)',
  kinds: {
    note: 'note',
    highlight: 'highlight',
    question: 'question',
  },
};

/** Arabic counting: 0 / 1 / 2 / 3-10 / 11+. */
function arNotes(count: number): string {
  if (count === 0) return 'مفيش نوتس';
  if (count === 1) return 'نوتة واحدة';
  if (count === 2) return 'نوتتين';
  if (count <= 10) return `${count} نوتس`;
  return `${count} نوتة`;
}

const ar: UiStrings = {
  dir: 'rtl',

  openPdf: 'افتح PDF',
  openPdfAria: 'افتح هاندت PDF',
  exportNotes: 'تصدير',
  exportNotesAria: 'صدّر النوتس في ملف PDF',
  pageOf: (current, total) => `صفحة ${current} من ${total}`,
  pagesAndNotes: (pages, notes) => `${pages} صفحة · ${notes} ملاحظة`,
  railToggle: (open) => (open ? 'إخفاء الشريط الجانبي' : 'إظهار الشريط الجانبي'),
  recentHeading: 'الأحدث',
  railSearch: 'بحث',
  textStyleTitle: 'تنسيق النص',
  textColourLabel: 'اللون',
  textSizeLabel: 'الحجم',
  textMixed: 'مختلط',
  textMoreColours: 'ألوان أخرى',
  textSizeUp: 'أكبر',
  textSizeDown: 'أصغر',
  textHexLabel: 'كود اللون',
  textApplyColour: 'تطبيق',
  textStyleDone: (runs) => (runs === 1 ? 'أُعيد تنسيق مقطع واحد' : `أُعيد تنسيق ${runs} مقاطع`),
  studyMode: 'وضع الدراسة',
  pptxTitle: 'فتح ملفات PowerPoint',
  pptxLead: (file) =>
    `«${file}» ملف PowerPoint. علشان يفتح كصفحات، البرنامج بيحوّله لـ PDF بمحوّل مش جزء من البرنامج، فلازم يتنزّل مرة واحدة.`,
  pptxSizeLabel: 'التنزيل',
  pptxDiskLabel: 'على القرص',
  pptxOnceLabel: 'كام مرة',
  pptxOnceValue: 'مرة واحدة. وبعد كده يشتغل من غير إنترنت.',
  pptxLicenceLabel: 'المحوّل',
  pptxKeepsWorking:
    'مفيش حاجة تانية بتتغير: الـ PDF بيفتح زي ما هو بالظبط، وملف الـ PowerPoint نفسه مش بيتعدّل خالص.',
  pptxDownload: 'نزّل وافتح',
  pptxResumeAction: 'كمّل التنزيل',
  pptxResume: (size) => `${size} منه اتنزّل خلاص.`,
  pptxNotNow: 'مش دلوقتي',
  pptxCancel: 'إلغاء التنزيل',
  pptxDownloading: 'جاري التنزيل',
  pptxVerifying: 'بنراجع التنزيل',
  pptxExtracting: 'جاري فك الضغط',
  pptxUnavailable: 'النسخة دي مش فيها بيانات المحوّل، فمش هينفع تعرض التنزيل.',
  pptxFailed: 'المحوّل مش اتنزّل.',
  pptxSizeUnknown: 'حجم غير معروف',
  pptxUnitMb: 'ميجا',
  pptxUnitGb: 'جيجا',
  compressTitle: 'تصغير حجم الـ PDF',
  compressSubtitle: 'احفظ نسخة أصغر. الملف الأصلي يبقى كما هو.',
  compressSmallest: 'الأصغر',
  compressBalanced: 'متوازن',
  compressQuality: 'حافظ على الجودة',
  compressDefault: 'الافتراضي',
  compressRewritten: (size) => `إعادة كتابة عادية كانت ستنتج ${size}.`,
  quickLook: 'نظرة سريعة',
  peekOpen: 'افتح',
  peekClose: 'اقفل',
  peekPages: (pages) => `${pages} صفحة`,
  peekNotes: (count) => (count === 1 ? 'ملاحظة واحدة' : `${count} ملاحظات`),
  compressRun: 'صغّر…',
  compressWorking: 'جارٍ التصغير…',
  compressDone: (percent, pages) =>
    `أصغر بنسبة ${percent}% · ما زال ${pages} صفحة`,
  compressRefusedTitle: 'لا شيء لتوفيره',
  compressRefusedHint: 'هذا الملف صغير بالقدر الذي تصل إليه الأداة.',
  compressAction: 'تصغير الحجم',
  editAcrossRuns: 'هذا التعديل سيمسح جزءًا من مقطع بتنسيق مختلف. قصّره وحاول مرة أخرى.',
  studyExit: 'الخروج من وضع الدراسة',
  studyNotesLabel: 'النوتس',
  studyNotesSide: 'بجانب الصفحة',
  studyNotesOver: 'فوق الصفحة',
  filterFiles: 'فلترة الملفات',
  fileDone: 'تم الوصول إلى آخر صفحة',
  filePartWay: 'متوقف في المنتصف',
  pageShort: (current, total) => `${current} / ${total}`,
  previousPage: 'الصفحة اللي قبلها',
  nextPage: 'الصفحة اللي بعدها',
  zoomIn: 'تكبير',
  zoomOut: 'تصغير',
  zoomReset: 'رجّع التكبير',
  zoomAria: (percent) => `التكبير ${percent}%، دوس ترجّعه`,
  toggleNotesPanel: (open) =>
    open ? 'اقفل لوحة النوتس' : 'افتح لوحة النوتس',
  toggleLibraryPanel: (open) =>
    open ? 'اقفل لوحة المكتبة' : 'افتح لوحة المكتبة',
  openSettings: 'الإعدادات',

  notesPanelTitle: 'نوتس الصفحة دي',
  notesPanelSubtitle: (page) => `صفحة ${page}`,
  notesCount: arNotes,
  notesEmptyTitle: (page) => `مفيش نوتس في الصفحة ${page} لسه`,
  notesEmptyBody:
    'دوس على أي كلمة في الصفحة، اكتب نوتتك، واختار نوعها.',
  clickWordHint: 'دوس على كلمة عشان تعلّق عليها نوت.',
  noTextLayerNotice:
    'الصفحة دي ملهاش طبقة نص، فمش ممكن نختار كلمة منها.',
  closePanel: 'اقفل لوحة النوتس',

  editNoteAria: (anchor) => `تعديل النوتة على "${anchor}"`,
  deleteNoteAria: (anchor) => `حذف النوتة على "${anchor}"`,
  confirmRemove: 'احذف',
  confirmRemoveBody: 'تحذف النوتة دي؟',
  confirmNo: 'سيبها',
  edit: 'تعديل',
  delete: 'حذف',

  newNoteOn: 'نوتة جديدة على',
  editNoteOn: 'بتعدّل النوتة على',
  addNote: 'نوتة جديدة',
  editNoteLabel: 'تعديل النوتة',
  kindGroupAria: 'نوع النوتة',
  kindLockedHint: 'النوع بيتحدد وقت الإنشاء، ومش بيتغير بعد كده',
  bodyPlaceholder: 'اكتب هنا… عربي أو إنجليزي، زي ما تحب',
  tagLabel: 'وسم',
  tagPlaceholder: 'مثال: امتحان',
  tagSuggestionsAria: 'وسوم استخدمتها قبل كده',
  save: 'احفظ',
  cancel: 'إلغاء',
  closeEditor: 'اقفل المحرر',
  emptyBodyError: 'اكتب حاجة الأول.',

  toastSaved: 'النوتة اتحفظت',
  toastUpdated: 'النوتة اتعدلت',
  toastRemoved: 'النوتة اتحذفت',
  toastExported: (notes, pages) =>
    `اتكتب ${notes} نوتة على ${pages} صفحة`,

  statusNoDoc: 'مفيش هاندت مفتوح',
  statusNotesPage: (count) =>
    count === 1 ? 'نوتة واحدة هنا' : `${count} نوتس هنا`,
  statusNotesTotal: arNotes,
  statusZoom: (percent) => `${percent}%`,
  statusHint:
    'الأسهم للصفحات · Ctrl+عجلة للتكبير · Ctrl+B للنوتس · Esc يقفل',
  keyWheel: 'عجلة',
  compressSettingRan: (name, dpi, quality) => `اللي اشتغل: ${name} · ${dpi} dpi · جودة ${quality}%`,
  compressKeeps: 'النص بيفضل قابل للبحث، والنوتس والتحديد بيفضلوا مرفوعين عليه.',
  compressDetails: 'تفاصيل',
  pageToolsTitle: 'أدوات الصفحات',
  pageToolsSubtitle: 'كل واحدة بتكتب ملف جديد. المستند المفتوح مش بيتلمس.',
  pageToolsAction: 'أدوات الصفحات',
  ocrAction: 'طبقة النص',
  ocrTitle: 'طبقة النص',
  ocrSubtitle:
    'التعرّف بيكتب طبقة نص مخفية جوّه الملف. الصفحة بتفضل زي ما هي، وكلماتها تبقى قابلة للتحديد والبحث.',
  ocrLanguage: 'اللغة',
  ocrLangBoth: 'الإنجليزي والعربي',
  ocrLangEng: 'الإنجليزي',
  ocrLangAra: 'العربي',
  ocrThisPage: 'تعرَّف على الصفحة دي',
  ocrWholeDoc: 'تعرَّف على المستند كله',
  ocrStateHasText: 'فيه نص',
  ocrStateRecognised: 'متعَرَّف عليه',
  ocrStateNeeds: 'محتاج نص',
  ocrBadge: 'متعَرَّف عليه',
  ocrHereNeeds: 'الصفحة دي لسه من غير نص',
  ocrWritesLayer: 'ده بيعيد كتابة الملف نفسه.',
  ocrNoStop: 'مش ممكن توقف التشغيل بعد ما يبدأ: المحرّك ماسك الملف لحد ما يخلّص.',
  ocrPageOf: (page) => `صفحة ${page}`,
  ocrNeeds: (count) =>
    count === 1 ? 'صفحة واحدة محتاجة نص' : `${count} صفحة محتاجة نص`,
  ocrHas: (count) =>
    count === 1 ? 'صفحة واحدة فيها نص' : `${count} صفحة فيها نص`,
  ocrRecognisedCount: (count) =>
    count === 1 ? 'صفحة واحدة متعرَّف عليها' : `${count} متعرَّف عليها`,
  ocrRunPage: (page, total) => `صفحة ${page} من ${total}`,
  ocrRunCounts: (done, total, recognised, failed) =>
    `${done} من ${total} · ${recognised} متعرَّف عليها · ${failed} فشلت`,
  ocrSummary: (recognised, skipped, failed) =>
    `${recognised} متعرَّف عليها · ${skipped} اتخطّت · ${failed} فشلت`,
  ocrFailedPage: (page) => `صفحة ${page}.`,
  ocrPageDone: (words) =>
    words === 1 ? 'كلمة واحدة متعرَّف عليها' : `${words} كلمة متعرَّف عليها`,
  ocrPageAlreadyText: 'الصفحة دي فيها نص أصلاً.',
  ocrPageAlreadyRecognised: 'الصفحة دي متعرَّف عليها قبل كده.',
  ocrPageFailed: 'التعرّف فشل.',
  ocrRunning: 'جارٍ التعرّف…',
  paletteTitle: 'الأوامر',
  palettePlaceholder: 'اكتب اسم الأمر…',
  paletteEmpty: 'مفيش أمر بالاسم ده.',
  paletteHint: 'اكتب لتضييق القائمة · Enter ينفّذ · Esc يقفل',
  commandExport: 'تصدير',
  rangeTitle: 'تصدير صفحات معيّنة',
  rangeSubtitle:
    'الصفحات اللي تختارها بتتحفظ في ملف لوحدها. الحبر والصناديق والأغطية والصور بيدخلوا جوه الـ PDF دايمًا.',
  rangeFrom: 'من',
  rangeTo: 'لحد',
  rangePages: (count) => (count === 1 ? 'صفحة واحدة' : `${count} صفحة`),
  rangeOutside: (pageCount) => `المستند ده فيه ${pageCount} صفحة.`,
  rangeNotesTitle: 'النوتس',
  rangeNotesEmbedded: 'جوه الـ PDF',
  rangeNotesSeparate: 'في ملف لوحدهم',
  rangeNotesEmbeddedHint: 'النوتس بتتحوّل لتعليقات جوه الـ PDF اللي بيتصدّر.',
  rangeNotesSeparateHint:
    'النوتس بتتحفظ في ملف نصي جنب الـ PDF، والـ PDF يبقى من غيرها.',
  rangeNoNotesPath: 'لسه مفيش ملف',
  rangePickNotesPath: 'اختار ملف',
  rangeDone: (pages) => (pages === 1 ? 'اتكتبت صفحة واحدة.' : `اتكتبت ${pages} صفحة.`),
  rangeWritten: (size, embedded, file) =>
    embedded > 0
      ? `${size} · ${embedded} نوت جوه الـ PDF`
      : `${size} · النوتس في ${file ?? 'ملف لوحدها'}`,
  rangeSkipped: (notes, strokes, boxes, rects, images) =>
    `اتساب بره: ${notes} نوت، ${strokes} خط، ${boxes} صندوق، ${rects} صندوق نص، ${images} صورة`,
  rangeNotesFailedTitle: 'الـ PDF اتكتب، بس ملف النوتس مااتكتبش.',
  rangeNotesFailedBody: 'الصفحات موجودة في الملف. الناقص ملف النوتس اللي جنبه.',
  rangeRefusedTitle: 'محصلش أي كتابة.',
  rangeFootNote: 'أرقام الصفحات جوه ملف النوتس زي أرقام المستند.',
  rangeRun: 'صدّر الصفحات',
  rangeWorking: 'بيصدّر…',

  compressChanges: 'المحرّك عمل إيه',
  compressCurrentSize: (size) => `حجم الملف دلوقتي ${size}.`,
  picturesReplace: 'استبدل',
  picturesSharedForm:
    'الصورة دي مرسومة في فورم مشترك بين أكتر من صفحة، فإزالتها بتغطيها بلون خلفية الصفحة مش بتشيلها من الملف.',
  picturesNudge: 'حرّكها بأسهم الكيبورد',
  elementsTitle: 'كل اللي على الملف',
  elementsSubtitle:
    'كل صورة في الملف، وكل صورة ضفتها، وكل صندوق نص وغطاء، صفحة صفحة. اختار واحد تروحله.',
  elementsEmpty: 'لسه مفيش حاجة متحطة على المستند ده.',
  elementsLoading: (done, total) => `بيقرا صفحة ${Math.min(done + 1, total)} من ${total}…`,
  elementsCount: (count) => (count === 1 ? 'حاجة واحدة' : `${count} حاجة`),
  elementKindPicture: 'صورة',
  elementKindImage: 'منك',
  elementKindBox: 'نص',
  elementKindCover: 'غطاء',

  /* the whole document as one list */
  studyAction: 'كل النوتس والعلامات',
  studyTitle: 'كل اللي في الملف',
  studySubtitle: 'كل نوتة وهايلايت وسؤال، وكل علامة عملتها، بترتيب الصفحات.',
  studyFilterKind: 'ورّيني',
  studyAllKinds: 'الكل',
  studyKindInk: 'حبر',
  studyKindBox: 'مربع نص',
  studyKindCover: 'تغطية',
  studyKindPicture: 'صورة',
  studyTagLabel: 'التاج',
  studyTagAll: 'كل التاجات',
  studyExamOnly: 'حاجات الامتحان',
  studyLoading: (done, total) => `بيقرا الصفحات… ${done} من ${total}`,
  studyEmpty: 'لسه مفيش حاجة في الملف ده.',
  studyNoMatch: 'مفيش حاجة مطابقة للفلتر ده.',
  studyPage: (page) => `صفحة ${page}`,
  studyMore: (left) => `ورّيني ${left} كمان`,
  studyCount: (shown, total) => `${shown} من ${total}`,
  studyExport: 'احفظ كنص',
  studyExportBusy: 'بيحفظ…',
  studyExportDone: (notes) => `اتحفظ ${notes} نوتة في`,
  elementPicture: (n) => `صورة ${n}`,
  elementImage: (n) => `صورة ${n} انت ضفتها`,
  elementTextBox: (n) => `صندوق نص ${n}`,
  elementCover: (n) => `غطاء ${n}`,
  elementPlaced: 'متحطة على الصفحة',
  secLibrary: 'فولدر الهاندتس',
  libraryFolderNone: 'لسه مفيش فولدر متختار',
  libraryFolderChoose: 'اختار فولدر',
  libraryFolderChange: 'غيّر الفولدر',
  libraryFolderClear: 'شيله',
  libraryRefresh: 'حدّث',
  libraryRefreshing: 'بيقرا الفولدر…',
  libraryRefreshReadout: (imported, known, skipped) => `${imported} جديد، ${known} موجود، ${skipped} اتخطّى`,
  libraryStatusMissing: 'الفولدر مش موجود خلاص.',
  libraryStatusNotFolder: 'المسار ده مش فولدر.',
  libraryStatusUnreadable: 'الفولدر مش مقروء.',
  libraryHint:
    'حدّد هنا فولدر الهاندتس مرة واحدة. الملفات الجديدة بتتقرا أول ما التطبيق يفتح، والبحث بيغطي كل اللي جواه.',
  searchScopeTitle: 'تدوّر فين',
  searchScopeDocument: 'الهاندت ده',
  searchScopeLibrary: 'المكتبة كلها',
  searchingLibrary: 'بيدوّر في كل الهاندتس…',
  searchLibrarySummary: (matches, files) => `${matches} نتيجة في ${files} هاندت`,
  searchKindNote: 'نوت',
  searchTruncated: 'القائمة طويلة واتقصّت. ضيّق الكلام تشوف الباقي.',
  searchTruncatedCount: (total) => `${total} نتيجة في الإجمالي، والقائمة اتقصّت.`,
  searchFailures: (count) => (count === 1 ? 'ملف واحد مقراش' : `${count} ملفات مقرتش`),
  searchNoResultsNoText: (pages) =>
    pages === 1
      ? 'مفيش نتيجة. فيه صفحة هنا من غير طبقة نص، شغّل التعرّف عليها وادوّر تاني.'
      : `مفيش نتيجة. فيه ${pages} صفحات من غير طبقة نص، شغّل التعرّف عليها وادوّر تاني.`,
  spotTop: 'فوق',
  spotMiddle: 'النص',
  spotBottom: 'تحت',
  spotLeft: 'شمال',
  spotCentre: 'النص',
  spotRight: 'يمين',

  picturesReplaced: 'الصورة اتغيّرت.',
  objectDeleted: 'اتشال.',
  objectCopied: 'اتنقل.',
  objectDuplicate: 'نسخة',
  compressKeptOriginal: 'اتحفظت نسخة من الأصل، فتقدر ترجّعه من النسخ.',
  compressRestoreOriginal: 'افتح النسخ',
  versionsAction: 'النسخ',
  versionsTitle: 'النسخ',
  versionsSubtitle:
    'قبل أي كتابة على الملف بتتحفظ نسخة منه ومن نوتسه. آخر خمس نسخ بتفضل محفوظة.',
  versionsEmpty: 'مفيش نسخ بالاسم ده.',
  versionsEmptyRename:
    'أول تعديل بيعمل نسخة. ولو الملف اتغيّر اسمه، نسخه بتفضل بالاسم القديم.',
  versionsCurrent: 'الحالية',
  versionsNoNotes: 'الملف بس',
  versionsWithNotes: 'ومعاه نوتسه',
  versionsRestore: 'رجّع',
  versionsConfirmTitle: (when) => `ترجّع نسخة ${when}؟`,
  versionsConfirmBody:
    'الرجوع بيرجّع الملف زي ما كان بالظبط في اللحظة دي، والنوتس معاه. أي شغل اتعمل بعده مش هيفضل في الملف. وتقدر ترجّعه: التطبيق بيحفظ نسخة من اللي موجود دلوقتي في أول القائمة.',
  versionsConfirmGo: 'رجّعها',
  versionsRestoring: 'بيرجّع…',
  versionsDone: 'اترجع. المستند اتفتح من جديد.',
  versionsEngineLead: 'المحرّك: ',
  versionsChecks: (count) => (count === 1 ? 'فحص واحد عدّى' : `${count} فحص عدّى`),
  versionsPages: (count) => (count === 1 ? 'صفحة واحدة' : `${count} صفحة`),
  versionsNotes: (count) => (count === 1 ? 'نوت واحد' : `${count} نوت`),
  versionsChecked: 'اللي اتفحص',
  versionsNoRoom: 'مفيش مساحة تكفي لحفظ نسخة، فمحصلش أي تغيير.',
  versionsReplacedUnreadable:
    'النسخة اتحطت مكان الملف بس مقرتش صح. الحالة اللي قبل الرجوع محفوظة في أول القائمة.',
  versionsClose: 'اقفل',
  versionsFootNote: 'الرجوع مش باب من ناحية واحدة: الحالة اللي قبله بتتحفظ نسخة كمان.',
  versionsSize: (text) => text,
  ocrEngineLead: 'محرك النص: ',
  ocrUnavailable: 'التعرّف مش شغّال في النسخة دي.',
  ocrPartial: 'ملف لغة ناقص.',
  toolRotate: 'لف الصفحات',
  toolRotateHint: 'لف الصفحة ربع أو نص أو تلات أرباع',
  toolDelete: 'امسح صفحات',
  toolDeleteHint: 'شيل صفحات من نسخة',
  toolReorder: 'رتّب من جديد',
  toolReorderHint: 'حدّد ترتيب المستند كله',
  toolExtract: 'اسحب صفحات',
  toolExtractHint: 'خلّي الصفحات اللي تسميها بس',
  toolSplit: 'اقسمه اتنين',
  toolSplitHint: 'الصفحات اللي قبل نقطة في ملف، والباقي في ملف تاني',
  toolInsert: 'حط صفحات',
  toolInsertHint: 'حط صفحات من PDF تاني في المستند ده',
  pagesLabel: 'الصفحات',
  pagesHint: 'مثال: 1، 3، 5-7.',
  orderLabel: 'الترتيب الجديد',
  orderHint: (pageCount, given) => `كل صفحة مرة واحدة، ${pageCount} صفحة. اتكتب ${given}.`,
  degreesLabel: 'اللف',
  splitAtLabel: 'اقسم عند صفحة',
  splitAtHint: (pageCount) => `الصفحة دي تبدأ الملف التاني. من 1 لـ ${pageCount}.`,
  sourceLabel: 'الصفحات من',
  sourceNone: 'مفيش ملف متختار',
  sourcePick: 'اختار PDF',
  toolRun: 'نفّذ',
  toolRunning: 'بيشتغل…',
  toolDone: (pages, outputs) => `اتكتب ${pages} صفحة · ${outputs}`,
  toolWarnings: (warnings) => warnings.join(' · '),
  toolCarryCame: (count) =>
    count === 1 ? 'علامة واحدة اتنقلت مع الصفحة' : `${count} علامات اتنقلت مع الصفحة`,
  toolCarryLeft: (count) =>
    count === 1
      ? 'علامة واحدة فضلت مع الصفحة اللي شلتها'
      : `${count} علامات فضلت مع الصفحة اللي شلتها`,
  toolCarryApproximate: (count) =>
    count === 1
      ? 'ملاحظة واحدة نزلت بالتقريب: كلمتها مش موجودة في الصفحة اللي اتنقلت لها'
      : `${count} ملاحظات نزلت بالتقريب: كلماتها مش موجودة في الصفحة اللي اتنقلت لها`,
  toolRefused: 'مرفوض',
  toolKeepsOriginal: 'الملف الأصلي بيفضل زي ما هو.',
  rotateWordsWarning: (pages) =>
    `لف الصفحة بيغيّر طريقة تقسيم كلماتها، فالنوتس على الصفحات دي ممكن تتحرك: ${pages}.`,
  picturesTitle: 'الصور',
  picturesNone: 'مفيش صور في الصفحة دي.',
  picturesRow: (index) => `صورة ${index}`,
  picturesHint: 'اختار واحدة، اسحبها على الصفحة، وDelete بيشيلها.',
  picturesInForm: 'داخل فورم',
  picturesInline: 'مدمجة',
  picturesAction: 'الصور',
  pictureMoved: 'الصورة اتحركت',
  pictureDeleted: 'الصورة اتشالت',
  pictureCovered: 'الصورة اتغطت بدل ما تتقص، يعني ممكن تكون لسه موجودة تحتها',
  compressTradeSmallest: 'أصغر ملف، ممكن يخفّف وضوح الخط الصغير والأشكال',
  compressTradeBalanced: 'سلايدات ونصوص يومية',
  compressTradeQuality: 'رسومات كثيفة وسكانر وطباعة',
  compressActualSize: 'الحجم الفعلي بيظهر بعد التصغير. وتقدر ترجع قبل الحفظ.',
  compressSaved: 'اتحفظ',
  compressSavedTo: 'اتحفظ في',
  compressNotSmaller: 'النسخة دي طلعت مش أصغر من الأصل.',
  compressSaves: (size, percent) => `اتوفّر ${size} · أصغر بنسبة ${percent}%`,
  compressAgain: 'صغّر تاني',
  compressBack: 'رجوع',
  peekMeta: (size, pages, notes) => `${size} · ${pages} صفحة · ${notes} ملاحظات`,
  notesAddNote: 'ضيف نوتة',
  notesPickPrompt: 'دوس على كلمة في الصفحة',
  deleteLeftGap: 'اتمسح، والفراغ فضل مكانه',
  deleteCovered: 'النص اتغطى بدل ما يتقص، يعني الكلمات القديمة لسه ينفع تتنقل بالنسخ',
  deleteRemoved: (text: string) => `اتمسح: "${text}"`,
  nudgeMoved: (blocks: number, points: number, marks: number, staying: number) => {
    const moved = `اتحرك ${blocks === 1 ? 'بلوك واحد' : `${blocks} بلوكات`} بمقدار ${points} نقطة`;
    const withMarks = marks > 0 ? `، واتحرك معاه ${marks === 1 ? 'علامة واحدة' : `${marks} علامات`}` : '';
    const left = staying > 0 ? `؛ و${staying === 1 ? 'علامة واحدة فضلت' : `${staying} علامات فضلت`} مكانها` : '';
    return moved + withMarks + left;
  },
  nudgeMarksDisagree: 'العلامة اللي اتحركت مش فوق النص اللي كانت متعالية عليه، فالحركة اترجعت.',
  nudgeOverlap: (words: number) =>
    `ده بينزل على ${words === 1 ? 'سطر نص موجود' : `${words} كلمة موجودة`}، وترتيب النص في الصفحة هيبوظ عند التزاحم. حرّكه تاني عشان تفصلهم.`,
  nudgeNothing: 'مفيش حاجة تتحرك: حدد النص الأول.',
  editCovered: 'التعديل اتحفظ بالطلاء بدل القص، يعني الكلمات القديمة لسه ينفع تتنقل بالنسخ',
  editCoveredArabic: 'النص العربي اتحفظ بالطلاء مش بالقص، يعني الكلمات القديمة لسه ينفع تتنقل بالنسخ',

  homeTitle: 'النوتس بتقعد على الكلمة اللي بتخصها',
  homeBody:
    'افتح هاندت ودوس على أي كلمة تعلّق عليها نوتة أو تحديد أو سؤال. كل حاجة بتفضل على جهازك.',
  dropTitle: 'اسحب PDF هنا',
  dropHint: 'أو دوس تختار ملف',
  recentsTitle: 'آخر اللي فتحته',
  recentPages: (count) =>
    count === 1 ? 'صفحة واحدة' : count === 2 ? 'صفحتين' : `${count} صفحة`,
  forgetRecent: 'شيله من القائمة',
  dropVeilTitle: 'سيب الملف عشان يفتح',

  noDocumentTitle: 'افتح هاندت عشان تبدأ',
  noDocumentBody:
    'اختار ملف PDF من جهازك. النوتس بتتخزن جنبه، فبترجع معاه تاني.',
  noDocumentHint: 'مفيش حاجة بتطلع من جهازك.',
  loadingPage: 'بيجهّز الصفحة…',
  hashWarning:
    'الـPDF اتغير بعد ما النوتس اتحفظت. النوتس لسه موجودة زي ما هي.',
  hashAcceptAction: 'رجّع النوتس على النسخة دي',

  settingsTitle: 'الإعدادات',
  settingsSubtitle: 'بتتطبق على البرنامج كله',
  closeSettings: 'اقفل الإعدادات',
  tipPencil: 'قلم رصاص - رفيع ودقيق',
  tipPen: 'قلم - الخط العادي',
  tipMarker: 'ماركر - عريض وشفاف',
  inkTitle: 'الحبر',
  hideFavourites: 'اخفي شريط الأقلام',
  favouritesRow: 'شريط الأقلام المحفوظة',
  notesSideRow: 'ناحية عمود الملاحظات',
  notesSideRowHint: 'الملاحظات تظهر على أي ناحية من الصفحة.',
  sideStart: 'شمال',
  sideEnd: 'يمين',
  favouritesRowHint: 'سيب شريط الأقلام المحفوظة ظاهر على الشاشة.',
  settingsBack: 'رجوع للمكتبة',
  secAppearance: 'الشكل',
  secNotes: 'الملاحظات',
  secPerformance: 'الأداء',
  tabLoadRow: 'التابات المفتوحة',
  pictureMoveRow: 'تحريك صورة جوّه إطار',
  pictureMoveWhole: 'حرّك الصورة',
  pictureMoveWholeHint: 'الصورة تتبع إيدك وتظهر كاملة، والإطار اللي كانت مقصوصة بيه يفضل مكانه.',
  pictureMoveFramed: 'حرّكها جوّه الإطار',
  pictureMoveFramedHint: 'القص يفضل زي ما هو، فالصورة تتحرك جوّه إطارها واللي برّه الإطار يفضل مستخبي.',
  tabLoadLight: 'توفير الذاكرة',
  tabLoadLightHint: 'الملف بيتحمّل من جديد لما ترجع للتاب. أبطأ شوية، بس أخف على الأجهزة القديمة.',
  tabLoadInstant: 'تبديل فوري',
  tabLoadInstantHint: 'الملفات المفتوحة تفضل محمّلة. بياخد رام أكتر، ومناسب لو جهازك جديد وفيه ٨ جيجا أو أكتر.',
  tabLoadFallbackNote: 'لو الرام قربت تخلص، هيحوّل لوضع توفير الذاكرة لوحده.',
  tabLoadFellBack: 'الرام قربت تتملي — حولنا لوضع توفير الذاكرة مؤقتاً.',
  tabLoadDismiss: 'اقفل التنبيه',
  tabLoadWorking: 'بيحمّل الملف',
  tabReloading: 'بيعيد تحميل الملف',
  secKeyboard: 'الكيبورد',
  secAbout: 'عن البرنامج',
  notesPanelRow: 'عمود الملاحظات',
  notesPanelRowHint: 'سيب عمود الملاحظات مفتوح جنب الصفحة.',
  aboutBody: 'RustyNotes بيقرا المنشورات الطبية على الجهاز ده بس. الملاحظات والحبر بيتخزنوا في قاعدة البيانات المحلية، ومفيش حاجة بتترفع.',
  shortcutSlots: 'اختار خانة قلم',
  shortcutModes: 'غيّر الوضع',
  shortcutTools: 'تحديد، قلم، نص',
  shortcutSearch: 'دوّر في الملف',
  shortcutDelete: 'امسح التحديد',
  shortcutUndo: 'تراجع عن آخر خطوة',
  shortcutRedo: 'رجّع آخر خطوة',
  themeRow: 'المظهر',
  themeRowHint: 'بريسيتات ألوان، بتتبدل من التوكنز بس',
  languageRow: 'اللغة',
  languageHint: 'لغة الواجهة واتجاهها',
  noteColoursRow: 'ألوان النوتس',
  noteColoursHint: 'نوتة، تحديد، سؤال',
  shortcutsTitle: 'الكيبورد',
  shortcutPages: 'تنقّل بين الصفحات',
  shortcutZoom: 'تكبير وتصغير',
  shortcutPanel: 'إظهار أو إخفاء النوتس',
  shortcutClose: 'قفل المحرر أو النافذة',
  aboutRow: 'RustyNotes',
  versionLabel: 'الإصدار',

  exportTitle: 'تصدير النوتس',
  exportSubtitle: (count) =>
    count === 1
      ? 'نوتة واحدة هتتكتب جوه الـPDF'
      : `${count} نوتة هتتكتب جوه الـPDF`,
  exportScopeNote:
    'التصدير بيكتب النوتس على نسخة من الهاندت. الملف الأصلي مش بيتغير.',
  exportChoose: 'اختار مكان الحفظ',
  exporting: 'بيتصدّر…',
  exportClose: 'اقفل نافذة التصدير',
  exportStatTotal: 'نوتة في المستند',
  exportStatPage: 'في الصفحة دي',

  toolSelect: 'تحديد',
  toolPen: 'قلم',
  toolText: 'نص',
  toolSelectHint: 'دوس على كلمة عشان نوتة، أو على علامة عشان تختارها · Delete يشيلها',
  toolPenHint: 'ارسم على الصفحة · 1 2 3 لأقلامك، V تحديد، T نص',
  toolTextHint: 'دوس أو اسحب على الصفحة تحط مربع نص · Enter يحفظ',
  inkColour: 'لون الحبر',
  inkWidth: 'سمك القلم',
  textPlaceholder: 'اكتب هنا…',
  deleteSelection: 'امسح اللي مختاره',
  toastMarkDeleted: 'العلامة اتشالت',
  toastUndone: 'آخر خطوة اتلغت',
  toastRedone: 'آخر خطوة رجعت',
  toastNothingToUndo: 'مفيش خطوة تتراجع',
  toastNothingToRedo: 'مفيش خطوة ترجع',
  exportIncludesMarks: 'الخطوط ومربعات النص بتتكتب كمان.',

  modeRead: 'قراءة',
  modeAnnotate: 'نوتس',
  modeEdit: 'تعديل',
  modeReadHint: 'السكرول بيقرا على طول · الأسهم تقلّب الصفحة · Ctrl+عجلة تكبير',
  modeAnnotateHint: 'دوس على كلمة عشان نوتة، أو ارسم بالقلم · 1 قراءة، 3 تعديل',
  modeEditHint: 'اختار صفحات من الشريط: لف، نقل، إدراج، حذف، دمج · Shift+2 للنوتس',
  opRotate: 'لف الصفحة',
  opMove: 'نقل الصفحة',
  opDelete: 'حذف الصفحة',
  opInsert: 'إدراج صفحة فاضية',
  opMerge: 'دمج PDF تاني',
  opCover: 'تغطية / حجب',
  opImage: 'حط صورة',
  imagePlaced: 'الصورة اتحطت',
  opPending: 'بتيجي مع أوامر Rust',
  editEmptyTitle: 'أدوات الصفحة بتتوصل دلوقتي',
  editEmptyBody:
    'اللف والنقل والإدراج والدمج والحذف والتغطية مبنيين هنا، وبيشتغلوا أول ما أوامر Rust توصل.',

  pendingChanges: (count) =>
    count === 1 ? 'تغيير واحد معلّق' : `${count} تغييرات معلّقة`,
  pendingNote: 'مفيش حاجة اتغيرت في الملف لسه.',
  discardPlan: 'امسح الخطة',
  discardConfirm: 'تمسح الخطة المعلّقة؟',
  discardNo: 'سيبها',
  planCleared: 'الخطة المعلّقة اتشالت',

  thumbnailsAria: 'الصفحات',
  thumbPage: (page, notes) =>
    notes === 0 ? `صفحة ${page}` : `صفحة ${page}، ${notes} نوتس`,
  mergeShort: 'دمج',
  blankPage: 'صفحة فاضية',
  mergedChip: 'مدمج',
  mergedSlot: (name) => (name ? `صفحة مدمجة من ${name}` : 'صفحة مدمجة'),
  pageActionsAria: 'أدوات الصفحة',
  selectionCount: (count) =>
    count === 1 ? 'صفحة واحدة محددة' : `${count} صفحات محددة`,
  actRotateLeft: 'لف لليسار',
  actRotateRight: 'لف لليمين',
  actMoveUp: 'طلّع',
  actMoveDown: 'نزّل',
  actInsert: 'إدراج صفحة فاضية بعدها',
  actDelete: 'حذف الصفحات دي',
  clearSelection: 'إلغاء التحديد',
  planExportWarn: 'التصدير مش موصول بالخطة لسه.',
  editRailHint: 'اختار صفحات من الشريط تلفها أو تنقلها أو تحذفها أو تدمج',
  planExportFailed: 'التصدير بالخطة فشل. الخطة لسه موجودة.',
  paletteAria: 'أدوات القلم',
  libraryTitle: 'المكتبة',
  sidebarDocument: 'المستند',
  shellAria: 'الأماكن',
  moveToFolder: 'نقل لفولدر',
  noFolder: 'من غير فولدر',
  newFolder: 'فولدر جديد',
  folderName: 'اسم الفولدر',
  createFolder: 'اعمل',
  renameFolder: 'غيّر اسم الفولدر',
  deleteFolder: 'امسح الفولدر',
  folderEmpty: 'مفيش حاجة هنا لسه.',
  folderMore: 'خيارات الفولدر',
  folderFavourite: 'حطّه في المفضلة',
  folderUnfavourite: 'شيله من المفضلة',
  folderFavouriteTitle: 'مفضّل',
  folderColour: 'اللون',
  folderShape: 'الشكل',
  folderLookDefault: 'الشكل الأصلي',
  folderColourAria: (key) => `لون ${key}`,
  folderShapeAria: (key) => `شكل ${key}`,
  folderDeleteAsk: 'تمسح',
  folderDeleteMark: '؟',
  folderDeleteKeep: 'امسح الفولدر وسيب الملفات',
  folderDeleteWithFiles: (count) =>
    `امسح الفولدر و${count} ${count === 1 ? 'ملف' : 'ملفات'} اللي جوّه من المكتبة`,
  folderDeleteBodyWithFiles: (count) =>
    `الفولدر و${count === 1 ? 'الملف اللي جوّه' : `${count} ملف اللي جوّه`} بيتشالوا من المكتبة بس. مفيش أي حاجة على جهازك بتتمسح: ${count === 1 ? 'الملف فضل' : 'الملفات فضلت'} مكان ${count === 1 ? 'ما هو' : 'ما هم'}، ولينكات زمايلك شغالة زي ما هي.`,
  folderDeleteStopped: (removed, total, name) =>
    `وقفت بعد ${removed} من ${total}. "${name}" لسه في المكتبة.`,
  removedTitle: 'اللي شلته من المكتبة',
  removedBody:
    'الهاندتس دي متشالة من المكتبة بس. مفيش حاجة منهم اتمسحت: كل واحد فيهم لسه مكانه بالظبط، ولينكه شغال.',
  removedEmpty: 'مفيش حاجة متشالة.',
  removedReturnsTo: (folder) => `يرجع لـ ${folder}`,
  removedRestore: 'رجّعه',
  removedMissing: 'الملف مش موجود خلاص',
  refreshNoFolder: 'مفيش فولدر هاندتس متحدد لسه.',
  refreshFailed: 'مش عارف أقرا الفولدر.',
  refreshNothingNew: (known) => `مفيش جديد. ${known} هاندت كانوا موجودين.`,
  refreshCame: (imported, known) => `${imported} هاندت جداد نزلوا. ${known} كانوا موجودين.`,
  folderDeleteBody:
    'الهاندتس اللي جوّه بتفضل في المكتبة من غير فولدر، والفولدرات اللي جوّه بتطلع مكانه. مفيش أي حاجة على جهازك بتتغير.',
  folderNewInside: (name) => `فولدر جديد جوّه ${name}`,
  folderExpand: 'اعرض اللي جوّه',
  folderCollapse: 'اخفي اللي جوّه',
  libraryEmpty: 'افتح هاندت وهيتحفظ هنا.',
  librarySubtitle: 'كل الهاندتس اللي فتحتها، مرتبة بالمجلدات.',
  selectionCopied: 'اتنسخ التحديد',
  editText: 'عدّل النص',
  editTextTitle: 'استبدل النص ده',
  editTextApply: 'طبّق',
  editTextWorking: 'بيحفظ الصفحة…',
  editTextDone: 'اتغيّر النص',
  editSubstituteFace: (character: string) =>
    `اتغيّر، بس بخط تاني: خط الصفحة دي مش فيه ${character}، فالكلام الجديد شكله هيبقى مختلف عن باقي السطر`,
  editSubstituteFaceUnknown:
    'اتغيّر، بس بخط تاني: خط الصفحة دي مش قادر يكتب الكلام الجديد، فشكله هيبقى مختلف عن باقي السطر',
  editSubstituteNoFont: (font: string) =>
    `اتغيّر بخط بديل: الـ PDF ده مش شايل خط ${font}، فالكلام الجديد اتكتب بخط تاني. لو صدّرت الـ PDF بخطوط مدمجة هيطلع بنفس الخط.`,
  editSubstituteMissingLetter: (letter: string) =>
    `اتغيّر بخط بديل: حرف "${letter}" مش موجود في الجزء المدمج من الخط ده، فالكلام الجديد بس اتكتب بخط تاني.`,
  editTextNoRange: 'النص ده مش قابل للتعديل: مفيش سطر قابل للتعديل هنا.',
  editBoxGrowLines: (lines: number) =>
    `الصندوق ده محتفظ بـ ${lines} سطور: Grow بيوسّعه لليمين بدل ما يزود سطور. اختار Wrap لو عايز الكلام ينزل سطور أكتر.`,
  editWrapCannotAdd:
    'Wrap هيزوّد السطور عن اللي في الصندوق، والصفحة دي مش بتستقبل سطر جديد لسه: الكلام هينزل فوق السطر اللي تحته. مفيش حاجة اتكتبت.',
  editWrapCannotRemove:
    'Wrap هيسيب الكلام على سطور أقل من اللي في الصندوق، والصفحة دي مش بتقفل السطر الزيادة لسه. مفيش حاجة اتكتبت.',
  boxGrow: 'Grow',
  boxWrap: 'Wrap',
  boxWidthRule: 'الصندوق ده بياخد كلام أكتر إزاي',
  boxWidthHandle: 'اسحب لتغيير العرض، والكلام هيتلف من جديد',
  boxWidthNeedsLine: 'الصندوق ده مش بياخد سطر جديد لسه، فمش هينفع يبقى أضيق من كده.',
  boxWidthNeedsFewer: 'كده هيفضل سطر فاضي في الصندوق، فالعرض بيقف هنا.',
  boxWidthNoRoom: 'الصندوق ده واصل لآخر الصفحة خلاص، فمفيش مساحة يزيد فيها.',
  boxWidthDone: 'الكلام اتوزّع من جديد واتكتب مكانه',
  boxWidthNothing: 'مااتكتبش حاجة: الصفحة رجعت زي ما هي بالظبط',
  editOneLineOnly: 'الصندوق ده كان مغطي أكتر من سطر من غير سحب، فاتقصّر على السطر اللي ضغطت عليه',
  boxPanelTitle: 'الصندوق ده',
  boxPanelEmpty: 'صندوق فاضي',
  boxPanelLine: 'سطر',
  boxPanelLines: 'سطور',
  boxPanelAdd: 'ضيف على الصفحة',
  boxPanelAddText: 'نص',
  boxPanelAddTable: 'جدول',
  boxPanelAddImage: 'صورة',
  boxPanelFonts: 'الخطوط في الصفحة دي',
  boxPanelFontsPending: 'نص الصفحة لسه ما اتقريش، فالخطوط مش متعدّدة.',
  boxPanelFontsUnclassified:
    'العدّ جاي من نص الصفحة. إن الملف شايل الخط نفسه ده بيتقرر مع مسار الخطوط، وهيبان هنا لما يشتغل.',
  boxPanelGrouping: 'السطور بتتجمّع إزاي',
  boxPanelGroupAuto: 'تلقائي',
  boxPanelGroupLine: 'سطر',
  boxPanelSave: 'حفظ',
  boxPanelSaving: 'بيحفظ…',
  boxPanelTableMissing: 'إضافة جدول لسه مش مبنية؛ الزرار سايبه هنا عشان القايمة تبقى كاملة.',
  boxPanelImageMissing: 'إضافة صورة من هنا لسه مش مبنية؛ بانل الصور بيضيفها دلوقتي.',
  editTextUseDelete: 'لو عايز تشيل النص ده استخدم Delete. تفريغ الصندوق مش بيمسحه.',
  refusalNoRoom: 'مفيش مساحة كفاية في السطر ده للنص الجديد. قصّره، أو انزّله السطر اللي بعده.',
  refusalEmpty: 'السطر ده ما ينفعش يفضل فاضي. امسح السطر نفسه بدل ما تفضيه.',
  refusalUnsupported: 'السطر ده ما ينفعش يتعدل لسه. الملف بتاعك ما اتغيرش.',
  refusalMultiRun: 'السطر ده فيه أكتر من نوع خط، والنسخة دي ما بتقدرش تعيد كتابته. جرّب تحدد جزء أصغر.',
  refusalAlignment: 'الصفحة ونصها مش متطابقين هنا، فالتعديل ما اتعملش. الملف بتاعك ما اتغيرش.',
  refusalUnnamed: 'فيه حرف في السطر ده مش مقروء من الملف، فما ينفعش يتكتب تاني. الملف بتاعك ما اتغيرش.',
  refusalGeneric: 'التعديل ده ما اتعملش. الملف بتاعك ما اتغيرش.',
  editTextModeSwitch: 'وضع التعديل: غيّر الكلام وبعدين Enter',
  windowMinimize: 'صغّر',
  windowMaximize: 'كبّر',
  windowClose: 'اقفل',
  selectionActions: 'التحديد',
  copySelection: 'انسخ',
  highlightSelection: 'تظليل',
  noteSelection: 'ملاحظة',
  questionSelection: 'سؤال',
  tabsAria: 'الملفات المفتوحة',
  closeTab: 'اقفل',
  backToLibrary: 'ارجع للمكتبة',
  paletteDrag: 'اسحب الأدوات',
  quickSlots: 'الأزرار السريعة',
  slotFilled: (index, kind) => `زر ${index}: ${kind}`,
  slotEmpty: (index) => `زر ${index} فاضي`,
  slotHint: (index) => `زر ${index} · Shift لتغييره`,
  slotAssignHint: (index) => `دوس تحط القلم الحالي في زر ${index}`,
  penColour: 'اللون',
  penColourPick: 'اختار أي لون',
  penSize: 'الحجم',
  penOpacity: 'الشفافية',
  opacityNotExported: 'الـ PDF مش بيخزّن شفافية، فالخط في الملف المصدَّر بيطلع صلب.',
  favourites: 'المفضلة',
  saveFavourite: 'احفظ الحالي في المفضلة',
  noFavourites: 'مفيش حاجة محفوظة لسه.',
  loadFavourite: 'حمّل',
  updateFavourite: 'استبدلها بالقلم الحالي',
  deleteFavourite: 'امسح',
  toolNote: 'حط نوت',
  toolHighlighter: 'قلم تحديد',
  favouriteSaved: 'اتحفظ في المفضلة',
  slotAssigned: 'الزر اتظبط',
  exportedPlan: (pages) => `اتصدّر ${pages} صفحة بالخطة`,
  exportSkipped: (count) => `${count} مارك مش اتطبقوا واتخطّوا`,
  exportImageFailures: (count, pages) =>
    `${count} صور مش اتحطّت (صفحة ${pages} في الملف المصدَّر)`,
  mergeFailed: (names) => `مش قادر أقرا ${names}، فمتدمجش.`,
  planNeedsPageCount: (names) => `عدد صفحات ${names} مش معروف، فصفحاته مش هتتدرج لسه.`,
  mergedFlash: (count) =>
    count === 1 ? 'اتضاف ملف واحد للخطة' : `اتضاف ${count} ملفات للخطة`,

  recentMissing: 'الملف مش موجود',

  searchTitle: 'دوّر في الهاندت',
  searchPlaceholder: 'دوّر في المستند كله…',
  searchHint: 'اكتب حرفين على الأقل. Ctrl+F يفتح البحث في أي وقت.',
  searching: 'بيدوّر…',
  searchNoResults: 'مفيش حاجة في الهاندت بالكلمة دي.',
  searchResults: (count) =>
    count === 1 ? 'نتيجة واحدة' : count === 2 ? 'نتيجتين' : `${count} نتيجة`,
  closeSearch: 'اقفل البحث',

  /* the folder in the cloud */
  secDrive: 'فولدر الدرايف',
  driveRow: 'لينك الفولدر',
  driveRowHint:
    'الصق لينك فولدر متشارك باللينك. ملفاته بتظهر هنا، ومفيش حاجة بتتنزّل غير لما تطلبها.',
  driveConnect: 'اربط الفولدر',
  driveDisconnect: 'افصل الفولدر',
  driveLinked: (folderId) => folderId,
  driveLinkedLabel: 'الفولدر المربوط',
  driveAutoRow: 'نزّل الملفات الجديدة أوتوماتيك',
  driveAutoHint:
    'مقفول في الأصل. أي حد الفولدر متشارك معاه يقدر يحط ملف، فافتحه بس لفولدر واثق فيه: ملفاته الجديدة تتنزّل وتفضل محفوظة عندك.',
  driveAutoNeedsFolder: 'اربط فولدر الأول.',
  libraryDrive: 'فولدر الدرايف',
  driveInCloud: 'في السحابة',
  driveOffline: 'محفوظ',
  driveUpdate: 'فيه نسخة أحدث',
  driveUpdateAction: 'نزّل النسخة الجديدة',
  driveNotPdf: 'مش PDF',
  driveNotPdfWhy: 'البرنامج بيقرا PDF بس، فالملف ده بيتعرض ومش بيتفتح.',
  driveDownload: 'نزّل',
  driveDownloading: 'بينزّل…',
  driveDownloadAll: 'نزّل الكل',
  driveRefresh: 'حدّث الفولدر',
  driveForget: 'امسح النسخة',
  driveEmpty: 'مفيش ملفات في الفولدر.',
  driveUnlinked: 'مفيش فولدر درايف مربوط.',
  driveUnlinkedHint: 'ضيف فولدر متشارك باللينك من الإعدادات، وملفاته هتظهر هنا.',
  driveKept: (size, limit) => `${size} محفوظ عندك، لحد ${limit}`,
  driveListed: (files, cloud) => `${files} ملف · ${cloud} في السحابة`,
  driveBulkDone: (downloaded, bytes) =>
    downloaded === 1 ? `اتنزّل ملف واحد · ${bytes}` : `اتنزّل ${downloaded} ملفات · ${bytes}`,
  driveBulkNothing: 'كل اللي في الفولدر موجود عندك خلاص.',
  driveNoKey: 'مفيش مفتاح Drive API متسجل. الصق مفتاح من الإعدادات، تحت "إعدادات متقدمة"، عشان تقرا فولدر متشارك.',
  driveKeyNote:
    'اللينك محتاج مشروع Google Cloud مجاني ومفتاح Drive API شغال، ومحتاج حساب جوجل. مفيش كارت ومفيش فلوس: المشروع بيفضل جوه حصة الدرايف المجانية. المفتاح بيتحفظ في إعداداتك على الجهاز؛ اللي تديهوله يقدر يصرف من الحصة، ومش أكتر.',
  driveKeyRow: 'مفتاح Drive API',
  driveKeyRowHint:
    'الصق المفتاح من Google Cloud مرة واحدة. بيتحفظ مع إعداداتك على الجهاز، ومش بيظهر تاني، ومش بيتبعت لحاجة غير الدرايف.',
  driveKeySave: 'احفظ المفتاح',
  driveKeyClear: 'امسح المفتاح',
  driveKeySaved: 'النسخة دي فيها مفتاح درايف جاهز.',
  driveAdvanced: 'إعدادات متقدمة',
  driveAdvancedHint: '(لو بتستخدم مفتاحك)',
  kinds: {
    note: 'نوتة',
    highlight: 'تحديد',
    question: 'سؤال',
  },
};

export const TRANSLATIONS: Record<UiLang, UiStrings> = { en, ar };

export function getStrings(lang: UiLang): UiStrings {
  return TRANSLATIONS[lang];
}
