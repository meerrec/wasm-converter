import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { verifyBrowserKernel } from '../browser-kernel.mjs';
const root = fileURLToPath(new URL('../../../', import.meta.url));
test('A07 worker FontFaceSet and OffscreenCanvas render identical cold and warm frames', async () => {
  const result = await verifyBrowserKernel(root);
  assert.equal(result.frames.length, 2);
  assert.equal(result.fontRequests, 3);
  const [cold, warm] = result.frames;
  assert.deepEqual(cold.statuses, ['loaded', 'loaded', 'loaded']);
  assert.deepEqual(warm.statuses, ['loaded', 'loaded', 'loaded']);
  assert.deepEqual(cold.stats, { registeredFaces: 3, retainedBytes: 269180, disposed: false });
  assert.deepEqual(warm.stats, cold.stats);
  assert.deepEqual(cold.capabilities, { offscreenCanvas: true, fonts: true });
  assert.equal(cold.rasterHash, warm.rasterHash);
  assert.ok(cold.widths.every((width) => width > 0));
  assert.ok(cold.widths.some((width, index) => Math.abs(width - cold.fallbackWidths[index]) > 0.01));
});
