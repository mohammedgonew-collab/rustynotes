/**
 * Pending page changes.
 *
 * These are instructions, not edits: nothing about the open document changes
 * until the plan is applied. The plan is UI state, kept in localStorage keyed
 * by the document's file hash, so reopening the same handout shows the same
 * pending plan and the sidecar schema never has to grow for it.
 *
 * The store holds an ordered list of operations plus the files that were
 * merged in. The page layout the rail draws is projected from that list, so
 * there is one source of truth and no way for the strip count and the rail to
 * disagree.
 */
export type PlanSource = {
  id: string;
  path: string;
  name: string;
  /**
   * Page count when it is known. No command reports the page count of a file
   * that is not open, so a freshly merged file has null here and the rail
   * shows it as one file slot until export expands it.
   */
  pages: number | null;
};

export type PlanSlot = {
  kind: 'doc' | 'blank' | 'merged';
  /** Page index in the open document, or in the merged file. */
  page: number;
  /** Degrees clockwise, 0 / 90 / 180 / 270. */
  rotation: number;
  sourceId?: string;
};

export type PageOp =
  | { kind: 'rotate'; at: number; delta: 90 | -90 }
  | { kind: 'move'; from: number; to: number }
  | { kind: 'delete'; at: number }
  | { kind: 'insert'; after: number }
  | { kind: 'merge'; sourceId: string };

export type Plan = { ops: PageOp[]; sources: PlanSource[] };

const PLAN_PREFIX = 'rustynotes.plan.v2.';
const INDEX_KEY = 'rustynotes.plan.index.v2';

type PlanIndex = Record<string, { hash: string; count: number }>;

export const EMPTY_PLAN: Plan = { ops: [], sources: [] };

/**
 * What `export_pdf_with_plan` wants: the final page order, not the deltas.
 * `page_index` for an inserted blank is usize::MAX on the Rust side, which
 * arrives in JavaScript as Number.MAX_SAFE_INTEGER.
 */
export const BLANK_PAGE_INDEX = Number.MAX_SAFE_INTEGER;

export type PlanPageRef = {
  /** 0 is the open document, 1.. are the merged files in `merged` order. */
  source: number;
  page_index: number;
  rotation: number;
};

export type PlanExportPayload = {
  pages: PlanPageRef[];
  merged: string[];
  blank_size: null;
};

/** A merged file whose page count is unknown: its pages cannot be listed. */
export class PlanPagesUnknown extends Error {
  readonly paths: string[];

  constructor(paths: string[]) {
    super(`page count unknown for ${paths.join(', ')}`);
    this.name = 'PlanPagesUnknown';
    this.paths = paths;
  }
}

export function planExportPayload(
  pageCount: number,
  plan: Plan,
): PlanExportPayload {
  const slots = projectPlan(pageCount, plan);
  const used = new Set(slots.map((slot) => slot.sourceId).filter(Boolean));
  const unknown = plan.sources
    .filter((source) => used.has(source.id) && source.pages == null)
    .map((source) => source.name);
  if (unknown.length > 0) throw new PlanPagesUnknown(unknown);

  const merged = plan.sources.map((source) => source.path);
  const numberOf = new Map(plan.sources.map((source, index) => [source.id, index + 1]));
  const pages: PlanPageRef[] = slots.map((slot) => ({
    source:
      slot.kind === 'merged' ? numberOf.get(slot.sourceId ?? '') ?? 0 : 0,
    page_index: slot.kind === 'blank' ? BLANK_PAGE_INDEX : slot.page,
    rotation: slot.rotation,
  }));

  return { pages, merged, blank_size: null };
}

export function planCount(plan: Plan): number {
  return plan.ops.length;
}

/** The pages as they will be exported: the open document plus the plan. */
export function projectPlan(pageCount: number, plan: Plan): PlanSlot[] {
  const slots: PlanSlot[] = Array.from({ length: pageCount }, (_, index) => ({
    kind: 'doc' as const,
    page: index,
    rotation: 0,
  }));

  for (const op of plan.ops) {
    switch (op.kind) {
      case 'rotate': {
        const slot = slots[op.at];
        if (!slot) break;
        slot.rotation = (slot.rotation + op.delta + 360) % 360;
        break;
      }
      case 'move': {
        if (op.from === op.to) break;
        const [slot] = slots.splice(op.from, 1);
        if (!slot) break;
        slots.splice(op.to, 0, slot);
        break;
      }
      case 'delete': {
        slots.splice(op.at, 1);
        break;
      }
      case 'insert': {
        slots.splice(op.after + 1, 0, {
          kind: 'blank',
          page: 0,
          rotation: 0,
        });
        break;
      }
      case 'merge': {
        const source = plan.sources.find((item) => item.id === op.sourceId);
        if (!source) break;
        const pages = source.pages ?? 1;
        for (let page = 0; page < pages; page += 1) {
          slots.push({
            kind: 'merged',
            page,
            rotation: 0,
            sourceId: source.id,
          });
        }
        break;
      }
      default:
        break;
    }
  }

  return slots;
}

function readIndex(): PlanIndex {
  try {
    const raw = window.localStorage.getItem(INDEX_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    return parsed && typeof parsed === 'object' ? (parsed as PlanIndex) : {};
  } catch {
    return {};
  }
}

function writeIndex(index: PlanIndex): void {
  try {
    window.localStorage.setItem(INDEX_KEY, JSON.stringify(index));
  } catch {
    /* storage unavailable */
  }
}

export function loadPlan(hash: string): Plan {
  if (!hash) return EMPTY_PLAN;
  try {
    const raw = window.localStorage.getItem(PLAN_PREFIX + hash);
    if (!raw) return EMPTY_PLAN;
    const parsed = JSON.parse(raw) as unknown;
    if (!parsed || typeof parsed !== 'object') return EMPTY_PLAN;
    const plan = parsed as Partial<Plan>;
    return {
      ops: Array.isArray(plan.ops) ? plan.ops : [],
      sources: Array.isArray(plan.sources) ? plan.sources : [],
    };
  } catch {
    return EMPTY_PLAN;
  }
}

export function savePlan(hash: string, path: string, plan: Plan): void {
  if (!hash) return;
  try {
    if (plan.ops.length === 0) {
      window.localStorage.removeItem(PLAN_PREFIX + hash);
    } else {
      window.localStorage.setItem(PLAN_PREFIX + hash, JSON.stringify(plan));
    }
  } catch {
    return;
  }
  const index = readIndex();
  if (plan.ops.length === 0) delete index[path];
  else index[path] = { hash, count: plan.ops.length };
  writeIndex(index);
}

/** How many pending changes a recent file is carrying, by its path. */
export function pendingCountFor(path: string): number {
  return readIndex()[path]?.count ?? 0;
}