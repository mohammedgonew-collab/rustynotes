// The delete-then-type path: a Backspace, and the letter typed back.
//
// Run against `npm run dev` with CHROME_BIN set.
//
// A Backspace sets `deleting` and makes the value shorter at the same time, so the editor
// writes at once - deliberately, so a deletion is visible on the page as it happens. What
// must not happen is that the letter typed back afterwards starts a second, separate edit
// against a page that no longer matches what the field shows.

import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const input = '.inline-edit__input';
const LAYOUT = [
  { text: 'Improving Access', y: 700 },
  { text: 'the second line stays', y: 670 },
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
        chars.push({ index, text, bbox: [x, line.y, x + 6, line.y + 12], font: 'Helvetica', font_size: 12, color: '#000000' });
        index += 1;
        x += 7;
      }
      x += 4;
    }
  });
  return chars;
}

const state = (page) => page.evaluate(() => ({
  edits: globalThis.__probe.edits,
  chars: globalThis.__fixtureChars.filter((c) => c.text !== '\r\n').map((c) => c.text).join(''),
  field: document.querySelector('.inline-edit__input')?.value ?? null,
}));

async function open(browser, charsOf) {
  const page = await browser.newPage();
  await page.setViewport({ width: 1500, height: 1100 });
  await page.evaluateOnNewDocument((chars) => {
    globalThis.__fixtureChars = chars;
  }, charsOf);
  await page.goto('http://localhost:1420/', { waitUntil: 'networkidle2' });
  await page.waitForSelector('.page__img');
  await page.waitForFunction(() =>
    (document.querySelector('.page__img')?.getAttribute('src') ?? '').startsWith('data:'));
  await page.evaluate(async () => {
    const { api } = await import('/src/bridge.ts');
    globalThis.__probe = { edits: [] };
    api.editPageTextBatch = async (index, ranges) => {
      const chars = globalThis.__fixtureChars;
      const reports = [];
      for (const range of ranges) {
        const covered = chars.slice(range.start, range.end).filter((c) => c.text !== '\r\n');
        globalThis.__probe.edits.push({ start: range.start, end: range.end, was: covered.map((c) => c.text).join(''), text: range.new_text });
        const added = [...range.new_text].map((text, at) => ({
          ...covered[0],
          text,
          bbox: [60 + at * 7, covered[0].bbox[1], 66 + at * 7, covered[0].bbox[3]],
        }));
        chars.splice(range.start, range.end - range.start, ...added);
        chars.forEach((c, at) => { c.index = at; });
        reports.push({ old_text: covered.map((c) => c.text).join(''), used_fallback: false, covered: false });
      }
      return reports;
    };
    api.deletePageText = async (index, ranges, closeGap) => {
      const chars = globalThis.__fixtureChars;
      const reports = [];
      for (const range of [...ranges].sort((a, b) => b.start - a.start)) {
        const covered = chars.slice(range.start, range.end).filter((c) => c.text !== '\r\n');
        globalThis.__probe.edits.push({ start: range.start, end: range.end, was: covered.map((c) => c.text).join(''), text: '' });
        chars.splice(range.start, range.end - range.start);
        chars.forEach((c, at) => { c.index = at; });
        reports.unshift({ old_text: covered.map((c) => c.text).join(''), shift: 0, lines_shifted: 0, covered: false });
      }
      return reports;
    };
  });
  return page;
}

async function clickWord(page, word) {
  const point = await page.evaluate(async (wanted) => {
    const { api } = await import('/src/bridge.ts');
    const report = await api.pageWords(0);
    const found = report.words.find((entry) => entry.text === wanted);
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
}

test('one Backspace, then the same letter typed back, leaves the word as it was', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await open(browser, pageCharsOf(LAYOUT));
    await clickWord(page, 'Access');
    /* The caret at the end of the word, and one Backspace takes its last letter. */
    await page.$eval(input, (field) => {
      const start = field.value.indexOf('Access');
      field.setSelectionRange(start + 6, start + 6);
    });
    await page.keyboard.press('Backspace');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const afterBackspace = await state(page);
    console.log('AFTER BACKSPACE', JSON.stringify(afterBackspace));
    await page.keyboard.type('s');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => !document.querySelector('.inline-edit__input'), { timeout: 8000 });
    await new Promise((resolve) => setTimeout(resolve, 700));
    const after = await state(page);
    console.log('AFTER TYPING BACK', JSON.stringify(after));
    assert.equal(
      after.chars,
      'ImprovingAccessthesecondlinestays',
      'the word did not come back as it was',
    );
  } finally {
    await browser.close();
  }
});
