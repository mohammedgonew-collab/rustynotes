// Grow, pressed in the running app: CHROME_BIN=... node --test tests/grow.browser.mjs
// against `npm run dev`. Requires puppeteer-core (`npm install --no-save --package-lock=false`).
//
// The page is a small engine of its own: three lines of characters, two commands that
// rewrite or delete a range exactly as the engine does, and a line wide enough to say
// where the page's own text ends. Grow is pressed the way he presses it, in the box
// panel, and what reaches the engine is what this test reads.
import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const LINE1 = 'Alpha beta';
const LINE2 = 'gamma delta';
const WIDE = 'The page reaches right about here';

const LAYOUT = [
  { text: LINE1, y: 700 },
  { text: LINE2, y: 670 },
  /* A paragraph below the box: it says where the page's text ends without being text
     the box may take. */
  { text: WIDE, y: 600 },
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

const probe = (page) => page.evaluate(() => ({
  edits: globalThis.__growProbe.edits,
  deletes: globalThis.__growProbe.deletes,
  flash: document.querySelector('.statusbar__flash')?.textContent ?? '',
  tone: document.querySelector('.statusbar__flash')?.dataset.tone ?? '',
}));

/* Skipped while the control is hidden. The panel has no Grow button until the engine
   refuses to close a gap across something drawn on the page (529caa4 hid it, and the
   engine moved text out of every box below the line it emptied - see
   core/tests/close_gap_paint.rs). This is the acceptance test for when the control
   comes back: unskip it in the same change that reverts 529caa4. */
test.skip('Grow widens the box into the page and the next line comes up into it', async () => {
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
    await page.goto(process.env.GROW_URL ?? 'http://localhost:1420/', { waitUntil: 'networkidle2' });
    await page.waitForSelector('.page__img');
    await page.waitForFunction(() => {
      const image = document.querySelector('.page__img');
      return !!image && (image.getAttribute('src') ?? '').startsWith('data:');
    });
    await page.evaluate(async () => {
      const { api } = await import('/src/bridge.ts');
      globalThis.__growProbe = { edits: [], deletes: [] };
      api.editPageTextBatch = async (index, ranges) => {
        if (index !== 0) throw new Error('wrong page');
        const chars = globalThis.__fixtureChars;
        const reports = [];
        for (const range of ranges) {
          const covered = chars.slice(range.start, range.end).filter((char) => char.text !== '\r\n');
          if (covered.length === 0) throw new Error('no characters in that range');
          globalThis.__growProbe.edits.push({ start: range.start, end: range.end, text: range.new_text });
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
      };
      api.deletePageText = async (index, ranges, closeGap) => {
        if (index !== 0) throw new Error('wrong page');
        const chars = globalThis.__fixtureChars;
        const reports = [];
        const ordered = [...ranges].sort((a, b) => b.start - a.start);
        for (const range of ordered) {
          const covered = chars.slice(range.start, range.end).filter((char) => char.text !== '\r\n');
          globalThis.__growProbe.deletes.push({ start: range.start, end: range.end, closeGap });
          /* The line goes, and the break that ended it goes with it. */
          const lineBreak = range.end < chars.length && chars[range.end].text === '\r\n' ? 1 : 0;
          chars.splice(range.start, range.end - range.start + lineBreak);
          chars.forEach((char, at) => {
            char.index = at;
          });
          reports.unshift({ old_text: covered.map((char) => char.text).join(''), shift: 0, lines_shifted: 0, covered: false });
        }
        return reports;
      };
    });

    /* Edit mode is where a word press selects the line. */
    await page.keyboard.down('Shift');
    await page.keyboard.press('Digit3');
    await page.keyboard.up('Shift');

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
    }, 'Alpha');
    await page.mouse.click(point.x, point.y);
    await page.waitForSelector('.boxpanel__btn', { timeout: 8000 });

    const grow = await page.evaluateHandle(() =>
      [...document.querySelectorAll('.boxpanel__btn')].find((button) => button.textContent?.trim() === 'Grow'),
    );
    assert.ok(grow.asElement(), 'the panel has no Grow control');
    await grow.asElement().click();

    await page.waitForFunction(() => !!document.querySelector('.statusbar__flash'), { timeout: 8000 });
    await page.waitForFunction(() => {
      const probe = globalThis.__growProbe;
      return probe.edits.length > 0 || probe.deletes.length > 0;
    }, { timeout: 8000 });
    await new Promise((resolve) => setTimeout(resolve, 800));

    const seen = await probe(page);
    const text = await pageText(page);
    console.log('PROBE', JSON.stringify(seen));
    console.log('PAGE', JSON.stringify(text));

    assert.equal(seen.edits.length, 1, 'the grown line was not written once');
    assert.equal(
      seen.edits[0].text,
      'Alpha beta gamma delta',
      'the line the grow wrote is not the line plus the words that came up',
    );
    assert.equal(seen.deletes.length, 1, 'the line the grow emptied was not taken out');
    assert.equal(seen.deletes[0].closeGap, true, 'the emptied line was left as a gap');
    /* The page's text layer is characters: the gaps between words are the page's own
       spacing, not characters, so the second line reads without them here. */
    assert.deepEqual(
      text,
      ['Alpha beta gamma delta', WIDE.replaceAll(' ', '')],
      'the page does not read as it should',
    );
    assert.equal(seen.tone, 'ok', 'the app did not say the box was written');
  } finally {
    await browser.close();
  }
});
