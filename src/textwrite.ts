/**
 * The queue that writes an edit to the page.
 *
 * Every write is a file write and a render, and a held Backspace asks for one per
 * character. Three things went wrong without this queue: the writes ran on top of
 * each other, so the page and the buffer could disagree; the ones that arrived
 * while a write was running were thrown away, so the last characters he deleted
 * were never written at all; and once nothing was thrown away, a key held down
 * wrote once per repeat, which is a file write and a render thirty times a second.
 *
 * So the queue does two things, and they are separate:
 *
 * One write is on the wire at a time. A change that arrives while it runs is kept
 * as the newest state and written next, and the newest state replaces an older one
 * still waiting. Nothing is coalesced away that the page has not been told about,
 * because the value kept is always the whole buffer, not a diff.
 *
 * And a burst is spaced out. The first change of a burst is written at once, so one
 * delete feels like one delete. After a write, the next one waits at least
 * `intervalMs`, and the newest state wins over everything typed in between. A burst
 * that stops is written as soon as it has been quiet for `quietMs`, so the page
 * catches up the moment he lifts the key. Enter flushes at once: a commit is not a
 * keystroke to be spaced out.
 *
 * A job carries the box it belongs to. If that box is gone by the time the job comes
 * up - he stepped to another line, or cancelled - the write is dropped rather than
 * aimed at whatever box is open now. Nothing here touches React, so the ordering can
 * be run as a plain function.
 */

export type WriteRequest = {
  /** Which box this write belongs to, so a write never lands in another one. */
  serial: number;
  /** The whole buffer as it stands; never a diff. */
  value: string;
  /** True for a delete, which leaves the editor open; false for Enter. */
  keepOpen: boolean;
  /**
   * True when the change is the keyboard taking characters out. A buffer shorter
   * than the page is not the same thing: a word replaced by a letter is shorter too.
   * The difference is what decides whether two spaces in a row are the gap a removed
   * word left behind or two gaps he typed.
   */
  deleting?: boolean;
};

export type WriteRunner = (request: WriteRequest) => Promise<void>;

export type WriteQueueOptions = {
  /** The least time between two writes while he keeps typing, in milliseconds. */
  intervalMs?: number;
  /** How long the newest change waits for him to stop, in milliseconds. */
  quietMs?: number;
};

export type WriteQueue = {
  /** True while a write is on the wire. */
  readonly running: boolean;
  /** The newest change waiting for the wire, or null. */
  readonly pending: WriteRequest | null;
  /** Hand a change over: written now, or written as the newest one when the wire frees. */
  push: (request: WriteRequest, run: WriteRunner) => 'started' | 'queued';
  /** Write what is waiting now, without waiting for the gap or the quiet. */
  flush: () => Promise<void>;
  /** Resolves when nothing is running and nothing is waiting. */
  idle: () => Promise<void>;
  /** Forget what is waiting. A write already on the wire still lands. */
  clear: () => void;
};

export function createWriteQueue(options: WriteQueueOptions = {}): WriteQueue {
  const interval = Math.max(0, options.intervalMs ?? 300);
  const quiet = Math.max(0, options.quietMs ?? 150);

  let running = false;
  let pending: { request: WriteRequest; run: WriteRunner } | null = null;
  let timer: ReturnType<typeof setTimeout> | null = null;
  /** When the next write is allowed to start. */
  let opensAt = 0;
  /** When he last changed the buffer. */
  let lastChangeAt = 0;
  /** True when a flush is waiting for the wire to free. */
  let urgent = false;
  const waiters: (() => void)[] = [];

  const settle = () => {
    if (running || pending || timer) return;
    for (const wake of waiters.splice(0)) wake();
  };

  const fire = async () => {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    if (running || !pending) {
      settle();
      return;
    }
    const job = pending;
    pending = null;
    urgent = false;
    running = true;
    try {
      await job.run(job.request);
    } catch {
      /* The write says its own failure on the editor. The queue's job is to
         keep the next one from being lost behind it, not to report it. */
    }
    running = false;
    opensAt = Date.now() + interval;
    if (pending) arm();
    else settle();
  };

  const arm = () => {
    if (running || !pending) return;
    if (urgent) {
      void fire();
      return;
    }
    const now = Date.now();
    /* While he is still typing, the gap is the wait: that is what keeps a held key
       from writing once per repeat. Once he has stopped, the wait is over, and the
       newest state goes without sitting out the rest of the gap. */
    const gap = Math.max(0, opensAt - now);
    const quietLeft = Math.max(0, quiet - (now - lastChangeAt));
    const wait = quietLeft === 0 ? 0 : Math.max(gap, quietLeft);
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      void fire();
    }, wait);
  };

  return {
    get running() {
      return running;
    },
    get pending() {
      return pending ? pending.request : null;
    },
    push(request, run) {
      const wasIdle = !running && !pending;
      pending = { request, run };
      lastChangeAt = Date.now();
      if (running) return 'queued';
      /* The first change of a burst goes at once: one delete is not a burst. */
      if (wasIdle && Date.now() >= opensAt) {
        void fire();
        return 'started';
      }
      arm();
      return 'queued';
    },
    async flush() {
      urgent = true;
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
      if (running) {
        await this.idle();
        return;
      }
      await fire();
    },
    idle() {
      if (!running && !pending && !timer) return Promise.resolve();
      return new Promise<void>((done) => waiters.push(done));
    },
    clear() {
      pending = null;
      lastChangeAt = 0;
      if (timer) {
        clearTimeout(timer);
        timer = null;
      }
      settle();
    },
  };
}
