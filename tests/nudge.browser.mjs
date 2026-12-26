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

async function open(browser, withBox = false) {
  const page = await browser.newPage();
  await page.setViewport({ width: 1500, height: 1100 });
  await page.evaluateOnNewDocument((chars, withBoxNow) => {
    globalThis.__fixtureChars = chars;
    /* A highlight drawn inside the middle of "Gamma delta". */
    globalThis.__fixtureBoxes = withBoxNow
      ? [{ id: 1, page_index: 0, bbox: { x0: 68, y0: 689, x1: 110, y1: 697 }, color: '#ffee00', text: '', created_at: 0, updated_at: 0 }]
      : [];
    globalThis.__nudgeProbe = true;
  }, pageCharsOf(LINES), withBox);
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
      const box = (globalThis.__fixtureBoxes ?? []).find((row) => row.id === id);
      if (box) box.bbox = { ...bbox };
      return { id, page_index: index, bbox };
    };
    /* The app snapshots the characters before a write and reads them again after it.
       A copy keeps those two reads separate, the way a real reload does. */
    api.pageChars = async () => structuredClone(globalThis.__fixtureChars);
    api.imagesForPage = async () => [];
    api.strokesForPage = async () => [];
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
  const live = await page.evaluate((points) => ({
    live: globalThis.__nudgeLive ?? null,
    under: points.map((p) => {
      const el = document.elementFromPoint(p.x, p.y);
      return el ? `${el.tagName}.${el.className}` : null;
    }),
  }), points);
  console.log('DRAG:', JSON.stringify(live));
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
    /* The arrows belong to the selection in edit mode, the way he works. The mode
       buttons sit in the third slot of the view controls. */
    /* The palette advertises Shift 3 for edit mode, so that is what the test presses. */
    await page.keyboard.down('Shift');
    await page.keyboard.press('Digit3');
    await page.keyboard.up('Shift');
    await new Promise((resolve) => setTimeout(resolve, 200));
    const live = await page.evaluate(() => globalThis.__nudgeLive ?? null);
    assert.equal(live?.mode, 'edit', 'Shift 3 reaches edit mode');
    await selectWords(page, 'Gamma', 'delta');
    const before = await page.evaluate(() => globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1]);

    await page.keyboard.press('ArrowDown');
    await new Promise((resolve) => setTimeout(resolve, 400));

    const keys = await page.evaluate(() => ({ keys: globalThis.__nudgeKeys ?? [], gate: globalThis.__nudgeGate ?? [] }));
    console.log('KEY GATE:', JSON.stringify(keys));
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
    console.log('KEY GATE 2:', JSON.stringify(await page.evaluate(() => globalThis.__nudgeKeys ?? [])));
    const undone = await probe(page);
    assert.equal(undone.nudges.length, 2, 'undo asked for the opposite move');
    assert.equal(undone.nudges[1].dy, 2, 'and by the opposite delta');
    const back = await page.evaluate(() => globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1]);
    assert.equal(back, before, 'the line is back where it was');
  } finally {
    await browser.close();
  }
});

test('a landing on the line below is announced, not refused', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await open(browser, false);
    const modeButtons = await page.$$('.seg[role="group"] button');
    await modeButtons[2].click();
    await new Promise((resolve) => setTimeout(resolve, 200));
    await selectWords(page, 'Gamma', 'delta');
    const flash = () => page.evaluate(() => document.querySelector('.statusbar__flash')?.textContent ?? '');
    const gamma = () => page.evaluate(() => globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1]);
    const before = { y: await gamma(), flash: await flash() };

    /* Ten points puts the line on the one below it: legal, and said out loud. */
    await page.keyboard.down('Shift');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.up('Shift');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const after = await probe(page);
    console.log('NUDGES:', JSON.stringify(after.nudges));
    assert.equal(after.nudges.length, 1, 'the ten-point step reached the engine');
    assert.equal(after.nudges[0].dy, -10);
    assert.equal(await gamma(), before.y - 10, 'the line moved ten points');
    const notice = await flash();
    assert.notEqual(notice, before.flash, 'the landing is announced');
    assert.match(notice, /\d/, 'the notice counts what it lands on');

    await page.keyboard.down('Control');
    await page.keyboard.press('KeyZ');
    await page.keyboard.up('Control');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const undone = await probe(page);
    assert.equal(undone.nudges.length, 2, 'undo asked for the opposite move');
    assert.equal(undone.nudges[1].dy, 10);
    assert.equal(await gamma(), before.y, 'the line is back');
  } finally {
    await browser.close();
  }
});

test('a highlight inside the moved box travels with it, and undo brings it back', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await open(browser, true);
    const modeButtons = await page.$$('.seg[role="group"] button');
    await modeButtons[2].click();
    await new Promise((resolve) => setTimeout(resolve, 200));
    await selectWords(page, 'Gamma', 'delta');
    const state = () => page.evaluate(() => ({
      y: globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1],
      box: globalThis.__fixtureBoxes[0].bbox.y0,
    }));
    const before = await state();

    /* Two points, clear of the line below, so what is under the highlight does not change. */
    await page.keyboard.press('ArrowDown');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const after = await probe(page);
    console.log('NUDGES:', JSON.stringify(after.nudges), 'MARKS:', JSON.stringify(after.marks));
    assert.equal(after.nudges.length, 1, 'one write, no revert');
    assert.equal(after.nudges[0].dy, -2);
    assert.equal(after.marks.length, 1, 'the highlight was written once');
    assert.equal(after.marks[0].kind, 'box');
    const moved = await state();
    assert.equal(moved.y, before.y - 2, 'the line moved');
    assert.equal(moved.box, before.box - 2, 'the highlight travelled with it');

    await page.keyboard.down('Control');
    await page.keyboard.press('KeyZ');
    await page.keyboard.up('Control');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const undone = await probe(page);
    assert.equal(undone.nudges.length, 2, 'undo asked for the opposite move');
    assert.equal(undone.marks.length, 2, 'and for the highlight to come back');
    const back = await state();
    assert.equal(back.y, before.y, 'the text is back');
    assert.equal(back.box, before.box, 'the highlight is back');
  } finally {
    await browser.close();
  }
});

test('the pixels move: the line leaves blank rows behind and inks the rows below', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await open(browser, false);
    await page.keyboard.down('Shift');
    await page.keyboard.press('Digit3');
    await page.keyboard.up('Shift');
    await new Promise((resolve) => setTimeout(resolve, 200));
    await selectWords(page, 'Gamma', 'delta');

    /* The image the app shows, read as pixels: the rows of "Gamma delta" that carry
       ink, inside the columns the line occupies. */
    const rows = () =>
      page.evaluate(() => {
        const img = document.querySelector('.page__img');
        const canvas = document.createElement('canvas');
        canvas.width = img.naturalWidth;
        canvas.height = img.naturalHeight;
        const context = canvas.getContext('2d');
        context.drawImage(img, 0, 0);
        const height = img.naturalHeight;
        const inked = [];
        for (let y = 140; y < 165; y += 1) {
          const pixels = context.getImageData(58, y, 82, 1).data;
          for (let i = 0; i < pixels.length; i += 4) {
            if (pixels[i] < 128) {
              inked.push(y);
              break;
            }
          }
        }
        return { inked, height };
      });

    const before = await rows();
    const gammaRows = before.inked.filter((y) => y >= 146 && y <= 158);
    assert.ok(gammaRows.length > 0, 'the line carries ink before the move');
    const top = Math.min(...gammaRows);

    await page.keyboard.press('ArrowDown');
    await new Promise((resolve) => setTimeout(resolve, 600));
    const after = await rows();
    const afterGamma = after.inked.filter((y) => y >= 146 && y <= 160);
    console.log('PIXELS:', JSON.stringify({ before: gammaRows, after: afterGamma }));
    const newTop = Math.min(...afterGamma);
    assert.equal(newTop, top + 2, 'the line ink starts two rows lower');
    assert.ok(!after.inked.includes(top), 'the top row it used to ink is now blank');
    assert.ok(!after.inked.includes(top + 1), 'and so is the next one');
    assert.ok(after.inked.includes(Math.max(...gammaRows) + 2), 'the row it moved onto carries ink');

    await page.keyboard.down('Control');
    await page.keyboard.press('KeyZ');
    await page.keyboard.up('Control');
    await new Promise((resolve) => setTimeout(resolve, 600));
    const undone = await rows();
    assert.equal(Math.min(...undone.inked.filter((y) => y >= 146 && y <= 158)), top, 'undo puts the ink back');
  } finally {
    await browser.close();
  }
});
