import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

import { readRecords, wideString, xlsbText } from '../biff12.mjs';
import { censusCorpus, codePointRanges } from '../census.mjs';
import { buildCorpus, generateCorpus, loadSpecs, sha256 } from '../generate.mjs';
import { verifyGolden } from '../verify.mjs';
import { readZip, writeZip } from '../zip.mjs';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const specsPath = `${root}test-fixtures/fonts/specs.json`;

test('stored ZIP is deterministic, bounded and CRC checked', () => {
  const entries = [
    { name: 'mimetype', data: Buffer.from('application/test') },
    { name: 'nested/content.xml', data: Buffer.from('<x>Кириллица 😀</x>') },
  ];
  const first = writeZip(entries);
  const second = writeZip(entries);
  assert.equal(first.equals(second), true);
  const zip = readZip(first);
  assert.deepEqual(zip.names(), ['mimetype', 'nested/content.xml']);
  assert.equal(zip.text('nested/content.xml'), '<x>Кириллица 😀</x>');
  const corrupted = Buffer.from(first);
  corrupted[40] ^= 0xff;
  assert.throws(() => readZip(corrupted), /integrity|invalid|truncated/);
  assert.throws(() => writeZip([{ name: '../escape', data: Buffer.alloc(0) }]), /unsafe ZIP entry/);
});

test('BIFF12 writer emits parseable records and shared strings', () => {
  const specs = loadSpecs(specsPath);
  const fixture = buildCorpus(specs).find((entry) => entry.format === 'xlsb');
  const zip = readZip(fixture.data);
  const records = readRecords(zip.read('xl/workbook.bin'));
  assert.deepEqual(records.map((entry) => entry.id), [131, 153, 143, 156, 144, 132]);
  const text = xlsbText(zip.read('xl/sharedStrings.bin'));
  assert.deepEqual(text, specs.texts);
  assert.equal(wideString('😀').length, 8);
});

test('Unicode ranges include supplementary planes without duplicate points', () => {
  const ranges = codePointRanges('AAAB😀😀𐀀');
  assert.deepEqual(ranges[0], [65, 66]);
  assert.ok(ranges.some(([start, end]) => start === 0x1f600 && end === 0x1f600));
  assert.ok(ranges.some(([start, end]) => start === 0x10000 && end === 0x10000));
});

test('all seven generated packages satisfy their structural contracts', () => {
  const specs = loadSpecs(specsPath);
  const corpus = buildCorpus(specs);
  assert.equal(corpus.length, 7);
  assert.ok(corpus.every((fixture) => fixture.bytes < 16 * 1024));
  for (const fixture of corpus) {
    const zip = readZip(fixture.data);
    assert.equal(sha256(fixture.data), fixture.sha256);
    if (['odt', 'ods', 'odp'].includes(fixture.format)) {
      assert.equal(zip.names()[0], 'mimetype');
      assert.ok(zip.has('META-INF/manifest.xml'));
    }
    if (fixture.format === 'xlsb') assert.ok(zip.has('xl/styles.bin'));
  }
});

test('A03 golden generation and census are idempotent', () => {
  const result = verifyGolden(root);
  assert.deepEqual(result, { fixtures: 7, families: 10, unverified: 7, idempotent: true });
  const temporary = mkdtempSync(join(tmpdir(), 'font-census-test-'));
  let census;
  try {
    generateCorpus(specsPath, temporary);
    census = censusCorpus(specsPath, temporary, `${root}packages/fonts/policy/catalog-v1.json`);
  } finally {
    rmSync(temporary, { recursive: true, force: true });
  }
  const docx = census.fixtures.find((fixture) => fixture.id === 'docx-mixed');
  assert.equal(docx.families.find((entry) => entry.family === 'Aptos').status, 'unsupported');
  assert.equal(docx.families.find((entry) => entry.family === 'Aptos Display').status, 'unknown');
  assert.equal(docx.families.find((entry) => entry.family === 'Nirmala UI').status, 'unknown');
  const xlsb = census.fixtures.find((fixture) => fixture.id === 'xlsb-default-font');
  assert.equal(xlsb.families[0].family, 'Calibri');
  assert.match(xlsb.warnings[0], /BrtFont is not implemented/);
});
