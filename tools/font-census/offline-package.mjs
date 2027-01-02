import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { sha256 } from './generate.mjs';

export async function verifyOfflinePackage(root) {
  execFileSync('npx', ['--yes', 'pnpm@9.12.0', '--filter', '@meerrec/fonts', 'build'], { cwd: root, stdio: 'pipe' });
  const temporary = mkdtempSync(join(tmpdir(), 'fonts-offline-package-'));
  try {
    const packDir = join(temporary, 'pack'); const installDir = join(temporary, 'install');
    mkdirSync(packDir, { recursive: true }); mkdirSync(installDir, { recursive: true });
    const packOutput = execFileSync('npm', ['pack', './packages/fonts', '--pack-destination', packDir, '--ignore-scripts', '--json'], { cwd: root, encoding: 'utf8', maxBuffer: 4 * 1024 * 1024 });
    const report = JSON.parse(packOutput)[0];
    writeFileSync(join(installDir, 'package.json'), '{"private":true,"type":"module"}\n');
    execFileSync('npm', ['install', '--offline', '--ignore-scripts', '--no-audit', '--no-fund', join(packDir, report.filename)], { cwd: installDir, stdio: 'pipe', env: { ...process.env, npm_config_offline: 'true' } });
    const installedRoot = join(installDir, 'node_modules/@meerrec/fonts');
    const installed = await import(pathToFileURL(join(installedRoot, 'dist/index.js')).href);
    const manifest = JSON.parse(readFileSync(join(root, 'packages/fonts/assets/generated/assets.json'), 'utf8'));
    let bytes = 0; let faces = 0;
    for (const family of manifest.families) {
      for (const face of family.faces) {
        const asset = installed.fontAsset(family.family, face.weight === 700 ? (face.style === 'italic' ? 'bold-italic' : 'bold') : (face.style === 'italic' ? 'italic' : 'regular'));
        if (asset === undefined) throw new Error(`offline package missing ${face.assetId}`);
        const data = readFileSync(join(installedRoot, 'fonts', asset.file));
        if (data.length !== face.derivation.outputBytes || sha256(data) !== face.derivation.outputSha256) throw new Error(`offline package integrity mismatch: ${face.assetId}`);
        bytes += data.length; faces += 1;
      }
    }
    return { faces, bytes, tarballBytes: report.size, files: report.files.length, offlineInstall: true };
  } finally { rmSync(temporary, { recursive: true, force: true }); }
}
const invoked = process.argv[1] === undefined ? undefined : pathToFileURL(process.argv[1]).href;
if (invoked === import.meta.url) {
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const result = await verifyOfflinePackage(root);
  console.log(`OK: offline tarball install, ${result.faces} faces, ${result.bytes} bytes, tarball ${result.tarballBytes}`);
}
