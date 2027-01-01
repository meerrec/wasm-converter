import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { censusCorpus } from '../tools/font-census/census.mjs';
import { generateCorpus } from '../tools/font-census/generate.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));
const output = join(root, 'target/font-fixtures');
const manifest = generateCorpus(join(root, 'test-fixtures/fonts/specs.json'), output);
const census = censusCorpus(
  join(root, 'test-fixtures/fonts/specs.json'),
  output,
  join(root, 'packages/fonts/policy/catalog-v1.json'),
);
writeFileSync(join(output, 'census.json'), `${JSON.stringify(census, null, 2)}\n`);
console.log(`Generated ${manifest.fixtures.length} font fixtures and census for ${census.summary.families.length} families`);
