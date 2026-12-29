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
    { name: 'n1', metal: { colorTint: '#5a5a5a', softness: 0.15, repetition: 2.5, contour: 0.55, distortion: 0.1, shiftRed: 0, shiftBlue: 0 } },
    { name: 'n2', metal: { colorTint: '#5a5a5a', softness: 0.15, repetition: 2.2, contour: 0.55, distortion: 0.05, shiftRed: 0, shiftBlue: 0, angle: 40 } },
    { name: 'n3', metal: { colorTint: '#6e6e6e', softness: 0.1, repetition: 2.8, contour: 0.6, distortion: 0.08, shiftRed: 0.08, shiftBlue: 0.08, angle: 100 } },
    { name: 'n4', metal: { colorTint: '#5a5a5a', softness: 0.3, repetition: 2.0, contour: 0.7, distortion: 0.15, shiftRed: 0, shiftBlue: 0, angle: 70 } },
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
  // star test: chrome vs flat, then both dithered at small size
  const starTest = await page.evaluate(async () => {
    await window.harnessReady;
    const H = window.harness;
    const starMask = H.drawStarMask(300, 0.11);
    const chromeStar = await H.renderLiquidMetal(starMask, { colorTint: '#5a5a5a', softness: 0.15, repetition: 2.5, contour: 0.55, distortion: 0.1, shiftRed: 0, shiftBlue: 0 });
    // flat star: simple white-to-silver radial
    const c = H.makeCanvas(300, 300);
    const x = c.getContext('2d');
    x.drawImage(starMask, 0, 0);
    x.globalCompositeOperation = 'source-in';
    const g = x.createRadialGradient(150, 120, 10, 150, 150, 200);
    g.addColorStop(0, '#ffffff');
    g.addColorStop(0.5, '#c9ced6');
    g.addColorStop(1, '#5c626b');
    x.fillStyle = g;
    x.fillRect(0, 0, 300, 300);
    return { chromeStar, flatStar: c.toDataURL('image/png') };
  });
  await writeFile('out/star-chrome.png', Buffer.from(starTest.chromeStar.split(',')[1], 'base64'));
  await writeFile('out/star-flat.png', Buffer.from(starTest.flatStar.split(',')[1], 'base64'));
  console.log('saved stars');
} finally {
  await browser.close();
  server.kill();
}
