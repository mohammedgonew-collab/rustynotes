import type {
  PageObject,
  CompressReadout,
  LibraryFile,
  LibraryFolderState,
  LibraryReport,
  SearchReport,
  FileFacts,
  RangeExportReport,
  RangeNotesMode,
  NotesTextReport,
  FileVersion,
  NotesCopy,
  RestoreReport,
  PageChar,
  EditTextResult,
  PictureReport,
  OcrLanguage,
  OcrPageReport,
  OcrPageStatus,
  OcrStatusReport,
  OcrDocumentReport,
  ParkedReport,
  TabSwap,
  PptStatus,
  StepReport,
} from './bridge';
import type {
  BBox,
  CloudBulk,
  CloudFile,
  CloudRefresh,
  CloudState,
  HashAcceptResult,
  ImageMark,
  LibraryTree,
  PageCarry,
  RecentEntry,
  RectMark,
  SearchHit,
  Note,
  NoteDraft,
  OpenResult,
  PageWords,
  Point,
  Rgb,
  Stroke,
  TextBox,
  Word,
  NudgeReport,
} from './bridge';

/**
 * Browser-only stand-in for the Rust side, used when the app runs outside
 * Tauri (design previews, screenshots, `npm run dev`).
 *
 * It renders one believable handout page as an SVG and returns the word boxes
 * that belong to it. Both come from the same layout pass, so a click lands on
 * the word it looks like it lands on. Nothing here ships in the desktop build:
 * inside Tauri every call goes to Rust.
 */

const PAGE_W = 595.30396;
const PAGE_H = 841.8898;
const MARGIN = 62;
const CONTENT_W = PAGE_W - MARGIN * 2;

type Family = 'serif' | 'sans';

const FAMILY: Record<Family, string> = {
  serif: "Georgia, 'Times New Roman', serif",
  sans: "'Segoe UI', Arial, Helvetica, sans-serif",
};

/* The page is a fake handout, so its ink colours describe that document, not
   the app chrome. They never appear outside this file. */
const INK = '#1f2430';
const MUTED = '#6b7280';
const RULE = '#e4e7ec';
const ACCENT = '#2f7d78';
const CALLOUT_BG = '#f1f7f6';
const CALLOUT_LINE = '#cfe3e0';

type Style = {
  size: number;
  family: Family;
  weight: number;
  color: string;
};

type Placed = { text: string; x: number; width: number };

type Line = { y: number; style: Style; words: Placed[] };

let measureContext: CanvasRenderingContext2D | null = null;

function measure(text: string, style: Style): number {
  if (typeof document === 'undefined') return text.length * style.size * 0.52;
  if (!measureContext) {
    measureContext = document.createElement('canvas').getContext('2d');
  }
  if (!measureContext) return text.length * style.size * 0.52;
  measureContext.font = `${style.weight} ${style.size}px ${FAMILY[style.family]}`;
  return measureContext.measureText(text).width;
}

const escapeXml = (value: string): string =>
  value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&apos;');

interface Built {
  svg: string;
  words: Word[];
  hasTextLayer: boolean;
}

const cache = new Map<number, Built>();

const TITLES = [
  'Acute Appendicitis',
  'Fetal Circulation at Birth',
  'Left-to-Right Shunts',
  'Ventricular Septal Defect',
  'Aortic Stenosis',
  'Mitral Regurgitation',
  'Nephrotic Syndrome',
  'Acute Kidney Injury',
  'Liver Function Tests',
  'Peptic Ulcer Disease',
  'Thyroid Nodules',
  'Breast Lump: Approach',
];

/** One page drawn as a grey-text bitmap, the shape the engine hands back. */
async function drawThumb(page: number, maxWidthPx: number): Promise<number[]> {
  const width = Math.min(400, Math.max(48, Math.round(maxWidthPx)));
  const height = Math.round((width * PAGE_H) / PAGE_W);
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  const built = build(page);
  if (!ctx) return [];
  ctx.fillStyle = '#ffffff';
  ctx.fillRect(0, 0, width, height);
  const scale = width / PAGE_W;
  ctx.fillStyle = '#b9bfc8';
  for (const word of built.words.slice(0, 220)) {
    ctx.fillRect(
      word.bbox.x0 * scale,
      word.bbox.y0 * scale,
      Math.max(1, (word.bbox.x1 - word.bbox.x0) * scale),
      Math.max(1, (word.bbox.y1 - word.bbox.y0) * scale),
    );
  }
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, 'image/png'),
  );
  if (!blob) return [];
  return Array.from(new Uint8Array(await blob.arrayBuffer()));
}

function build(page: number): Built {
  /* A harness that supplies characters gets a page drawn from them, so a move it
     makes is visible in the pixels and not only in the numbers. */
  const fixture = (globalThis as unknown as {
    __fixtureChars?: { text: string; bbox: number[] }[];
  }).__fixtureChars;
  if (fixture) {
    const nodes = fixture
      .filter((char) => char.text && char.text !== '\r\n')
      .map((char) => {
        const [x0, y0, , y1] = char.bbox;
        const size = Math.max(1, y1 - y0);
        return `<text x="${x0}" y="${PAGE_H - y0}" font-family="Arial, Helvetica, sans-serif" font-size="${size}" fill="#000000" xml:space="preserve">${escapeXml(char.text)}</text>`;
      })
      .join('');
    return {
      svg: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(
        `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${PAGE_W} ${PAGE_H}" width="${PAGE_W}" height="${PAGE_H}"><rect width="${PAGE_W}" height="${PAGE_H}" fill="#ffffff"/>${nodes}</svg>`,
      )}`,
      words: [],
      hasTextLayer: true,
    };
  }

  const cached = cache.get(page);
  if (cached) return cached;

  const lines: Line[] = [];
  const shapes: string[] = [];
  let lineIndex = 0;

  const push = (words: Placed[], y: number, style: Style) => {
    if (words.length === 0) return;
    lines.push({ y, style, words });
  };

  /** Lay a paragraph out, wrapping at CONTENT_W, and return the next y. */
  const paragraph = (
    text: string,
    style: Style,
    startY: number,
    lineHeight: number,
    x = MARGIN,
    width = CONTENT_W,
  ): number => {
    const space = measure(' ', style);
    const tokens = text.split(/\s+/).filter(Boolean);
    let current: Placed[] = [];
    let cursorX = x;
    let y = startY;
    for (const token of tokens) {
      const tokenWidth = measure(token, style);
      if (cursorX > x && cursorX + tokenWidth > x + width) {
        push(current, y, style);
        current = [];
        cursorX = x;
        y += lineHeight;
      }
      current.push({ text: token, x: cursorX, width: tokenWidth });
      cursorX += tokenWidth + space;
    }
    push(current, y, style);
    return y + lineHeight;
  };

  /** Lay one line out as words, the way a page's text layer reports it.
   *
   * A real page hands the reader one word per token, with the space between two
   * words implied by where they sit and not by a character. A heading pushed as
   * one string is the one shape no real page produces, and the editor reads a line
   * back from its words: it drops any whitespace character and puts one space back
   * between two words, so a heading held as a single word lost every space in it
   * ("Emergencysurgery · clinicalhandout") and saving wrote it back that way. */
  const lay = (text: string, x: number, style: Style): Placed[] => {
    const space = measure(' ', style);
    const placed: Placed[] = [];
    let cursor = x;
    for (const token of text.split(/\s+/).filter(Boolean)) {
      const width = measure(token, style);
      placed.push({ text: token, x: cursor, width });
      cursor += width + space;
    }
    return placed;
  };

  const heading = (text: string, y: number): number => {
    shapes.push(
      `<rect x="${MARGIN}" y="${y - 9.5}" width="3.6" height="12" rx="1.2" fill="${ACCENT}" />`,
    );
    const style: Style = { size: 10.6, family: 'sans', weight: 700, color: ACCENT };
    push(lay(text, MARGIN + 12, style), y, style);
    return y + 20;
  };

  const body: Style = { size: 10.3, family: 'serif', weight: 400, color: INK };
  const small: Style = { size: 8.6, family: 'sans', weight: 400, color: MUTED };

  /* header */
  push([{ text: openTitle, x: MARGIN, width: 0 }], 58, small);
  push([{ text: `Slide ${page + 1}`, x: PAGE_W - MARGIN - 34, width: 0 }], 58, small);
  shapes.push(
    `<line x1="${MARGIN}" y1="70" x2="${PAGE_W - MARGIN}" y2="70" stroke="${RULE}" stroke-width="1" />`,
  );

  /* title */
  const titleStyle: Style = { size: 20, family: 'sans', weight: 700, color: INK };
  /* Page one names the file that is open, so two tabs never look alike. */
  const stem = openTitle.replace(/\.pdf$/i, '');
  const pageTitle = page === 0 ? stem : TITLES[page % TITLES.length];
  push(lay(pageTitle, MARGIN, titleStyle), 102, titleStyle);
  push(
    lay('Emergency surgery · clinical handout', MARGIN, small),
    120,
    small,
  );

  /* section 1 */
  let y = 154;
  y = heading('1. Pathophysiology', y);
  y = paragraph(
    'Obstruction of the appendiceal lumen raises intraluminal pressure and compromises venous drainage. The mucosa ulcerates, and bacterial overgrowth follows, with Neutrophilic infiltration of the muscularis and serosa. Progressive ischaemia leads to gangrene and, eventually, perforation.',
    body,
    y,
    15.4,
  );

  /* section 2 */
  y += 12;
  y = heading('2. Clinical picture', y);
  const bullets = [
    'Peri-umbilical pain that migrates to the right iliac fossa within 24 hours.',
    'Anorexia, low-grade fever, and nausea in most patients.',
    "Rovsing's sign: pain in the right iliac fossa when the left side is pressed.",
    'Gangrenous change explains the sudden relief of pain before perforation.',
  ];
  for (const bullet of bullets) {
    shapes.push(
      `<circle cx="${MARGIN + 2.6}" cy="${y - 3.4}" r="1.7" fill="${ACCENT}" />`,
    );
    y = paragraph(bullet, body, y, 15.4, MARGIN + 14, CONTENT_W - 14);
    y += 3;
  }

  /* callout */
  y += 8;
  const calloutTop = y - 12;
  const calloutText =
    'The pain begins visceral and dull, then becomes somatic and sharp once the parietal peritoneum is inflamed.';
  const calloutTextStart = calloutTop + 34;
  const calloutStyle: Style = { size: 10, family: 'serif', weight: 400, color: INK };
  const calloutEnd = paragraph(
    calloutText,
    calloutStyle,
    calloutTextStart,
    14.6,
    MARGIN + 16,
    CONTENT_W - 32,
  );
  shapes.push(
    `<rect x="${MARGIN}" y="${calloutTop}" width="${CONTENT_W}" height="${
      calloutEnd - calloutTop + 4
    }" rx="5" fill="${CALLOUT_BG}" stroke="${CALLOUT_LINE}" stroke-width="1" />`,
    `<rect x="${MARGIN}" y="${calloutTop}" width="3" height="${
      calloutEnd - calloutTop + 4
    }" rx="1.5" fill="${ACCENT}" />`,
  );
  push(
    [{ text: 'Exam pearl', x: MARGIN + 16, width: 0 }],
    calloutTop + 18,
    { size: 8.6, family: 'sans', weight: 700, color: ACCENT },
  );

  /* section 3 */
  y = calloutEnd + 18;
  y = heading('3. Investigations', y);
  y = paragraph(
    'Alvarado score for the clinical picture; ultrasound first in children and pregnant patients; CT when the diagnosis is equivocal in adults.',
    body,
    y,
    15.4,
  );

  /* footer */
  shapes.push(
    `<line x1="${MARGIN}" y1="${PAGE_H - 54}" x2="${PAGE_W - MARGIN}" y2="${
      PAGE_H - 54
    }" stroke="${RULE}" stroke-width="1" />`,
  );
  push(
    [{ text: 'Acute appendicitis · v24', x: MARGIN, width: 0 }],
    PAGE_H - 38,
    small,
  );
  push(
    [{ text: `${page + 1} / 12`, x: PAGE_W - MARGIN - 30, width: 0 }],
    PAGE_H - 38,
    small,
  );

  /* --- serialise ------------------------------------------------------- */

  const textNodes: string[] = [];
  const words: Word[] = [];
  let wordIndex = 0;

  for (const line of lines) {
    for (const placed of line.words) {
      const width = placed.width || measure(placed.text, line.style);
      textNodes.push(
        `<text x="${placed.x.toFixed(2)}" y="${line.y.toFixed(2)}" font-family="${
          FAMILY[line.style.family]
        }" font-size="${line.style.size}" font-weight="${line.style.weight}" fill="${
          line.style.color
        }" xml:space="preserve">${escapeXml(placed.text)}</text>`,
      );

      const ascent = line.style.size * 0.74;
      const descent = line.style.size * 0.24;
      words.push({
        word_index: wordIndex,
        line_index: lineIndex,
        text: placed.text,
        bbox: {
          x0: placed.x,
          y0: PAGE_H - line.y - descent,
          x1: placed.x + width,
          y1: PAGE_H - line.y + ascent,
        },
      });
      wordIndex += 1;
    }
    lineIndex += 1;
  }

  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${PAGE_W} ${PAGE_H}" width="${PAGE_W}" height="${PAGE_H}"><rect width="${PAGE_W}" height="${PAGE_H}" fill="#ffffff"/>${shapes.join(
    '',
  )}${textNodes.join('')}</svg>`;

  const built: Built = {
    svg: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`,
    words,
    hasTextLayer: true,
  };
  cache.set(page, built);
  return built;
}

/* ------------------------------------------------------------------ notes */

const cleanWord = (text: string): string => text.replace(/[^A-Za-z'-]/g, '');

function findWord(page: number, text: string): Word | null {
  return (
    build(page).words.find((word) => cleanWord(word.text) === text) ?? null
  );
}

const PAGE_ZERO = 0;
const HASH = 'a'.repeat(64);

/* Which file the mock has open, so two tabs really look like two files. */
let openTitle = 'Lecture 3 — sample notes.pdf';
let lastPath = '/Users/you/Downloads/Lecture 3 — sample notes.pdf';

function seedNote(
  id: number,
  kind: Note['kind'],
  word: string,
  tag: string | null,
  body: string,
): Note {
  const hit = findWord(PAGE_ZERO, word);
  return {
    id,
    kind,
    tag,
    body,
    anchor: {
      file_hash: HASH,
      page_index: PAGE_ZERO,
      word_index: hit?.word_index ?? id,
      line_index: hit?.line_index ?? 1,
      bbox: hit?.bbox ?? { x0: 60, y0: 700, x1: 140, y1: 714 },
      word_text: word,
      context_before: '',
      context_after: '',
    },
    created_at: 1_766_410_800,
    updated_at: 1_766_411_260,
  };
}

let notes: Note[] | null = null;
let nextId = 4;

function seed(): Note[] {
  return [
    seedNote(
      1,
      'note',
      'Neutrophilic',
      'امتحان',
      'ده التعريف اللي بييجي في الامتحان كل سنة: neutrophils في الـmuscularis هي اللي بتفرّق بين الـearly والـlate.',
    ),
    seedNote(
      2,
      'highlight',
      'Gangrenous',
      'pearl',
      'الفرق بين gangrenous و perforated: الأول بيقلّل الألم فجأة، والتاني بيزيده.',
    ),
    seedNote(
      3,
      'question',
      "Rovsing's",
      null,
      'Ask: why does gangrenous appendicitis relieve the pain just before perforation?',
    ),
    /* `__seedNotes` adds that many more, spread over the twelve pages, so a run
       can look at the list the size a term's worth of handouts makes it. It is a
       driving flag, like the refusal flags below; nothing sets it in the app. */
    ...Array.from(
      { length: Number((globalThis as unknown as { __seedNotes?: number }).__seedNotes) || 0 },
      (_, index) => {
        const id = 100 + index;
        const row = seedNote(
          id,
          index % 4 === 0 ? 'question' : index % 3 === 0 ? 'highlight' : 'note',
          ['Perforation', 'Ischaemia', 'Appendix', 'Peritonitis'][index % 4],
          index % 5 === 0 ? 'exam' : index % 2 === 0 ? 'pearl' : null,
          `Note ${id}: what the handout says about ${
            ['the blood supply', 'the pain moving', 'the fever', 'the white cell count'][index % 4]
          }.`,
        );
        /* Spread over the twelve pages, so the list has pages to sort into. */
        row.anchor.page_index = index % 12;
        return row;
      },
    ),
  ];
}

/* ------------------------------------------------------ ink and text boxes */

/* Nothing sits on the page until he draws it: the mock starts clean. */
let strokes: Stroke[] = [];
let boxes: TextBox[] = [];
let rects: RectMark[] = [];
let images: ImageMark[] = [];


let nextRectId = 1;
let nextImageId = 1;
const imageBytes = new Map<number, number[]>();

async function placeholderPng(): Promise<number[]> {
  if (typeof document === 'undefined') return [];
  const canvas = document.createElement('canvas');
  canvas.width = 240;
  canvas.height = 160;
  const ctx = canvas.getContext('2d');
  if (!ctx) return [];
  ctx.fillStyle = '#dfe6ee';
  ctx.fillRect(0, 0, 240, 160);
  ctx.fillStyle = '#8fa0b5';
  ctx.fillRect(24, 24, 192, 112);
  ctx.fillStyle = '#f7fafc';
  ctx.font = '600 22px Arial';
  ctx.textAlign = 'center';
  ctx.fillText('IMAGE', 120, 92);
  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob((result) => resolve(result), 'image/png'),
  );
  if (!blob) return [];
  const buffer = await blob.arrayBuffer();
  return Array.from(new Uint8Array(buffer));
}
/* The library tree, held the way the app holds it: in its own database. No
   call below opens, moves, renames or writes a handout. */
type MockFolder = {
  id: number;
  parent_id: number | null;
  name: string;
  colour: string | null;
  shape: string | null;
  favourite: boolean;
  position: number;
  created_at: number;
};

const mockNow = () => Math.floor(Date.now() / 1000);

let folders: MockFolder[] = [
  { id: 1, parent_id: null, name: 'Anatomy', colour: 'teal', shape: null, favourite: true, position: 0, created_at: mockNow() - 40 * 86400 },
  { id: 2, parent_id: 1, name: 'Upper limb', colour: null, shape: null, favourite: false, position: 0, created_at: mockNow() - 20 * 86400 },
  { id: 3, parent_id: null, name: 'Pharmacology', colour: 'amber', shape: 'tag', favourite: false, position: 1, created_at: mockNow() - 30 * 86400 },
  { id: 4, parent_id: null, name: 'Pathology', colour: null, shape: 'book', favourite: false, position: 2, created_at: mockNow() - 30 * 86400 },
];

/* The carry a page operation reports. The flags below let a test see the three
   states: everything follows, marks left behind, notes placed by position. */
function mockCarry(tool: string, pages: number[]): PageCarry {
  const flags = globalThis as unknown as {
    __carryLeft?: number;
    __carryApproximate?: number;
    __carryWarnings?: string[];
  };
  const left = flags.__carryLeft ?? 0;
  const approximate = flags.__carryApproximate ?? 0;
  return {
    notes: {
      carried: 2,
      dropped: tool === 'delete' ? Math.max(left, 0) : 0,
      moved: 1,
      approximate,
      warnings: flags.__carryWarnings ?? [],
    },
    marks: {
      strokes: 1,
      boxes: 0,
      rects: 0,
      images: 0,
      dropped: 0,
      rotated: tool === 'rotate' ? pages.length : 0,
      warnings: [],
    },
  };
}

let nextFolderId = 5;

/* Tauri rejects with the command's own string, not an Error object, so the
   sentences below are thrown bare: what reaches the screen is what was said. */
function refuse(sentence: string): never {
  throw sentence;
}

let recent: RecentEntry[] = [
  {
    path: '/Users/you/Downloads/Lecture 1 — topic.pdf',
    folder_id: 2,
    display_name: 'Lecture 1 — topic.pdf',
    page_count: 24,
    last_page: 6,
    last_opened: Math.floor(Date.now() / 1000) - 3 * 3600,
  },
  {
    path: '/Users/you/Downloads/Lecture 2 — topic.pdf',
    folder_id: 4,
    display_name: 'Lecture 2 — topic.pdf',
    page_count: 18,
    last_page: 0,
    last_opened: Math.floor(Date.now() / 1000) - 2 * 86400,
  },
  {
    path: '/Users/you/Downloads/Lecture 4 — topic.pdf',
    folder_id: 3,
    display_name: 'Lecture 4 — topic.pdf',
    page_count: 31,
    last_page: 12,
    last_opened: Math.floor(Date.now() / 1000) - 5 * 86400,
  },
  {
    path: '/Users/you/Downloads/Lecture 5 — topic.pdf',
    display_name: 'Lecture 5 — topic.pdf',
    page_count: 9,
    last_page: 3,
    last_opened: Math.floor(Date.now() / 1000) - 9 * 86400,
  },
  {
    path: '/Users/you/Downloads/Lecture 6 — topic.pdf',
    display_name: 'Lecture 6 — topic.pdf',
    page_count: 15,
    last_page: 0,
    last_opened: Math.floor(Date.now() / 1000) - 14 * 86400,
  },
];
let nextStrokeId = 3;
let nextBoxId = 1;

function all(): Note[] {
  if (!notes) notes = seed();
  return notes;
}

/** Files the mock has "written". The engine writes them for real; this keeps
 *  them here so a browser run can read what the surface asked it to write. */
const mockFiles = new Map<string, string>();
(globalThis as unknown as { __mockFiles?: Map<string, string> }).__mockFiles = mockFiles;

/** The engine's notes text, stood in for so the sheet can be driven in a browser.
 *  The real one is `notes_text` in core/src/app.rs; the shape is the same. */
function mockNotesText(
  name: string,
  path: string,
  pageCount: number,
  notes: Note[],
  firstPage: number,
  lastPage: number,
): string {
  const lines = [
    `Notes for ${name}`,
    path,
    `pages ${firstPage + 1}-${lastPage + 1} of ${pageCount}`,
    `${notes.length} ${notes.length === 1 ? 'note' : 'notes'}`,
  ];
  for (const note of notes) {
    lines.push('');
    const tag = note.tag ? `  tag: ${note.tag}` : '';
    lines.push(`page ${note.anchor.page_index + 1}  ${note.kind}${tag}`);
    lines.push(`  word: ${note.anchor.word_text}`);
    for (const line of note.body.split('\n')) lines.push(`  ${line.trimEnd()}`);
  }
  return `${lines.join('\n')}\n`;
}

function makeDoc(path = openTitle): OpenResult {
  return {
    path,
    render_path: path,
    file_hash: HASH,
    page_count: 12,
    pages: Array.from({ length: 12 }, (_, index) => ({
      index,
      width: PAGE_W,
      height: PAGE_H,
    })),
    hash_warning: null,
  };
}

/* What the mock believes each page's text is, so an edit really changes the
   page and a refusal can be produced on purpose. */
const editedText = new Map<string, string>();
/* Restyles the mock engine remembers, so a restyle shows up on the next read. */
/** Words rebuilt from a real character payload, for fixture runs. */
function fixtureWords(page: number, chars: PageChar[]): PageWords {
  const real = chars.filter(
    (char) =>
      char.text !== '\r' &&
      char.text !== '\n' &&
      char.text !== '\r\n' &&
      char.bbox[2] - char.bbox[0] > 0.001 &&
      char.text.trim() !== '',
  );
  const lines: PageChar[][] = [];
  for (const char of [...real].sort((a, b) => a.bbox[1] - b.bbox[1] || a.bbox[0] - b.bbox[0])) {
    const line = lines[lines.length - 1];
    if (line && Math.abs(line[0].bbox[1] - char.bbox[1]) < 2) line.push(char);
    else lines.push([char]);
  }
  const words: Word[] = [];
  lines.forEach((line, lineIndex) => {
    const ordered = [...line].sort((a, b) => a.bbox[0] - b.bbox[0]);
    let current: PageChar[] = [];
    const flush = () => {
      if (current.length === 0) return;
      words.push({
        word_index: words.length,
        line_index: lineIndex,
        text: current.map((char) => char.text).join(''),
        bbox: {
          x0: Math.min(...current.map((char) => char.bbox[0])),
          y0: Math.min(...current.map((char) => char.bbox[1])),
          x1: Math.max(...current.map((char) => char.bbox[2])),
          y1: Math.max(...current.map((char) => char.bbox[3])),
        },
      });
      current = [];
    };
    for (const char of ordered) {
      const last = current[current.length - 1];
      if (last && char.bbox[0] - last.bbox[2] > 1.6) flush();
      current.push(char);
    }
    flush();
  });
  const width = Math.max(...real.map((char) => char.bbox[2]), 595);
  const height = Math.max(...real.map((char) => char.bbox[3]), 842);
  return { page_index: page, has_text_layer: true, width, height, words };
}

/* Restyles the mock engine remembers, as character ranges, so a restyle shows
   up on the very next read of the page characters. */
const styleRanges: { start: number; end: number; color?: string; fontSize?: number }[] = [];

/* The mock page is mostly one style with a bold, coloured term every so often,
   which is enough to prove a selection really is split into runs. */
function mockStyle(wordIndex: number) {
  return wordIndex % 7 === 3
    ? { font: 'Helvetica-Bold', font_size: 10.3, color: '#bf3b2b' }
    : { font: 'Helvetica', font_size: 10.3, color: '#1d2430' };
}

/* -------------------------------------------------------------------- OCR */
/* The stand-in engine's text layer. The pages here always render their own
   words, so this map is what decides whether a page is a scan that needs
   recognising, a page that already has text, or one this feature wrote. */
type MockOcr = { state: 'HasText' | 'Recognised' | 'NeedsOcr'; chars: number; words: number; languages: string[] };

const ocrPages = new Map<number, MockOcr>();

function ocrEntry(page: number): MockOcr {
  const held = ocrPages.get(page);
  if (held) return held;
  /* A believable handout: the first pages are typed, the middle is a scan that
     was already recognised on a previous run, the rest still need it. */
  const seeded: MockOcr =
    page <= 1
      ? { state: 'HasText', chars: 980 - page * 140, words: 160 - page * 20, languages: [] }
      : page === 2
        ? { state: 'Recognised', chars: 812, words: 134, languages: ['eng', 'ara'] }
        : { state: 'NeedsOcr', chars: page === 5 ? 18 : 0, words: 0, languages: [] };
  ocrPages.set(page, seeded);
  return seeded;
}

/* The page that fails, so the interface's error path is reachable without the
   engine: its language pack is "missing". */
const OCR_FAIL_PAGE = 5;
const OCR_FAIL_TEXT = 'language data for ara is missing from this install';

const ocrListeners = new Set<(report: OcrPageReport) => void>();

/** Browser stand-in for the engine's `ocr://page` event. */
export function listenToMockOcr(handler: (report: OcrPageReport) => void): () => void {
  ocrListeners.add(handler);
  return () => {
    ocrListeners.delete(handler);
  };
}

function emitOcrPage(report: OcrPageReport) {
  for (const listener of [...ocrListeners]) listener(report);
}

/* Slower than an instant mock and faster than the engine's 1.6 s, so a run can
   be watched in a preview without waiting half a minute for it. */
const OCR_PAGE_MS = 650;

function recogniseOne(page: number, languages: string[]): OcrPageReport {
  const entry = ocrEntry(page);
  if (entry.state === 'HasText') {
    return {
      page_index: page,
      outcome: 'AlreadyHasText',
      words: entry.words,
      mean_confidence: 0,
      languages: entry.languages,
      elapsed_ms: 0,
      error: null,
    };
  }
  if (entry.state === 'Recognised') {
    return {
      page_index: page,
      outcome: 'AlreadyRecognised',
      words: entry.words,
      mean_confidence: 0,
      languages: entry.languages,
      elapsed_ms: 0,
      error: null,
    };
  }
  if (page === OCR_FAIL_PAGE) {
    return {
      page_index: page,
      outcome: 'Failed',
      words: 0,
      mean_confidence: 0,
      languages,
      elapsed_ms: OCR_PAGE_MS,
      error: OCR_FAIL_TEXT,
    };
  }
  const words = 90 + ((page * 37) % 60);
  ocrPages.set(page, {
    state: 'Recognised',
    chars: words * 6,
    words,
    languages,
  });
  return {
    page_index: page,
    outcome: 'Recognised',
    words,
    mean_confidence: 0.94,
    languages,
    elapsed_ms: OCR_PAGE_MS,
    error: null,
  };
}

const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/* ---------------------------------------------------------------- versions */
/* Five kept copies of the open handout, seeded so the surface can be read and
   restored without the backend. The newest is the one a real store would have
   taken at the last write. */
let versionSeed = 0;

function seedVersions(path: string): FileVersion[] {
  if (versionSeed === 0) versionSeed = 5;
  const now = Math.floor(Date.now() / 1000);
  const name = path.split('/').pop() ?? 'handout.pdf';
  const stem = name.replace(/\.pdf$/i, '');
  return Array.from({ length: versionSeed }, (_, index) => {
    const taken = now - (index + 1) * 3600 - index * 137;
    const notes: NotesCopy | null =
      index === 1
        ? null
        : {
            id: `20261222T2341${String(7 - index).padStart(2, '0')}Z__000${index + 1}__${stem}.notes.sqlite`,
            path: `/data/versions/${stem}/notes-${index + 1}.sqlite`,
            bytes: 24_576 - index * 1024,
            digest: 'b'.repeat(64),
          };
    return {
      id: `20261222T2341${String(7 - index).padStart(2, '0')}Z__000${index + 1}__${name}`,
      file_name: name,
      path: `/data/versions/${stem}/copy-${index + 1}.pdf`,
      taken_at: new Date(taken * 1000).toISOString().replace(/\.\d+Z$/, 'Z'),
      taken_at_unix: taken,
      bytes: 2_418_000 - index * 61_400,
      digest: 'a'.repeat(64),
      notes,
      ...((globalThis as unknown as { __versionMeta?: boolean }).__versionMeta
        ? { pages: 12 - index, notes_count: 9 - index }
        : {}),
    };
  });
}

const versionsByPath = new Map<string, FileVersion[]>();

/* The tabs the instant mode would be keeping warm in Rust, and a log of every
   switch, so a preview run can prove which mode actually did what. */
const warmTabs = new Set<string>();

export type MockTabLogEntry = {
  op: 'open' | 'activate' | 'drop';
  path: string | null;
  keep?: boolean;
  reused?: boolean;
};

function tabLog(entry: MockTabLogEntry): void {
  const flags = globalThis as unknown as { __rnTabLog?: MockTabLogEntry[] };
  if (!flags.__rnTabLog) flags.__rnTabLog = [];
  flags.__rnTabLog.push(entry);
}

/** What one kept session is pretended to cost. */
const MOCK_TAB_BYTES = 48 * 1024 * 1024;

export function createMockApi() {
  /* One of each kind on the first two pages, so the list of everything placed
     can be read with a mix in it rather than pictures alone. Seeded here so the
     marks are built exactly as the add commands build them. */
  if ((globalThis as unknown as { __elementSeeds?: boolean }).__elementSeeds) {
    const now = Math.floor(Date.now() / 1000);
    boxes = [
      { id: 901, page_index: 0, bbox: { x0: 90, y0: 500, x1: 330, y1: 560 }, text: 'Clinical pearl: the appendix lies at McBurney point', color: [24, 36, 48], font_size: 11, created_at: now, updated_at: now },
      { id: 902, page_index: 1, bbox: { x0: 90, y0: 420, x1: 300, y1: 470 }, text: 'Exam note', color: [24, 36, 48], font_size: 11, created_at: now, updated_at: now },
    ];
    rects = [
      { id: 911, page_index: 0, bbox: { x0: 60, y0: 120, x1: 240, y1: 200 }, color: [255, 240, 200], created_at: now, updated_at: now },
    ];
    images = [
      { id: 921, page_index: 1, bbox: { x0: 300, y0: 200, x1: 420, y1: 300 }, data: [], created_at: now, updated_at: now },
    ];
    void placeholderPng().then((png) => imageBytes.set(921, png));
  }

  return {
    async openDocument(path: string) {
      /* The mock never converts: a deck is a PDF here, so the same open answers. */
      return this.openPdf(path);
    },
    async pptStatus(): Promise<PptStatus> {
      return {
        pinned: true,
        installed: false,
        version: '26.8.4',
        licence: 'MPL-2.0',
        source_url: 'https://download.documentfoundation.org/libreoffice/stable/26.8.4/',
        compressed_bytes: 102_760_448,
        unpacked_bytes: 281_000_000,
        partial_bytes: 0,
        running: false,
        engine_version: null,
      };
    },
    async pptInstall(): Promise<void> {
      return undefined;
    },
    async pptCancel(): Promise<void> {
      return undefined;
    },
    async openPdf(path: string) {
      tabLog({ op: 'open', path });
      /* A slow disk, for previews that need to see the switch happen. */
      const slow = (globalThis as unknown as { __rnSlowOpen?: number }).__rnSlowOpen;
      if (slow) await wait(slow);
      warmTabs.delete(path);
      openTitle = path.split('/').pop() ?? path;
      lastPath = path;
      /* A new file means new pages: the build cache belongs to the old one. */
      cache.clear();
      return makeDoc(lastPath);
    },
    async activatePdf(
      path: string,
      keep: boolean,
      _budgetBytes: number,
    ): Promise<TabSwap> {
      const flags = globalThis as unknown as { __tabRefuse?: boolean; __rnSlowOpen?: number };
      if (flags.__rnSlowOpen) await wait(flags.__rnSlowOpen);
      const reused = warmTabs.has(path);
      tabLog({ op: 'activate', path, keep, reused });
      /* A refusal is what the budget does in Rust: the tab we left is let go,
         so the next visit to it has to read the file again. */
      const refused = keep && Boolean(flags.__tabRefuse);
      if (refused) warmTabs.clear();
      else if (keep) warmTabs.add(path);
      openTitle = path.split('/').pop() ?? path;
      lastPath = path;
      if (!reused) cache.clear();
      const doc = makeDoc(path);
      return {
        ...doc,
        reused,
        kept: warmTabs.size,
        bytes: warmTabs.size * MOCK_TAB_BYTES,
        refused,
      };
    },
    async dropParked(path: string | null): Promise<ParkedReport> {
      tabLog({ op: 'drop', path });
      if (path) warmTabs.delete(path);
      else warmTabs.clear();
      return { kept: warmTabs.size, bytes: warmTabs.size * MOCK_TAB_BYTES };
    },
    async closePdf() {
      return undefined;
    },
    async fileVersions(path: string): Promise<FileVersion[]> {
      /* No copies at all, so the empty state can be driven in a preview. */
      if ((globalThis as unknown as { __versionsEmpty?: boolean }).__versionsEmpty) return [];
      const held = versionsByPath.get(path);
      if (held) return held;
      const seeded = seedVersions(path);
      versionsByPath.set(path, seeded);
      return seeded;
    },
    async restoreFileVersion(path: string, version: string): Promise<RestoreReport> {
      /* A refused restore, so the notice strip can be driven in a preview. */
      const refuse = (globalThis as unknown as { __restoreRefuse?: string }).__restoreRefuse;
      if (refuse) throw refuse;
      const held = await this.fileVersions(path);
      const found = held.find((entry) => entry.id === version);
      if (!found) throw `"${path}" has no kept copy called "${version}"`;
      /* The file as it stood becomes the newest copy, and the restored one is
         consumed, exactly as the store does it. */
      const now = Math.floor(Date.now() / 1000);
      const previous: FileVersion = {
        ...found,
        id: `restored-${now}-${found.file_name}`,
        taken_at: new Date(now * 1000).toISOString().replace(/\.\d+Z$/, 'Z'),
        taken_at_unix: now,
        bytes: found.bytes + 4_096,
      };
      versionsByPath.set(path, [previous, ...held.filter((entry) => entry.id !== version)]);
      return {
        file: found.file_name,
        version: found,
        previous,
        bytes: found.bytes,
        digest: 'a'.repeat(64),
        structure: '12 pages · 1 note store',
        notes: found.notes,
        checks: ['the copy matches the digest taken with it', 'the pages open', 'the notes open'],
      };
    },
    async ocrStatus(): Promise<OcrStatusReport> {
      const flags = globalThis as unknown as { __ocrUnavailable?: string; __ocrMissingAra?: boolean };
      const pages: OcrPageStatus[] = Array.from({ length: 12 }, (_, page) => {
        const entry = ocrEntry(page);
        return {
          page_index: page,
          state: entry.state,
          text_chars: entry.chars,
          languages: entry.languages,
          words: entry.words,
        };
      });
      const araPresent = !flags.__ocrMissingAra;
      const unavailable = flags.__ocrUnavailable;
      return {
        readiness: {
          available: !unavailable,
          engine: unavailable ? null : 'libtesseract.dylib',
          data_dir: '/usr/local/share/tessdata',
          languages: [
            { code: 'eng', file: 'eng.traineddata', present: true },
            { code: 'ara', file: 'ara.traineddata', present: araPresent },
          ],
          reason: unavailable ?? (araPresent ? null : 'ara.traineddata is missing from /usr/local/share/tessdata'),
        },
        pages,
      };
    },
    async ocrPage(page: number, languages: OcrLanguage[] | null): Promise<OcrPageReport> {
      if (page < 0 || page > 11) throw 'page out of range';
      const packs = languages ?? ['eng', 'ara'];
      await wait(OCR_PAGE_MS);
      return recogniseOne(page, packs);
    },
    async ocrDocument(
      languages: OcrLanguage[] | null,
      maxPages: number | null,
    ): Promise<OcrDocumentReport> {
      /* A whole-run failure, so the notice strip can be driven in a preview. */
      const refuse = (globalThis as unknown as { __ocrRefuse?: string }).__ocrRefuse;
      if (refuse) throw refuse;
      const packs = languages ?? ['eng', 'ara'];
      const total = maxPages === null ? 12 : Math.min(12, maxPages);
      const pages: OcrPageReport[] = [];
      const started = Date.now();
      for (let page = 0; page < total; page += 1) {
        await wait(OCR_PAGE_MS);
        const report = recogniseOne(page, packs);
        pages.push(report);
        emitOcrPage(report);
      }
      return {
        pages,
        recognised: pages.filter((page) => page.outcome === 'Recognised').length,
        skipped: pages.filter(
          (page) => page.outcome === 'AlreadyHasText' || page.outcome === 'AlreadyRecognised',
        ).length,
        failed: pages.filter((page) => page.outcome === 'Failed').length,
        elapsed_ms: Date.now() - started,
      };
    },
    /* The browser preview has no page protocol, so the strip the editor would draw
       behind the line is empty and the editor keeps the sampled paper colour. */
    async suppressedTileUrl() {
      return '';
    },
    async pageUrl(page: number, _width: number) {
      return build(page).svg;
    },
    /* A tile of the page, the way the engine answers one: the same drawing, cut to the
       region asked for. The mock draws one pixel per point, so a tile asked for in the
       render's pixels is turned back into points and cut with a viewBox. */
    async pageTileUrl(
      page: number,
      width: number,
      x: number,
      y: number,
      tileWidth: number,
      tileHeight: number,
    ) {
      const scale = width > 0 ? width / PAGE_W : 1;
      const source = decodeURIComponent(build(page).svg.slice(build(page).svg.indexOf(',') + 1));
      const cut = source.replace(/<svg([^>]*)>/, (tag) =>
        tag
          .replace(
            /viewBox="[^"]*"/,
            `viewBox="${x / scale} ${y / scale} ${tileWidth / scale} ${tileHeight / scale}"`,
          )
          .replace(
            /width="[^"]*" height="[^"]*"/,
            `width="${tileWidth / scale}" height="${tileHeight / scale}"`,
          ),
      );
      return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(cut)}`;
    },
    async pageWords(page: number): Promise<PageWords> {
      /* With a real engine payload loaded as a fixture, the words come from it
         too, so a selection in the UI lands on the same boxes. */
      const fixture = (globalThis as unknown as { __fixtureChars?: PageChar[] }).__fixtureChars;
      if (fixture) return fixtureWords(page, fixture);
      const built = build(page);
      return {
        page_index: page,
        has_text_layer: built.hasTextLayer,
        width: PAGE_W,
        height: PAGE_H,
        words: built.words,
      };
    },
    async pageChars(page: number): Promise<PageChar[]> {
      /* A real engine payload, for driving the selection path over it. */
      const fixture = (globalThis as unknown as { __fixtureChars?: PageChar[] }).__fixtureChars;
      if (fixture) return fixture;
      /* A shape the app must survive: what a changed character payload looks
         like before the reader has been taught about it. */
      if ((globalThis as unknown as { __badChars?: boolean }).__badChars) {
        return [
          { index: 0, text: 'A', bbox: { x0: 0, y0: 0, x1: 1, y1: 1 }, color: { r: 1, g: 2, b: 3 }, font_size: 'ten' },
          { index: 1, text: 'B' },
          null,
          { text: 'C', bbox: [0, 0, 1, 1] },
          { index: 4, text: 'D', bbox: [0, 0, 1, 1], font: 12, color: null },
        ] as unknown as PageChar[];
      }
      const built = build(page);
      const chars: PageChar[] = [];
      let index = 0;
      let line = -1;
      for (const word of built.words) {
        const text = editedText.get(`${page}:${word.word_index}`) ?? word.text;
        if (word.line_index !== line) {
          if (line !== -1) {
            chars.push({ index, text: '\r\n', bbox: [0, 0, 0, 0] });
            index += 1;
          }
          line = word.line_index;
        }
        const step = (word.bbox.x1 - word.bbox.x0) / Math.max(1, text.length);
        const style = mockStyle(word.word_index);
        for (let at = 0; at < text.length; at += 1) {
          chars.push({
            index,
            text: text[at],
            ...style,
            bbox: [
              word.bbox.x0 + step * at,
              word.bbox.y0,
              word.bbox.x0 + step * (at + 1),
              word.bbox.y1,
            ],
          });
          index += 1;
        }
      }
      for (const char of chars) {
        for (const range of styleRanges) {
          if (char.index < range.start || char.index >= range.end) continue;
          if (range.color) char.color = range.color;
          if (range.fontSize) char.font_size = range.fontSize;
        }
      }
      return chars;
    },

    async editPageText(
      page: number,
      start: number,
      end: number,
      newText: string,
      style?: { colorHex?: string; fontSize?: number; moveDx?: number; moveDy?: number },
    ) {
      if (!newText.trim()) throw 'the new text is empty';
      const log = ((globalThis as unknown as { __editCalls?: unknown[] }).__editCalls ??= []);
      log.push({ page, start, end, newText, ...style });
      const chars = await this.pageChars(page);
      const run = chars.filter((c) => c.index >= start && c.index < end && c.text !== '\r\n');
      if (run.length === 0) throw 'no document is open';
      const oldText = run.map((c) => c.text).join('');
      const oldWidth = run[run.length - 1].bbox[2] - run[0].bbox[0];
      const perChar = oldWidth / Math.max(1, oldText.length);
      const newWidth = perChar * newText.length;
      const limit = oldWidth * 1.6;
      if (newWidth > limit) {
        throw `the new text needs ${newWidth.toFixed(1)}pt but only ${limit.toFixed(1)}pt is free before the next text`;
      }
      const built = build(page);
      /* The word this run sits on, matched on both axes: x alone found a word on
         another line that happened to share the column, so a write could land on
         the subtitle above the line being edited and a harness could pass while
         testing nothing. */
      const charMiddleY = (run[0].bbox[1] + run[0].bbox[3]) / 2;
      const hit = built.words.find(
        (word) =>
          word.bbox.x0 <= run[0].bbox[0] + 1 &&
          word.bbox.x1 >= run[0].bbox[0] - 1 &&
          word.bbox.y0 - 1 <= charMiddleY &&
          charMiddleY <= word.bbox.y1 + 1,
      );
      if (hit) {
        if (newText !== oldText) editedText.set(`${page}:${hit.word_index}`, newText);
        if (style && (style.colorHex || style.fontSize)) {
          styleRanges.push({ start, end, color: style.colorHex, fontSize: style.fontSize });
        }
      }
      cache.clear();
      return {
        page,
        font: 'Helvetica',
        font_size: 10.3,
        old_text: oldText,
        new_text: newText,
        used_fallback: false,
        missing_char: null,
        width_old: oldWidth,
        width_new: newWidth,
        rect_old: [run[0].bbox[0], run[0].bbox[1], run[run.length - 1].bbox[2], run[run.length - 1].bbox[3]],
        rect_new: [run[0].bbox[0], run[0].bbox[1], run[0].bbox[0] + newWidth, run[run.length - 1].bbox[3]],
        rotation: 0,
      } as EditTextResult;
    },

    async compressPdf(input: string, output: string, dpi?: number, quality?: number) {
      const log = ((globalThis as unknown as { __compressCalls?: unknown[] }).__compressCalls ??= []);
      log.push({ input, output, dpi, quality });
      if ((globalThis as unknown as { __compressRefuse?: boolean }).__compressRefuse) {
        throw 'the copy came out no smaller than the original';
      }
      const original = 4_812_336;
      const outputBytes = Math.round(original * (dpi && dpi <= 150 ? 0.52 : dpi && dpi >= 300 ? 0.79 : 0.64));
      return {
        original_bytes: original,
        output_bytes: outputBytes,
        saved_bytes: original - outputBytes,
        pages: 12,
        rewritten_bytes: Math.round(original * 0.94),
        levers: [
          { name: 'images', before_bytes: original, after_bytes: outputBytes, applied: true },
          { name: 'object streams', before_bytes: original, after_bytes: Math.round(original * 0.94), applied: true },
        ],
        images: [
          { object: 12, before_bytes: 940_000, after_bytes: 410_000, width_before: 1600, height_before: 2200, width_after: 900, height_after: 1240 },
          { object: 31, before_bytes: 210_000, after_bytes: 210_000, reason: 'left alone: already compressed' },
        ],
        images_kept: 9,
      };
    },
    async fileFacts(path: string): Promise<FileFacts> {
      const doc = await this.openPdf(path);
      return {
        path,
        page_count: doc.page_count,
        note_count: 3,
        last_opened: Math.floor(Date.now() / 1000),
        size_bytes: 4_812_336,
        modified: Math.floor(Date.now() / 1000) - 3600,
        from_cache: false,
      };
    },
    async exportPdfRange(
      output: string,
      firstPage: number,
      lastPage: number,
      notes: RangeNotesMode,
      notesPath?: string,
    ): Promise<RangeExportReport> {
      /* The refusals the engine can hand back, for driving the surface. */
      const refuse = (globalThis as unknown as { __rangeRefuse?: string }).__rangeRefuse;
      if (refuse) throw refuse;
      if (notes === 'separate' && !notesPath) throw 'a separate notes file needs a path';
      const pagesWritten = lastPage - firstPage + 1;
      return {
        first_page: firstPage,
        last_page: lastPage,
        pages_written: pagesWritten,
        output,
        output_bytes: pagesWritten * 410_000,
        notes_in_range: 2,
        notes_embedded: notes === 'embedded' ? 2 : 0,
        notes_file: notes === 'separate' ? notesPath ?? null : null,
        annotations_written: notes === 'embedded' ? 2 : 0,
        pages_touched: Math.min(2, pagesWritten),
        skipped_notes: 0,
        skipped_strokes: 0,
        skipped_boxes: 0,
        skipped_rects: 0,
        skipped_images: 0,
        image_failures: 0,
      };
    },
    async exportNotesText(
      path: string,
      firstPage: number,
      lastPage: number,
    ): Promise<NotesTextReport> {
      const notes = all().filter(
        (note) => note.anchor.page_index >= firstPage && note.anchor.page_index <= lastPage,
      );
      const text = mockNotesText(openTitle, path, 12, notes, firstPage, lastPage);
      mockFiles.set(path, text);
      return {
        path,
        notes: notes.length,
        pages: lastPage - firstPage + 1,
        bytes: text.length,
      };
    },
    async compressWithReadout(input: string, output: string, dpi?: number, quality?: number): Promise<CompressReadout> {
      const report = await this.compressPdf(input, output, dpi, quality);
      const before = report.original_bytes;
      const after = report.output_bytes;
      const saved = Math.max(0, before - after);
      const percent = before > 0 ? Math.floor((saved / before) * 100) : 0;
      /* The engine's three sentences, including the 5% rule, so the sheet can be
         read against the real wording rather than a paraphrase. */
      const summary =
        percent >= 5
          ? `smaller: ${before} bytes to ${after} bytes (${percent}% less)`
          : `the file did not get smaller: ${before} bytes in, ${after} bytes out`;
      return {
        input,
        output,
        before_bytes: before,
        after_bytes: after,
        saved_bytes: saved,
        saved_percent: percent,
        shrank: after < before,
        summary,
        pages: report.pages,
        snapshot: ((globalThis as unknown as { __compressSnapshot?: boolean }).__compressSnapshot
          ? {
              id: `snapshot-${input.split('/').pop() ?? 'file'}`,
              file_name: input.split('/').pop() ?? 'handout.pdf',
              path: `/data/versions/${input.split('/').pop() ?? 'handout.pdf'}`,
              taken_at: new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
              taken_at_unix: Math.floor(Date.now() / 1000),
              bytes: before,
              digest: 'c'.repeat(64),
              notes: null,
            }
          : null),
        changes: [
          `images: ${report.images.length} checked, ${report.images_kept} left alone`,
          `dpi ${dpi ?? 200}, quality ${quality ?? 75}`,
        ],
        report,
      };
    },
    async wrapPageLines(
      page: number,
      start: number,
      end: number,
      lines: string[],
      _sources: [number, number][][] = [],
    ) {
      /* The mock writes the first line through the same path an edit takes and reports
         the rest where the engine would put them: one page pitch (30.24pt) below. */
      const refuse = (globalThis as unknown as { __editRefuse?: string }).__editRefuse;
      if (refuse) throw refuse;
      if (lines.length < 2) throw 'a wrap needs a line to put under the box';
      const report = await this.editPageText(page, start, end, lines[0]);
      const pitch = 30.24;
      const added = lines.slice(1).map((text, at) => {
        const baseline = report.rect_old[1] - pitch * (at + 1);
        return {
          text,
          font: report.font,
          fonts: [report.font],
          font_size: report.font_size,
          baseline,
          rect: [report.rect_old[0], baseline - 3, report.rect_old[2], baseline + 10] as [
            number,
            number,
            number,
            number,
          ],
          used_fallback: report.used_fallback,
          missing_char: null,
        };
      });
      return { report, added };
    },
    async editPageTextBatch(page: number, ranges: { start: number; end: number; new_text: string }[]) {
      /* A refusal the engine can hand back, for driving the error surface. */
      const refuse = (globalThis as unknown as { __editRefuse?: string }).__editRefuse;
      if (refuse) throw refuse;
      /* All or nothing: validate every range first, then write them in order. */
      const chars = await this.pageChars(page);
      for (const range of ranges) {
        if (!range.new_text.trim()) throw 'the new text is empty';
        const covered = chars.filter((c) => c.index >= range.start && c.index < range.end && c.text !== '\r\n');
        if (covered.length === 0) throw 'no document is open';
      }
      const reports: EditTextResult[] = [];
      for (const range of ranges) {
        const report = await this.editPageText(page, range.start, range.end, range.new_text);
        reports.push({ ...report, resized: true, moved: false, gap_shift: 0, covered: false });
      }
      if (reports.length === 0) throw 'nothing to write';
      return reports;
    },
    /* The plan the app sends for a box save: a delete and the write after it, all or
       nothing. Every step is checked before any of them is applied, which is the same
       promise the engine keeps by working on a scratch copy. */
    async applyPlan(
      page: number,
      steps: Array<
        | { kind: 'delete'; ranges: Array<{ start: number; end: number }>; close_gap?: boolean }
        | { kind: 'edit'; ranges: Array<{ start: number; end: number; new_text: string }> }
      >,
    ) {
      const refuse = (globalThis as unknown as { __editRefuse?: string }).__editRefuse;
      if (refuse) throw refuse;
      const chars = await this.pageChars(page);
      for (const step of steps) {
        for (const range of step.ranges) {
          if (step.kind === 'edit' && !(range as { new_text: string }).new_text.trim()) {
            throw 'the new text is empty';
          }
          const covered = chars.filter(
            (c) => c.index >= range.start && c.index < range.end && c.text !== '\r\n',
          );
          if (covered.length === 0) {
            throw step.kind === 'edit' ? 'no document is open' : 'nothing to delete there';
          }
        }
      }
      const log = ((globalThis as unknown as { __planCalls?: unknown[] }).__planCalls ??= []);
      log.push({ page, steps });
      const reports: StepReport[] = [];
      for (const step of steps) {
        if (step.kind === 'delete') {
          reports.push({
            kind: 'deleted',
            reports: (await this.deletePageText(page, step.ranges, step.close_gap ?? false)) as never,
          });
        } else {
          reports.push({ kind: 'edited', reports: await this.editPageTextBatch(page, step.ranges) });
        }
      }
      return reports;
    },
    async deletePageText(page: number, ranges: { start: number; end: number }[], closeGap: boolean) {
      const log = ((globalThis as unknown as { __deleteCalls?: unknown[] }).__deleteCalls ??= []);
      log.push({ page, ranges, closeGap });
      const chars = await this.pageChars(page);
      const built = build(page);
      let lines = 0;
      const reports: { old_text: string; shift: number; lines_shifted: number; covered: boolean }[] = [];
      for (const range of ranges) {
        const inside = chars.filter((c) => c.index >= range.start && c.index < range.end && c.text !== '\r\n');
        if (inside.length === 0) throw 'nothing to delete there';
        reports.push({ old_text: inside.map((c) => c.text).join(''), shift: closeGap ? 11.4 : 0, lines_shifted: 0, covered: false });
        /* The word this run sits on, matched on both axes, for the same reason
           `editPageText` does it: a heading and a body word share a column on every
           slide, and matching x alone deleted the header line instead of the heading
           the caller had ranged. */
        const charMiddleY = (inside[0].bbox[1] + inside[0].bbox[3]) / 2;
        const hit = built.words.find(
          (word) =>
            word.bbox.x0 <= inside[0].bbox[0] + 1 &&
            word.bbox.x1 >= inside[0].bbox[0] - 1 &&
            word.bbox.y0 - 1 <= charMiddleY &&
            charMiddleY <= word.bbox.y1 + 1,
        );
        if (hit) {
          editedText.set(`${page}:${hit.word_index}`, '');
          lines += 1;
        }
      }
      cache.clear();
      for (const report of reports) report.lines_shifted = closeGap ? lines : 0;
      return reports;
    },

    /* The object editor has no mock: in the browser build there is no engine to
       ask, so the list is empty and every edit says so. */
    async pageObjects(page: number): Promise<PageObject[]> {
      /* What the fixture actually holds on this page, so Objects mode has something
         real to select. The page's own drawing is an SVG, so the objects it reports
         are the marks the data carries: the seeded picture and text box on page 1,
         the seeded rectangle on page 0. Nothing is invented - a page with no marks
         answers with no objects, which is what an unmarked page is. */
      const objects: PageObject[] = [];
      for (const rect of rects.filter((mark) => mark.page_index === page)) {
        objects.push({ index: objects.length, kind: 'path', bbox: rect.bbox, refusal: null });
      }
      for (const image of images.filter((mark) => mark.page_index === page)) {
        objects.push({ index: objects.length, kind: 'image', bbox: image.bbox, refusal: null });
      }
      for (const box of boxes.filter((mark) => mark.page_index === page)) {
        objects.push({ index: objects.length, kind: 'text', bbox: box.bbox, refusal: null });
      }
      return objects;
    },

    async movePageObject(): Promise<PageObject[]> {
      throw new Error('the object editor needs the desktop engine');
    },

    async nudgeText(): Promise<NudgeReport> {
      throw new Error('the text nudge needs the desktop engine');
    },

    async moveStroke(): Promise<Stroke> {
      throw new Error('moving ink needs the desktop engine');
    },

    async deletePageObject(): Promise<PageObject[]> {
      throw new Error('the object editor needs the desktop engine');
    },

    async duplicatePageObject(): Promise<PageObject[]> {
      throw new Error('the object editor needs the desktop engine');
    },

    async addPageRect(): Promise<PageObject[]> {
      throw new Error('the object editor needs the desktop engine');
    },
    async pagePictures(page: number) {
      /* Two pictures at the page's edges, for checking where the strip lands. */
      const edges = (globalThis as unknown as { __pictureEdges?: boolean }).__pictureEdges
        ? [
            {
              page_index: page,
              bbox: { x0: 512, y0: 300, x1: 602, y1: 400 },
              width_px: 900,
              height_px: 600,
              object_number: 51,
              object_generation: 0,
              draw: 0,
              in_form: false,
            },
            {
              page_index: page,
              bbox: { x0: 80, y0: 6, x1: 220, y1: 66 },
              width_px: 700,
              height_px: 300,
              object_number: 52,
              object_generation: 0,
              draw: 0,
              in_form: false,
            },
          ]
        : [];
      return [...edges,
        {
          page_index: page,
          bbox: { x0: 70, y0: 300, x1: 300, y1: 460 },
          width_px: 1200,
          height_px: 840,
          object_number: 42,
          object_generation: 0,
          draw: 0,
          /* A picture drawn inside a shared form, for the sentence that only
             belongs to that case. */
          in_form: Boolean((globalThis as unknown as { __pictureInForm?: boolean }).__pictureInForm),
        },
        {
          page_index: page,
          bbox: { x0: 320, y0: 300, x1: 460, y1: 400 },
          width_px: 600,
          height_px: 400,
          object_number: null,
          object_generation: null,
          draw: 1,
          in_form: false,
        },
      ];
    },
    async deletePagePicture(page: number, objectNumber: number | null, objectGeneration: number | null, draw: number): Promise<PictureReport> {
      const log = ((globalThis as unknown as { __pictureCalls?: unknown[] }).__pictureCalls ??= []);
      log.push({ op: 'delete', page, objectNumber, objectGeneration, draw });
      if ((globalThis as unknown as { __pictureCover?: boolean }).__pictureCover) {
        return {
          page_index: page,
          landed_on: page,
          method: 'cover',
          from: { x0: 0, y0: 0, x1: 1, y1: 1 },
          to: null,
          object_dropped: false,
          pages_checked: 1,
          stray_pixel_changes: 0,
        };
      }
      return {
        page_index: page,
        landed_on: page,
        method: 'stream',
        from: { x0: 0, y0: 0, x1: 1, y1: 1 },
        to: null,
        object_dropped: true,
        pages_checked: 1,
        stray_pixel_changes: 0,
      };
    },
    async replacePagePicture(
      page: number,
      objectNumber: number | null,
      objectGeneration: number | null,
      draw: number,
      path: string,
    ): Promise<PictureReport> {
      const log = ((globalThis as unknown as { __pictureCalls?: unknown[] }).__pictureCalls ??= []);
      log.push({ command: 'replace_page_picture', page, objectNumber, objectGeneration, draw, path });
      const refuse = (globalThis as unknown as { __pictureRefuse?: string }).__pictureRefuse;
      if (refuse) throw refuse;
      return {
        page_index: page,
        landed_on: page,
        method: 'stream',
        from: { x0: 0, y0: 0, x1: 100, y1: 100 },
        to: null,
        object_dropped: false,
        pages_checked: 1,
        stray_pixel_changes: 0,
      };
    },
    async movePagePicture(
      page: number,
      objectNumber: number | null,
      objectGeneration: number | null,
      draw: number,
      toPage: number,
      to: { x0: number; y0: number; x1: number; y1: number } | null,
    ): Promise<PictureReport> {
      const log = ((globalThis as unknown as { __pictureCalls?: unknown[] }).__pictureCalls ??= []);
      log.push({ op: 'move', page, objectNumber, objectGeneration, draw, toPage, to });
      if (objectNumber === null) throw 'this picture is painted inline and cannot be moved yet';
      return {
        page_index: page,
        landed_on: toPage,
        method: 'stream',
        from: { x0: 0, y0: 0, x1: 1, y1: 1 },
        to,
        object_dropped: false,
        pages_checked: 1,
        stray_pixel_changes: 0,
      };
    },
    async rotatePages(input: string, output: string, pages: number[], degrees: number) {
      const log = ((globalThis as unknown as { __toolCalls?: unknown[] }).__toolCalls ??= []);
      log.push({ tool: 'rotate', input, output, pages, degrees });
      if (output === input) throw 'the output cannot be the file you opened';
      return {
        pages_written: 12,
        warnings: pages.map((page) => `page ${page + 1} now reads its words sideways`),
        carry: mockCarry('rotate', pages),
      };
    },
    async deletePages(input: string, output: string, pages: number[]) {
      const log = ((globalThis as unknown as { __toolCalls?: unknown[] }).__toolCalls ??= []);
      log.push({ tool: 'delete', input, output, pages });
      return {
        pages_written: Math.max(1, 12 - pages.length),
        warnings: [],
        carry: mockCarry('delete', pages),
      };
    },
    async reorderPages(input: string, output: string, order: number[]) {
      const log = ((globalThis as unknown as { __toolCalls?: unknown[] }).__toolCalls ??= []);
      log.push({ tool: 'reorder', input, output, order });
      return { pages_written: order.length, warnings: [], carry: mockCarry('reorder', order) };
    },
    async extractPages(input: string, output: string, pages: number[]) {
      const log = ((globalThis as unknown as { __toolCalls?: unknown[] }).__toolCalls ??= []);
      log.push({ tool: 'extract', input, output, pages });
      return { pages_written: pages.length, warnings: [], carry: mockCarry('extract', pages) };
    },
    async splitPdf(input: string, firstOutput: string, secondOutput: string, at: number) {
      const log = ((globalThis as unknown as { __toolCalls?: unknown[] }).__toolCalls ??= []);
      log.push({ tool: 'split', input, firstOutput, secondOutput, at });
      return { pages_written: 12, warnings: [], carry: mockCarry('split', []) };
    },
    async insertPages(target: string, source: string, pages: number[], at: number, output: string) {
      const log = ((globalThis as unknown as { __toolCalls?: unknown[] }).__toolCalls ??= []);
      log.push({ tool: 'insert', target, source, pages, at, output });
      return { pages_written: 12 + pages.length, warnings: [], carry: mockCarry('insert', pages) };
    },
    async notesForPage(page: number) {
      return all().filter((note) => note.anchor.page_index === page);
    },
    async allNotes() {
      return all();
    },
    async insertNote(draft: NoteDraft, now: number): Promise<Note> {
      const note: Note = {
        id: nextId++,
        kind: draft.kind,
        tag: draft.tag,
        body: draft.body,
        anchor: {
          file_hash: HASH,
          page_index: draft.page_index,
          word_index: draft.word_index,
          line_index: draft.line_index,
          bbox: draft.bbox,
          word_text: draft.word_text,
          context_before: draft.context_before,
          context_after: draft.context_after,
        },
        created_at: now,
        updated_at: now,
      };
      notes = [...all(), note];
      return note;
    },
    async updateNote(id: number, body: string, tag: string | null, now: number) {
      const existing = all().find((note) => note.id === id);
      if (!existing) throw new Error('note not found');
      const updated: Note = { ...existing, body, tag, updated_at: now };
      notes = all().map((note) => (note.id === id ? updated : note));
      return updated;
    },
    async deleteNote(id: number) {
      const before = all().length;
      notes = all().filter((note) => note.id !== id);
      return all().length < before;
    },
    async exportPdf(_output: string) {
      return {
        annotations_written: all().length + strokes.length + boxes.length,
        pages_touched: 1,
      };
    },

    async addStroke(
      page: number,
      points: Point[],
      color: Rgb,
      width: number,
      kind: 'pen' | 'highlighter',
      alpha: number,
      _now: number,
    ) {
      const stroke: Stroke = {
        id: nextStrokeId++,
        page_index: page,
        points,
        color,
        width,
        kind,
        alpha,
        created_at: Math.floor(Date.now() / 1000),
        updated_at: Math.floor(Date.now() / 1000),
      };
      strokes = [...strokes, stroke];
      return stroke;
    },
    async strokesForPage(page: number) {
      return strokes.filter((stroke) => stroke.page_index === page);
    },
    async restyleStroke(
      id: number,
      color: Rgb,
      width: number,
      alpha: number,
      _now: number,
    ) {
      const found = strokes.find((item) => item.id === id);
      if (!found) throw new Error('no such stroke');
      const next: Stroke = { ...found, color, width, alpha };
      strokes = strokes.map((item) => (item.id === id ? next : item));
      return next;
    },
    async deleteStroke(id: number) {
      const before = strokes.length;
      strokes = strokes.filter((stroke) => stroke.id !== id);
      return strokes.length < before;
    },
    async addBox(
      page: number,
      bbox: BBox,
      text: string,
      color: Rgb,
      fontSize: number,
      _now: number,
    ) {
      const box: TextBox = {
        id: nextBoxId++,
        page_index: page,
        bbox,
        text,
        color,
        font_size: fontSize,
        created_at: Math.floor(Date.now() / 1000),
        updated_at: Math.floor(Date.now() / 1000),
      };
      boxes = [...boxes, box];
      return box;
    },
    async boxesForPage(page: number) {
      /* A box the harness drew, the same way it supplies characters: what the
         selection path sees is what it put there. */
      const fixture = (globalThis as unknown as { __fixtureBoxes?: TextBox[] }).__fixtureBoxes;
      if (fixture) return fixture.filter((box) => box.page_index === page);
      return boxes.filter((box) => box.page_index === page);
    },
    async updateBox(id: number, bbox: BBox | null, text: string | null, _now: number) {
      const existing = boxes.find((box) => box.id === id);
      if (!existing) throw new Error('text box not found');
      const updated: TextBox = {
        ...existing,
        text: text ?? existing.text,
        bbox: bbox ?? existing.bbox,
        updated_at: Math.floor(Date.now() / 1000),
      };
      boxes = boxes.map((box) => (box.id === id ? updated : box));
      return updated;
    },
    async deleteBox(id: number) {
      const before = boxes.length;
      boxes = boxes.filter((box) => box.id !== id);
      return boxes.length < before;
    },

    async searchReport(query: string, limit: number, caseSensitive: boolean): Promise<SearchReport> {
      const hits = await this.search(query, limit);
      return {
        query,
        hits,
        total_matches: hits.length,
        pages_with_matches: new Set(hits.map((hit) => hit.page_index)).size,
        pages_searched: 12,
        truncated: hits.length >= limit,
        case_sensitive: caseSensitive,
        scope: 'document',
        pages_without_text: 0,
        notes_searched: 3,
        elapsed_ms: 12,
      };
    },
    async searchLibrary(
      folder: string,
      query: string,
      _recursive: boolean,
      _maxFiles: number,
      _caseSensitive: boolean,
      _hitLimit: number,
      requestId: string,
    ): Promise<LibraryReport> {
      const needle = query.trim();
      if (needle.length < 2) {
        return {
          folder,
          query,
          files_scanned: 0,
          files_with_matches: 0,
          total_matches: 0,
          matches: [],
          failures: [],
          skipped_files: 0,
          truncated: false,
          scope: 'library',
          request_id: requestId,
          elapsed_ms: 3,
        };
      }
      const names = [
        'Lecture 1 — topic.pdf',
        'Lecture 2 — topic.pdf',
        'Lecture 3 — topic.pdf',
        'Lecture 4 — topic.pdf',
      ];
      const files: LibraryFile[] = names.slice(0, 3).map((name, fileIndex) => {
        const path = `/Users/you/Downloads/${name}`;
        const hits: SearchHit[] = Array.from({ length: 3 }, (_, at) => ({
          page_index: 1 + at + fileIndex,
          word_index: at * 7,
          line_index: at,
          bbox: { x0: 90, y0: 500 - at * 40, x1: 300, y1: 520 - at * 40 },
          rects: [{ x0: 90, y0: 500 - at * 40, x1: 300, y1: 520 - at * 40 }],
          snippet: `…${needle} in ${name.replace(/\.pdf$/, '')}, line ${at + 1}…`,
          text: needle,
          start: 0,
          end: needle.length,
          kind: at === 1 ? 'note' : 'text',
          file_path: path,
          file_name: name,
          note_id: at === 1 ? 300 + fileIndex : null,
          note_kind: at === 1 ? 'highlight' : null,
          tag: at === 1 ? 'exam' : null,
        }));
        return {
          path,
          name,
          page_count: 12,
          match_count: hits.length,
          pages_with_matches: hits.length,
          hits,
          first_page: hits[0]?.page_index ?? null,
          first_snippet: hits[0]?.snippet ?? null,
        };
      });
      return {
        folder,
        query,
        files_scanned: 64,
        files_with_matches: files.length,
        total_matches: files.reduce((sum, file) => sum + file.match_count, 0),
        matches: files,
        failures: [
          { path: '/Users/you/Downloads/Lecture 6 — topic.pdf', name: 'Lecture 6 — topic.pdf', error: 'the PDF is password protected' },
        ],
        skipped_files: 0,
        truncated: false,
        scope: 'library',
        request_id: requestId,
        elapsed_ms: 240,
      };
    },
    async libraryFolderGet(): Promise<string | null> {
      return (globalThis as unknown as { __libraryFolder?: string }).__libraryFolder ?? null;
    },
    async libraryFolderSet(folder: string): Promise<string | null> {
      (globalThis as unknown as { __libraryFolder?: string }).__libraryFolder = folder || undefined;
      return folder ? folder : null;
    },
    async libraryRefresh(): Promise<LibraryFolderState> {
      const folder = (globalThis as unknown as { __libraryFolder?: string }).__libraryFolder ?? null;
      return {
        folder,
        status: folder ? 'ok' : 'unset',
        imported: folder ? 3 : 0,
        known: folder ? 61 : 0,
        skipped: folder ? 2 : 0,
        unreadable: 0,
        message: null,
      };
    },
    async search(query: string, limit: number): Promise<SearchHit[]> {
      const needle = query.trim().toLowerCase();
      if (needle.length === 0) return [];
      const hits: SearchHit[] = [];
      for (let pageIndex = 0; pageIndex < 12 && hits.length < limit; pageIndex += 1) {
        const built = build(pageIndex);
        const words = built.words;
        for (let index = 0; index < words.length; index += 1) {
          const word = words[index];
          if (!word.text.toLowerCase().includes(needle)) continue;
          const from = Math.max(0, index - 3);
          const to = Math.min(words.length, index + 4);
          hits.push({
            page_index: pageIndex,
            word_index: word.word_index,
            line_index: word.line_index,
            bbox: word.bbox,
            rects: [word.bbox],
            snippet: words
              .slice(from, to)
              .map((entry) => entry.text)
              .join(' '),
            text: word.text,
            start: 0,
            end: word.text.length,
            kind: 'text',
            file_path: lastPath,
            file_name: lastPath.split('/').pop() ?? 'handout.pdf',
            note_id: null,
            note_kind: null,
            tag: null,
          });
          if (hits.length >= limit) break;
        }
      }
      return hits;
    },

    async pdfPageCount(path: string) {
      /* The preview's merged file is a two-page handout. */
      if (!path.toLowerCase().endsWith('.pdf')) {
        throw new Error('not a PDF');
      }
      return 2;
    },

    async pageThumbnail(page: number, maxWidthPx: number) {
      /* The real command hands back encoded PNG bytes; the preview draws the
         same page into a canvas so the rail shows what Rust would return. */
      return drawThumb(page, maxWidthPx);
    },

    async libraryThumbnail(path: string, page: number, maxWidthPx: number) {
      /* A closed handout's first page. The real command renders the file
         itself; the preview has no file, so it draws one of its pages, picked
         from the path so sixty cards are not sixty identical pictures. */
      let seed = 0;
      for (let at = 0; at < path.length; at += 1) {
        seed = (seed * 31 + path.charCodeAt(at)) % 9973;
      }
      return drawThumb((seed + page) % TITLES.length, maxWidthPx);
    },

    async recordRecent(lastPage: number, now: number) {
      const doc = makeDoc(lastPath);
      recent = [
        {
          path: doc.path,
          display_name: doc.path,
          page_count: doc.page_count,
          last_page: lastPage,
          last_opened: now,
        },
        ...recent.filter((entry) => entry.path !== doc.path),
      ];
    },
    /* The browser preview is one made-up file in no folder: there is nothing to
       watch and nothing to announce. Inside Tauri these come from the folder watcher. */
    onLibraryChanged(_handler: (paths: string[]) => void) {
      return Promise.resolve(() => {});
    },
    async libraryWatch(_folder: string | null) {
      return undefined;
    },
    async libraryFiles(limit: number) {
      return recent.filter((row) => !row.removed).slice(0, limit);
    },

    /* ------------------------------------------------- the folder tree */

    async libraryTree(limit: number): Promise<LibraryTree> {
      const counter = globalThis as unknown as { __treeCalls?: number };
      counter.__treeCalls = (counter.__treeCalls ?? 0) + 1;
      const children = (parent: number | null) =>
        folders
          .filter((folder) => folder.parent_id === parent)
          .sort((a, b) => a.position - b.position || a.id - b.id);
      /* A hidden handout is not in the library, and does not count in a
         folder: the engine's counts skip it, so these do too. */
      const shown = () => recent.filter((row) => !row.removed);
      const deep = (id: number): number =>
        shown().filter((row) => row.folder_id === id).length +
        children(id).reduce((sum, child) => sum + deep(child.id), 0);
      const order: MockFolder[] = [];
      const walk = (parent: number | null) => {
        for (const folder of children(parent)) {
          order.push(folder);
          walk(folder.id);
        }
      };
      walk(null);
      /* A hand-edited database can hold a cycle; the engine's drawing guard
         lists every folder anyway, so the mock does the same. */
      for (const folder of folders) if (!order.includes(folder)) order.push(folder);
      const name = (id: number | null | undefined) =>
        folders.find((folder) => folder.id === id)?.name ?? null;
      return {
        folders: order.map((folder) => ({
          ...folder,
          file_count: shown().filter((row) => row.folder_id === folder.id).length,
          deep_count: deep(folder.id),
        })),
        files: shown()
          .slice(0, limit)
          .map((row) => ({ ...row, folder: name(row.folder_id) })),
      };
    },
    async folderAdd(parentId: number | null, name: string, now: number) {
      const trimmed = name.trim();
      if (!trimmed) refuse('a folder needs a name');
      const twin = folders.find(
        (folder) =>
          folder.parent_id === parentId &&
          folder.name.trim().toLowerCase() === trimmed.toLowerCase(),
      );
      /* The engine refuses a twin among siblings; this is the mock's sentence,
         not the engine's. */
      if (twin) refuse(`another folder here is already called "${twin.name}"`);
      const id = nextFolderId++;
      folders = [
        ...folders,
        {
          id,
          parent_id: parentId,
          name: trimmed,
          colour: null,
          shape: null,
          favourite: false,
          position: folders.filter((folder) => folder.parent_id === parentId).length,
          created_at: now,
        },
      ];
      return id;
    },
    async folderRenameId(id: number, name: string) {
      const target = folders.find((folder) => folder.id === id);
      if (!target) refuse(`no folder ${id}`);
      const trimmed = name.trim();
      if (!trimmed) refuse('a folder needs a name');
      const twin = folders.find(
        (folder) =>
          folder.id !== id &&
          folder.parent_id === target.parent_id &&
          folder.name.trim().toLowerCase() === trimmed.toLowerCase(),
      );
      if (twin) refuse(`another folder here is already called "${twin.name}"`);
      folders = folders.map((folder) =>
        folder.id === id ? { ...folder, name: trimmed } : folder,
      );
    },
    async folderSetStyle(id: number, colour: string | null, shape: string | null) {
      folders = folders.map((folder) =>
        folder.id === id
          ? {
              ...folder,
              colour: colour === null ? folder.colour : colour === '' ? null : colour,
              shape: shape === null ? folder.shape : shape === '' ? null : shape,
            }
          : folder,
      );
    },
    async folderSetFavourite(id: number, favourite: boolean) {
      folders = folders.map((folder) =>
        folder.id === id ? { ...folder, favourite } : folder,
      );
    },
    async folderMove(id: number, parentId: number | null, position: number | null) {
      const target = folders.find((folder) => folder.id === id);
      if (!target) refuse(`no folder ${id}`);
      /* Into itself, or into anything under it, is refused. The sentence is
         the mock's; the engine's own words are what the user sees. */
      if (parentId === id) refuse(`"${target.name}" cannot go inside itself`);
      let walker = parentId;
      let reached: MockFolder | null = null;
      while (walker !== null) {
        if (walker === id) {
          refuse(`"${target.name}" cannot go inside "${reached?.name ?? ''}", which is inside it`);
        }
        const parent = folders.find((folder) => folder.id === walker);
        if (!parent) break;
        reached = parent;
        walker = parent.parent_id;
      }
      const twin = folders.find(
        (folder) =>
          folder.id !== id &&
          folder.parent_id === parentId &&
          folder.name.trim().toLowerCase() === target.name.trim().toLowerCase(),
      );
      if (twin) refuse(`another folder there is already called "${twin.name}"`);
      const siblings = folders
        .filter((folder) => folder.parent_id === parentId && folder.id !== id)
        .sort((a, b) => a.position - b.position);
      const at = position === null ? siblings.length : Math.max(0, Math.min(position, siblings.length));
      siblings.splice(at, 0, { ...target, parent_id: parentId });
      folders = folders.map((folder) => {
        if (folder.id === id) return { ...folder, parent_id: parentId };
        const index = siblings.findIndex((item) => item.id === folder.id);
        return index >= 0 ? { ...folder, position: index } : folder;
      });
    },
    async folderSetPosition(id: number, position: number) {
      const target = folders.find((folder) => folder.id === id);
      if (!target) refuse(`no folder ${id}`);
      const siblings = folders
        .filter((folder) => folder.parent_id === target.parent_id && folder.id !== id)
        .sort((a, b) => a.position - b.position);
      const at = Math.max(0, Math.min(position, siblings.length));
      siblings.splice(at, 0, target);
      folders = folders.map((folder) => {
        const index = siblings.findIndex((item) => item.id === folder.id);
        return index >= 0 ? { ...folder, position: index } : folder;
      });
    },
    async fileSetFolderId(path: string, folderId: number | null) {
      const before = recent.find((row) => row.path === path);
      if (!before) refuse(`no file ${path}`);
      recent = recent.map((row) => (row.path === path ? { ...row, folder_id: folderId } : row));
      return true;
    },
    async fileSetRemoved(path: string, removed: boolean) {
      const flags = globalThis as unknown as { __fileRemovedFail?: string };
      if (flags.__fileRemovedFail && path.includes(flags.__fileRemovedFail)) {
        refuse(`the library refused to hide that row: ${path}`);
      }
      const before = recent.find((row) => row.path === path);
      if (!before) refuse(`no file ${path}`);
      recent = recent.map((row) => (row.path === path ? { ...row, removed } : row));
    },
    async libraryRemoved(limit: number) {
      /* Rows carry the folder name as well as its id, so the list can say where
         a file goes back to; a file whose folder was deleted comes back
         unfiled, and its folder_id is already null by then. */
      const name = (id: number | null | undefined) =>
        folders.find((folder) => folder.id === id)?.name ?? null;
      return recent
        .filter((row) => row.removed)
        .slice(0, limit)
        .map((row) => ({ ...row, folder: name(row.folder_id) }));
    },
    async folderDeleteId(id: number) {
      const target = folders.find((folder) => folder.id === id);
      if (!target) return false;
      /* His handouts stay in the library, unfiled; the folders inside move up
         to where this one was. */
      recent = recent.map((row) => (row.folder_id === id ? { ...row, folder_id: null } : row));
      const siblings = folders
        .filter((folder) => folder.parent_id === target.parent_id && folder.id !== id)
        .sort((a, b) => a.position - b.position);
      siblings.splice(
        Math.max(0, Math.min(target.position, siblings.length)),
        0,
        ...folders.filter((folder) => folder.parent_id === id),
      );
      folders = folders
        .filter((folder) => folder.id !== id)
        .map((folder) => {
          const index = siblings.findIndex((item) => item.id === folder.id);
          if (index >= 0) return { ...folder, parent_id: target.parent_id, position: index };
          if (folder.parent_id === id) return { ...folder, parent_id: target.parent_id };
          return folder;
        });
      return true;
    },

    async recentFiles(limit: number) {
      return recent.slice(0, limit);
    },
    async removeRecent(path: string) {
      /* The row leaves the library. The handout itself is not touched: it is
         where it always was, on disk and in the Drive folder. */
      const flags = globalThis as unknown as { __fileDeleteFail?: string };
      if (flags.__fileDeleteFail && path.includes(flags.__fileDeleteFail)) {
        throw `the library refused to forget that row: ${path}`;
      }
      const before = recent.length;
      recent = recent.filter((entry) => entry.path !== path);
      return recent.length < before;
    },
    async clearRecent() {
      recent = [];
    },

    async rectsForPage(page: number) {
      return rects.filter((rect) => rect.page_index === page);
    },
    async addRect(page: number, bbox: BBox, color: Rgb, now: number) {
      const rect: RectMark = {
        id: nextRectId++,
        page_index: page,
        bbox,
        color,
        created_at: now,
        updated_at: now,
      };
      rects = [...rects, rect];
      return rect;
    },
    async deleteRect(id: number) {
      const before = rects.length;
      rects = rects.filter((rect) => rect.id !== id);
      return rects.length < before;
    },
    async imagesForPage(page: number) {
      return images.filter((image) => image.page_index === page);
    },
    async addImage(page: number, bbox: BBox, _path: string, now: number) {
      const image: ImageMark = {
        id: nextImageId++,
        page_index: page,
        bbox,
        data: [],
        created_at: now,
        updated_at: now,
      };
      images = [...images, image];
      imageBytes.set(image.id, await placeholderPng());
      return image;
    },
    async moveImage(id: number, pageIndex: number, bbox: BBox, now: number): Promise<ImageMark> {
      const log = ((globalThis as unknown as { __markMoves?: unknown[] }).__markMoves ??= []);
      log.push({ command: 'move_image', id, pageIndex, bbox });
      const refuse = (globalThis as unknown as { __moveRefuse?: string }).__moveRefuse;
      if (refuse) throw refuse;
      const found = images.find((image) => image.id === id);
      const next: ImageMark = {
        ...(found ?? { id, page_index: pageIndex, bbox, data: [], created_at: now, updated_at: now }),
        page_index: pageIndex,
        bbox,
        updated_at: now,
      };
      images = images.map((image) => (image.id === id ? next : image));
      return next;
    },
    async moveBox(id: number, pageIndex: number, bbox: BBox, now: number): Promise<TextBox> {
      const log = ((globalThis as unknown as { __markMoves?: unknown[] }).__markMoves ??= []);
      log.push({ command: 'move_box', id, pageIndex, bbox });
      const refuse = (globalThis as unknown as { __moveRefuse?: string }).__moveRefuse;
      if (refuse) throw refuse;
      const found = boxes.find((box) => box.id === id);
      const next: TextBox = {
        ...(found ?? { id, page_index: pageIndex, bbox, text: '', color: [0, 0, 0] as Rgb, font_size: 11, created_at: now, updated_at: now }),
        page_index: pageIndex,
        bbox,
        updated_at: now,
      };
      boxes = boxes.map((box) => (box.id === id ? next : box));
      return next;
    },
    async deleteImage(id: number) {
      const before = images.length;
      images = images.filter((image) => image.id !== id);
      imageBytes.delete(id);
      return images.length < before;
    },
    async imageData(id: number) {
      return imageBytes.get(id) ?? [];
    },

    /* ------------------------------------------- the folder in the cloud */
    async hashAccept(): Promise<HashAcceptResult> {
      /* The mock never raises the warning, so there is nothing to re-key. */
      return { moved: 0, from: [], already_here: 0, file_hash: '' };
    },
    async driveState(): Promise<CloudState> {
      return cloudState();
    },
    async driveConnect(link: string): Promise<CloudState> {
      const id = mockFolderIdFromLink(link);
      if (!id) throw 'That is not a Drive folder link. Open the folder in Drive and copy the address.';
      if (mockCloud.folderId !== id) {
        mockCloud.folderId = id;
        mockCloud.auto = false;
        mockCloud.files = seedCloudFiles();
      }
      return cloudState();
    },
    async driveDisconnect(): Promise<CloudState> {
      mockCloud.folderId = null;
      mockCloud.auto = false;
      mockCloud.files = [];
      return cloudState();
    },
    async driveAutoSet(on: boolean): Promise<CloudState> {
      mockCloud.auto = on;
      return cloudState();
    },
    async driveList(): Promise<CloudRefresh> {
      if (!mockCloud.folderId) {
        return { status: 'unset', listed: 0, truncated: false, message: null, state: cloudState() };
      }
      return {
        status: 'ok',
        listed: mockCloud.files.length,
        truncated: false,
        message: null,
        state: cloudState(),
      };
    },
    async driveDownload(fileId: string): Promise<CloudFile> {
      const file = mockCloud.files.find((entry) => entry.id === fileId);
      if (!file) throw 'that file is not in the linked folder';
      if (!file.is_pdf) throw 'That file is not a PDF, so the app will not download it.';
      file.downloaded = true;
      file.local_path = `/mock/drive/${fileId}.pdf`;
      file.fetched_at = Math.floor(Date.now() / 1000);
      file.needs_update = false;
      return file;
    },
    async driveDownloadAll(): Promise<CloudBulk> {
      const pending = mockCloud.files.filter((file) => file.is_pdf && !file.downloaded);
      for (const file of pending) await this.driveDownload(file.id);
      const bytes = pending.reduce((total, file) => total + (file.size ?? 0), 0);
      return {
        downloaded: pending.length,
        not_pdf: mockCloud.files.filter((file) => !file.is_pdf).length,
        already: mockCloud.files.filter((file) => file.is_pdf && file.downloaded).length,
        over_count: 0,
        over_size: 0,
        failed: 0,
        bytes,
        message: null,
        state: cloudState(),
      };
    },
    async driveKeySet(key: string): Promise<CloudState> {
      mockCloud.keySet = key.trim().length > 0;
      return cloudState();
    },
    async driveKeyClear(): Promise<CloudState> {
      mockCloud.keySet = false;
      return cloudState();
    },
    async driveForget(fileId: string): Promise<CloudState> {
      const file = mockCloud.files.find((entry) => entry.id === fileId);
      if (file) {
        file.downloaded = false;
        file.local_path = null;
        file.needs_update = false;
        file.fetched_at = null;
      }
      return cloudState();
    },
  };
}

/** The mock's own Drive folder, so the cloud side can be driven in a preview. */
const mockCloud: {
  folderId: string | null;
  auto: boolean;
  keySet: boolean;
  files: CloudFile[];
} = {
  folderId: '1MockDriveFolder000000000000000000',
  auto: false,
  keySet: true,
  files: [],
};

function seedCloudFiles(): CloudFile[] {
  const row = (
    id: string,
    name: string,
    size: number,
    downloaded: boolean,
  ): CloudFile => ({
    id,
    name,
    mime_type: name.toLowerCase().endsWith('.pdf')
      ? 'application/pdf'
      : 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
    size,
    modified: '2026-12-20T10:00:00Z',
    is_pdf: name.toLowerCase().endsWith('.pdf'),
    downloaded,
    local_path: downloaded ? `/mock/drive/${id}.pdf` : null,
    fetched_at: downloaded ? 1_798_000_000 : null,
    needs_update: false,
  });
  return [
    row('mock-lce', 'Local Cardiac Examination v1.pdf', 2_412_544, false),
    row('mock-ischaemia', 'Limb Ischaemia v36.pdf', 3_190_784, true),
    row('mock-surgical', 'Surgical aspects of congenital heart disease v24.pdf', 1_884_160, false),
    row('mock-slides', 'Lecture slides week 2.pptx', 8_192_000, false),
  ];
}

mockCloud.files = seedCloudFiles();

function cloudState(): CloudState {
  return {
    folder_id: mockCloud.folderId,
    auto_download: mockCloud.auto,
    files: mockCloud.files,
    kept_bytes: mockCloud.files.reduce(
      (total, file) => total + (file.downloaded ? file.size ?? 0 : 0),
      0,
    ),
    key_set: mockCloud.keySet,
  };
}

function mockFolderIdFromLink(link: string): string | null {
  const text = link.trim();
  const after = text.split('/folders/')[1];
  const id = (after ?? text).split(/[?#/&]/)[0].trim();
  return id.length >= 10 && /^[A-Za-z0-9_-]+$/.test(id) ? id : null;
}
