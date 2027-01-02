import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { manifestHash as contractManifestHash } from '../src/contracts.js';
import { downloadAsset, generateManifests, loadFragments, sha256, validateFragment, verifyAssets, verifyPackage } from '../scripts/pipeline.mjs';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const assetsRoot = join(root, 'packages/fonts/assets');
afterEach(() => vi.unstubAllGlobals());

describe('A04 generated assets and offline verification', () => {
  it('generates deterministic manifests with A02-compatible domain hash', async () => {
    const before = readFileSync(join(assetsRoot, 'generated/assets.json'), 'utf8');
    const generated = generateManifests(assetsRoot);
    const after = readFileSync(join(assetsRoot, 'generated/assets.json'), 'utf8');
    expect(after).toBe(before);
    const parsed = JSON.parse(after);
    const { manifestHash, ...base } = parsed;
    expect(manifestHash).toBe(generated.manifest.manifestHash);
    expect(await contractManifestHash(base)).toBe(manifestHash);
    expect(Buffer.byteLength(after)).toBeLessThan(524288);
  });

  it('verifies all current output bytes, sfnt formats, licenses and generated files offline', () => {
    expect(verifyAssets(root)).toEqual({
      fragments: 1, faces: 4, bytes: 377616, licenses: 1,
      manifestHash: '15769776b07248ca5f15aa6b17e6a01c14a621b9735da068010c0be195034dfc',
    });
  });

  it('keeps the npm tarball within the no-growth budget', () => {
    const result = verifyPackage(root);
    expect(result.bytes).toBe(16466588);
    expect(result.files).toBe(59);
  });
});

describe('A04 fragment security and provenance validation', () => {
  const fragment = loadFragments(assetsRoot)[0]!;
  const copy = () => structuredClone(fragment);

  it('rejects moving URLs, traversal, duplicate faces and invalid derivations', () => {
    expect(() => validateFragment({ ...copy(), faces: [copy().faces[0]!, copy().faces[0]!] })).toThrow(/duplicate/);
    const moving = copy(); moving.faces[0]!.sourceUrl = 'https://example.com/main/font.ttf';
    expect(() => validateFragment(moving)).toThrow(/moving or insecure URL/);
    const traversal = copy(); traversal.faces[0]!.path = '../font.ttf';
    expect(() => validateFragment(traversal)).toThrow(/unsafe path/);
    const invalid = copy(); invalid.faces[0]!.derivation.outputBytes = 0;
    expect(() => validateFragment(invalid)).toThrow(/invalid derivation/);
    const hash = copy(); hash.faces[0]!.derivation.sourceSha256 = '0'.repeat(64);
    expect(() => validateFragment(hash)).toThrow(/invalid derivation/);
  });

  it('requires quarantined verification when policy quarantines a candidate', () => {
    const candidate = copy(); candidate.policy = 'quarantine';
    expect(() => validateFragment(candidate)).toThrow(/requires quarantined verification/);
    candidate.verification.status = 'quarantined';
    expect(validateFragment(candidate)).toBe(candidate);
  });
});

describe('A04 Node downloader', () => {
  it('retries a recoverable response and verifies bytes and SHA-256', async () => {
    const bytes = new TextEncoder().encode('pinned-font');
    const fetchMock = vi.fn().mockResolvedValueOnce(new Response('failure', { status: 503 })).mockResolvedValueOnce(new Response(bytes, { status: 200 }));
    vi.stubGlobal('fetch', fetchMock);
    const directory = mkdtempSync(join(tmpdir(), 'font-download-'));
    try {
      const output = join(directory, 'font.ttf');
      const result = await downloadAsset('https://assets.test/font.ttf', output, { sha256: sha256(bytes), bytes: bytes.length, retries: 1, timeoutMs: 1000 });
      expect(result.attempts).toBe(2);
      expect(readFileSync(output)).toEqual(Buffer.from(bytes));
      expect(fetchMock).toHaveBeenCalledTimes(2);
    } finally { rmSync(directory, { recursive: true, force: true }); }
  });

  it('does not write a file after integrity failure', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(new Response('wrong', { status: 200 })));
    const directory = mkdtempSync(join(tmpdir(), 'font-download-bad-'));
    try {
      const output = join(directory, 'font.ttf');
      await expect(downloadAsset('https://assets.test/font.ttf', output, { sha256: '0'.repeat(64), retries: 0 })).rejects.toThrow(/SHA-256 mismatch/);
      expect(() => readFileSync(output)).toThrow(/ENOENT/);
    } finally { rmSync(directory, { recursive: true, force: true }); }
  });
});
