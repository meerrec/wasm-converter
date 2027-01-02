import { createHash } from 'node:crypto';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FontAssetDescriptor, FontRuntimeScope } from '../src/worker/font_runtime.js';
import { clearFontRuntimeByteCache, createFontRuntime, detectFontRuntimeCapabilities, fontAssetCacheKey } from '../src/worker/font_runtime.js';

class FakeFace {
  static failNext = false;
  status = 'unloaded';
  constructor(readonly family: string, readonly source: BufferSource, readonly descriptors: FontFaceDescriptors) {}
  async load(): Promise<FontFace> {
    if (FakeFace.failNext) { FakeFace.failNext = false; throw new Error('face parse failed'); }
    this.status = 'loaded';
    return this as unknown as FontFace;
  }
}
function fakeScope(withFonts = true) {
  const fonts = new Set<FakeFace>();
  const scope = (withFonts ? { fonts, FontFace: FakeFace, OffscreenCanvas: class {} } : {}) as unknown as FontRuntimeScope;
  return { scope, fonts };
}
function response(bytes: Uint8Array): Response { return new Response(bytes.slice().buffer as ArrayBuffer, { status: 200 }); }
function hash(bytes: Uint8Array): string { return createHash('sha256').update(bytes).digest('hex'); }
const TTF = new Uint8Array([0, 1, 0, 0, 4, 5, 6, 7]);
function asset(id = 'carlito-regular', bytes = TTF, url = `https://assets.test/${id}`): FontAssetDescriptor {
  return { assetId: id, family: 'Carlito', url, weight: 400, style: 'normal', stretch: 'normal', sha256: hash(bytes), format: 'ttf' };
}
function fetchOf(...responses: Array<Response | Error>): typeof fetch {
  const mock = vi.fn();
  for (const value of responses) {
    if (value instanceof Error) mock.mockRejectedValueOnce(value); else mock.mockResolvedValueOnce(value);
  }
  return mock as unknown as typeof fetch;
}
beforeEach(() => { clearFontRuntimeByteCache(); FakeFace.failNext = false; });

describe('A06 capabilities and integrity', () => {
  it('reports actual scope capabilities', () => {
    const { scope } = fakeScope();
    expect(detectFontRuntimeCapabilities(scope)).toEqual({ fontFaceSet: true, fontFace: true, offscreenCanvas: true, webCrypto: true });
    expect(detectFontRuntimeCapabilities({}).fontFaceSet).toBe(false);
  });
  it('includes face descriptors and integrity in the cache key', () => {
    const base = asset();
    expect(fontAssetCacheKey(base)).toContain(base.sha256);
    expect(fontAssetCacheKey({ ...base, weight: 700 })).not.toBe(fontAssetCacheKey(base));
    expect(fontAssetCacheKey({ ...base, sha256: '0'.repeat(64) })).not.toBe(fontAssetCacheKey(base));
  });
  it('rejects SHA and sfnt format mismatches without registration', async () => {
    const { scope, fonts } = fakeScope();
    const runtime = createFontRuntime({ scope, fetch: fetchOf(response(TTF)) });
    const wrongHash = { ...asset(), sha256: '0'.repeat(64) };
    const hashResult = await runtime.loadAssets([wrongHash]);
    expect(hashResult[0]?.error?.code).toBe('integrity-failed');
    const wrongBytes = new TextEncoder().encode('not-a-font');
    const wrongFormat = asset('bad-format', wrongBytes);
    const formatRuntime = createFontRuntime({ scope, fetch: fetchOf(response(wrongBytes)) });
    const formatResult = await formatRuntime.loadAssets([wrongFormat]);
    expect(formatResult[0]?.error?.code).toBe('integrity-failed');
    expect(fonts.size).toBe(0);
  });
  it('returns unsupported-capability before trying to construct a face', async () => {
    const runtime = createFontRuntime({ scope: {}, fetch: fetchOf(response(TTF)) });
    const result = await runtime.loadAssets([asset()]);
    expect(result[0]?.error?.code).toBe('unsupported-capability');
    expect(result[0]?.status).toBe('failed');
  });
});

describe('A06 shared bytes and per-worker ownership', () => {
  it('deduplicates bytes but registers independent FontFace objects', async () => {
    const first = fakeScope(); const second = fakeScope();
    const fetchMock = fetchOf(response(TTF));
    const one = createFontRuntime({ scope: first.scope, fetch: fetchMock });
    const two = createFontRuntime({ scope: second.scope, fetch: fetchMock });
    const cold = await one.loadAssets([asset(), asset()]);
    const warm = await two.loadAssets([asset()]);
    expect(cold).toHaveLength(1);
    expect(cold[0]?.cached).toBe(false);
    expect(warm[0]?.cached).toBe(true);
    expect(first.fonts.size).toBe(1);
    expect(second.fonts.size).toBe(1);
    expect([...first.fonts][0]).not.toBe([...second.fonts][0]);
    expect(one.stats().retainedBytes).toBe(TTF.length);
    expect(two.stats().retainedBytes).toBe(TTF.length);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
  it('evicts rejected byte promises so a later call can succeed', async () => {
    const { scope, fonts } = fakeScope();
    const fetchMock = fetchOf(new Error('network down'), response(TTF));
    const runtime = createFontRuntime({ scope, fetch: fetchMock });
    const failed = await runtime.loadAssets([asset()]);
    expect(failed[0]?.error?.code).toBe('load-failed');
    const loaded = await runtime.loadAssets([asset()]);
    expect(loaded[0]?.status).toBe('loaded');
    expect(fonts.size).toBe(1);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
  it('dispose removes only this runtime faces and is idempotent', async () => {
    const first = fakeScope(); const second = fakeScope();
    const fetchMock = fetchOf(response(TTF));
    const one = createFontRuntime({ scope: first.scope, fetch: fetchMock });
    const two = createFontRuntime({ scope: second.scope, fetch: fetchMock });
    await one.loadAssets([asset()]); await two.loadAssets([asset()]);
    one.dispose(); one.dispose();
    expect(first.fonts.size).toBe(0);
    expect(second.fonts.size).toBe(1);
    expect(one.stats()).toEqual({ registeredFaces: 0, retainedBytes: 0, disposed: true });
    await expect(one.loadAssets([asset()])).rejects.toMatchObject({ code: 'disposed' });
  });
  it('keeps the previous working face when a replacement fails to parse', async () => {
    const { scope, fonts } = fakeScope();
    const fetchMock = fetchOf(response(TTF), response(new Uint8Array([0, 1, 0, 0, 9, 9])));
    const runtime = createFontRuntime({ scope, fetch: fetchMock });
    await runtime.loadAssets([asset()]);
    const previous = [...fonts][0];
    FakeFace.failNext = true;
    const replacementBytes = new Uint8Array([0, 1, 0, 0, 9, 9]);
    const result = await runtime.loadAssets([asset('carlito-regular', replacementBytes, 'https://assets.test/next')]);
    expect(result[0]?.status).toBe('failed');
    expect([...fonts][0]).toBe(previous);
    expect(runtime.stats().registeredFaces).toBe(1);
  });
});

describe('A06 cancellation', () => {
  it('abort rejects the caller without registering the shared font', async () => {
    const { scope, fonts } = fakeScope();
    const runtime = createFontRuntime({ scope, fetch: fetchOf(response(TTF)) });
    const controller = new AbortController(); controller.abort();
    await expect(runtime.loadAssets([asset()], { signal: controller.signal })).rejects.toMatchObject({ name: 'AbortError' });
    expect(fonts.size).toBe(0);
    expect(runtime.stats().registeredFaces).toBe(0);
  });
});
