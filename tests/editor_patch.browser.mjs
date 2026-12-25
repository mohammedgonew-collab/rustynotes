// Run against `npm run dev`: CHROME_BIN=... node --test tests/editor_patch.browser.mjs.
// Requires puppeteer-core, available via `npm install --no-save --package-lock=false puppeteer-core`.
//
// The editor hides the page's own glyphs with a patch of the page's paper. On a body
// line the patch used to be skipped, because the paper sampled two to six pixels
// outside the box is the descender of the line above: the sample refused a colour, no
// patch was drawn, and the line came out drawn twice on its own baseline. This test
// opens the editor on a body line - a line with a line above it - and holds the patch
// to the two things that make it a patch: it exists, it is opaque, and it covers the
// box.
import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const input = '.inline-edit__input';
/* A word on a body line of the mock page: the line above it sits 15.4pt up. */
const BODY_WORD = 'Obstruction';

const wordPoint = (page, text) => page.evaluate(async (wanted) => {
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
}, text);

test('a body line gets a patch that covers the page glyphs under the editor', async () => {
  const browser = await puppeteer.launch({
    executablePath: process.env.CHROME_BIN ?? '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--disable-dev-shm-usage', '--disable-gpu'],
    headless: true,
  });
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: 1500, height: 1100 });
    await page.goto(process.env.EDITOR_URL ?? 'http://localhost:1420/', { waitUntil: 'networkidle2' });
    await page.waitForSelector('.page__img');
    await page.waitForFunction(() => {
      const image = document.querySelector('.page__img');
      return !!image && (image.getAttribute('src') ?? '').startsWith('data:');
    });

    const at = await wordPoint(page, BODY_WORD);
    await page.mouse.click(at.x, at.y);
    await page.mouse.click(at.x, at.y);
    await page.waitForFunction((selector) => document.activeElement?.matches(selector), {}, input);

    const patch = await page.evaluate(() => {
      const cover = document.querySelector('.inline-edit__patch');
      const editor = document.querySelector('.inline-edit');
      if (!cover || !editor) return null;
      const box = cover.getBoundingClientRect();
      const frame = editor.getBoundingClientRect();
      const style = getComputedStyle(cover);
      return {
        width: box.width,
        height: box.height,
        frameWidth: frame.width,
        frameHeight: frame.height,
        background: style.backgroundColor,
      };
    });
    assert.ok(patch, 'no patch: the page glyphs are still drawn under the editor');
    assert.ok(
      patch.width >= patch.frameWidth - 0.5 && patch.height >= patch.frameHeight - 0.5,
      `the patch does not cover the box (${patch.width}x${patch.height} in ${patch.frameWidth}x${patch.frameHeight})`,
    );
    assert.notEqual(patch.background, 'rgba(0, 0, 0, 0)', 'the patch is transparent, so it hides nothing');
    await page.keyboard.press('Escape');
  } finally {
    await browser.close();
  }
});
