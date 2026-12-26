// Run against `npm run dev`: CHROME_BIN=... node --test tests/word_gap.browser.mjs.
// Requires puppeteer-core, available via `npm install --no-save --package-lock=false puppeteer-core`.
//
// Case 7: typing after a word is deleted from the middle of a line goes where the word
// was. The page here is a text layer with real space characters, like a real extraction:
// words and the spaces between them are characters, and the editor folds the spaces into
// the words it shows.
//
// The engine stands in for the real one, and it keeps the one behaviour that decides
// this case: a delete takes the space after the deleted word with it (`absorb` in
// core/src/pdf/edit.rs). The editor has to know that, or its own count of the page's
// characters drifts by one per deleted word and every later write in the box lands one
// character early.
import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const input = '.inline-edit__input';
const LINE = 'Improving Access fast';
const BELOW = 'second line here';

const LAYOUT = [
  { text: LINE, y: 700 },
  { text: BELOW, y: 650 },
];

/* Every character of the line, spaces included, the way a PDF's text layer carries
   them: a space has a box as wide as a gap and the glyphs after it are where they are. */
function pageCharsOf(layout) {
  const chars = [];
  let index = 0;
  layout.forEach((line, at) => {
    if (at > 0) {
      chars.push({ index, text: '\r\n', bbox: [0, 0, 0, 0] });
      index += 1;
    }
    let x = 60;
    for (const text of line.text) {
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
  });
  return chars;
}

const clickWord = async (page, word) => {
  const point = await page.evaluate(async (wanted) => {
    const { api } = await import('/src/bridge.ts');
    const report = await api.pageWords(0);
    const found = report.words.find((entry) => entry.text === wanted);
    if (!found) throw new Error(`no word ${wanted} on the page`);
    const image = document.querySelector('.page__img');
    const box = image.getBoundingClientRect();
    const scale = box.width / report.width;
    return {
      x: box.left + ((found.bbox.x0 + found.bbox.x1) / 2) * scale,
      y: box.top + (report.height - (found.bbox.y0 + found.bbox.y1) / 2) * scale,
    };
  }, word);
  await page.mouse.click(point.x, point.y);
  await page.mouse.click(point.x, point.y);
  await page.waitForFunction((selector) => document.activeElement?.matches(selector), {}, input);
};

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

const settle = async (page) => {
  await page.waitForFunction(() => {
    const field = document.querySelector('.inline-edit__input');
    return !field || field.dataset.busy === 'false';
  }, { timeout: 8000 });
  let last = -1;
  for (let attempt = 0; attempt < 40; attempt += 1) {
    const count = await page.evaluate(() => globalThis.__editorProbe.writes.length);
    if (count === last) return;
    last = count;
    await new Promise((done) => setTimeout(done, 450));
  }
};

async function withEditor(run) {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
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
      const probe = { writes: [], errors: [] };
      globalThis.__editorProbe = probe;
      const reindex = (chars) => chars.forEach((char, at) => { char.index = at; });
      const lineOf = (chars, at) => {
        let y = null;
        for (let i = at; i >= 0; i -= 1) {
          if (chars[i].text !== '\r\n') { y = chars[i].bbox[1]; break; }
        }
        return y;
      };
      /* The engine: a range is replaced by the text sent for it, or taken out. A delete
         takes the space after the word with it, exactly as `pieces_for_run` does, and a
         write wider than the range pushes the rest of its line along. */
      api.editPageTextBatch = async (index, ranges) => {
        if (index !== 0) throw new Error('wrong page');
        const chars = globalThis.__fixtureChars;
        const reports = [];
        for (const range of [...ranges].sort((a, b) => b.start - a.start)) {
          if (range.start > range.end || range.end > chars.length) {
            throw new Error(`range ${range.start}:${range.end} is not on the page`);
          }
          const covered = chars.slice(range.start, range.end).filter((char) => char.text !== '\r\n');
          if (covered.length === 0) throw new Error('no characters in that range');
          probe.writes.push({ kind: 'edit', start: range.start, end: range.end, text: range.new_text });
          const y = covered[0].bbox[1];
          const step = 7;
          const added = [...range.new_text].map((text, at) => ({
            ...covered[0],
            text,
            bbox: [covered[0].bbox[0] + at * step, y, covered[0].bbox[0] + (at + 1) * step, y + 12],
          }));
          const grew = added.length * step - (covered.length * step);
          chars.splice(range.start, range.end - range.start, ...added);
          if (grew !== 0) {
            for (let at = range.start + added.length; at < chars.length; at += 1) {
              if (chars[at].text === '\r\n' || chars[at].bbox[1] !== y) break;
              chars[at].bbox = [chars[at].bbox[0] + grew, chars[at].bbox[1], chars[at].bbox[2] + grew, chars[at].bbox[3]];
            }
          }
          reindex(chars);
          reports.push({ old_text: covered.map((char) => char.text).join(''), used_fallback: false, covered: false });
        }
        return reports;
      };
      api.deletePageText = async (index, ranges) => {
        if (index !== 0) throw new Error('wrong page');
        const chars = globalThis.__fixtureChars;
        const reports = [];
        for (const range of [...ranges].sort((a, b) => b.start - a.start)) {
          const covered = chars.slice(range.start, range.end).filter((char) => char.text !== '\r\n');
          if (covered.length === 0) throw new Error('nothing to delete there');
          probe.writes.push({ kind: 'delete', start: range.start, end: range.end });
          const y = lineOf(chars, range.start);
          let end = range.end;
          /* The space after the deleted word goes with it. */
          if (chars[end] && chars[end].text === ' ' && chars[end].bbox[1] === y) end += 1;
          chars.splice(range.start, end - range.start);
          reindex(chars);
          reports.unshift({ old_text: covered.map((char) => char.text).join(''), shift: 0, lines_shifted: 0, covered: false });
        }
        return reports;
      };
    });
    await run(page);
  } finally {
    await browser.close();
  }
}

test('a word typed in place of the first word of the line keeps its gap', () =>
  withEditor(async (page) => {
    await clickWord(page, 'Improving');
    assert.equal(await page.$eval(input, (field) => field.value), LINE);

    /* Take the first word out: the page loses it, and the box keeps the gap it left,
       so the word typed next is a word of its own and not glued to "Access". */
    await page.$eval(input, (field) => field.setSelectionRange(0, 9));
    await page.keyboard.press('Backspace');
    await settle(page);
    assert.equal((await pageText(page))[0], 'Access fast', 'the page did not lose the word');
    assert.equal(await page.$eval(input, (field) => field.value), ' Access fast');

    await page.keyboard.type('Better', { delay: 80 });
    assert.equal(await page.$eval(input, (field) => field.value), 'Better Access fast');
    await page.keyboard.press('Enter');
    await page.waitForSelector(input, { hidden: true, timeout: 8000 });
    await settle(page);
    const text = await pageText(page);
    assert.equal(text[0], 'Better Access fast', `the page says "${text[0]}"`);
    assert.equal(text[1], BELOW, 'a line the editor was not on changed');
  }));

test('a word typed into the gap a middle word left is saved in its place', () =>
  withEditor(async (page) => {
    await clickWord(page, 'Improving');
    assert.equal(await page.$eval(input, (field) => field.value), LINE);

    await page.$eval(input, (field) => field.setSelectionRange(10, 16));
    await page.keyboard.press('Backspace');
    await settle(page);
    assert.equal((await pageText(page))[0], 'Improving fast', 'the page did not lose the word');
    /* The gap the word left is on both sides of the caret, so a word typed there is a
       word of its own on both sides. */
    assert.equal(await page.$eval(input, (field) => field.value), 'Improving  fast');

    await page.$eval(input, (field) => field.setSelectionRange(10, 10));
    await page.keyboard.type('Reading', { delay: 80 });
    assert.equal(await page.$eval(input, (field) => field.value), 'Improving Reading fast');
    await page.keyboard.press('Enter');
    await page.waitForSelector(input, { hidden: true, timeout: 8000 });
    await settle(page);
    const text = await pageText(page);
    assert.equal(text[0], 'Improving Reading fast', `the page says "${text[0]}"`);
    assert.equal(text[1], BELOW, 'a line the editor was not on changed');
  }));
