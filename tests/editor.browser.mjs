// Run against `npm run dev`: CHROME_BIN=... node --test tests/editor.browser.mjs.
// Requires puppeteer-core, available via `npm install --no-save --package-lock=false puppeteer-core`.
//
// The page here is a small engine of its own: a text layer of characters laid out on
// three lines, and two commands that rewrite or remove a range of them exactly as the
// engine does. No write is held open and no write is delayed, so the editor meets the
// timing a real engine has: a write that finishes between two keystrokes.
//
// The header line exists because a deck's header and its heading share a column, and a
// delete that resolves its range by column cleared the wrong line.
import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const input = '.inline-edit__input';
const HEADER = 'header';
const HEADING = 'Backspace';
const BODY = 'other words here';

/* Three lines, characters with a gap between words, no space characters: the page's
   text layer is words and gaps, exactly like a real one. */
const LAYOUT = [
  { text: HEADER, y: 700 },
  { text: HEADING, y: 650 },
  { text: BODY, y: 600 },
];

function pageCharsOf(layout) {
  const chars = [];
  let index = 0;
  layout.forEach((line, at) => {
    if (at > 0) {
      chars.push({ index, text: '\r\n', bbox: [0, 0, 0, 0] });
      index += 1;
    }
    let x = 60;
    for (const word of line.text.split(' ')) {
      for (const text of word) {
        chars.push({
          index,
          text,
          bbox: [x, line.y, x + 6, line.y + 12],
          font: 'Helvetica',
          font_size: 12,
          color: '#000000',
        });
        index += 1;
        x += 7;
      }
      x += 4;
    }
  });
  return chars;
}

const lineText = (chars, y) =>
  chars
    .filter((char) => char.text !== '\r\n' && Math.abs((char.bbox[1] + char.bbox[3]) / 2 - (y + 6)) < 3)
    .map((char) => char.text)
    .join('');

const clickWord = async (page, word) => {
  const point = await page.evaluate(async (wanted) => {
    const { api } = await import('/src/bridge.ts');
    const report = await api.pageWords(0);
    const word = report.words.find((entry) => entry.text === wanted);
    if (!word) throw new Error(`no word ${wanted} on the page`);
    const image = document.querySelector('.page__img');
    const box = image.getBoundingClientRect();
    const scale = box.width / report.width;
    return {
      x: box.left + ((word.bbox.x0 + word.bbox.x1) / 2) * scale,
      y: box.top + (report.height - (word.bbox.y0 + word.bbox.y1) / 2) * scale,
    };
  }, word);
  await page.mouse.click(point.x, point.y);
  await page.mouse.click(point.x, point.y);
  await page.waitForFunction((selector) => document.activeElement?.matches(selector), {}, input);
  await page.$eval(input, (field) => field.setSelectionRange(field.value.length, field.value.length));
};

async function withEditor(run) {
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'], headless: true });
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: 1500, height: 1100 });
    await page.evaluateOnNewDocument((chars) => {
      globalThis.__fixtureChars = chars;
    }, pageCharsOf(LAYOUT));
    await page.goto(process.env.EDITOR_URL ?? 'http://localhost:1420/', { waitUntil: 'networkidle2' });
    await page.waitForSelector('.page__img');
    await page.waitForFunction(() => {
      const image = document.querySelector('.page__img');
      return !!image && (image.getAttribute('src') ?? '').startsWith('data:');
    });
    await page.evaluate(async () => {
      const { api } = await import('/src/bridge.ts');
      const probe = { edits: [], deletes: [], tiles: 0, inFlight: 0, maxInFlight: 0 };
      globalThis.__editorProbe = probe;
      /* The engine: a range of characters is replaced by the text sent for it, or
         taken out. Every character after it moves down by the difference. */
      api.editPageTextBatch = async (index, ranges) => {
        if (index !== 0) throw new Error('wrong page');
        probe.inFlight += 1;
        probe.maxInFlight = Math.max(probe.maxInFlight, probe.inFlight);
        try {
          const chars = globalThis.__fixtureChars;
          const reports = [];
          for (const range of ranges) {
            if (range.start > range.end || range.end > chars.length) {
              throw new Error(`range ${range.start}:${range.end} is not on the page`);
            }
            const covered = chars.slice(range.start, range.end).filter((char) => char.text !== '\r\n');
            if (covered.length === 0) throw new Error('no characters in that range');
            probe.edits.push({ start: range.start, end: range.end, text: range.new_text });
            const added = [...range.new_text].map((text, at) => ({
              ...covered[0],
              text,
              bbox: [60 + at * 7, covered[0].bbox[1], 66 + at * 7, covered[0].bbox[3]],
            }));
            chars.splice(range.start, range.end - range.start, ...added);
            chars.forEach((char, at) => {
              char.index = at;
            });
            reports.push({ old_text: covered.map((char) => char.text).join(''), used_fallback: false, covered: false });
          }
          return reports;
        } finally {
          probe.inFlight -= 1;
        }
      };
      api.deletePageText = async (index, ranges, closeGap) => {
        if (index !== 0) throw new Error('wrong page');
        probe.inFlight += 1;
        probe.maxInFlight = Math.max(probe.maxInFlight, probe.inFlight);
        try {
          const chars = globalThis.__fixtureChars;
          const reports = [];
          /* Latest range first, so the earlier ranges keep their indices. */
          const ordered = [...ranges].sort((a, b) => b.start - a.start);
          for (const range of ordered) {
            const covered = chars.slice(range.start, range.end).filter((char) => char.text !== '\r\n');
            if (covered.length === 0) throw new Error('nothing to delete there');
            probe.deletes.push({ start: range.start, end: range.end, closeGap });
            chars.splice(range.start, range.end - range.start);
            chars.forEach((char, at) => {
              char.index = at;
            });
            reports.unshift({ old_text: covered.map((char) => char.text).join(''), shift: 0, lines_shifted: 0, covered: false });
          }
          return reports;
        } finally {
          probe.inFlight -= 1;
        }
      };
      const tile = api.pageTileUrl.bind(api);
      api.pageTileUrl = (...args) => {
        probe.tiles += 1;
        return tile(...args);
      };
    });
    await run(page);
  } finally {
    await browser.close();
  }
}

const pageText = (page) => page.evaluate(() => {
  const chars = globalThis.__fixtureChars;
  const lines = [];
  let current = '';
  for (const char of chars) {
    if (char.text === '\r\n') {
      lines.push(current);
      current = '';
      continue;
    }
    current += char.text;
  }
  lines.push(current);
  return lines;
});

const snapshot = (page) => page.evaluate(() => {
  const { edits, deletes, tiles, maxInFlight } = globalThis.__editorProbe;
  return { edits, deletes, tiles, maxInFlight };
});

/* Wait until the queue has nothing left: no new call for a quiet moment, and the
   editor is not waiting on a write. */
const settle = async (page) => {
  await page.waitForFunction(() => {
    const field = document.querySelector('.inline-edit__input');
    return !field || field.dataset.busy === 'false';
  }, { timeout: 8000 });
  /* The queue spaces a burst out, so a quiet moment has to be longer than that gap:
     a write can still be waiting 300 ms after the last keystroke. */
  let last = -1;
  for (let attempt = 0; attempt < 40; attempt += 1) {
    const count = await page.evaluate(() => globalThis.__editorProbe.edits.length + globalThis.__editorProbe.deletes.length);
    if (count === last) return;
    last = count;
    await new Promise((done) => setTimeout(done, 450));
  }
};

const holdBackspace = async (page, { holdMs, everyMs }) => {
  const started = Date.now();
  let keys = 0;
  await page.keyboard.down('Backspace');
  keys += 1;
  while (Date.now() - started < holdMs) {
    await new Promise((done) => setTimeout(done, everyMs));
    await page.keyboard.down('Backspace');
    keys += 1;
  }
  await page.keyboard.up('Backspace');
  return keys;
};

/* Holding a key is not a wall-clock measurement. The key repeats for as long as the
   condition it is meant to reach has not been reached, so a loaded machine presses more
   times instead of proving less - which is how this test used to fail with "the key was
   not held long enough to prove anything" while the product was fine. */
const holdBackspaceUntil = async (page, done, limit = 40) => {
  let keys = 0;
  await page.keyboard.down('Backspace');
  keys += 1;
  while (keys < limit) {
    if (await page.evaluate(done)) break;
    await new Promise((resolve) => setTimeout(resolve, 60));
    await page.keyboard.down('Backspace');
    keys += 1;
  }
  await page.keyboard.up('Backspace');
  return keys;
};

test('two fast Backspaces both reach the page, and no band is drawn while editing', () =>
  withEditor(async (page) => {
    const before = await pageText(page);
    await clickWord(page, HEADING);
    assert.equal(await page.$eval(input, (field) => field.value), HEADING);
    assert.equal(await page.$$eval('.text-sel', (bands) => bands.length), 0, 'a band is drawn behind the editor');
    await page.keyboard.press('Backspace');
    await page.keyboard.press('Backspace');
    assert.equal(await page.$eval(input, (field) => field.value), 'Backspa');
    await settle(page);
    const after = await pageText(page);
    assert.equal(after[1], 'Backspa', 'the page did not take both deletions');
    assert.deepEqual([after[0], after[2]], [before[0], before[2]], 'a line the editor was not on changed');
    const { edits, deletes, maxInFlight } = await snapshot(page);
    assert.equal(deletes.length, 0);
    assert.ok(edits.length >= 1 && edits.length <= 2, `two keystrokes wrote ${edits.length} times`);
    assert.equal(maxInFlight, 1, 'two writes were on the wire at once');
    assert.equal(await page.$eval(input, (field) => field.value), 'Backspa');
  }));

test('Backspace then Enter before the write settles closes without losing the character', () =>
  withEditor(async (page) => {
    await clickWord(page, HEADING);
    await page.keyboard.press('Backspace');
    await page.keyboard.press('Enter');
    await page.waitForSelector(input, { hidden: true });
    await settle(page);
    const after = await pageText(page);
    assert.equal(after[1], 'Backspac', 'Enter lost the delete');
    assert.equal(after[0], HEADER);
    const { edits, deletes } = await snapshot(page);
    assert.equal(edits.length, 1, 'Enter wrote more than once');
    assert.equal(deletes.length, 0);
    assert.equal(await page.$$eval('.text-sel', (bands) => bands.length), 0, 'the band came back after the commit');
  }));

// The key is held until the line is empty, so the test proves the same thing on a quiet
// machine and a loaded one; it used to count presses in a fixed 1.3s and fail on a slow
// run without the product being wrong.
test('holding Backspace to empty writes a few times, empties that word, and leaves the rest of the page alone', () =>
  withEditor(async (page) => {
    const before = await pageText(page);
    await clickWord(page, HEADING);
    const keys = await holdBackspaceUntil(page, () => {
      const field = document.querySelector('.inline-edit__input');
      return !field || field.value === '';
    });
    await page.waitForSelector(input, { hidden: true });
    await settle(page);
    const after = await pageText(page);
    assert.equal(after[1], '', 'the word is still on the page');
    assert.deepEqual([after[0], after[2]], [before[0], before[2]], 'a line the editor was not on changed');
    const { edits, deletes, maxInFlight } = await snapshot(page);
    const writes = edits.length + deletes.length;
    assert.equal(deletes.length, 1, 'the last character was not taken off the page');
    assert.ok(writes >= 2, `the hold wrote once, so it proved nothing: ${keys} presses, ${writes} writes`);
    assert.ok(writes <= 6, `${keys} presses wrote ${writes} times`);
    assert.equal(maxInFlight, 1, 'two writes were on the wire at once');
  }));

test('holding Backspace on a line of words stops with the page matching the buffer', () =>
  withEditor(async (page) => {
    const before = await pageText(page);
    /* The click lands on the first word; the box covers the rest of the line. */
    await clickWord(page, BODY.split(' ')[0]);
    assert.equal(await page.$eval(input, (field) => field.value), BODY);
    await holdBackspace(page, { holdMs: 700, everyMs: 120 });
    const value = await page.$eval(input, (field) => field.value);
    await settle(page);
    const after = await pageText(page);
    assert.ok(value.length < BODY.length, 'the hold typed nothing');
    assert.equal(
      after[2].replace(/\s/g, ''),
      value.replace(/\s/g, ''),
      `the page says "${after[2]}" and the box says "${value}"`,
    );
    assert.deepEqual([after[0], after[1]], [before[0], before[1]], 'a line the editor was not on changed');
    const { maxInFlight } = await snapshot(page);
    assert.equal(maxInFlight, 1, 'two writes were on the wire at once');
  }));

/* The box of one word, in client coordinates, from the page's own word map. */
const wordBox = (page, text) => page.evaluate(async (wanted) => {
  const { api } = await import('/src/bridge.ts');
  const report = await api.pageWords(0);
  const word = report.words.find((entry) => entry.text === wanted);
  if (!word) throw new Error(`no word ${wanted} on the page`);
  const image = document.querySelector('.page__img');
  const box = image.getBoundingClientRect();
  const scale = box.width / report.width;
  return {
    right: box.left + word.bbox.x1 * scale,
    midY: box.top + (report.height - (word.bbox.y0 + word.bbox.y1) / 2) * scale,
  };
}, text);

test('a click on the text just written lands on it, not on the word it replaced', () =>
  withEditor(async (page) => {
    const before = await wordBox(page, HEADING);
    await clickWord(page, HEADING);
    await page.$eval(input, (field) => field.setSelectionRange(field.value.length, field.value.length));
    await page.keyboard.type('XY');
    await page.keyboard.press('Enter');
    await page.waitForSelector(input, { hidden: true, timeout: 8000 });
    await settle(page);

    /* The page's own word map now says the word is two characters longer. */
    const after = await wordBox(page, `${HEADING}XY`);
    assert.ok(
      after.right > before.right + 4,
      `the written word is not wider than the one it replaced (${before.right} -> ${after.right})`,
    );

    /* A point inside the new text, past where the old word ended. */
    const at = { x: (before.right + after.right) / 2, y: before.midY };
    await page.mouse.click(at.x, at.y);
    await page.mouse.click(at.x, at.y);
    await page.waitForFunction((selector) => document.activeElement?.matches(selector), { timeout: 5000 }, input);
    const value = await page.$eval(input, (field) => field.value);
    assert.ok(value.includes(`${HEADING}XY`), `the click opened "${value}", not the text that is there now`);
    await page.keyboard.press('Escape');
  }));
