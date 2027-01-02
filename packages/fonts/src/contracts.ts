/**
 * Внутренний контракт универсальной font-подсистемы (ADR-0074, contract v1).
 * Не реэкспортируется из публичного package entry point до отдельного решения.
 */

export type SourceFormat = 'docx' | 'xlsx' | 'pptx' | 'odt' | 'ods' | 'odp' | 'xlsb';
export type FontRole = 'ascii' | 'hAnsi' | 'eastAsia' | 'cs';
export type CodePointRange = readonly [start: number, endInclusive: number];
export type GenericFamily =
  | 'serif' | 'sans-serif' | 'monospace' | 'cursive' | 'fantasy'
  | 'system-ui' | 'emoji' | 'math' | 'fangsong';

export type FamilySelector =
  | { readonly type: 'named'; readonly name: string }
  | { readonly type: 'generic'; readonly name: GenericFamily }
  | { readonly type: 'embedded'; readonly embeddedId: string }
  | { readonly type: 'css-stack'; readonly families: readonly string[] };

export type TextRequirement =
  | { readonly type: 'unicode'; readonly ranges: readonly CodePointRange[] }
  | {
      readonly type: 'glyph-ids';
      readonly embeddedId: string;
      readonly glyphIds: Uint32Array | readonly number[];
      readonly toUnicode?: readonly CodePointRange[];
    }
  | {
      readonly type: 'legacy-text';
      readonly charset: string;
      readonly bytes: Uint8Array | readonly number[];
    };

export type DocumentObjectKind =
  | 'paragraph' | 'table-cell' | 'slide-shape' | 'chart-label'
  | 'header-footer' | 'note' | 'comment' | 'numbering' | 'plain-text';

export interface FontRequestSource {
  readonly format: SourceFormat;
  readonly documentPart: string;
  readonly objectKind: DocumentObjectKind;
  readonly objectId?: string;
  readonly styleId?: string;
  readonly themeId?: string;
}

export interface FontRequest {
  readonly requestId: string;
  readonly selector: FamilySelector;
  readonly text: TextRequirement;
  readonly source: FontRequestSource;
  readonly role?: FontRole;
  readonly language?: string;
  readonly writingMode?: 'horizontal-tb' | 'vertical-rl' | 'vertical-lr';
  readonly weight: number;
  readonly style: 'normal' | 'italic' | 'oblique';
  readonly stretch: string;
  readonly featureSettings?: string;
  readonly variationSettings?: string;
}

export interface EmbeddedFontRef {
  readonly embeddedId: string;
  readonly documentHash: string;
  readonly fontProgramHash: string;
  readonly documentPart: string;
  readonly subsetPrefix?: string;
  readonly embeddingMode: 'render' | 'convert' | 'reembed';
  readonly policy: 'allow' | 'quarantine';
}

export type MissingReason =
  | 'unknown-family' | 'unsupported-family' | 'unsupported-script'
  | 'unsupported-encoding' | 'missing-glyph' | 'missing-face'
  | 'asset-missing' | 'embedded-font-invalid' | 'embedding-restricted'
  | 'integrity-failed' | 'load-failed' | 'unsupported-capability'
  | 'unsupported-format' | 'manifest-mismatch';

export interface FontDiagnostic {
  readonly code: MissingReason;
  readonly message: string;
  readonly requestId?: string;
  readonly family?: string;
  readonly codePoints?: readonly number[];
  readonly retryable: boolean;
}

export interface FontFacePlan {
  readonly assetId: string;
  readonly weight: number;
  readonly style: string;
  readonly stretch: string;
  readonly sha256: string;
  readonly format: 'ttf' | 'otf' | 'woff2';
  readonly status: 'pending' | 'loaded' | 'failed';
}

export interface FontPlanEntry {
  readonly requestId: string;
  readonly selector: FamilySelector;
  readonly resolvedFamily?: string;
  readonly internalFamily?: string;
  readonly embeddedFontId?: string;
  readonly fallbackChain: readonly string[];
  readonly faces: readonly FontFacePlan[];
  readonly encodingStatus: 'unicode' | 'mapped' | 'glyph-only' | 'unsupported';
}

export interface FontPlan {
  readonly contractVersion: 1;
  readonly manifestHash: string;
  readonly entries: readonly FontPlanEntry[];
  readonly missing: readonly FontDiagnostic[];
  readonly warnings: readonly FontDiagnostic[];
}

export interface LayoutEvidenceRun {
  readonly runId: string;
  readonly requestId?: string;
  readonly text: string;
  readonly glyphIds: Uint32Array | readonly number[];
  readonly resolvedFamily: string;
  readonly assetId?: string;
  readonly weight: number;
  readonly style: string;
  readonly advance: number;
  readonly offsetX: number;
  readonly offsetY: number;
  readonly bounds: readonly [x: number, y: number, width: number, height: number];
  readonly diagnostics: readonly FontDiagnostic[];
}

export interface LayoutEvidenceUnit {
  readonly unitId: string;
  readonly kind: 'page' | 'sheet' | 'slide';
  readonly width: number;
  readonly height: number;
  readonly runs: readonly LayoutEvidenceRun[];
  readonly autofit?: {
    readonly kind: 'cell' | 'shape';
    readonly before: number;
    readonly after: number;
  };
}

export interface LayoutEvidence {
  readonly contractVersion: 1;
  readonly engineVersion: string;
  readonly manifestHash: string;
  readonly documentHash: string;
  readonly fontPlanHash: string;
  readonly sourceFormat: SourceFormat;
  readonly units: readonly LayoutEvidenceUnit[];
  readonly layoutHash: string;
}

function assertString(value: string): void {
  for (let index = 0; index < value.length; index += 1) {
    const unit = value.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = value.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) throw new Error('font contract: lone high surrogate');
      index += 1;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      throw new Error('font contract: lone low surrogate');
    }
  }
}

function compareUtf8(left: string, right: string): number {
  const a = new TextEncoder().encode(left);
  const b = new TextEncoder().encode(right);
  const length = Math.min(a.length, b.length);
  for (let index = 0; index < length; index += 1) {
    const difference = a[index]! - b[index]!;
    if (difference !== 0) return difference;
  }
  return a.length - b.length;
}

function canonicalize(value: unknown, stack: Set<object>, inArray = false): unknown {
  if (value === null || typeof value === 'boolean') return value;
  if (typeof value === 'string') { assertString(value); return value; }
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) throw new Error('font contract: non-finite number');
    return Object.is(value, -0) ? 0 : value;
  }
  if (value === undefined) {
    if (inArray) throw new Error('font contract: undefined array item');
    return undefined;
  }
  if (typeof value === 'bigint' || typeof value === 'function' || typeof value === 'symbol') {
    throw new Error(`font contract: unsupported ${typeof value}`);
  }
  if (ArrayBuffer.isView(value)) {
    if (value instanceof DataView) throw new Error('font contract: DataView is unsupported');
    return Array.from(value as unknown as ArrayLike<number>, (item) => canonicalize(item, stack, true));
  }
  if (value instanceof ArrayBuffer) return Array.from(new Uint8Array(value));
  if (typeof value !== 'object') throw new Error('font contract: unsupported value');
  const object = value as object;
  if (stack.has(object)) throw new Error('font contract: cyclic value');
  stack.add(object);
  try {
    if (Array.isArray(value)) return value.map((item) => canonicalize(item, stack, true));
    const prototype = Object.getPrototypeOf(value) as object | null;
    if (prototype !== Object.prototype && prototype !== null) throw new Error('font contract: non-plain object');
    const output: Record<string, unknown> = {};
    for (const key of Object.keys(value as Record<string, unknown>).sort(compareUtf8)) {
      assertString(key);
      const item = canonicalize((value as Record<string, unknown>)[key], stack);
      if (item !== undefined) output[key] = item;
    }
    return output;
  } finally {
    stack.delete(object);
  }
}

/** Canonical JSON: sorted keys, normalized typed arrays, finite numbers, no cycles. */
export function canonicalJson(value: unknown): string {
  return JSON.stringify(canonicalize(value, new Set()));
}

export function normalizeCodePointRanges(ranges: readonly CodePointRange[]): CodePointRange[] {
  const sorted = ranges.map((range) => {
    const [start, end] = range;
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || end < start || end > 0x10ffff) {
      throw new Error(`font contract: invalid code point range ${start}-${end}`);
    }
    return [start, end] as const;
  }).sort((left, right) => left[0] - right[0] || left[1] - right[1]);
  const result: CodePointRange[] = [];
  for (const [start, end] of sorted) {
    const previous = result.at(-1);
    if (previous !== undefined && start <= previous[1] + 1) {
      result[result.length - 1] = [previous[0], Math.max(previous[1], end)];
    } else result.push([start, end]);
  }
  return result;
}

async function digest(domain: string, value: unknown): Promise<string> {
  if (globalThis.crypto?.subtle === undefined) throw new Error('font contract: WebCrypto SHA-256 is unavailable');
  const bytes = new TextEncoder().encode(`${domain}\0${canonicalJson(value)}`);
  const hash = await globalThis.crypto.subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(hash), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

export function manifestHash(manifest: unknown): Promise<string> {
  return digest('meerrec-font-manifest-v1', manifest);
}

export function canonicalFontPlanJson(plan: FontPlan): string {
  const diagnosticOrder = (left: FontDiagnostic, right: FontDiagnostic): number =>
    compareUtf8(canonicalJson(left), canonicalJson(right));
  const entries = plan.entries.map((entry) => ({
    ...entry,
    fallbackChain: [...entry.fallbackChain],
    faces: [...entry.faces].sort((left, right) =>
      compareUtf8(left.assetId, right.assetId)
      || left.weight - right.weight
      || compareUtf8(left.style, right.style)
      || compareUtf8(left.stretch, right.stretch)),
  })).sort((left, right) => compareUtf8(left.requestId, right.requestId));
  return canonicalJson({
    ...plan,
    entries,
    missing: [...plan.missing].sort(diagnosticOrder),
    warnings: [...plan.warnings].sort(diagnosticOrder),
  });
}

export function fontPlanHash(plan: FontPlan): Promise<string> {
  return digest('meerrec-font-plan-v1', JSON.parse(canonicalFontPlanJson(plan)));
}

export function layoutEvidenceHash(evidence: Omit<LayoutEvidence, 'layoutHash'>): Promise<string> {
  return digest('meerrec-layout-evidence-v1', evidence);
}

export function assertManifestMatch(expected: string, actual: string): void {
  if (!/^[0-9a-f]{64}$/.test(expected) || expected !== actual) {
    const error = new Error('font manifest hash mismatch') as Error & { code: string };
    error.code = 'manifest-mismatch';
    throw error;
  }
}
