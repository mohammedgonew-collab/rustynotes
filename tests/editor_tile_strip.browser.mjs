// Run against `npm run dev`: CHROME_BIN=... node --test tests/editor_tile_strip.browser.mjs.
// Requires puppeteer-core, available via `npm install --no-save --package-lock=false puppeteer-core`.
//
// The state he is in most of the time: the page already carries a tile from the last
// save, and he opens the editor on that same line again. The tile is the page drawn from
// the file as it was after the write; where it overlaps the box it carries glyphs, so it
// must sit under the strip the editor draws, and the strip must sit under the text field.
// This saves an edit, waits for the tile, reopens the editor, and reads the pixels inside
// the box back: the strip's colour has to be what shows.
import assert from 'node:assert/strict';
import test from 'node:test';
import puppeteer from 'puppeteer-core';

const input = '.inline-edit__input';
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

const share = async (page, clip) => {
  const shot = await page.screenshot({ clip, encoding: 'base64' });
  return page.evaluate(async (base64) => {
    const image = new Image();
    image.src = `data:image/png;base64,${base64}`;
    await image.decode();
    const canvas = document.createElement('canvas');
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    const data = context.getImageData(0, 0, canvas.width, canvas.height).data;
    let strip = 0;
    let paper = 0;
    let total = 0;
    for (let i = 0; i < data.length; i += 4) {
      total += 1;
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      if (r > 140 && g < 90 && b > 140) strip += 1;
      if (r > 245 && g > 245 && b > 245) paper += 1;
    }
    return { strip, paper, total };
  }, shot);
};

test('the strip still covers the box after a save has left a tile on the page', async () => {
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

    const magenta = await page.evaluate(async () => {
      const canvas = document.createElement('canvas');
      canvas.width = 64;
      canvas.height = 16;
      const context = canvas.getContext('2d');
      context.fillStyle = '#cc00cc';
      context.fillRect(0, 0, canvas.width, canvas.height);
      const url = canvas.toDataURL('image/png');
      const { api } = await import('/src/bridge.ts');
      api.suppressedTileUrl = async () => url;
      return url;
    });
    assert.ok(magenta.startsWith('data:image/png'), 'the strip stand-in was not built');

    const at = await wordPoint(page, BODY_WORD);
    await page.mouse.click(at.x, at.y);
    await page.mouse.click(at.x, at.y);
    await page.waitForFunction((selector) => document.activeElement?.matches(selector), {}, input);
    await page.keyboard.type('X');
    await page.keyboard.press('Enter');
    await page.waitForSelector('.page__tile');
    await page.waitForFunction(() => {
      const tile = document.querySelector('.page__tile');
      return !!tile && tile.complete && tile.naturalWidth > 0;
    });

    await page.mouse.click(at.x, at.y);
    await page.mouse.click(at.x, at.y);
    await page.waitForFunction((selector) => document.activeElement?.matches(selector), {}, input);
    await page.waitForFunction(() => {
      const strip = document.querySelector('.page__patch');
      return !!strip && strip.complete && strip.naturalWidth > 0;
    });

    const frame = await page.evaluate(() => {
      const editor = document.querySelector('.inline-edit');
      const box = editor.getBoundingClientRect();
      return { x: box.x, y: box.y, width: box.width, height: box.height };
    });
    const seen = await share(page, { x: frame.x, y: frame.y, width: frame.width, height: frame.height });
    const stripShare = seen.strip / seen.total;
    const paperShare = seen.paper / seen.total;
    await page.screenshot({ path: (process.env.SHOT_DIR ?? '/tmp') + '/second-open.png' });
    assert.ok(
      stripShare > 0.25,
      `the tile is painting over the strip: only ${(stripShare * 100).toFixed(1)}% of the box is the strip's colour`,
    );
    assert.ok(
      paperShare < 0.05,
      `something white is painting over the strip: ${(paperShare * 100).toFixed(1)}% of the box is white`,
    );
    await page.keyboard.press('Escape');
  } finally {
    await browser.close();
  }
});
