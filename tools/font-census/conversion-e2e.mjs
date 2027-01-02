import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { generateCorpus } from './generate.mjs';
function run(command, args, cwd) { return execFileSync(command, args, { cwd, encoding: 'utf8', stdio: 'pipe', maxBuffer: 16 * 1024 * 1024 }); }
export async function verifyConversionE2E(root) {
  run('npx', ['--yes', 'pnpm@9.12.0', 'build:wasm'], root);
  run('npx', ['--yes', 'pnpm@9.12.0', 'turbo', 'run', 'build', '--filter=./packages/*'], root);
  const temporary = mkdtempSync(join(tmpdir(), 'font-conversion-e2e-'));
  try {
    generateCorpus(join(root, 'test-fixtures/fonts/specs.json'), temporary);
    const cli = await import(pathToFileURL(join(root, 'packages/cli/dist/index.js')).href);
    const results = [];
    for (const format of ['docx', 'xlsx', 'pptx']) {
      const input = join(temporary, `${format}-mixed.${format}`);
      const output = join(temporary, `${format}-mixed.pdf`);
      const conversion = await cli.convertFile({ input, output, format: 'pdf', pdf: {} });
      const bytes = readFileSync(output);
      if (bytes.subarray(0, 5).toString() !== '%PDF-' || bytes.length < 1000) throw new Error(`${format}: invalid or empty PDF output`);
      const text = run('pdftotext', [output, '-'], root);
      if (!text.includes('Latin Arial') || !text.includes('Кириллица')) throw new Error(`${format}: PDF text layer lost synthetic text`);
      results.push({ format, bytes: bytes.length, ms: conversion.ms, textBytes: text.length });
    }
    return results;
  } finally { rmSync(temporary, { recursive: true, force: true }); }
}
const invoked = process.argv[1] === undefined ? undefined : pathToFileURL(process.argv[1]).href;
if (invoked === import.meta.url) {
  const root = fileURLToPath(new URL('../../', import.meta.url));
  const results = await verifyConversionE2E(root);
  for (const result of results) console.log(`OK: ${result.format} -> PDF ${result.bytes} bytes in ${result.ms} ms`);
}
