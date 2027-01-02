import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, renameSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const ID = /^[a-z0-9][a-z0-9._-]*$/;
const SHA256 = /^[0-9a-f]{64}$/;
const STATUSES = new Set(['metric', 'verified', 'partial', 'unverified', 'quarantined']);
const KINDS = new Set(['bundled', 'metric', 'stylistic', 'symbol']);
const SCENARIOS = new Set(['docx', 'xlsx', 'pptx', 'odt', 'ods', 'odp', 'xlsb', 'pdf-output', 'family-default']);
function fail(message) { throw new Error(`font-assets: ${message}`); }
export function sha256(value) { return createHash('sha256').update(value).digest('hex'); }
function compareUtf8(left, right) {
  const a = Buffer.from(left, 'utf8'); const b = Buffer.from(right, 'utf8');
  const length = Math.min(a.length, b.length);
  for (let index = 0; index < length; index += 1) if (a[index] !== b[index]) return a[index] - b[index];
  return a.length - b.length;
}
function canonical(value) {
  if (value === null || typeof value === 'boolean' || typeof value === 'string') return value;
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) fail('non-finite number');
    return Object.is(value, -0) ? 0 : value;
  }
  if (ArrayBuffer.isView(value)) return Array.from(value);
  if (Array.isArray(value)) return value.map(canonical);
  if (typeof value === 'object' && value !== null) {
    const output = {};
    for (const key of Object.keys(value).sort(compareUtf8)) if (value[key] !== undefined) output[key] = canonical(value[key]);
    return output;
  }
  fail(`unsupported canonical value ${typeof value}`);
}
export function canonicalJson(value) { return JSON.stringify(canonical(value)); }
export function manifestHash(manifest) { return sha256(`meerrec-font-manifest-v1\0${canonicalJson(manifest)}`); }
function safePath(path) {
  if (typeof path !== 'string' || path.length === 0 || path.startsWith('/') || path.includes('\\') || path.split('/').includes('..')) fail(`unsafe path ${path}`);
  return path;
}
function immutableUrl(value) {
  const url = new URL(value);
  if (url.protocol !== 'https:' || /\/(main|master|latest)(\/|$)/.test(url.pathname)) fail(`moving or insecure URL ${value}`);
  return value;
}
function validRanges(ranges) {
  if (!Array.isArray(ranges)) fail('Unicode ranges must be an array');
  for (const range of ranges) {
    if (!Array.isArray(range) || range.length !== 2 || !Number.isInteger(range[0]) || !Number.isInteger(range[1]) || range[0] < 0 || range[1] < range[0] || range[1] > 0x10ffff) fail('invalid Unicode range');
  }
}

export function validateFragment(fragment) {
  const required = ['schemaVersion', 'kind', 'assetId', 'family', 'substitute', 'license', 'faces', 'verification'];
  for (const key of required) if (fragment[key] === undefined) fail(`${fragment.assetId ?? 'fragment'}: missing ${key}`);
  if (fragment.schemaVersion !== 1 || !ID.test(fragment.assetId) || !KINDS.has(fragment.kind)) fail(`${fragment.assetId}: invalid header`);
  if (typeof fragment.family !== 'string' || !fragment.family || typeof fragment.substitute !== 'string' || !fragment.substitute) fail(`${fragment.assetId}: invalid family`);
  if (!['allow', 'quarantine'].includes(fragment.policy)) fail(`${fragment.assetId}: invalid policy`);
  if (fragment.aliases !== undefined && (!Array.isArray(fragment.aliases) || new Set(fragment.aliases).size !== fragment.aliases.length)) fail(`${fragment.assetId}: invalid aliases`);
  const license = fragment.license;
  if (!['SIL-OFL-1.1', 'Apache-2.0', 'Bitstream-Vera'].includes(license.id) || !SHA256.test(license.sha256)) fail(`${fragment.assetId}: invalid license`);
  immutableUrl(license.url); safePath(license.path);
  if (!Array.isArray(fragment.faces) || fragment.faces.length === 0) fail(`${fragment.assetId}: no faces`);
  const faceIds = new Set();
  for (const face of fragment.faces) {
    if (!ID.test(face.assetId) || faceIds.has(face.assetId)) fail(`${fragment.assetId}: duplicate/invalid face ${face.assetId}`);
    faceIds.add(face.assetId);
    for (const key of ['weight', 'style', 'stretch', 'format', 'path', 'sourceUrl', 'sourceRevision', 'sourceVersion', 'sourceSha256', 'sourceBytes', 'derivation']) if (face[key] === undefined) fail(`${face.assetId}: missing ${key}`);
    if (!Number.isInteger(face.weight) || face.weight < 1 || face.weight > 1000 || !['normal', 'italic', 'oblique'].includes(face.style) || !['ttf', 'otf', 'woff2'].includes(face.format) || !Number.isInteger(face.sourceBytes) || face.sourceBytes < 1 || !/^[0-9a-f]{40}$/.test(face.sourceRevision) || !SHA256.test(face.sourceSha256)) fail(`${face.assetId}: invalid face metadata`);
    immutableUrl(face.sourceUrl); safePath(face.path); validRanges(face.unicodeRanges ?? []);
    const derivation = face.derivation;
    if (typeof derivation.tool !== 'string' || !derivation.tool || typeof derivation.version !== 'string' || !derivation.version || typeof derivation.parameters !== 'object' || derivation.parameters === null || derivation.sourceSha256 !== face.sourceSha256 || !SHA256.test(derivation.outputSha256) || !Number.isInteger(derivation.outputBytes) || derivation.outputBytes < 1) fail(`${face.assetId}: invalid derivation`);
  }
  const verification = fragment.verification;
  if (!STATUSES.has(verification.status) || typeof verification.referenceVersion !== 'string' || !verification.referenceVersion || !Array.isArray(verification.faces) || verification.faces.length === 0 || !Array.isArray(verification.scenarios) || verification.scenarios.length === 0) fail(`${fragment.assetId}: invalid verification`);
  for (const id of verification.faces) if (!faceIds.has(id)) fail(`${fragment.assetId}: verification references unknown face ${id}`);
  for (const scenario of verification.scenarios) if (!SCENARIOS.has(scenario)) fail(`${fragment.assetId}: invalid scenario ${scenario}`);
  if (verification.ranges !== undefined) validRanges(verification.ranges);
  if (fragment.policy === 'quarantine' && verification.status !== 'quarantined') fail(`${fragment.assetId}: quarantine policy requires quarantined verification`);
  return fragment;
}

function jsonFiles(directory) {
  const output = [];
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) output.push(...jsonFiles(path));
    else if (entry.isFile() && entry.name.endsWith('.json')) output.push(path);
  }
  return output;
}
export function loadFragments(assetsRoot) {
  const fragments = [];
  for (const directory of ['families', 'substitutions']) {
    const path = join(assetsRoot, directory);
    if (!existsSync(path)) continue;
    for (const file of jsonFiles(path)) fragments.push(validateFragment(JSON.parse(readFileSync(file, 'utf8'))));
  }
  fragments.sort((left, right) => compareUtf8(left.assetId, right.assetId));
  const ids = new Set(); const faceIds = new Set(); const aliases = new Set();
  for (const fragment of fragments) {
    if (ids.has(fragment.assetId)) fail(`duplicate family ${fragment.assetId}`);
    ids.add(fragment.assetId);
    for (const name of [fragment.family, ...(fragment.aliases ?? [])]) {
      const key = name.toLocaleLowerCase('en-US');
      if (aliases.has(key)) fail(`duplicate family alias ${name}`);
      aliases.add(key);
    }
    for (const face of fragment.faces) {
      if (faceIds.has(face.assetId)) fail(`duplicate face ${face.assetId}`);
      faceIds.add(face.assetId);
    }
  }
  return fragments;
}

export function buildManifest(fragments) {
  const base = { schemaVersion: 1, generatorVersion: 1, families: fragments };
  return { ...base, manifestHash: manifestHash(base) };
}
function generatedFiles(manifest) {
  const pretty = JSON.stringify(manifest, null, 2);
  return {
    'assets.json': `${pretty}\n`,
    'manifest.ts': `// Generated by A04. Do not edit.\nexport const FONT_ASSETS_URL = new URL('assets.json', import.meta.url);\nexport const FONT_MANIFEST_HASH = ${JSON.stringify(manifest.manifestHash)} as const;\n`,
    'manifest.rs': `// Generated by A04. Do not edit.\npub(crate) const FONT_ASSETS_JSON: &str = include_str!("assets.json");\npub(crate) const FONT_MANIFEST_HASH: &str = ${JSON.stringify(manifest.manifestHash)};\n`,
    'notices.json': `${JSON.stringify(manifest.families.map((family) => ({ assetId: family.assetId, license: family.license })), null, 2)}\n`,
  };
}
function atomicWrite(path, content) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(`${path}.tmp`, content);
  renameSync(`${path}.tmp`, path);
}
export function generateManifests(assetsRoot) {
  const manifest = buildManifest(loadFragments(assetsRoot));
  const files = generatedFiles(manifest);
  const output = join(assetsRoot, 'generated');
  for (const [name, content] of Object.entries(files)) atomicWrite(join(output, name), content);
  return { manifest, files: Object.keys(files).length };
}

export function verifyLicenses(root) {
  const fragments = loadFragments(join(root, 'packages/fonts/assets'));
  let checked = 0;
  for (const fragment of fragments) {
    const license = fragment.license;
    const bytes = readFileSync(join(root, 'packages/fonts/fonts', license.path));
    if (sha256(bytes) !== license.sha256) fail(`${fragment.assetId}: license hash mismatch`);
    const normalized = bytes.toString('utf8').toLocaleLowerCase('en-US');
    if (license.id === 'SIL-OFL-1.1' && !normalized.includes('sil open font license')) fail(`${fragment.assetId}: OFL text mismatch`);
    if (license.id === 'Apache-2.0' && !normalized.includes('apache license')) fail(`${fragment.assetId}: Apache text mismatch`);
    if (license.id === 'Bitstream-Vera' && !normalized.includes('bitstream vera')) fail(`${fragment.assetId}: Vera notice missing`);
    checked += 1;
  }
  return { checked };
}

export function verifyAssets(root) {
  const assetsRoot = join(root, 'packages/fonts/assets');
  const manifest = buildManifest(loadFragments(assetsRoot));
  const generated = generatedFiles(manifest);
  for (const [name, expected] of Object.entries(generated)) {
    const actual = readFileSync(join(assetsRoot, 'generated', name), 'utf8');
    if (actual !== expected) fail(`generated/${name} is stale`);
  }
  let faces = 0; let bytesTotal = 0;
  for (const fragment of manifest.families) {
    if (fragment.policy === 'quarantine') continue;
    for (const face of fragment.faces) {
      const bytes = readFileSync(join(root, 'packages/fonts/fonts', face.path));
      if (bytes.length !== face.derivation.outputBytes || sha256(bytes) !== face.derivation.outputSha256) fail(`${face.assetId}: output integrity mismatch`);
      const tag = bytes.subarray(0, 4);
      const valid = (face.format === 'ttf' && ((tag[0] === 0 && tag[1] === 1 && tag[2] === 0 && tag[3] === 0) || tag.toString() === 'true')) || (face.format === 'otf' && tag.toString() === 'OTTO') || (face.format === 'woff2' && tag.toString() === 'wOF2');
      if (!valid) fail(`${face.assetId}: sfnt format mismatch`);
      faces += 1; bytesTotal += bytes.length;
    }
  }
  const license = verifyLicenses(root);
  return { fragments: manifest.families.length, faces, bytes: bytesTotal, licenses: license.checked, manifestHash: manifest.manifestHash };
}

async function fetchOnce(url, timeoutMs, maxBytes) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(new Error('font request timeout')), timeoutMs);
  try {
    const response = await fetch(url, { signal: controller.signal, redirect: 'follow' });
    if (!response.ok) {
      const error = new Error(`font request failed ${response.status}`);
      error.retryable = response.status === 429 || response.status >= 500;
      throw error;
    }
    const length = Number(response.headers.get('content-length') ?? 0);
    if (length > maxBytes) fail(`font exceeds ${maxBytes} bytes`);
    const reader = response.body.getReader(); const chunks = []; let total = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > maxBytes) { await reader.cancel(); fail(`font exceeds ${maxBytes} bytes`); }
      chunks.push(Buffer.from(value));
    }
    return Buffer.concat(chunks, total);
  } finally { clearTimeout(timer); }
}
export async function downloadAsset(url, output, options = {}) {
  immutableUrl(url);
  const timeoutMs = options.timeoutMs ?? 20_000; const retries = options.retries ?? 3;
  const maxBytes = options.maxBytes ?? 32 * 1024 * 1024;
  let lastError;
  for (let attempt = 0; attempt <= retries; attempt += 1) {
    try {
      const bytes = await fetchOnce(url, timeoutMs, maxBytes);
      if (options.sha256 !== undefined && sha256(bytes) !== options.sha256) fail('downloaded SHA-256 mismatch');
      if (options.bytes !== undefined && bytes.length !== options.bytes) fail('downloaded byte length mismatch');
      mkdirSync(dirname(output), { recursive: true });
      atomicWrite(output, bytes);
      return { bytes: bytes.length, sha256: sha256(bytes), attempts: attempt + 1 };
    } catch (error) {
      lastError = error;
      if (error.message.includes('mismatch') || error.retryable === false || attempt === retries) break;
      await new Promise((resolveDelay) => setTimeout(resolveDelay, 100 * 2 ** attempt));
    }
  }
  throw lastError;
}
export async function updateSources(root, output) {
  const fragments = loadFragments(join(root, 'packages/fonts/assets'));
  const results = [];
  for (const fragment of fragments) {
    for (const face of fragment.faces) results.push(await downloadAsset(face.sourceUrl, join(output, `${face.assetId}-source`), { sha256: face.sourceSha256, bytes: face.sourceBytes }));
    results.push(await downloadAsset(fragment.license.url, join(output, `${fragment.assetId}-license`), { sha256: fragment.license.sha256 }));
  }
  return results;
}

export function verifyPackage(root) {
  const budgets = JSON.parse(readFileSync(join(root, 'packages/fonts/policy/budgets-v1.json'), 'utf8'));
  const output = execFileSync('npm', ['pack', './packages/fonts', '--dry-run', '--json', '--ignore-scripts'], { cwd: root, encoding: 'utf8', maxBuffer: 4 * 1024 * 1024 });
  const report = JSON.parse(output)[0];
  const paths = report.files.map((file) => file.path);
  if (!paths.some((path) => /^fonts\/[^/]+\.ttf$/.test(path)) || !paths.some((path) => path.startsWith('dist/')) || !paths.includes('LICENSE') || !paths.includes('README.md')) fail('npm tarball is incomplete');
  if (report.size > budgets.assets.npmTarballMaxBytes) fail(`npm tarball exceeds budget: ${report.size}`);
  return { files: paths.length, bytes: report.size, unpackedBytes: report.unpackedSize };
}
