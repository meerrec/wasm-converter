// A07 internal kernel orchestration. Public entry points не изменяются.
import { FONT_ASSETS_URL } from '../../fonts/assets/generated/manifest.js';
import type { FontDiagnostic, FontPlan, FontPlanEntry, FontRequest, SourceFormat } from './font_contract.js';
import { assertManifestMatch, manifestHash as computeManifestHash, normalizeCodePointRanges } from './font_contract.js';
import type { FontAssetDescriptor, FontRuntimeScope } from './worker/font_runtime.js';
import { createFontRuntime } from './worker/font_runtime.js';

export interface GeneratedFace {
  readonly assetId: string;
  readonly weight: number;
  readonly style: 'normal' | 'italic' | 'oblique';
  readonly stretch: string;
  readonly format: 'ttf' | 'otf' | 'woff2';
  readonly path: string;
  readonly derivation: { readonly outputSha256: string; readonly outputBytes: number };
}
export interface GeneratedFamily {
  readonly family: string;
  readonly substitute: string;
  readonly aliases?: readonly string[];
  readonly policy: 'allow' | 'quarantine';
  readonly faces: readonly GeneratedFace[];
}
export interface GeneratedManifest {
  readonly schemaVersion: 1;
  readonly generatorVersion: 1;
  readonly families: readonly GeneratedFamily[];
  readonly manifestHash: string;
}
export interface LoadedManifest { readonly manifest: GeneratedManifest; readonly url: URL }
export interface ResolvedFontPlan { readonly plan: FontPlan; readonly assets: readonly FontAssetDescriptor[] }

export async function loadGeneratedManifest(fetchImpl: typeof fetch = fetch): Promise<LoadedManifest> {
  const response = await fetchImpl(FONT_ASSETS_URL);
  if (!response.ok) throw new Error(`font manifest request failed: ${response.status}`);
  const manifest = await response.json() as GeneratedManifest;
  if (manifest.schemaVersion !== 1 || manifest.generatorVersion !== 1 || !Array.isArray(manifest.families)) throw new Error('font manifest schema mismatch');
  const { manifestHash, ...base } = manifest;
  assertManifestMatch(manifestHash, await computeManifestHash(base));
  return { manifest, url: new URL(FONT_ASSETS_URL, response.url || FONT_ASSETS_URL) };
}
function textRanges(text: string) {
  return normalizeCodePointRanges(Array.from(text, (char) => { const code = char.codePointAt(0)!; return [code, code] as const; }));
}
type KernelKind = 'pages' | 'sheets' | 'slides';
const KERNEL: Readonly<Record<KernelKind, { format: SourceFormat; part: string; object: 'paragraph' | 'table-cell' | 'slide-shape'; objectId: string; requestId: string; text: string; weight: number; style: 'normal' | 'italic' }>> = {
  pages: { format: 'docx', part: 'word/document.xml', object: 'paragraph', objectId: 'page-1', requestId: 'request-page', text: 'Paragraph A Ж', weight: 400, style: 'normal' },
  sheets: { format: 'xlsx', part: 'xl/worksheets/sheet1.xml', object: 'table-cell', objectId: 'sheet-1', requestId: 'request-sheet', text: 'Cell 0123 №', weight: 700, style: 'normal' },
  slides: { format: 'pptx', part: 'ppt/slides/slide1.xml', object: 'slide-shape', objectId: 'slide-1', requestId: 'request-slide', text: 'Slide ±', weight: 400, style: 'italic' },
};
export function kernelFontRequests(): FontRequest[] {
  return (Object.keys(KERNEL) as KernelKind[]).map((key) => {
    const item = KERNEL[key];
    return {
      requestId: item.requestId, selector: { type: 'named', name: 'Calibri' },
      text: { type: 'unicode', ranges: textRanges(item.text) },
      source: { format: item.format, documentPart: item.part, objectKind: item.object, objectId: item.objectId },
      weight: item.weight, style: item.style, stretch: 'normal',
    };
  });
}
function diagnostic(code: FontDiagnostic['code'], message: string, requestId: string): FontDiagnostic {
  return { code, message, requestId, retryable: false };
}
export function resolveGeneratedFontPlan(loaded: LoadedManifest, requests: readonly FontRequest[]): ResolvedFontPlan {
  const byName = new Map<string, GeneratedFamily>();
  for (const family of loaded.manifest.families) for (const name of [family.family, ...(family.aliases ?? [])]) byName.set(name.toLowerCase(), family);
  const entries: FontPlanEntry[] = []; const assets: FontAssetDescriptor[] = [];
  const missing: FontDiagnostic[] = []; const warnings: FontDiagnostic[] = [];
  for (const request of requests) {
    if (request.selector.type !== 'named') {
      missing.push(diagnostic('unsupported-capability', 'A07 kernel accepts named selectors', request.requestId)); continue;
    }
    const requested = request.selector.name;
    const family = byName.get(requested.toLowerCase());
    if (family === undefined || family.policy === 'quarantine') {
      missing.push(diagnostic('unknown-family', `No cataloged replacement for ${requested}`, request.requestId));
      entries.push({ requestId: request.requestId, selector: request.selector, fallbackChain: [], faces: [], encodingStatus: 'unsupported' });
      continue;
    }
    const exact = family.faces.find((face) => face.weight === request.weight && face.style === (request.style === 'normal' ? 'normal' : 'italic'));
    const selected = exact ?? family.faces.find((face) => face.weight === 400 && face.style === 'normal');
    if (exact === undefined) warnings.push(diagnostic('missing-face', `${requested} has no exact face; regular fallback is explicit`, request.requestId));
    const faces = selected === undefined ? [] : [{
      assetId: selected.assetId, weight: selected.weight, style: selected.style, stretch: selected.stretch,
      sha256: selected.derivation.outputSha256, format: selected.format, status: 'pending' as const,
    }];
    if (selected !== undefined) assets.push({
      assetId: selected.assetId, family: requested, url: new URL(`../../fonts/${selected.path}`, loaded.url).href,
      weight: selected.weight === 700 ? 700 : 400, style: selected.style === 'normal' ? 'normal' : 'italic',
      stretch: selected.stretch, sha256: selected.derivation.outputSha256, format: selected.format,
    });
    entries.push({
      requestId: request.requestId, selector: request.selector, resolvedFamily: family.substitute,
      ...(selected === undefined ? {} : { internalFamily: `__meerrec_${selected.assetId}` }),
      fallbackChain: [family.substitute], faces, encodingStatus: 'unicode',
    });
  }
  return { plan: { contractVersion: 1, manifestHash: loaded.manifest.manifestHash, entries, missing, warnings }, assets };
}
export async function loadResolvedPlanAssets(resolved: ResolvedFontPlan, runtime: ReturnType<typeof createFontRuntime>, signal?: AbortSignal): Promise<FontPlan> {
  const registrations = await runtime.loadAssets(resolved.assets, signal === undefined ? {} : { signal });
  const byAsset = new Map(registrations.map((registration) => [registration.assetId, registration]));
  const requestByAsset = new Map<string, string>();
  for (const entry of resolved.plan.entries) for (const face of entry.faces) requestByAsset.set(face.assetId, entry.requestId);
  const warnings = [...resolved.plan.warnings];
  const entries = resolved.plan.entries.map((entry) => ({
    ...entry,
    faces: entry.faces.map((face) => {
      const registration = byAsset.get(face.assetId);
      const status = registration?.status === 'loaded' ? 'loaded' as const : 'failed' as const;
      if (registration?.status === 'failed') {
        const failureCode = registration.error?.code;
        warnings.push({
          code: failureCode === 'load-failed' ? 'load-failed' : failureCode === 'integrity-failed' ? 'integrity-failed' : 'unsupported-capability',
          message: registration.error?.message ?? 'Unknown font load error',
          ...(requestByAsset.has(face.assetId) ? { requestId: requestByAsset.get(face.assetId)! } : {}),
          retryable: registration.error?.code === 'load-failed',
        });
      }
      return { ...face, status };
    }),
  }));
  return { ...resolved.plan, entries, warnings };
}
export async function runKernelSlice(options: { readonly manifestFetch?: typeof fetch; readonly assetFetch?: typeof fetch; readonly scope?: FontRuntimeScope; readonly signal?: AbortSignal } = {}) {
  const loaded = await loadGeneratedManifest(options.manifestFetch);
  const resolved = resolveGeneratedFontPlan(loaded, kernelFontRequests());
  const runtime = createFontRuntime({
    ...(options.scope === undefined ? {} : { scope: options.scope }),
    ...(options.assetFetch === undefined ? {} : { fetch: options.assetFetch }),
  });
  const plan = await loadResolvedPlanAssets(resolved, runtime, options.signal);
  return { loaded, resolved, plan, runtime, registrations: runtime.registered(), stats: runtime.stats() };
}
