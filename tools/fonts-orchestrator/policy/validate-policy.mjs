#!/usr/bin/env node
import { readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const POLICY_FILES = [
  'catalog-v1.json',
  'license-policy.json',
  'provenance-policy.json',
  'embedded-policy.json',
  'budgets-v1.json',
];

function fail(message) {
  throw new Error(`fonts-policy: ${message}`);
}

function readJson(path) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

function unique(values, label) {
  if (new Set(values).size !== values.length) fail(`${label} contains duplicates`);
}

function lowerMap(values, label) {
  const result = new Map();
  for (const value of values) {
    const key = value.toLocaleLowerCase('en-US');
    if (result.has(key)) fail(`${label} has a case-insensitive duplicate: ${value}`);
    result.set(key, value);
  }
  return result;
}

export async function validatePolicy(root) {
  const policyDir = join(root, 'packages/fonts/policy');
  const policies = Object.fromEntries(POLICY_FILES.map((file) => [file, readJson(join(policyDir, file))]));
  const catalog = policies['catalog-v1.json'];
  const licenses = policies['license-policy.json'];
  const provenance = policies['provenance-policy.json'];
  const embedded = policies['embedded-policy.json'];
  const budgets = policies['budgets-v1.json'];

  if (catalog.catalogVersion !== 1 || catalog.status !== 'accepted-initial') fail('unsupported catalog');
  if (!Array.isArray(catalog.families) || catalog.families.length === 0) fail('catalog families are empty');
  const selectors = lowerMap(catalog.families.map((entry) => entry.selector), 'catalog selectors');
  const unsupported = lowerMap((catalog.unsupported ?? []).map((entry) => entry.selector), 'unsupported selectors');
  for (const key of unsupported.keys()) {
    if (selectors.has(key)) fail(`selector is both active and unsupported: ${unsupported.get(key)}`);
  }
  const allowedStatuses = new Set(['partial', 'unverified', 'verified', 'quarantined']);
  const allowedKinds = new Set(['bundled', 'metric', 'stylistic', 'symbol']);
  for (const entry of catalog.families) {
    if (!allowedKinds.has(entry.kind)) fail(`${entry.selector}: invalid kind`);
    if (!allowedStatuses.has(entry.verification)) fail(`${entry.selector}: invalid verification`);
    if (entry.verification === 'verified') fail(`${entry.selector}: A01 cannot grant universal verified status`);
    if (!Array.isArray(entry.faces) || entry.faces.length === 0) fail(`${entry.selector}: faces are empty`);
    unique(entry.faces, `${entry.selector} faces`);
    if (!Array.isArray(entry.scenarios) || entry.scenarios.length === 0) fail(`${entry.selector}: scenarios are empty`);
    if (!Array.isArray(entry.limitations)) fail(`${entry.selector}: limitations must be an array`);
  }

  const manifestPath = join(root, 'packages/fonts/dist/index.js');
  let manifest;
  try {
    manifest = await import(pathToFileURL(manifestPath).href);
  } catch (error) {
    fail(`cannot import ${manifestPath}; run pnpm --filter @meerrec/fonts build first (${error.message})`);
  }
  const sourceFamilies = [...new Set(manifest.FONTS.map((asset) => asset.family))];
  const catalogSourceFamilies = catalog.families.map((entry) => entry.selector).filter((name) => name !== 'Calibri');
  const expected = lowerMap(sourceFamilies, 'FONTS families');
  const actual = lowerMap(catalogSourceFamilies, 'catalog source families');
  for (const key of new Set([...expected.keys(), ...actual.keys()])) {
    if (!expected.has(key) || !actual.has(key)) {
      fail(`catalog/FONTS family mismatch: ${expected.get(key) ?? actual.get(key)}`);
    }
  }
  for (const entry of catalog.families) {
    const sourceFamily = entry.selector === 'Calibri' ? 'Carlito' : entry.selector;
    for (const face of entry.faces) {
      const asset = manifest.fontAsset(sourceFamily, face);
      if (asset === undefined) fail(`${entry.selector}: missing ${face} asset in FONTS`);
      if (asset.substitute !== entry.substitute) fail(`${entry.selector}: substitute mismatch for ${face}`);
      if (entry.kind === 'metric' && !asset.metricCompatible) fail(`${entry.selector}: metric kind conflicts with FONTS`);
      if (entry.kind === 'stylistic' && asset.metricCompatible) fail(`${entry.selector}: stylistic kind conflicts with FONTS`);
    }
  }

  const substitutes = [...new Set(manifest.FONTS.map((asset) => asset.substitute))];
  const licensedSubstitutes = Object.values(licenses.currentAssets).flat();
  unique(licensedSubstitutes, 'license currentAssets');
  const licensed = lowerMap(licensedSubstitutes, 'licensed substitutes');
  for (const substitute of substitutes) {
    if (!licensed.has(substitute.toLocaleLowerCase('en-US'))) fail(`missing license classification: ${substitute}`);
  }
  for (const decision of [...licenses.allowlist, ...licenses.denylist]) {
    if (typeof decision.id !== 'string' || typeof decision.decision !== 'string') fail('invalid license decision');
  }
  if (!licenses.denylist.some((entry) => entry.id === 'unknown' && entry.decision === 'quarantine')) {
    fail('unknown licenses must be quarantined');
  }
  unique(provenance.requiredPerFace, 'requiredPerFace');
  for (const field of ['sourceSha256', 'sourceBytes', 'licenseSha256', 'derivation']) {
    if (!provenance.requiredPerFace.includes(field)) fail(`provenance requires ${field}`);
  }
  if (embedded.defaultDecision !== 'quarantine' || embedded.reembed.defaultDecision !== 'quarantine') {
    fail('embedded and reembed defaults must be quarantine');
  }

  const baseline = readJson(join(root, 'docs/analysis/fonts-universal-baseline-2027-01-02.json'));
  if (budgets.assets.sourceAssetDirectoryMaxBytes !== baseline.fontPackage.sourceAssetDirectory.bytes) {
    fail('asset no-growth ceiling differs from A00 baseline');
  }
  if (budgets.assets.npmTarballMaxBytes !== baseline.fontPackage.npmPack.bytes) {
    fail('tarball no-growth ceiling differs from A00 baseline');
  }
  if (budgets.manifest.coreEsmGzipMaxBytes !== baseline.fontPackage.dist.currentManifestBudgetGzipBytes) {
    fail('manifest budget differs from existing size-limit baseline');
  }
  const carlitoBytes = ['regular', 'bold', 'italic', 'bold-italic']
    .reduce((sum, face) => sum + statSync(join(root, 'packages/fonts/fonts', manifest.fontAsset('Carlito', face).file)).size, 0);
  if (carlitoBytes !== budgets.documentPayload.currentCarlitoFourFaceBytes) {
    fail(`Carlito four-face baseline mismatch: ${carlitoBytes}`);
  }
  if (budgets.documentPayload.latinFourFaceColdMaxBytes < carlitoBytes) fail('Latin payload budget is below baseline');
  const policyBytes = POLICY_FILES.reduce((sum, file) => sum + statSync(join(policyDir, file)).size, 0);
  if (policyBytes > budgets.manifest.policyMetadataRawMaxBytes) fail('policy metadata exceeds its own budget');

  return {
    policies: POLICY_FILES.length,
    selectors: catalog.families.length,
    sourceFamilies: sourceFamilies.length,
    licensedSubstitutes: substitutes.length,
    policyBytes,
    carlitoBytes,
  };
}

const invokedPath = process.argv[1] === undefined ? undefined : pathToFileURL(process.argv[1]).href;
if (invokedPath === import.meta.url) {
  const root = fileURLToPath(new URL('../../../', import.meta.url));
  const result = await validatePolicy(root);
  console.log(`OK: ${result.policies} policies, ${result.selectors} selectors, ${result.sourceFamilies} FONTS families`);
  console.log(`Policy bytes: ${result.policyBytes}; Carlito four faces: ${result.carlitoBytes}`);
}
