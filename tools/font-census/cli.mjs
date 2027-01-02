#!/usr/bin/env node
import { writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

import { censusCorpus } from './census.mjs';
import { generateCorpus } from './generate.mjs';
import { updateGolden, verifyGolden } from './verify.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const output = join(root, 'target/font-fixtures');
const specs = join(root, 'test-fixtures/fonts/specs.json');
const catalog = join(root, 'packages/fonts/policy/catalog-v1.json');
const [command = 'verify'] = process.argv.slice(2);

switch (command) {
  case 'generate': {
    const manifest = generateCorpus(specs, output);
    console.log(`Generated ${manifest.fixtures.length} deterministic fixtures in ${output}`);
    break;
  }
  case 'census': {
    generateCorpus(specs, output);
    const census = censusCorpus(specs, output, catalog);
    writeFileSync(join(output, 'census.json'), `${JSON.stringify(census, null, 2)}\n`);
    console.log(`Census: ${census.fixtures.length} fixtures, ${census.summary.families.length} families`);
    break;
  }
  case 'verify': {
    const result = verifyGolden(root);
    console.log(`OK: ${result.fixtures} fixtures, ${result.families} families, ${result.unverified} explicitly unverified`);
    console.log('Generation and census are deterministic; golden files match');
    break;
  }
  case 'update-golden': {
    const result = updateGolden(root);
    console.log(`Updated A03 golden files: ${result.fixtures} fixtures, ${result.families} families`);
    break;
  }
  default:
    throw new Error('usage: node tools/font-census/cli.mjs <generate|census|verify|update-golden>');
}
