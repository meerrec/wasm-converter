import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { censusCorpus } from './census.mjs';
import { generateCorpus, sha256 } from './generate.mjs';

const canonical = (value) => `${JSON.stringify(value, null, 2)}\n`;

export function verifyGolden(root) {
  const specsPath = join(root, 'test-fixtures/fonts/specs.json');
  const catalogPath = join(root, 'packages/fonts/policy/catalog-v1.json');
  const first = mkdtempSync(join(tmpdir(), 'font-corpus-a-'));
  const second = mkdtempSync(join(tmpdir(), 'font-corpus-b-'));
  try {
    const manifestA = generateCorpus(specsPath, first);
    const manifestB = generateCorpus(specsPath, second);
    if (canonical(manifestA) !== canonical(manifestB)) throw new Error('font corpus generation is not idempotent');
    const censusA = censusCorpus(specsPath, first, catalogPath);
    const censusB = censusCorpus(specsPath, second, catalogPath);
    if (canonical(censusA) !== canonical(censusB)) throw new Error('font census is not deterministic');
    const expectedManifest = JSON.parse(readFileSync(join(root, 'test-fixtures/fonts/manifest.json'), 'utf8'));
    const expectedCensus = JSON.parse(readFileSync(join(root, 'test-fixtures/fonts/census-expected.json'), 'utf8'));
    if (canonical(manifestA) !== canonical(expectedManifest)) throw new Error('generated manifest differs from golden');
    if (sha256(canonical(censusA)) !== expectedCensus.censusSha256) throw new Error('census hash differs from golden');
    if (canonical(censusA.summary) !== canonical(expectedCensus.summary)) {
      throw new Error('census summary differs from golden');
    }
    const specs = JSON.parse(readFileSync(specsPath, 'utf8'));
    for (const spec of specs.fixtures) {
      const actual = censusA.fixtures.find((fixture) => fixture.id === spec.id);
      const families = actual.families.map((entry) => entry.family);
      if (canonical(families) !== canonical(spec.expectedFamilies)) {
        throw new Error(`${spec.id}: expected families differ: ${JSON.stringify(families)}`);
      }
      if (actual.families.some((entry) => entry.verification === 'verified')) {
        throw new Error(`${spec.id}: unexpected universal verified status`);
      }
    }
    return {
      fixtures: censusA.fixtures.length,
      families: censusA.summary.families.length,
      unverified: censusA.summary.unverifiedFixtures,
      idempotent: true,
    };
  } finally {
    rmSync(first, { recursive: true, force: true });
    rmSync(second, { recursive: true, force: true });
  }
}

export function updateGolden(root) {
  const output = join(root, 'target/font-fixtures');
  const manifest = generateCorpus(join(root, 'test-fixtures/fonts/specs.json'), output);
  const census = censusCorpus(
    join(root, 'test-fixtures/fonts/specs.json'),
    output,
    join(root, 'packages/fonts/policy/catalog-v1.json'),
  );
  writeFileSync(join(root, 'test-fixtures/fonts/manifest.json'), canonical(manifest));
  writeFileSync(join(root, 'test-fixtures/fonts/census-expected.json'), canonical({
    schemaVersion: 1,
    generatorVersion: census.generatorVersion,
    censusSha256: sha256(canonical(census)),
    summary: census.summary,
  }));
  writeFileSync(join(output, 'census.json'), canonical(census));
  return { fixtures: manifest.fixtures.length, families: census.summary.families.length };
}
