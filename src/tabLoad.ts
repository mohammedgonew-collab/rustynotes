/**
 * How tabs get their file back, and how much keeping them may cost.
 *
 * The instant mode leaves a file's session warm in Rust: the parsed pages and
 * the text index built from them, which is most of what opening a handout
 * costs. That is real memory per tab, so the mode has a budget and a way back.
 * When keeping another file would go over the budget, the app drops to the
 * light mode itself and says so, instead of growing until the machine swaps or
 * the tab dies.
 *
 * The numbers here are estimates built from what the engine holds. No webview
 * reports a trustworthy heap figure, so this counts what the app itself keeps
 * rather than pretending to measure the process.
 */

export type TabLoadMode = 'instant' | 'light';

/** What one kept session holds: the file, its page structures and its index. */
export function sessionBytes(fileBytes: number, pages: number): number {
  return Math.max(0, fileBytes) + Math.max(0, pages) * 256 * 1024;
}

/** The share of the machine's memory kept tabs may use. */
const SHARE = 0.15;
const MIN_BUDGET = 128 * 1024 * 1024;
const MAX_BUDGET = 768 * 1024 * 1024;
/** When the machine will not say how much memory it has. */
const UNKNOWN_BUDGET = 256 * 1024 * 1024;

/**
 * How much memory the machine reports, in GB, or null when it reports nothing.
 * Chromium-based webviews answer; WebKitGTK does not, which is why every
 * caller has to handle null rather than assume a number.
 */
export function deviceMemoryGb(): number | null {
  const memory = (navigator as Navigator & { deviceMemory?: number }).deviceMemory;
  return typeof memory === 'number' && memory > 0 ? memory : null;
}

/** The budget kept tabs share, in bytes. */
export function tabBudgetBytes(memoryGb: number | null): number {
  if (memoryGb === null) return UNKNOWN_BUDGET;
  const share = memoryGb * 1024 * 1024 * 1024 * SHARE;
  return Math.round(Math.min(MAX_BUDGET, Math.max(MIN_BUDGET, share)));
}

/** Whether one more kept tab fits in what is left of the budget. */
export function fitsBudget(
  keptBytes: number,
  nextBytes: number,
  budget: number,
): boolean {
  return keptBytes + nextBytes <= budget;
}
