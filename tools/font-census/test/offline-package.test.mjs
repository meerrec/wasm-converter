import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { verifyOfflinePackage } from '../offline-package.mjs';
const root = fileURLToPath(new URL('../../../', import.meta.url));
test('A07 package tarball installs offline and preserves every Carlito face', async () => {
  assert.deepEqual(await verifyOfflinePackage(root), { faces: 4, bytes: 377616, tarballBytes: 16466588, files: 59, offlineInstall: true });
});
