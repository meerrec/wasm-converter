import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { entriesFor } from './templates.mjs';
import { writeZip } from './zip.mjs';

export function sha256(input) {
  return createHash('sha256').update(input).digest('hex');
}

function atomicWrite(path, bytes) {
  writeFileSync(`${path}.tmp`, bytes);
  renameSync(`${path}.tmp`, path);
}

export function loadSpecs(path) {
  const specs = JSON.parse(readFileSync(path, 'utf8'));
  if (specs.schemaVersion !== 1 || specs.generatorVersion !== 1) throw new Error('unsupported font corpus specs');
  if (!Array.isArray(specs.texts) || specs.texts.length === 0 || !Array.isArray(specs.fixtures)) {
    throw new Error('invalid font corpus texts or fixtures');
  }
  const ids = new Set();
  const files = new Set();
  for (const fixture of specs.fixtures) {
    if (ids.has(fixture.id) || files.has(fixture.file)) throw new Error(`duplicate fixture: ${fixture.id}`);
    if (!/^[a-z0-9-]+\.[a-z0-9]+$/.test(fixture.file)) throw new Error(`unsafe fixture file: ${fixture.file}`);
    ids.add(fixture.id);
    files.add(fixture.file);
  }
  return specs;
}

export function buildCorpus(specs) {
  return specs.fixtures.map((fixture) => {
    const bytes = writeZip(entriesFor({ ...fixture, texts: specs.texts }));
    return {
      id: fixture.id,
      format: fixture.format,
      file: fixture.file,
      bytes: bytes.length,
      sha256: sha256(bytes),
      data: bytes,
    };
  });
}

export function generateCorpus(specsPath, outDir) {
  const specs = loadSpecs(specsPath);
  const built = buildCorpus(specs);
  mkdirSync(outDir, { recursive: true });
  for (const fixture of built) atomicWrite(join(outDir, fixture.file), fixture.data);
  const manifest = {
    schemaVersion: 1,
    generatorVersion: specs.generatorVersion,
    compression: specs.compression,
    timestamp: specs.timestamp,
    fixtures: built.map(({ data, ...fixture }) => fixture),
  };
  atomicWrite(join(outDir, 'manifest.json'), Buffer.from(`${JSON.stringify(manifest, null, 2)}\n`));
  return manifest;
}
