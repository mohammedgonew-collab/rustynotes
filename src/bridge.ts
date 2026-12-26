import { invoke } from '@tauri-apps/api/core';
import { open as openDialog, save as saveDialog } from '@tauri-apps/plugin-dialog';
import { createMockApi, listenToMockOcr } from './mock';
import type { PlanExportPayload } from './plan';

export type BBox = { x0: number; y0: number; x1: number; y1: number };
/** What kind of thing a page object is, as the object editor sees it. */
export type PageObjectKind = 'path' | 'image' | 'text' | 'shading' | 'form' | 'unsupported';
/** One object a page is drawn from, with the box it covers in page points. */
export type NudgeReport = {
  page_index: number;
  blocks: number;
  runs: number;
  dx: number;
  dy: number;
  rect: [number, number, number, number];
};

export type PageObject = {
  index: number;
  kind: PageObjectKind;
  bbox: BBox;
  refusal: string | null;
};
export type PageSize = { index: number; width: number; height: number };
export type Word = {
  word_index: number;
  line_index: number;
  text: string;
  bbox: BBox;
};
export type PageWords = {
  page_index: number;
  has_text_layer: boolean;
  width: number;
  height: number;
  words: Word[];
};
/** One character of a page's text layer, in unrotated page points. A line
    break arrives as "\r\n" with a zero box and is skipped when ranging. */
export type PageChar = {
  index: number;
  text: string;
  bbox: [number, number, number, number];
  /** The run's own face, size in points and colour, as the engine reports them. */
  font?: string;
  font_size?: number;
  color?: string;
};

/** The optional restyle arguments `edit_page_text` accepts beside the text. */
/** One run to rewrite, for the all-or-nothing batch call. */
/* ------------------------------------------------------------------- OCR */
/* What the engine says about a page's text, before anything is run. */
export type OcrState = 'HasText' | 'Recognised' | 'NeedsOcr';
export type OcrPageStatus = {
  page_index: number;
  state: OcrState;
  text_chars: number;
  languages: string[];
  words: number;
};
/* Whether recognition can run at all, and which language files are installed.
   Computing it opens the engine library and reads its data folder, so it is
   cheap but not free: it is asked for when a document opens, not per render. */
export type OcrLanguageFile = { code: string; file: string; present: boolean };
export type OcrReadiness = {
  available: boolean;
  engine: string | null;
  data_dir: string;
  languages: OcrLanguageFile[];
  reason: string | null;
};
export type OcrStatusReport = {
  readiness: OcrReadiness;
  pages: OcrPageStatus[];
};
export type OcrOutcome =
  | 'Recognised'
  | 'AlreadyHasText'
  | 'AlreadyRecognised'
  | 'NoWords'
  | 'Failed';
export type OcrPageReport = {
  page_index: number;
  outcome: OcrOutcome;
  words: number;
  mean_confidence: number;
  languages: string[];
  elapsed_ms: number;
  error: string | null;
};
export type OcrDocumentReport = {
  pages: OcrPageReport[];
  recognised: number;
  skipped: number;
  failed: number;
  elapsed_ms: number;
};
/* The two shipped language packs. null means both of them. */
export type OcrLanguage = 'eng' | 'ara';
/* --------------------------------------------------------------- versions */
/* One copy of the notes database that belongs to a kept version. */
export type NotesCopy = {
  id: string;
  path: string;
  bytes: number;
  digest: string | null;
};
/* One kept copy of a file: the PDF and its notes together, as they stood. */
export type FileVersion = {
  /** The copy's name in the store; this is what a restore takes. */
  id: string;
  file_name: string;
  path: string;
  /** `2026-12-22T23:41:07Z`, UTC. */
  taken_at: string;
  /** The same moment in Unix seconds, for local time. */
  taken_at_unix: number;
  bytes: number;
  digest: string | null;
  notes: NotesCopy | null;
  /* Not in the engine's Version today. They arrive with the .meta written beside
     each copy; until then they are absent and the row shows what it has. */
  pages?: number | null;
  notes_count?: number | null;
};
/* What a restore did. */
export type RestoreReport = {
  /** The file's name, not its path. */
  file: string;
  version: FileVersion;
  /** A copy of what the file held before the restore, so it can be undone. */
  previous: FileVersion | null;
  bytes: number;
  digest: string;
  /** What the restored file holds, in one line. */
  structure: string;
  notes: NotesCopy | null;
  /** The checks that passed, in the order they ran. */
  checks: string[];
};

export type TextEditRange = {
  start: number;
  end: number;
  new_text: string;
};

/** One step of a plan: a delete or an edit, applied in the order given. */
export type PlanStep =
  | { kind: 'delete'; ranges: Array<{ start: number; end: number }>; close_gap?: boolean }
  | { kind: 'edit'; ranges: TextEditRange[] };

/** What one step of a plan did. */
export type StepReport =
  | { kind: 'deleted'; reports: DeleteTextReport[] }
  | { kind: 'edited'; reports: EditTextResult[] };

/** A picture on a page, as `page_pictures` describes it. */
export type PagePicture = {
  page_index: number;
  bbox: BBox;
  width_px: number;
  height_px: number;
  /** Null when the picture is painted inline rather than as an object. */
  object_number: number | null;
  object_generation: number | null;
  /** Its index among the inline pictures on the page. */
  draw: number;
  in_form: boolean;
};

export type PictureReport = {
  page_index: number;
  landed_on: number;
  method: 'stream' | 'cover';
  from: BBox;
  to: BBox | null;
  object_dropped: boolean;
  pages_checked: number;
  stray_pixel_changes: number;
};

/** What the page tools report: pages written plus anything they want to warn about. */
/** What followed a page and what did not, on every page operation. The engine
    counts the marks; the totals below are the sums of these fields. */
export type PageCarry = {
  notes: {
    carried: number;
    dropped: number;
    moved: number;
    /** Notes placed by position alone: their word was not on the page they
        moved to. */
    approximate: number;
    warnings: string[];
  };
  marks: {
    strokes: number;
    boxes: number;
    rects: number;
    images: number;
    dropped: number;
    /** Marks turned with their page. */
    rotated: number;
    warnings: string[];
  };
};

export type PageToolReport = {
  pages_written?: number;
  warnings?: string[];
  /** Present on every page operation: rotate, delete, reorder, extract,
      insert and split. Absent only from an older engine. */
  carry?: PageCarry;
  [key: string]: unknown;
};

/** What `delete_page_text` reports: how far the blocks below moved, in points. */
export type DeleteTextReport = {
  /** The words the engine actually removed, as the file now reads. */
  old_text: string;
  shift: number;
  lines_shifted: number;
  covered?: boolean;
};

export type TextStyleArgs = {
  colorHex?: string;
  fontSize?: number;
  moveDx?: number;
  moveDy?: number;
};

/** What the backend did to the file when a run was rewritten in place. */
/** One line the engine wrote below a run, and where it landed. */
export type AddedLine = {
  text: string;
  /** Font resource the line was drawn with: the run's own, or the bundled face. */
  font: string;
  /** Every font resource the line draws from, in drawing order. Two when its words
      come from two runs; each part is drawn with its own resource and codes. */
  fonts: string[];
  font_size: number;
  /** Baseline in unrotated page space. */
  baseline: number;
  rect: [number, number, number, number];
  used_fallback: boolean;
  /** The first character the page font could not draw, when it could not draw the line. */
  missing_char: string | null;
};

/** What a wrap that wrote extra lines did. */
export type WrapLinesResult = {
  report: EditTextResult;
  /** The lines written below the run, top first. */
  added: AddedLine[];
};

export type EditTextResult = {
  page: number;
  font: string;
  font_size: number;
  old_text: string;
  new_text: string;
  used_fallback: boolean;
  missing_char: string | null;
  width_old: number;
  width_new: number;
  rect_old: [number, number, number, number];
  rect_new: [number, number, number, number];
  rotation: number;
  /* What the newer engine adds to the same answer. */
  resized?: boolean;
  moved?: boolean;
  gap_shift?: number;
  /** True when the change was painted over the text rather than cut out. */
  covered?: boolean;
};

export type NoteKind = 'note' | 'highlight' | 'question';
export type Anchor = {
  file_hash: string;
  page_index: number;
  word_index: number;
  line_index: number;
  bbox: BBox;
  word_text: string;
  context_before: string;
  context_after: string;
};
export type Note = {
  id: number;
  kind: NoteKind;
  tag: string | null;
  body: string;
  anchor: Anchor;
  created_at: number;
  updated_at: number;
};
export type HashWarning = { stored: string; current: string };
export type OpenResult = {
  path: string;
  /** The PDF the pages come from: the same file, unless a deck was converted. */
  render_path: string;
  file_hash: string;
  page_count: number;
  pages: PageSize[];
  hash_warning: HashWarning | null;
};
export type ExportResult = { annotations_written: number; pages_touched: number };

/** The converter the app offers once, the first time a deck is opened. */
export type PptStatus = {
  pinned: boolean;
  installed: boolean;
  version: string;
  licence: string;
  source_url: string;
  compressed_bytes: number;
  unpacked_bytes: number;
  partial_bytes: number;
  running: boolean;
  engine_version: string | null;
};

/** One progress report from the converter download. */
export type PptInstallEvent = {
  phase: 'downloading' | 'verifying' | 'extracting' | 'done' | 'failed';
  received: number;
  total: number;
  error: string | null;
};

/** What accepting the hash warning did: the marks moved to the file's current hash. */
export type HashAcceptResult = {
  moved: number;
  from: string[];
  already_here: number;
  file_hash: string;
};

/** What switching to a file did: where it came from, and what is kept warm. */
export type TabSwap = {
  path: string;
  /** Where the pages are read from: the PDF itself, or the converted copy of a deck. */
  render_path?: string;
  file_hash: string;
  page_count: number;
  pages: PageSize[];
  hash_warning: HashWarning | null;
  /** True when the file came back from the kept set: nothing was re-read. */
  reused: boolean;
  /** Sessions kept warm after the switch, and what they hold together. */
  kept: number;
  bytes: number;
  /** True when the tab we left did not fit the budget and was let go. */
  refused: boolean;
};

/** What the kept set holds after it was cleared or trimmed. */
export type ParkedReport = { kept: number; bytes: number };

/** A point on the page, in PDF points (origin bottom-left, y up). */
export type Point = { x: number; y: number };
/** An sRGB colour as three 0..255 integers, matching Rust's [u8; 3]. */
export type Rgb = [number, number, number];

export type StrokeKind = 'pen' | 'highlighter';

export type Stroke = {
  id: number;
  page_index: number;
  points: Point[];
  color: Rgb;
  /** Pen width in PDF points. */
  width: number;
  /** Which tool drew it. */
  kind: StrokeKind;
  /** Opacity 0..1; the export writes it as a real transparency group. */
  alpha: number;
  created_at: number;
  updated_at: number;
};

/** One match from the report search. The shape is the same in both scopes; the
 *  file fields are null when the search was the open document. */
export type SearchHit = {
  page_index: number;
  word_index: number;
  line_index: number;
  /** The match's own box, in PDF points like the page words. */
  bbox: BBox;
  /** One box per line the match covers: a phrase across a line is two boxes. */
  rects: BBox[];
  snippet: string;
  /** The matched words, for marking inside the snippet. */
  text: string;
  start: number;
  end: number;
  kind: 'text' | 'note';
  file_path: string | null;
  file_name: string | null;
  note_id: number | null;
  note_kind: string | null;
  tag: string | null;
};

/** The open document's search report. */
export type SearchReport = {
  query: string;
  hits: SearchHit[];
  /** Every match, including any the hit list was capped below. */
  total_matches: number;
  pages_with_matches: number;
  pages_searched: number;
  /** True when hits were capped; total_matches is the truth. */
  truncated: boolean;
  case_sensitive: boolean;
  scope: 'document' | 'library';
  /** Scanned pages: say they have no text layer rather than "no match". */
  pages_without_text: number;
  notes_searched: number;
  elapsed_ms: number;
};

/** One file's share of a library search. */
export type LibraryFile = {
  path: string;
  name: string;
  page_count: number;
  match_count: number;
  pages_with_matches: number;
  hits: SearchHit[];
  first_page: number | null;
  first_snippet: string | null;
};

/** A whole-library search: files that matched, and files it could not read. */
export type LibraryReport = {
  folder: string;
  query: string;
  files_scanned: number;
  files_with_matches: number;
  total_matches: number;
  /** Most matches first. */
  matches: LibraryFile[];
  failures: { path: string; name: string; error: string }[];
  /** Left unread because max_files was reached. */
  skipped_files: number;
  truncated: boolean;
  scope: 'library';
  /** Echoed: a result whose token is not the latest is dropped. */
  request_id: string;
  elapsed_ms: number;
};

/** The handouts folder, and what the last refresh did with it. */
export type LibraryFolderState = {
  folder: string | null;
  status: 'unset' | 'ok' | 'missing' | 'not_a_folder' | 'unreadable';
  imported: number;
  known: number;
  skipped: number;
  unreadable: number;
  message: string | null;
};

/* ------------------------------------------------- the folder in the cloud */

/** One file in the linked Drive folder, as the library shows it.
 *
 * A row exists whether or not the file has been downloaded: `downloaded` says
 * whether a copy is on this machine, and `is_pdf` says whether the app will
 * ever open it. A row that is not a PDF is listed and nothing else. */
export type CloudFile = {
  id: string;
  name: string;
  mime_type: string | null;
  size: number | null;
  modified: string | null;
  is_pdf: boolean;
  downloaded: boolean;
  local_path: string | null;
  fetched_at: number | null;
  /** The copy on disk is older than the file the folder has now. The copy is kept;
   * the library offers the new version instead of calling this row offline. */
  needs_update: boolean;
};

/** The cloud side of the library: the folder, its setting and its rows. */
export type CloudState = {
  folder_id: string | null;
  auto_download: boolean;
  files: CloudFile[];
  /** Bytes this folder is keeping in the app's cache. */
  kept_bytes: number;
  /** Whether this build carries a Drive API key at all. */
  key_set: boolean;
};

/** What one refresh of the folder did. */
export type CloudRefresh = {
  status: 'unset' | 'ok' | 'no_key' | 'error';
  listed: number;
  truncated: boolean;
  message: string | null;
  state: CloudState;
};

/** What one "download all" run did. */
export type CloudBulk = {
  downloaded: number;
  not_pdf: number;
  already: number;
  over_count: number;
  over_size: number;
  failed: number;
  bytes: number;
  message: string | null;
  state: CloudState;
};

export type RecentEntry = {
  path: string;
  display_name: string;
  page_count: number;
  last_page: number;
  last_opened: number;
  /** The library folder this file is filed under, if any. */
  folder?: string | null;
  /** The folder's identity. Filing is by this, not by name. */
  folder_id?: number | null;
  /** Hidden from the library. The file is still exactly where it was: this is
      one flag on the library record, and it can be cleared again. */
  removed?: boolean;
};

/** One folder in the library tree. Folders live in the app's own database;
    nothing on disk is moved, renamed or written when one is created or filed. */
export type LibraryFolderNode = {
  id: number;
  parent_id: number | null;
  name: string;
  /** A palette key such as `amber`, or null for the default look. */
  colour: string | null;
  /** An icon key such as `folder` or `star`, or null for the default. */
  shape: string | null;
  favourite: boolean;
  position: number;
  created_at: number;
  /** Files filed directly in this folder. */
  file_count: number;
  /** Files in this folder and everything under it. */
  deep_count: number;
};

/** The whole library in one call: folders in drawing order, files newest first. */
export type LibraryTree = {
  folders: LibraryFolderNode[];
  files: RecentEntry[];
};

export type RectMark = {
  id: number;
  page_index: number;
  bbox: BBox;
  color: Rgb;
  created_at: number;
  updated_at: number;
};

export type ImageMark = {
  id: number;
  page_index: number;
  bbox: BBox;
  /** Rust keeps the bytes; it returns them only if it chooses to. */
  data?: number[];
  created_at: number;
  updated_at: number;
};

export type TextBox = {
  id: number;
  page_index: number;
  bbox: BBox;
  text: string;
  color: Rgb;
  /** Font size in PDF points. */
  font_size: number;
  created_at: number;
  updated_at: number;
};

export type NoteDraft = {
  page_index: number;
  word_index: number;
  line_index: number;
  bbox: BBox;
  word_text: string;
  context_before: string;
  context_after: string;
  kind: NoteKind;
  tag: string | null;
  body: string;
};

export async function pickPdf(): Promise<string | null> {
  if (!runningInTauri()) return 'mock://handout.pdf';
  const picked = await openDialog({
    multiple: false,
    directory: false,
    filters: [
      { name: 'PDF or PowerPoint', extensions: ['pdf', 'pptx', 'ppsx', 'ppt', 'odp'] },
      { name: 'PDF', extensions: ['pdf'] },
      { name: 'PowerPoint', extensions: ['pptx', 'ppsx', 'ppt', 'odp'] },
    ],
  });
  return typeof picked === 'string' ? picked : null;
}

/** Pick a PNG or JPEG to place on the page. Rust reads and validates it. */
export async function pickImage(): Promise<string | null> {
  if (!runningInTauri()) return 'mock://diagram.png';
  const picked = await openDialog({
    multiple: false,
    directory: false,
    filters: [{ name: 'Image', extensions: ['png', 'jpg', 'jpeg'] }],
  });
  return typeof picked === 'string' ? picked : null;
}

/** Pick one or more PDFs to merge in, as plan state. */
export async function pickPdfs(): Promise<string[]> {
  if (!runningInTauri()) return ['/Users/you/Downloads/Lecture 1 — topic.pdf'];
  const picked = await openDialog({
    multiple: true,
    directory: false,
    filters: [{ name: 'PDF', extensions: ['pdf'] }],
  });
  if (!picked) return [];
  const list = Array.isArray(picked) ? picked : [picked];
  return list.filter((item): item is string => typeof item === 'string');
}

/** Pick the handouts folder once, in Settings. */
export async function pickFolder(): Promise<string | null> {
  if (!runningInTauri()) return '/Users/you/Downloads';
  const picked = await openDialog({ multiple: false, directory: true });
  return typeof picked === 'string' ? picked : null;
}

export async function pickExportPath(defaultPath: string): Promise<string | null> {
  if (!runningInTauri()) return 'mock://out.pdf';
  const picked = await saveDialog({
    defaultPath,
    filters: [{ name: 'PDF', extensions: ['pdf'] }],
  });
  return typeof picked === 'string' ? picked : null;
}

/** Where the notes text file should go. A text file, so the picker offers one. */
export async function pickTextPath(defaultPath: string): Promise<string | null> {
  if (!runningInTauri()) return 'mock://notes.txt';
  const picked = await saveDialog({
    defaultPath,
    filters: [{ name: 'Text', extensions: ['txt'] }],
  });
  return typeof picked === 'string' ? picked : null;
}

/** What writing a document's notes as a text file did. */
export type NotesTextReport = {
  /** The file that was written. */
  path: string;
  /** Notes it holds. */
  notes: number;
  /** Pages the range covered. */
  pages: number;
  /** Its size on disk, in bytes. */
  bytes: number;
};

/** What `file_facts` knows about a file on disk without opening it. */
export type FileFacts = {
  path: string;
  page_count: number;
  /** null until the file has a notes sidecar. */
  note_count: number | null;
  /** Unix seconds, UTC; null when it has never been opened. */
  last_opened: number | null;
  /** Bytes. */
  size_bytes: number;
  /** Unix seconds, UTC. */
  modified: number;
  /** True when the page count came from the cache rather than a parse. */
  from_cache: boolean;
};

/** How the notes travel with an exported range: inside the PDF as
 *  annotations, or in their own plain-text file beside it. Only notes can be
 *  separated; ink, text boxes, covers and pictures always go into the PDF. */
export type RangeNotesMode = 'embedded' | 'separate';

/** What `export_pdf_range` reports back: what was written and what was not. */
export type RangeExportReport = {
  /** Zero-based and inclusive, as the command takes them. */
  first_page: number;
  last_page: number;
  pages_written: number;
  output: string;
  output_bytes: number;
  notes_in_range: number;
  /** 0 when the notes went to their own file. */
  notes_embedded: number;
  notes_file: string | null;
  annotations_written: number;
  pages_touched: number;
  skipped_notes: number;
  skipped_strokes: number;
  skipped_boxes: number;
  skipped_rects: number;
  skipped_images: number;
  image_failures: number;
};

/** What `compress_pdf_with_readout` reports back: the numbers behind the pass,
 *  the engine's own one-line verdict, the levers it pulled, and the copy it kept
 *  so the original can be restored. */
export type CompressReadout = {
  input: string;
  output: string;
  before_bytes: number;
  after_bytes: number;
  saved_bytes: number;
  saved_percent: number;
  shrank: boolean;
  /** One plain sentence; shown as the headline and never rewritten. */
  summary: string;
  pages: number;
  snapshot: FileVersion | null;
  /** One line per lever the engine pulled. */
  changes: string[];
  report: CompressReport;
};

/** What `compress_pdf` reports back. The page count is equal by construction. */
export type CompressReport = {
  original_bytes: number;
  output_bytes: number;
  saved_bytes: number;
  pages: number;
  /** The size a bare rewrite would have produced: the honest baseline. */
  rewritten_bytes: number;
  /** Not displayed yet, so no field names are claimed: records as they arrive. */
  levers: Record<string, unknown>[];
  images: Record<string, unknown>[];
  images_kept: number;
};

/**
 * Write a smaller copy of a PDF. The engine only writes when the copy is
 * genuinely smaller and matches page for page; otherwise it rejects with the
 * reason and leaves the disk alone.
 *
 * Both extra arguments are optional; leaving them out is the engine's balanced
 * default, which is what the sheet's middle choice asks for anyway.
 */
export type CompressPreset = 'smallest' | 'balanced' | 'quality';

/** What `export_pdf_with_plan` reports back. */
export type PlanExportResult = {
  pages_written: number;
  annotations_written: number;
  pages_touched: number;
  skipped_notes: number;
  skipped_strokes: number;
  skipped_boxes: number;
  skipped_rects: number;
  skipped_images: number;
  image_failures: number;
  /** Output page indices (in the written PDF), not pages of the open file. */
  image_failure_pages: number[];
};

/**
 * Export the document with the pending page plan applied.
 *
 * The plan is sent as the final page order, not as deltas: one entry per page,
 * source 0 for the open document and 1.. for the merged files in `merged`
 * order, and usize::MAX as the page index of an inserted blank.
 */
export async function exportWithPlan(
  output: string,
  payload: PlanExportPayload,
): Promise<PlanExportResult> {
  if (!runningInTauri()) {
    /* The preview has no Rust to write a file; it reports the shape it would
       have written so the flow can be driven end to end. */
    return {
      pages_written: payload.pages.length,
      annotations_written: 0,
      pages_touched: 0,
      skipped_notes: 0,
      skipped_strokes: 0,
      skipped_boxes: 0,
      skipped_rects: 0,
      skipped_images: 0,
      image_failures: 0,
      image_failure_pages: [],
    };
  }
  return invoke<PlanExportResult>('export_pdf_with_plan', {
    output,
    pages: payload.pages,
    merged: payload.merged,
    blank_size: payload.blank_size,
  });
}

const realApi = {
  openPdf: (path: string) => invoke<OpenResult>('open_pdf', { path }),
  /* A deck is converted before it is shown, which can take seconds: this runs the
     conversion off the main thread and answers the same shape as openPdf. */
  openDocument: (path: string) => invoke<OpenResult>('open_document', { path }),
  /* The one-time PowerPoint converter: its state, the download, and stopping it. */
  pptStatus: () => invoke<PptStatus>('ppt_status'),
  pptInstall: () => invoke<void>('ppt_install'),
  pptCancel: () => invoke<void>('ppt_cancel'),
  closePdf: () => invoke<void>('close_pdf'),
  /* The file changed under the app and the person accepted it: the marks move to the
     hash the file has now, and the warning stops coming back. */
  hashAccept: () => invoke<HashAcceptResult>('hash_accept'),
  /* Tabs kept warm: switching back to one of them re-reads nothing. The
     budget is decided here, in the interface, and enforced in Rust. */
  activatePdf: (path: string, keep: boolean, budgetBytes: number) =>
    invoke<TabSwap>('activate_pdf', { path, keep, budgetBytes }),
  /* Let go of the kept sessions: one of them, or all of them. */
  dropParked: (path: string | null) => invoke<ParkedReport>('drop_parked', { path }),
  pageUrl: (page: number, width: number) => invoke<string>('page_url', { page, width }),
  /* One box of the page, rendered and encoded on its own: the same pixels the page
     image carries at that place, so it can be painted over the page. The box is in the
     page render's own pixels, because that is the grid the page image is drawn on. */
  pageTileUrl: (
    page: number,
    width: number,
    x: number,
    y: number,
    tileWidth: number,
    tileHeight: number,
  ) =>
    invoke<string>('page_tile_url', { page, width, x, y, tileWidth, tileHeight }),
  /* The same box, drawn from a scratch copy of the page with one range of text cut out:
     what the editor puts behind the line it is editing, so the page's own glyphs for
     that line cannot show through the box. */
  suppressedTileUrl: (
    page: number,
    start: number,
    end: number,
    width: number,
    x: number,
    y: number,
    tileWidth: number,
    tileHeight: number,
  ) =>
    invoke<string>('suppressed_tile_url', {
      page,
      start,
      end,
      width,
      x,
      y,
      tileWidth,
      tileHeight,
    }),
  pageWords: (page: number) => invoke<PageWords>('page_words', { page }),
  pageChars: (page: number) => invoke<PageChar[]>('page_chars', { page }),
  /* The handouts folder changed under us. Rust watches it and sends the files that
     changed, debounced, so nothing is polled and only those cards ask again. */
  onLibraryChanged: (handler: (paths: string[]) => void): Promise<() => void> => {
    if (!runningInTauri()) return Promise.resolve(() => {});
    return import('@tauri-apps/api/event').then(({ listen }) =>
      listen<string[]>('library://changed', (event) => handler(event.payload)),
    );
  },
  /* Which folder to watch. null stops the watch. */
  libraryWatch: (folder: string | null) => invoke<void>('library_watch', { folder }),
  /* Refusals reject with a plain string meant to be shown as it is. */
  editPageText: (
    page: number,
    start: number,
    end: number,
    newText: string,
    style?: TextStyleArgs,
  ) => invoke<EditTextResult>('edit_page_text', { page, start, end, newText, ...style }),
  compressPdf: (input: string, output: string, dpi?: number, quality?: number) =>
    invoke<CompressReport>('compress_pdf', { input, output, dpi, quality }),
  /* A file's facts without opening it: size, pages, notes, when it changed. */
  fileFacts: (path: string) => invoke<FileFacts>('file_facts', { path }),
  /* Pages first_page..=last_page of the open document into their own file,
     with the notes either inside it or beside it. */
  exportPdfRange: (
    output: string,
    firstPage: number,
    lastPage: number,
    notes: RangeNotesMode,
    notesPath?: string,
  ) =>
    invoke<RangeExportReport>('export_pdf_range', {
      output,
      first_page: firstPage,
      last_page: lastPage,
      notes,
      notes_path: notesPath,
    }),
  /* The document's notes as a text file of their own: the same text the range
     export puts beside a PDF, with no PDF written at all. */
  exportNotesText: (path: string, firstPage: number, lastPage: number) =>
    invoke<NotesTextReport>('export_notes_text', {
      path,
      first_page: firstPage,
      last_page: lastPage,
    }),
  /* The same pass, with the engine's own verdict and the copy it kept so the
     original can be put back. Its `summary` is shown as written. */
  compressWithReadout: (input: string, output: string, dpi?: number, quality?: number) =>
    invoke<CompressReadout>('compress_pdf_with_readout', { input, output, dpi, quality }),
  /* Pictures on a page, and the two things that can happen to one. */
  pagePictures: (page: number) => invoke<PagePicture[]>('page_pictures', { page }),
  deletePagePicture: (
    page: number,
    objectNumber: number | null,
    objectGeneration: number | null,
    draw: number,
  ) =>
    invoke<PictureReport>('delete_page_picture', {
      page,
      objectNumber,
      objectGeneration,
      draw,
    }),
  /* The image behind a placed picture, swapped for another one: same page,
     same rectangle, same place in the stack. `draw` names which painting of
     the object to rewrite - a page can paint the same object more than once. */
  replacePagePicture: (
    page: number,
    objectNumber: number | null,
    objectGeneration: number | null,
    draw: number,
    path: string,
  ) =>
    invoke<PictureReport>('replace_page_picture', {
      page,
      objectNumber,
      objectGeneration,
      draw,
      path,
    }),
  movePagePicture: (
    page: number,
    objectNumber: number | null,
    objectGeneration: number | null,
    draw: number,
    toPage: number,
    to: BBox | null,
  ) =>
    invoke<PictureReport>('move_page_picture', {
      page,
      objectNumber,
      objectGeneration,
      draw,
      toPage,
      to,
    }),
  /* Page tools: each writes a new file and never touches its input. */
  rotatePages: (input: string, output: string, pages: number[], degrees: number) =>
    invoke<PageToolReport>('rotate_pages', { input, output, pages, degrees }),
  deletePages: (input: string, output: string, pages: number[]) =>
    invoke<PageToolReport>('delete_pages', { input, output, pages }),
  reorderPages: (input: string, output: string, order: number[]) =>
    invoke<PageToolReport>('reorder_pages', { input, output, order }),
  extractPages: (input: string, output: string, pages: number[]) =>
    invoke<PageToolReport>('extract_pages', { input, output, pages }),
  splitPdf: (input: string, firstOutput: string, secondOutput: string, at: number) =>
    invoke<PageToolReport>('split_pdf', { input, firstOutput, secondOutput, at }),
  insertPages: (
    target: string,
    source: string,
    pages: number[],
    at: number,
    output: string,
  ) => invoke<PageToolReport>('insert_pages', { target, source, pages, at, output }),
  /* The copies kept of a file, newest first, and putting one back. A version is
     the PDF and its notes together. */
  fileVersions: (path: string) => invoke<FileVersion[]>('file_versions', { path }),
  /* Restoring an open document closes and reopens the session on the Rust side;
     the window then re-reads the file so its pages match the disk. */
  restoreFileVersion: (path: string, version: string) =>
    invoke<RestoreReport>('restore_file_version', { path, version }),

  /* Recognised text is written into the PDF as an invisible layer, so there is
     nothing to insert afterwards and nothing to copy out. */
  ocrStatus: () => invoke<OcrStatusReport>('ocr_status'),
  ocrPage: (page: number, languages: OcrLanguage[] | null) =>
    invoke<OcrPageReport>('ocr_page', { page, languages }),
  /* maxPages null means every page. Per-page failures come back as outcome
     "Failed" rather than rejecting the run. */
  ocrDocument: (languages: OcrLanguage[] | null, maxPages: number | null) =>
    invoke<OcrDocumentReport>('ocr_document', { languages, maxPages }),

  /* All or nothing: if any range is refused, nothing is written.
     The Rust command names the list `edits`, not `ranges`. */
  /* One style for the whole batch, which is what the command builds: colour, size
     and move are page-level settings of one call, not per range. */
  editPageTextBatch: (page: number, edits: TextEditRange[], style?: TextStyleArgs) =>
    invoke<EditTextResult[]>('edit_page_text_batch', { page, edits, ...style }),
  /* A delete and the write that follows it, as one action: the engine applies the
     steps on a scratch copy and replaces the file once, so a step that is refused
     leaves the file exactly as it was. The refusal comes back with the same message
     a single edit's refusal carries. */
  applyPlan: (page: number, steps: PlanStep[]) =>
    invoke<StepReport[]>('apply_plan', { page, steps }),
  /* A run rewritten into the lines a box wraps into: the first line stays in the run,
     every further line is written as its own text object below it, one page line pitch
     down, in the run's own font. All or nothing: a line that would land on text already
     on the page is refused and nothing is written. */
  wrapPageLines: (
    page: number,
    start: number,
    end: number,
    lines: string[],
    /* Per line below the box, the page character ranges that draw its words. A line
       whose words come from more than one run lists each of them. */
    sources: [number, number][][] = [],
  ) => invoke<WrapLinesResult>('wrap_page_lines', { page, start, end, lines, sources }),
  /* closeGap true pulls the blocks below up by the returned shift. */
  deletePageText: (page: number, ranges: { start: number; end: number }[], closeGap: boolean) =>
    invoke<DeleteTextReport[]>('delete_page_text', { page, ranges, closeGap }),
  /* Moves the text the ranges name, and nothing else. The unit that moves is the
     text block under the selection, so a line drawn as several runs travels as one. */
  nudgeText: (page: number, ranges: { start: number; end: number }[], dx: number, dy: number) =>
    invoke<NudgeReport>('nudge_text', { page, ranges: ranges.map((r) => [r.start, r.end]), dx, dy }),
  /* The objects a page is drawn from: what a click in edit mode lands on when it
     is not on a word. The anchor is the point he clicked, so the engine can
     refuse an index that no longer covers it rather than editing a neighbour. */
  pageObjects: (page: number) => invoke<PageObject[]>('page_objects', { page }),
  movePageObject: (
    page: number,
    index: number,
    anchor: { x: number; y: number },
    dx: number,
    dy: number,
    keepFrame: boolean,
  ) =>
    invoke<PageObject[]>('move_page_object', {
      page,
      index,
      anchorX: anchor.x,
      anchorY: anchor.y,
      dx,
      dy,
      keepFrame,
    }),
  deletePageObject: (page: number, index: number, anchor: { x: number; y: number }) =>
    invoke<PageObject[]>('delete_page_object', {
      page,
      index,
      anchorX: anchor.x,
      anchorY: anchor.y,
    }),
  duplicatePageObject: (
    page: number,
    index: number,
    anchor: { x: number; y: number },
    dx: number,
    dy: number,
  ) =>
    invoke<PageObject[]>('duplicate_page_object', {
      page,
      index,
      anchorX: anchor.x,
      anchorY: anchor.y,
      dx,
      dy,
    }),
  addPageRect: (page: number, bbox: BBox, color: string) =>
    invoke<PageObject[]>('add_page_rect', { page, bbox, color }),
  notesForPage: (page: number) => invoke<Note[]>('notes_for_page', { page }),
  allNotes: () => invoke<Note[]>('all_notes'),
  insertNote: (draft: NoteDraft, now: number) => invoke<Note>('insert_note', { draft, now }),
  updateNote: (id: number, body: string, tag: string | null, now: number) =>
    invoke<Note>('update_note', { id, body, tag, now }),
  deleteNote: (id: number) => invoke<boolean>('delete_note', { id }),
  exportPdf: (output: string) => invoke<ExportResult>('export_pdf', { output }),

  /* Ink and text boxes, in the same PDF point space as word boxes. */
  addStroke: (
    page: number,
    points: Point[],
    color: Rgb,
    width: number,
    kind: StrokeKind,
    alpha: number,
    now: number,
  ) =>
    invoke<Stroke>('add_stroke', { page, points, color, width, kind, alpha, now }),
  restyleStroke: (id: number, color: Rgb, width: number, alpha: number, now: number) =>
    invoke<Stroke>('restyle_stroke', { id, color, width, alpha, now }),
  strokesForPage: (page: number) => invoke<Stroke[]>('strokes_for_page', { page }),
  deleteStroke: (id: number) => invoke<boolean>('delete_stroke', { id }),
  addBox: (page: number, bbox: BBox, text: string, color: Rgb, fontSize: number, now: number) =>
    invoke<TextBox>('add_box', { page, bbox, text, color, fontSize, now }),
  boxesForPage: (page: number) => invoke<TextBox[]>('boxes_for_page', { page }),
  /* Rust takes either half of the update, so a move can leave the text alone. */
  updateBox: (id: number, bbox: BBox | null, text: string | null, now: number) =>
    invoke<TextBox>('update_box', { id, bbox, text, now }),
  deleteBox: (id: number) => invoke<boolean>('delete_box', { id }),

  /* document search */
  /* The report search: the open document, and every PDF in a folder. */
  searchReport: (query: string, limit: number, caseSensitive: boolean) =>
    invoke<SearchReport>('search_report', { query, limit, caseSensitive }),
  searchLibrary: (
    folder: string,
    query: string,
    recursive: boolean,
    maxFiles: number,
    caseSensitive: boolean,
    hitLimit: number,
    requestId: string,
  ) =>
    invoke<LibraryReport>('search_library', {
      folder,
      query,
      recursive,
      maxFiles,
      caseSensitive,
      hitLimit,
      requestId,
    }),
  /* The handouts folder: read it, point it somewhere, and refresh it. */
  libraryFolderGet: () => invoke<string | null>('library_folder_get', {}),
  libraryFolderSet: (folder: string) => invoke<string | null>('library_folder_set', { folder }),
  libraryRefresh: () => invoke<LibraryFolderState>('library_refresh', {}),

  /* the Drive folder the library reads from the cloud. Listing it downloads
     nothing; a file comes down only when it is asked for, or when the folder
     itself is marked to keep its new files offline. */
  driveState: () => invoke<CloudState>('drive_state'),
  driveConnect: (link: string) => invoke<CloudState>('drive_connect', { link }),
  driveDisconnect: () => invoke<CloudState>('drive_disconnect'),
  driveAutoSet: (on: boolean) => invoke<CloudState>('drive_auto_set', { on }),
  driveList: () => invoke<CloudRefresh>('drive_list'),
  driveDownload: (fileId: string) => invoke<CloudFile>('drive_download', { fileId }),
  driveDownloadAll: () => invoke<CloudBulk>('drive_download_all'),
  driveForget: (fileId: string) => invoke<CloudState>('drive_forget', { fileId }),
  /* The key is a setting he pastes once. It goes in and never comes back out:
     the interface only learns whether one is saved. */
  driveKeySet: (key: string) => invoke<CloudState>('drive_key_set', { key }),
  driveKeyClear: () => invoke<CloudState>('drive_key_clear'),
  search: (query: string, limit: number) =>
    invoke<SearchHit[]>('search', { query, limit }),

  /* page count of any file, without opening it in the session */
  pdfPageCount: (path: string) => invoke<number>('pdf_page_count', { path }),

  /* page thumbnails, PNG bytes */
  pageThumbnail: (page: number, maxWidthPx: number) =>
    invoke<number[]>('page_thumbnail', { page, maxWidthPx }),
  /* the first page of a handout that is not open, for its library card: the
     engine renders it from the file itself and caches it by path and modified
     time, so nothing is opened and a second look costs no render */
  libraryThumbnail: (path: string, page: number, maxWidthPx: number) =>
    invoke<number[]>('library_thumbnail', { path, page, maxWidthPx }),

  /* the library: every file the app has opened, plus its folders. These work
     with no document open, so the home screen can be the library itself. */
  libraryFiles: (limit: number) =>
    invoke<RecentEntry[]>('library_files', { limit }),
  /* The tree, in one call: every folder in drawing order and every file. The
     sidebar renders it as it comes; it never walks the tree folder by folder. */
  libraryTree: (limit: number) => invoke<LibraryTree>('library_tree', { limit }),
  folderAdd: (parentId: number | null, name: string, now: number) =>
    invoke<number>('folder_add', { parent_id: parentId, name, now }),
  folderRenameId: (id: number, name: string) =>
    invoke<void>('folder_rename_id', { id, name }),
  /* null leaves a part as it is; "" clears it back to the default look. */
  folderSetStyle: (id: number, colour: string | null, shape: string | null) =>
    invoke<void>('folder_set_style', { id, colour, shape }),
  folderSetFavourite: (id: number, favourite: boolean) =>
    invoke<void>('folder_set_favourite', { id, favourite }),
  /* Into another folder, or out to the top level with a null parent. A move
     into itself or into anything under it is refused by the engine. */
  folderMove: (id: number, parentId: number | null, position: number | null) =>
    invoke<void>('folder_move', { id, parent_id: parentId, position }),
  folderSetPosition: (id: number, position: number) =>
    invoke<void>('folder_set_position', { id, position }),
  /* Filing is one row in the library: the handout stays where it is on disk. */
  fileSetFolderId: (path: string, folderId: number | null) =>
    invoke<unknown>('file_set_folder_id', { path, folder_id: folderId }),
  folderDeleteId: (id: number) => invoke<boolean>('folder_delete_id', { id }),
  /* Hiding a handout from the library, and putting it back. One UPDATE on the
     library record: the file's bytes, its place on disk and its Drive folder
     are untouched, and the sweep will not re-import it. */
  fileSetRemoved: (path: string, removed: boolean) =>
    invoke<void>('file_set_removed', { path, removed }),
  /* What is hidden right now, so Settings can offer it back. */
  libraryRemoved: (limit: number) =>
    invoke<RecentEntry[]>('library_removed', { limit }),

  /* recent files */
  recordRecent: (lastPage: number, now: number) =>
    invoke<void>('record_recent', { lastPage, now }),
  recentFiles: (limit: number) => invoke<RecentEntry[]>('recent_files', { limit }),
  removeRecent: (path: string) => invoke<boolean>('remove_recent', { path }),
  clearRecent: () => invoke<void>('clear_recent'),

  /* cover rectangles and placed images */
  rectsForPage: (page: number) => invoke<RectMark[]>('rects_for_page', { page }),
  addRect: (page: number, bbox: BBox, color: Rgb, now: number) =>
    invoke<RectMark>('add_rect', { page, bbox, color, now }),
  deleteRect: (id: number) => invoke<boolean>('delete_rect', { id }),
  imagesForPage: (page: number) => invoke<ImageMark[]>('images_for_page', { page }),
  /* A path, not bytes: Rust reads and validates the file itself. */
  addImage: (page: number, bbox: BBox, path: string, now: number) =>
    invoke<ImageMark>('add_image', { page, bbox, path, now }),
  deleteImage: (id: number) => invoke<boolean>('delete_image', { id }),
  /* Moving a mark he placed. `now` is the same unix seconds the add commands
     take. A move off the page is refused by the engine, with the page's size in
     the message, and changes nothing. */
  moveImage: (id: number, pageIndex: number, bbox: BBox, now: number) =>
    invoke<ImageMark>('move_image', { id, pageIndex, bbox, now }),
  /* A pen stroke moves the way a box does: every point travels, so the mark stays on
     the words it was drawn over. */
  moveStroke: (id: number, pageIndex: number, dx: number, dy: number, now: number) =>
    invoke<Stroke>('move_stroke', { id, page: pageIndex, dx, dy, now }),
  moveBox: (id: number, pageIndex: number, bbox: BBox, now: number) =>
    invoke<TextBox>('move_box', { id, pageIndex, bbox, now }),
  /* The stored PNG or JPEG bytes for one placed image. */
  imageData: (id: number) => invoke<number[]>('image_data', { id }),
};

/** One page's report as the document run finishes it. */
export type OcrPageEvent = (report: OcrPageReport) => void;

/**
 * Listen for the engine's per-page progress during a document run. Attach
 * before calling ocrDocument and drop it when the promise settles: the command
 * holds the document until it returns, so this is the only sign of life.
 */
export async function onOcrPage(handler: OcrPageEvent): Promise<() => void> {
  if (!runningInTauri()) return listenToMockOcr(handler);
  const { listen } = await import('@tauri-apps/api/event');
  const unlisten = await listen<OcrPageReport>('ocr://page', (event) =>
    handler(event.payload),
  );
  return unlisten;
}

/**
 * Listen for the converter download as it runs. Attach before calling pptInstall:
 * the command returns at once and the events are the only sign of life.
 */
export async function onPptInstall(
  handler: (event: PptInstallEvent) => void,
): Promise<() => void> {
  if (!runningInTauri()) return () => undefined;
  const { listen } = await import('@tauri-apps/api/event');
  return listen<PptInstallEvent>('ppt://install', (event) => handler(event.payload));
}

const mockApi = createMockApi();

export function runningInTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export const api: typeof realApi = runningInTauri() ? realApi : mockApi;

export function nowSeconds(): number {
  return Math.floor(Date.now() / 1000);
}
