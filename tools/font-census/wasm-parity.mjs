import { execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
export function verifyWasmParity(root) {
  const temporary = mkdtempSync(join(tmpdir(), 'font-wasm-parity-'));
  try {
    for (const name of ['Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml']) cpSync(join(root, name), join(temporary, name));
    if (existsSync(join(root, '.cargo'))) cpSync(join(root, '.cargo'), join(temporary, '.cargo'), { recursive: true });
    cpSync(join(root, 'crates'), join(temporary, 'crates'), { recursive: true });
    mkdirSync(join(temporary, 'packages/fonts/assets'), { recursive: true });
    mkdirSync(join(temporary, 'packages/fonts/fonts'), { recursive: true });
    cpSync(join(root, 'packages/fonts/fonts/opensymbol-regular.ttf'), join(temporary, 'packages/fonts/fonts/opensymbol-regular.ttf'));
    cpSync(join(root, 'packages/fonts/assets/generated'), join(temporary, 'packages/fonts/assets/generated'), { recursive: true });
    const manifestPath = join(temporary, 'crates/render/Cargo.toml');
    const manifest = readFileSync(manifestPath, 'utf8').replace('[dev-dependencies]\n', '[dev-dependencies]\nwasm-bindgen-test = { workspace = true }\n');
    writeFileSync(manifestPath, manifest);
    execFileSync('wasm-pack', ['test', '--node', '--release', 'crates/render'], {
      cwd: temporary, encoding: 'utf8', stdio: 'pipe', maxBuffer: 16 * 1024 * 1024,
      env: { ...process.env, CARGO_TERM_COLOR: 'never' },
    });
    return { tests: 1, isolatedManifest: true, nativeGolden: true };
  } finally { rmSync(temporary, { recursive: true, force: true }); }
}
const invoked = process.argv[1] === undefined ? undefined : pathToFileURL(process.argv[1]).href;
if (invoked === import.meta.url) {
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const result = verifyWasmParity(root);
  console.log(`OK: ${result.tests} Node WASM test against native golden in isolated workspace`);
}
