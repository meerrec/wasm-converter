import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fontPlanHash } from '../src/font_contract.js';
import { kernelFontRequests, loadGeneratedManifest, loadResolvedPlanAssets, resolveGeneratedFontPlan, runKernelSlice } from '../src/font_plan.js';
import type { FontRuntimeScope } from '../src/worker/font_runtime.js';
import { clearFontRuntimeByteCache } from '../src/worker/font_runtime.js';
const root = fileURLToPath(new URL('../../../', import.meta.url));
const manifestPath = `${root}packages/fonts/assets/generated/assets.json`;
const PLAN_GOLDEN = [
  '85ec34ed4557c76877b6403bc31ebdd12c5053a701ffd3e2f64bb2b44967bb5e',
  'eb96d628ffb42fbbc1bdfceb7185e3529bdc4a95f586a84c978ae8cb9949542e',
  '8bf62469590b8e4a7f6c9a58d82290a2160070730c93f6d973ed2c14f10e384d',
] as const;
class FakeFace {
  constructor(readonly family: string, readonly source: BufferSource, readonly descriptors: FontFaceDescriptors) {}
  async load(): Promise<FontFace> { return this as unknown as FontFace; }
}
function scope() {
  const fonts = new Set<FakeFace>();
  return { fonts, scope: { fonts, FontFace: FakeFace, OffscreenCanvas: class {} } as unknown as FontRuntimeScope };
}
function response(bytes: Uint8Array, status = 200): Response { return new Response(bytes.slice().buffer as ArrayBuffer, { status }); }
function manifestFetch(custom?: Uint8Array): typeof fetch {
  return vi.fn(() => Promise.resolve(response(custom ?? readFileSync(manifestPath)))) as unknown as typeof fetch;
}
function assetFetch(failAsset?: string): typeof fetch {
  return vi.fn((input: string | URL | Request) => {
    const url = new URL(String(input));
    if (failAsset !== undefined && url.href.includes(failAsset)) return Promise.resolve(response(new Uint8Array(), 404));
    return Promise.resolve(response(readFileSync(fileURLToPath(url))));
  }) as unknown as typeof fetch;
}
beforeEach(() => clearFontRuntimeByteCache());
describe('A07 generated manifest and cross-language FontPlan', () => {
  it('verifies the generated manifest and matches all three Rust plan hashes', async () => {
    const loaded = await loadGeneratedManifest(manifestFetch());
    const requests = kernelFontRequests();
    expect(requests.map((request) => request.source.format)).toEqual(['docx', 'xlsx', 'pptx']);
    for (let index = 0; index < requests.length; index += 1) {
      const resolved = resolveGeneratedFontPlan(loaded, [requests[index]!]);
      expect(resolved.plan.missing).toEqual([]);
      expect(resolved.plan.warnings).toEqual([]);
      expect(await fontPlanHash(resolved.plan)).toBe(PLAN_GOLDEN[index]);
      expect(resolved.plan.entries[0]?.faces[0]?.status).toBe('pending');
    }
  });
  it('rejects a manifest hash mismatch before document processing', async () => {
    const parsed = JSON.parse(readFileSync(manifestPath, 'utf8')); parsed.manifestHash = '0'.repeat(64);
    await expect(loadGeneratedManifest(manifestFetch(new TextEncoder().encode(JSON.stringify(parsed))))).rejects.toMatchObject({ code: 'manifest-mismatch' });
  });
  it('keeps unknown families out of the asset list with an exact diagnostic', async () => {
    const loaded = await loadGeneratedManifest(manifestFetch());
    const unknown = { ...kernelFontRequests()[0]!, selector: { type: 'named' as const, name: 'Nirmala UI' } };
    const resolved = resolveGeneratedFontPlan(loaded, [unknown]);
    expect(resolved.assets).toEqual([]);
    expect(resolved.plan.missing[0]?.code).toBe('unknown-family');
    expect(resolved.plan.entries[0]?.faces).toEqual([]);
  });
});
describe('A07 real Carlito assets and worker runtime', () => {
  it('runs Pages/Sheets/Slides cold and warm without duplicate downloads or faces', async () => {
    const fake = scope(); const assets = assetFetch();
    const result = await runKernelSlice({ manifestFetch: manifestFetch(), assetFetch: assets, scope: fake.scope });
    expect(result.plan.entries).toHaveLength(3);
    expect(result.plan.entries.every((entry) => entry.faces[0]?.status === 'loaded')).toBe(true);
    expect(result.stats).toEqual({ registeredFaces: 3, retainedBytes: 269180, disposed: false });
    expect(assets).toHaveBeenCalledTimes(3);
    const warm = await loadResolvedPlanAssets(result.resolved, result.runtime);
    expect(warm.entries.every((entry) => entry.faces[0]?.status === 'loaded')).toBe(true);
    expect(result.runtime.stats()).toEqual({ registeredFaces: 3, retainedBytes: 269180, disposed: false });
    expect(fake.fonts.size).toBe(3);
    expect(assets).toHaveBeenCalledTimes(3);
    result.runtime.dispose();
    expect(result.runtime.stats()).toEqual({ registeredFaces: 0, retainedBytes: 0, disposed: true });
  });
  it('shares bytes with a second runtime but keeps independent FontFace ownership', async () => {
    const first = scope(); const second = scope(); const assets = assetFetch();
    const one = await runKernelSlice({ manifestFetch: manifestFetch(), assetFetch: assets, scope: first.scope });
    const two = await runKernelSlice({ manifestFetch: manifestFetch(), assetFetch: assets, scope: second.scope });
    expect(assets).toHaveBeenCalledTimes(3);
    expect(first.fonts.size).toBe(3); expect(second.fonts.size).toBe(3);
    expect([...first.fonts][0]).not.toBe([...second.fonts][0]);
    one.runtime.dispose();
    expect(first.fonts.size).toBe(0); expect(second.fonts.size).toBe(3);
    two.runtime.dispose();
  });
  it('marks only the failed face and preserves actionable load diagnostics', async () => {
    const fake = scope();
    const result = await runKernelSlice({ manifestFetch: manifestFetch(), assetFetch: assetFetch('carlito-bold-subset.ttf'), scope: fake.scope });
    expect(result.plan.entries[0]?.faces[0]?.status).toBe('loaded');
    expect(result.plan.entries[1]?.faces[0]?.status).toBe('failed');
    expect(result.plan.entries[2]?.faces[0]?.status).toBe('loaded');
    expect(result.plan.warnings.some((warning) => warning.code === 'load-failed' && warning.requestId === 'request-sheet')).toBe(true);
    expect(result.stats.registeredFaces).toBe(2);
  });
});
