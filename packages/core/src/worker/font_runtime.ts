// Versioned font runtime A06. Production viewers подключаются в A07.

export interface FontAssetDescriptor {
  readonly assetId: string;
  readonly family: string;
  readonly url: string;
  readonly weight: 400 | 700;
  readonly style: 'normal' | 'italic';
  readonly stretch: string;
  readonly sha256: string;
  readonly format: 'ttf' | 'otf' | 'woff2';
  readonly unicodeRange?: string;
}
export interface FontRuntimeCapabilities {
  readonly fontFaceSet: boolean;
  readonly fontFace: boolean;
  readonly offscreenCanvas: boolean;
  readonly webCrypto: boolean;
}
export interface FontRuntimeScope {
  readonly fonts?: {
    add(face: FontFace): void;
    delete(face: FontFace): boolean;
    [Symbol.iterator](): Iterator<FontFace>;
  };
  readonly FontFace?: typeof FontFace;
  readonly OffscreenCanvas?: unknown;
}
export type FontLoadFailureCode = 'unsupported-capability' | 'integrity-failed' | 'load-failed' | 'disposed';
export interface FontRegistration {
  readonly assetId: string;
  readonly family: string;
  readonly internalFamily: string;
  readonly status: 'loaded' | 'failed';
  readonly bytes: number;
  readonly cached: boolean;
  readonly error?: { readonly code: FontLoadFailureCode; readonly message: string };
}
export interface FontRuntimeStats { readonly registeredFaces: number; readonly retainedBytes: number; readonly disposed: boolean }
export class FontRuntimeError extends Error {
  constructor(readonly code: FontLoadFailureCode, message: string) {
    super(message); this.name = 'FontRuntimeError';
  }
}
const byteCache = new Map<string, Promise<Uint8Array>>();
export function clearFontRuntimeByteCache(): void { byteCache.clear(); }
export function fontAssetCacheKey(asset: FontAssetDescriptor): string {
  return [asset.assetId, asset.weight, asset.style, asset.stretch, asset.sha256, asset.url].join('\u0000');
}
export function detectFontRuntimeCapabilities(scope: FontRuntimeScope = globalThis): FontRuntimeCapabilities {
  return {
    fontFaceSet: scope.fonts !== undefined,
    fontFace: scope.FontFace !== undefined,
    offscreenCanvas: scope.OffscreenCanvas !== undefined || globalThis.OffscreenCanvas !== undefined,
    webCrypto: globalThis.crypto?.subtle !== undefined,
  };
}
function abortReason(signal: AbortSignal): unknown { return signal.reason ?? new DOMException('Font loading aborted', 'AbortError'); }
function throwIfAborted(signal: AbortSignal | undefined): void { if (signal?.aborted === true) throw abortReason(signal); }
function waitWithSignal<T>(promise: Promise<T>, signal: AbortSignal | undefined): Promise<T> {
  if (signal === undefined) return promise;
  throwIfAborted(signal);
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => { signal.removeEventListener('abort', onAbort); reject(abortReason(signal)); };
    signal.addEventListener('abort', onAbort, { once: true });
    void promise.then(
      (value) => { signal.removeEventListener('abort', onAbort); resolve(value); },
      (error: unknown) => { signal.removeEventListener('abort', onAbort); reject(error); },
    );
  });
}
async function sha256Hex(bytes: Uint8Array): Promise<string> {
  if (globalThis.crypto?.subtle === undefined) throw new FontRuntimeError('unsupported-capability', 'WebCrypto SHA-256 is unavailable');
  const hash = await globalThis.crypto.subtle.digest('SHA-256', bytes as BufferSource);
  return Array.from(new Uint8Array(hash), (byte) => byte.toString(16).padStart(2, '0')).join('');
}
function assertFontFormat(asset: FontAssetDescriptor, bytes: Uint8Array): void {
  const tag = String.fromCharCode(...bytes.subarray(0, 4));
  const valid = (asset.format === 'ttf' && (tag === 'true' || (bytes[0] === 0 && bytes[1] === 1 && bytes[2] === 0 && bytes[3] === 0)))
    || (asset.format === 'otf' && tag === 'OTTO') || (asset.format === 'woff2' && tag === 'wOF2');
  if (!valid) throw new FontRuntimeError('integrity-failed', `${asset.assetId}: sfnt format mismatch`);
}
async function fetchVerified(asset: FontAssetDescriptor, fetchImpl: typeof fetch): Promise<Uint8Array> {
  let response: Response;
  try { response = await fetchImpl(asset.url); }
  catch (error) { throw new FontRuntimeError('load-failed', `${asset.assetId}: ${String(error)}`); }
  if (!response.ok) throw new FontRuntimeError('load-failed', `${asset.assetId}: HTTP ${response.status}`);
  const bytes = new Uint8Array(await response.arrayBuffer());
  if (await sha256Hex(bytes) !== asset.sha256) throw new FontRuntimeError('integrity-failed', `${asset.assetId}: SHA-256 mismatch`);
  assertFontFormat(asset, bytes);
  return bytes;
}
function sharedBytes(asset: FontAssetDescriptor, fetchImpl: typeof fetch): { promise: Promise<Uint8Array>; cached: boolean } {
  const key = fontAssetCacheKey(asset);
  const existing = byteCache.get(key);
  if (existing !== undefined) return { promise: existing, cached: true };
  const promise = fetchVerified(asset, fetchImpl);
  byteCache.set(key, promise);
  void promise.catch(() => { if (byteCache.get(key) === promise) byteCache.delete(key); });
  return { promise, cached: false };
}
export interface CreateFontRuntimeOptions { readonly scope?: FontRuntimeScope; readonly fetch?: typeof fetch }

export function createFontRuntime(options: CreateFontRuntimeOptions = {}) {
  const scope = options.scope ?? globalThis;
  const fetchImpl = options.fetch ?? globalThis.fetch.bind(globalThis);
  const registrations = new Map<string, { face: FontFace; bytes: number; internalFamily: string }>();
  const retainedBytes = new Map<string, number>();
  let disposed = false;
  function assertActive(): void { if (disposed) throw new FontRuntimeError('disposed', 'Font runtime is disposed'); }

  async function loadAssets(assets: readonly FontAssetDescriptor[], loadOptions: { readonly signal?: AbortSignal } = {}): Promise<FontRegistration[]> {
    assertActive();
    const capabilities = detectFontRuntimeCapabilities(scope);
    if (!capabilities.fontFace || !capabilities.fontFaceSet || !capabilities.webCrypto) {
      return assets.map((asset) => ({
        assetId: asset.assetId, family: asset.family, internalFamily: `__meerrec_${asset.assetId}`,
        status: 'failed' as const, bytes: 0, cached: false,
        error: { code: 'unsupported-capability' as const, message: 'FontFace, FontFaceSet and WebCrypto are required' },
      }));
    }
    const FaceCtor = scope.FontFace!;
    const fonts = scope.fonts!;
    const unique = [...new Map(assets.map((asset) => [fontAssetCacheKey(asset), asset])).values()];
    const pending = unique.map((asset) => { const shared = sharedBytes(asset, fetchImpl); return { asset, ...shared }; });
    const results: FontRegistration[] = [];
    for (const { asset, promise, cached } of pending) {
      throwIfAborted(loadOptions.signal);
      assertActive();
      const internalFamily = `__meerrec_${asset.assetId}`;
      try {
        const bytes = await waitWithSignal(promise, loadOptions.signal);
        throwIfAborted(loadOptions.signal);
        assertActive();
        const face = new FaceCtor(internalFamily, bytes.slice() as BufferSource, {
          weight: String(asset.weight), style: asset.style, stretch: asset.stretch,
          ...(asset.unicodeRange === undefined ? {} : { unicodeRange: asset.unicodeRange }),
        });
        await face.load();
        throwIfAborted(loadOptions.signal);
        assertActive();
        const previous = registrations.get(asset.assetId);
        if (previous !== undefined) fonts.delete(previous.face);
        fonts.add(face);
        registrations.set(asset.assetId, { face, bytes: bytes.byteLength, internalFamily });
        retainedBytes.set(asset.assetId, bytes.byteLength);
        results.push({ assetId: asset.assetId, family: asset.family, internalFamily, status: 'loaded', bytes: bytes.byteLength, cached });
      } catch (error) {
        throwIfAborted(loadOptions.signal);
        if (error instanceof FontRuntimeError && error.code === 'disposed') throw error;
        const failure = error instanceof FontRuntimeError
          ? { code: error.code, message: error.message }
          : { code: 'load-failed' as const, message: String(error) };
        results.push({ assetId: asset.assetId, family: asset.family, internalFamily, status: 'failed', bytes: 0, cached, error: failure });
      }
    }
    return results;
  }

  function registered(): readonly { assetId: string; internalFamily: string; bytes: number }[] {
    return [...registrations].map(([assetId, entry]) => ({ assetId, internalFamily: entry.internalFamily, bytes: entry.bytes }))
      .sort((left, right) => left.assetId.localeCompare(right.assetId, 'en'));
  }
  function stats(): FontRuntimeStats {
    return { registeredFaces: registrations.size, retainedBytes: [...retainedBytes.values()].reduce((sum, bytes) => sum + bytes, 0), disposed };
  }
  function dispose(): void {
    if (disposed) return;
    disposed = true;
    const fonts = scope.fonts;
    if (fonts !== undefined) for (const entry of registrations.values()) fonts.delete(entry.face);
    registrations.clear();
    retainedBytes.clear();
  }
  return { loadAssets, registered, stats, dispose };
}
