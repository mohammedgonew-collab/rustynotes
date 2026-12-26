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
    globalThis.__fixtureBoxes = [
      { id: 1, page_index: 0, bbox: { x0: 68, y0: 689, x1: 110, y1: 697 }, color: '#ffee00', text: '', created_at: 0, updated_at: 0 },
    ];
    globalThis.__nudgeProbe = true;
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
    const modeButtons = await page.$$('.seg[role="group"] button');
    assert.equal(modeButtons.length, 3, 'three mode buttons');
    await modeButtons[2].click();
    await new Promise((resolve) => setTimeout(resolve, 200));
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

test('the overlap is announced, a highlight inside the box travels, undo puts both back', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await open(browser);
    /* The highlight comes from the fixture: one box drawn inside "Gamma delta". */
    const modeButtons = await page.$$('.seg[role="group"] button');
    await modeButtons[2].click();
    await new Promise((resolve) => setTimeout(resolve, 200));
    await selectWords(page, 'Gamma', 'delta');
    const image = () => page.evaluate(() => document.querySelector('.page__img')?.getAttribute('src') ?? '');
    const flash = () => page.evaluate(() => document.querySelector('.flash')?.textContent ?? '');
    const at = () => page.evaluate(() => ({
      gamma: globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1],
      box: globalThis.__fixtureBoxes[0].bbox.y0,
    }));
    const before = { ...(await at()), image: await image(), flash: await flash() };

    /* A ten-point step lands the line on the one below it: legal, and said out loud. */
    await page.keyboard.down('Shift');
    await page.keyboard.press('ArrowDown');
    await page.keyboard.up('Shift');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const after = await probe(page);
    const moved = await page.evaluate(() => ({
      gamma: globalThis.__fixtureChars.find((c) => c.text === 'G').bbox[1],
      box: globalThis.__fixtureBoxes[0].bbox.y0,
    }));
    const movedFlash = await flash();
    assert.equal(after.nudges.length, 1, 'the ten-point step reached the engine');
    assert.equal(after.nudges[0].dy, -10);
    assert.equal(moved.gamma, before.gamma - 10, 'the line moved ten points');
    assert.equal(moved.box, before.box - 10, 'the highlight travelled with it');
    console.log('MARKS:', JSON.stringify(after.marks));
    assert.equal(after.marks.length, 1, 'the highlight was written once');
    assert.equal(after.marks[0].kind, 'box');
    assert.notEqual(movedFlash, before.flash, 'the landing is announced');
    assert.match(movedFlash, /\d/, 'the notice counts the lines it lands on');
    assert.notEqual(await image(), before.image, 'the page was redrawn with the move');

    await page.keyboard.down('Control');
    await page.keyboard.press('KeyZ');
    await page.keyboard.up('Control');
    await new Promise((resolve) => setTimeout(resolve, 500));
    const undone = await probe(page);
    const back = await at();
    assert.equal(undone.nudges.length, 2, 'undo asked for the opposite move');
    assert.equal(undone.nudges[1].dy, 10);
    assert.equal(undone.marks.length, 2, 'and for the highlight to come back');
    assert.equal(back.gamma, before.gamma, 'the text is back');
    assert.equal(back.box, before.box, 'the highlight is back');
    assert.equal(await image(), before.image, 'and the page looks like it did');
  } finally {
    await browser.close();
  }
});
