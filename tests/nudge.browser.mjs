// The arrow nudge, pressed in the running app: CHROME_BIN=... node --test tests/nudge.browser.mjs
// against `npm run dev`.
//
// The page is three lines of characters, the nudge and the box moves are recorded where
// the app calls them, and what reaches them is what this test reads.
import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const LINES = [
  { text: 'Alpha beta', y: 700 },
  { text: 'Gamma delta', y: 688 },
  { text: 'Epsilon zeta', y: 676 },
];

function pageCharsOf(layout) {
  const chars = [];
  let index = 0;
  layout.forEach((line) => {
    let x = 60;
    for (const word of line.text.split(' ')) {
      for (const text of word) {
        chars.push({ index, text, bbox: [x, line.y, x + 6, line.y + 10], font: 'Helvetica', font_size: 10, color: '#000000' });
        index += 1;
        x += 7;
      }
      x += 4;
    }
    chars.push({ index, text: '\r\n', bbox: [0, 0, 0, 0], font: '', font_size: 10, color: '#000000' });
    index += 1;
  });
  return chars;
}

async function open(browser) {
  const page = await browser.newPage();
  await page.setViewport({ width: 1500, height: 1100 });
  await page.evaluateOnNewDocument((chars) => {
    globalThis.__fixtureChars = chars;
  }, pageCharsOf(LINES));
  await page.goto('http://localhost:1421/', { waitUntil: 'networkidle2' });
  await page.waitForSelector('.page__img');
  await page.waitForFunction(() =>
    (document.querySelector('.page__img')?.getAttribute('src') ?? '').startsWith('data:'));
  await page.evaluate(async () => {
    const { api } = await import('/src/bridge.ts');
    globalThis.__probe = { nudges: [], marks: [] };
    api.nudgeText = async (index, ranges, dx, dy) => {
      const chars = globalThis.__fixtureChars;
      globalThis.__probe.nudges.push({ ranges, dx, dy });
      let blocks = 0;
      for (const range of ranges) {
        const covered = chars.filter((c) => c.index >= range.start && c.index < range.end && c.text !== '\r\n');
        if (covered.length === 0) throw 'the selection is not on the page any more, so nothing was moved';
        for (const c of covered) {
          c.bbox = [c.bbox[0] + dx, c.bbox[1] + dy, c.bbox[2] + dx, c.bbox[3] + dy];
        }
        blocks += 1;
      }
      return { page_index: index, blocks, runs: blocks, dx, dy, rect: [0, 0, 0, 0] };
    };
    api.moveBox = async (id, index, bbox) => {
      globalThis.__probe.marks.push({ kind: 'box', id, bbox });
      return { id, page_index: index, bbox };
    };
    api.moveStroke = async (id, index, dx, dy) => {
      globalThis.__probe.marks.push({ kind: 'stroke', id, dx, dy });
      return { id, page_index: index };
    };
  });
  return page;
}

async function selectWords(page, from, to) {
  const points = await page.evaluate(async (words) => {
    const { api } = await import('/src/bridge.ts');
    const report = await api.pageWords(0);
    const image = document.querySelector('.page__img');
    const box = image.getBoundingClientRect();
    const scale = box.width / report.width;
    return words.map((wanted) => {
      const found = report.words.find((entry) => entry.text === wanted);
      return {
        x: box.left + ((found.bbox.x0 + found.bbox.x1) / 2) * scale,
        y: box.top + (report.height - (found.bbox.y0 + found.bbox.y1) / 2) * scale,
      };
    });
  }, [from, to]);
  await page.mouse.move(points[0].x, points[0].y);
  await page.mouse.down();
  await page.mouse.move(points[1].x, points[1].y, { steps: 6 });
  await page.mouse.up();
  await new Promise((resolve) => setTimeout(resolve, 250));
}

const probe = (page) => page.evaluate(() => globalThis.__probe);
const flashText = (page) =>
  page.evaluate(() => document.querySelector('.flash')?.textContent ?? document.body.textContent?.slice(0, 0) ?? '');

test('the arrows move the selected text, and undo puts it back', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await open(browser);
    /* The arrows belong to the selection in edit mode, the way he works. */
    await page.keyboard.down('Shift');
    await page.keyboard.press('Digit3');
    await page.keyboard.up('Shift');
    await new Promise((resolve) => setTimeout(resolve, 200));
    await selectWords(page, 'Gamma', 'delta');
    const before = await page.evaluate(() => globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1]);

    await page.keyboard.press('ArrowDown');
    await new Promise((resolve) => setTimeout(resolve, 400));

    const after = await probe(page);
    assert.equal(after.nudges.length, 1, 'one nudge reached the engine');
    assert.equal(after.nudges[0].dy, -2, 'down is a negative y in page space');
    assert.equal(after.nudges[0].dx, 0);
    const moved = await page.evaluate(() => globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1]);
    assert.equal(moved, before - 2, 'the line moved by exactly the step');

    await page.keyboard.down('Control');
    await page.keyboard.press('KeyZ');
    await page.keyboard.up('Control');
    await new Promise((resolve) => setTimeout(resolve, 400));
    const undone = await probe(page);
    assert.equal(undone.nudges.length, 2, 'undo asked for the opposite move');
    assert.equal(undone.nudges[1].dy, 2, 'and by the opposite delta');
    const back = await page.evaluate(() => globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1]);
    assert.equal(back, before, 'the line is back where it was');
  } finally {
    await browser.close();
  }
});
