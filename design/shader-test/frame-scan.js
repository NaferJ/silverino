import { spawn } from 'node:child_process';
import { writeFile } from 'node:fs/promises';
import puppeteer from 'puppeteer';

const server = spawn(process.execPath, ['serve.js'], { stdio: ['ignore', 'pipe', 'inherit'] });
const port = await new Promise((resolve) => {
  server.stdout.on('data', (d) => {
    const m = String(d).match(/PORT=(\d+)/);
    if (m) resolve(Number(m[1]));
  });
});
const browser = await puppeteer.launch({ channel: 'chrome', headless: true, args: ['--use-angle=d3d11', '--enable-gpu'] });
try {
  const page = await browser.newPage();
  page.on('pageerror', (e) => console.log('[pageerror]', e.message));
  await page.goto(`http://127.0.0.1:${port}/harness.html`, { waitUntil: 'networkidle0' });
  await page.evaluate(() => window.harnessReady);

  const frames = [0, 600, 1200, 1800, 2400, 3000];
  for (const f of frames) {
    const dataUrl = await page.evaluate(async (frame) => {
      await window.harnessReady;
      const H = window.harness;
      const mask = H.drawBubbleMask(700, { radius: 0.24 });
      return await H.renderLiquidMetal(mask, {
        colorTint: '#eeeeee', softness: 0.25, repetition: 2.0, contour: 0.55,
        distortion: 0.12, shiftRed: 0, shiftBlue: 0, angle: 70, scale: 1.0, frame,
      });
    }, f);
    await writeFile(`out/f${f}.png`, Buffer.from(dataUrl.split(',')[1], 'base64'));
    console.log('saved frame', f);
  }
  // bright fraction analysis in-page not needed; python after
} finally {
  await browser.close();
  server.kill();
}
