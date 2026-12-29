// Puppeteer driver: loads the harness in GPU Chrome, composes banner variants,
// saves PNGs. Usage: node render.js [specFile.json] [outPrefix]
import { spawn } from 'node:child_process';
import { writeFile, readFile } from 'node:fs/promises';
import puppeteer from 'puppeteer';

const specFile = process.argv[2];
const outPrefix = process.argv[3] ?? 'out/banner';

const specs = specFile
  ? JSON.parse(await readFile(specFile, 'utf-8'))
  : [{ name: 'default', spec: {} }];

// start static server
const server = spawn(process.execPath, ['serve.js'], { stdio: ['ignore', 'pipe', 'inherit'] });
const port = await new Promise((resolve) => {
  server.stdout.on('data', (d) => {
    const m = String(d).match(/PORT=(\d+)/);
    if (m) resolve(Number(m[1]));
  });
});

const browser = await puppeteer.launch({
  channel: 'chrome',
  headless: true,
  args: ['--use-angle=d3d11', '--enable-gpu', '--window-size=1400,1000'],
});

try {
  const page = await browser.newPage();
  page.on('console', (m) => console.log('[page]', m.text()));
  page.on('pageerror', (e) => console.log('[pageerror]', e.message));
  await page.goto(`http://127.0.0.1:${port}/harness.html`, { waitUntil: 'networkidle0', timeout: 60000 });
  await page.evaluate(() => window.harnessReady, );

  for (const { name, spec } of specs) {
    console.log('rendering', name);
    const dataUrl = await page.evaluate(async (s) => {
      await window.harnessReady;
      return await window.composeBanner(s);
    }, spec);
    const b64 = dataUrl.split(',')[1];
    await writeFile(`${outPrefix}-${name}.png`, Buffer.from(b64, 'base64'));
    console.log('saved', `${outPrefix}-${name}.png`);
  }
} finally {
  await browser.close();
  server.kill();
}
