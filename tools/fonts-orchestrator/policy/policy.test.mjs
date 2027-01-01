import assert from 'node:assert/strict';
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

import { validatePolicy } from './validate-policy.mjs';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const policyFiles = [
  'catalog-v1.json',
  'license-policy.json',
  'provenance-policy.json',
  'embedded-policy.json',
  'budgets-v1.json',
];
const carlitoFiles = [
  'carlito-subset.ttf',
  'carlito-bold-subset.ttf',
  'carlito-italic-subset.ttf',
  'carlito-bolditalic-subset.ttf',
];

function fixture(mutate) {
  const target = mkdtempSync(join(tmpdir(), 'fonts-policy-'));
  mkdirSync(join(target, 'packages/fonts/policy'), { recursive: true });
  mkdirSync(join(target, 'packages/fonts/dist'), { recursive: true });
  mkdirSync(join(target, 'packages/fonts/fonts'), { recursive: true });
  mkdirSync(join(target, 'docs/analysis'), { recursive: true });
  for (const file of policyFiles) {
    cpSync(join(root, 'packages/fonts/policy', file), join(target, 'packages/fonts/policy', file));
  }
  cpSync(join(root, 'packages/fonts/dist/index.js'), join(target, 'packages/fonts/dist/index.js'));
  cpSync(
    join(root, 'docs/analysis/fonts-universal-baseline-2027-01-02.json'),
    join(target, 'docs/analysis/fonts-universal-baseline-2027-01-02.json'),
  );
  for (const file of carlitoFiles) {
    cpSync(join(root, 'packages/fonts/fonts', file), join(target, 'packages/fonts/fonts', file));
  }
  mutate?.(target);
  return target;
}

test('accepted A01 policies match the actual FONTS manifest and A00 baseline', async () => {
  const result = await validatePolicy(root);
  assert.equal(result.policies, 5);
  assert.equal(result.selectors, 24);
  assert.equal(result.sourceFamilies, 23);
  assert.equal(result.carlitoBytes, 377616);
  const catalog = JSON.parse(readFileSync(join(root, 'packages/fonts/policy/catalog-v1.json'), 'utf8'));
  assert.equal(catalog.families.some((entry) => entry.verification === 'verified'), false);
  assert.equal(catalog.unsupported[0].selector, 'Aptos');
});

test('duplicate catalog selectors are rejected', async () => {
  const target = fixture((directory) => {
    const path = join(directory, 'packages/fonts/policy/catalog-v1.json');
    const catalog = JSON.parse(readFileSync(path, 'utf8'));
    catalog.families.push(structuredClone(catalog.families[0]));
    writeFileSync(path, JSON.stringify(catalog));
  });
  try {
    await assert.rejects(validatePolicy(target), /duplicate/);
  } finally {
    rmSync(target, { recursive: true, force: true });
  }
});

test('unclassified substitutes and verified promotion are rejected', async () => {
  const missingLicense = fixture((directory) => {
    const path = join(directory, 'packages/fonts/policy/license-policy.json');
    const policy = JSON.parse(readFileSync(path, 'utf8'));
    policy.currentAssets['SIL-OFL-1.1'] = policy.currentAssets['SIL-OFL-1.1']
      .filter((family) => family !== 'Carlito');
    writeFileSync(path, JSON.stringify(policy));
  });
  try {
    await assert.rejects(validatePolicy(missingLicense), /license classification/);
  } finally {
    rmSync(missingLicense, { recursive: true, force: true });
  }

  const promoted = fixture((directory) => {
    const path = join(directory, 'packages/fonts/policy/catalog-v1.json');
    const catalog = JSON.parse(readFileSync(path, 'utf8'));
    catalog.families[0].verification = 'verified';
    writeFileSync(path, JSON.stringify(catalog));
  });
  try {
    await assert.rejects(validatePolicy(promoted), /cannot grant universal verified/);
  } finally {
    rmSync(promoted, { recursive: true, force: true });
  }
});
