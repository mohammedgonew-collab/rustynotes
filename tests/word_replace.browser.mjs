// Typing over a selected word: what the app asks the engine to write, and what the page
// says afterwards.
//
// Run against `npm run dev` with CHROME_BIN set.
//
// Selecting a word and typing over it must be one write over that word. It used to be
// two: the first letter was written over the whole word on its own, because a shorter
// value was taken for a deletion, and the rest of the typing was composed against the
// word as it was before that write - so the old letters came back onto the page beside
// the new text. That is what he saw as "the old word is still there under the new one".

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

const dump = (page) => page.evaluate(() => ({
  edits: globalThis.__probe.edits,
  chars: globalThis.__fixtureChars.filter((c) => c.text !== '\r\n').map((c) => c.text).join(''),
}));

test('typing over a selected word is one write, and the old word is gone', async () => {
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
          globalThis.__probe.edits.push({
            start: range.start,
            end: range.end,
            was: covered.map((c) => c.text).join(''),
            text: range.new_text,
          });
          const added = [...range.new_text].map((text, at) => ({
            ...covered[0],
            text,
            bbox: [60 + at * 7, covered[0].bbox[1], 66 + at * 7, covered[0].bbox[3]],
          }));
          chars.splice(range.start, range.end - range.start, ...added);
          chars.forEach((c, at) => {
            c.index = at;
          });
          reports.push({ old_text: covered.map((c) => c.text).join(''), used_fallback: false, covered: false });
        }
        return reports;
      };
    });

    const point = await page.evaluate(async () => {
      const { api } = await import('/src/bridge.ts');
      const report = await api.pageWords(0);
      const found = report.words.find((entry) => entry.text === 'Improving');
      const image = document.querySelector('.page__img');
      const box = image.getBoundingClientRect();
      const scale = box.width / report.width;
      return {
        x: box.left + ((found.bbox.x0 + found.bbox.x1) / 2) * scale,
        y: box.top + (report.height - (found.bbox.y0 + found.bbox.y1) / 2) * scale,
      };
    });
    await page.mouse.click(point.x, point.y);
    await page.mouse.click(point.x, point.y);
    await page.waitForFunction((selector) => document.activeElement?.matches(selector), {}, input);
    /* Only the word is selected, the way a double-click leaves it. */
    await page.$eval(input, (field) => {
      const end = field.value.indexOf(' ');
      field.setSelectionRange(0, end < 0 ? field.value.length : end);
    });
    await page.keyboard.type('Improving C');
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => !document.querySelector('.inline-edit__input'), { timeout: 8000 });
    await new Promise((resolve) => setTimeout(resolve, 900));

    const after = await dump(page);
    console.log('AFTER', JSON.stringify(after));
    assert.equal(after.edits.length, 1, 'the word was written more than once');
    assert.equal(after.edits[0].was, 'Improving', 'the write did not cover the old word');
    assert.equal(after.edits[0].text, 'Improving C');
    assert.equal(
      after.chars,
      'Improving CAccessthesecondlinestays',
      'the page does not read as the line was typed',
    );
  } finally {
    await browser.close();
  }
});
