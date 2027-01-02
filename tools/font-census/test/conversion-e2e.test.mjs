import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { verifyConversionE2E } from '../conversion-e2e.mjs';
const root = fileURLToPath(new URL('../../../', import.meta.url));
test('A07 DOCX XLSX and PPTX convert through the real CLI WASM path', async () => {
  const results = await verifyConversionE2E(root);
  assert.deepEqual(results.map((result) => result.format), ['docx', 'xlsx', 'pptx']);
  for (const result of results) { assert.ok(result.bytes > 1000); assert.ok(result.textBytes > 20); }
});
