export interface FontFaceFragment {
  assetId: string;
  weight: number;
  style: 'normal' | 'italic' | 'oblique';
  stretch: string;
  format: 'ttf' | 'otf' | 'woff2';
  path: string;
  sourceUrl: string;
  sourceRevision: string;
  sourceVersion: string;
  sourceSha256: string;
  sourceBytes: number;
  unicodeRanges?: Array<[number, number]>;
  derivation: {
    tool: string;
    version: string;
    parameters: Record<string, unknown>;
    sourceSha256: string;
    outputSha256: string;
    outputBytes: number;
  };
}
export interface FontFragment {
  schemaVersion: 1;
  kind: 'bundled' | 'metric' | 'stylistic' | 'symbol';
  assetId: string;
  family: string;
  substitute: string;
  aliases?: string[];
  policy: 'allow' | 'quarantine';
  license: {
    id: 'SIL-OFL-1.1' | 'Apache-2.0' | 'Bitstream-Vera';
    url: string;
    sha256: string;
    path: string;
    noticeUrl?: string;
    noticeSha256?: string;
  };
  faces: FontFaceFragment[];
  verification: {
    status: 'metric' | 'verified' | 'partial' | 'unverified' | 'quarantined';
    referenceVersion: string;
    referenceSha256?: string;
    faces: string[];
    ranges?: Array<[number, number]>;
    scenarios: string[];
    evidence?: string[];
  };
  limitations?: string[];
}
export interface AssetManifest {
  schemaVersion: 1;
  generatorVersion: 1;
  families: FontFragment[];
  manifestHash: string;
}
export function sha256(value: unknown): string;
export function canonicalJson(value: unknown): string;
export function manifestHash(manifest: unknown): string;
export function validateFragment(fragment: FontFragment): FontFragment;
export function loadFragments(assetsRoot: string): FontFragment[];
export function buildManifest(fragments: FontFragment[]): AssetManifest;
export function generateManifests(assetsRoot: string): { manifest: AssetManifest; files: number };
export function verifyLicenses(root: string): { checked: number };
export function verifyAssets(root: string): { fragments: number; faces: number; bytes: number; licenses: number; manifestHash: string };
export function downloadAsset(url: string, output: string, options?: { timeoutMs?: number; retries?: number; maxBytes?: number; sha256?: string; bytes?: number }): Promise<{ bytes: number; sha256: string; attempts: number }>;
export function updateSources(root: string, output: string): Promise<Array<{ bytes: number; sha256: string; attempts: number }>>;
export function verifyPackage(root: string): { files: number; bytes: number; unpackedBytes: number };
