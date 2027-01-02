import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { extname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
const HTML = `<!doctype html><html><body><canvas id="canvas" width="800" height="300"></canvas><script type="module">
window.kernelResult = new Promise((resolve, reject) => {
  const canvas = document.querySelector('#canvas');
  const offscreen = canvas.transferControlToOffscreen();
  const worker = new Worker('/worker.js', { type: 'module' });
  const results = [];
  worker.onmessage = ({ data }) => {
    if (data.error) reject(new Error(data.error));
    else {
      results.push(data);
      if (results.length === 1) worker.postMessage({ again: true });
      else { window.kernelFrames = results; worker.terminate(); resolve(results); }
    }
  };
  worker.onerror = (event) => reject(new Error(event.message));
  worker.postMessage({ canvas: offscreen }, [offscreen]);
});
</script></body></html>`;
const WORKER = `import { runKernelSlice, loadResolvedPlanAssets } from './font_plan.js';
let state;
let offscreen;
async function frame(canvas) {
  canvas.width = 800; canvas.height = 300;
  if (state === undefined) state = await runKernelSlice();
  else state = { ...state, plan: await loadResolvedPlanAssets(state.resolved, state.runtime) };
  const context = canvas.getContext('2d');
  context.clearRect(0, 0, 800, 300);
  context.fillStyle = '#000';
  const texts = ['Paragraph A Ж', 'Cell 0123 №', 'Slide ±'];
  const widths = []; const fallbackWidths = [];
  state.plan.entries.forEach((entry, index) => {
    const face = entry.faces[0];
    const prefix = face.style === 'italic' ? 'italic ' : '';
    context.font = prefix + String(face.weight) + ' 16px ' + entry.internalFamily;
    widths.push(context.measureText(texts[index]).width);
    context.fillText(texts[index], 10, 40 + index * 60);
    context.font = prefix + String(face.weight) + ' 16px __meerrec_absent__';
    fallbackWidths.push(context.measureText(texts[index]).width);
  });
  const pixels = context.getImageData(0, 0, 800, 300).data;
  const digest = await crypto.subtle.digest('SHA-256', pixels);
  const rasterHash = Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
  return {
    rasterHash, widths, fallbackWidths,
    statuses: state.plan.entries.map((entry) => entry.faces[0].status),
    internalFamilies: state.plan.entries.map((entry) => entry.internalFamily),
    stats: state.runtime.stats(),
    capabilities: { offscreenCanvas: typeof OffscreenCanvas !== 'undefined', fonts: typeof self.fonts !== 'undefined' },
  };
}
self.onmessage = async ({ data }) => {
  try {
    if (data.canvas !== undefined) offscreen = data.canvas;
    self.postMessage(await frame(offscreen));
  }
  catch (error) { self.postMessage({ error: String(error?.stack ?? error) }); }
};`;
export async function verifyBrowserKernel(root) {
  const temporary = mkdtempSync(join(tmpdir(), 'font-browser-kernel-'));
  let server; let browser;
  try {
    const bundlerRequire = createRequire(realpathSync(join(root, 'packages/core/node_modules/tsup/package.json')));
    const { build } = bundlerRequire('esbuild');
    await build({ absWorkingDir: root, entryPoints: ['packages/core/src/font_plan.ts'], bundle: true, format: 'esm', target: 'es2022', outfile: join(temporary, 'font_plan.js') });
    copyFileSync(join(root, 'packages/fonts/assets/generated/assets.json'), join(temporary, 'assets.json'));
    writeFileSync(join(temporary, 'worker.js'), WORKER);
    execFileSync('npx', ['--yes', 'pnpm@9.12.0', '--filter', '@meerrec/example-viewer', 'exec', 'playwright', 'install', 'chromium'], { cwd: root, stdio: 'pipe' });
    let fontRequests = 0;
    server = createServer((request, response) => {
      const path = new URL(request.url, 'http://localhost').pathname;
      let file;
      if (path === '/') { response.setHeader('content-type', 'text/html'); response.end(HTML); return; }
      if (path === '/worker.js' || path === '/font_plan.js' || path === '/assets.json') file = join(temporary, path.slice(1));
      else if (path.startsWith('/fonts/')) { file = join(root, 'packages/fonts/fonts', path.slice('/fonts/'.length)); fontRequests += 1; }
      if (file === undefined) { response.statusCode = 404; response.end('not found'); return; }
      response.setHeader('content-type', extname(file) === '.js' ? 'text/javascript' : 'application/octet-stream');
      response.end(readFileSync(file));
    });
    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
    const address = server.address();
    const require = createRequire(join(root, 'examples/viewer/package.json'));
    const { chromium } = require('@playwright/test');
    browser = await chromium.launch({ headless: true, args: ['--no-sandbox'] });
    const page = await browser.newPage();
    await page.goto(`http://127.0.0.1:${address.port}/`);
    const frames = await page.evaluate(() => window.kernelResult);
    return { frames, fontRequests };
  } finally {
    if (browser !== undefined) await browser.close();
    if (server !== undefined) await new Promise((resolve) => server.close(resolve));
    rmSync(temporary, { recursive: true, force: true });
  }
}
const invoked = process.argv[1] === undefined ? undefined : pathToFileURL(process.argv[1]).href;
if (invoked === import.meta.url) {
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const result = await verifyBrowserKernel(root);
  console.log(`OK: ${result.frames.length} OffscreenCanvas frames, ${result.fontRequests} font requests, hash ${result.frames[0].rasterHash}`);
}
