import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { verifyWasmParity } from '../wasm-parity.mjs';
const root = fileURLToPath(new URL('../../../', import.meta.url));
test('A07 Node WASM layout and plan hashes match native golden', () => {
  assert.deepEqual(verifyWasmParity(root), { tests: 1, isolatedManifest: true, nativeGolden: true });
});
