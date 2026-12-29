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

  const variants = [
    { name: 'm1-default', metal: {} },
    { name: 'm2-noirish', metal: { colorTint: '#808080', softness: 0.2, repetition: 3, contour: 0.4 } },
    { name: 'm3-hardbands', metal: { colorTint: '#6a6a6a', softness: 0.08, repetition: 3.5, contour: 0.5, distortion: 0.12 } },
    { name: 'm4-dark', metal: { colorTint: '#4d4d4d', softness: 0.15, repetition: 2.5, contour: 0.55, distortion: 0.1, shiftRed: 0, shiftBlue: 0 } },
  ];
  for (const v of variants) {
    const dataUrl = await page.evaluate(async (metal) => {
      await window.harnessReady;
      const H = window.harness;
      const mask = H.drawBubbleMask(700, { radius: 0.24 });
      return await H.renderLiquidMetal(mask, metal);
    }, v.metal);
    await writeFile(`out/${v.name}.png`, Buffer.from(dataUrl.split(',')[1], 'base64'));
    console.log('saved', v.name);
  }
} finally {
  await browser.close();
  server.kill();
}
