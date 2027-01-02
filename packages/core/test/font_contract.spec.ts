import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import type { FontPlan, LayoutEvidence, SourceFormat } from '../src/font_contract.js';
import {
  assertManifestMatch,
  canonicalJson,
  fontPlanHash,
  layoutEvidenceHash,
  manifestHash,
  normalizeCodePointRanges,
} from '../src/font_contract.js';
import type { DocFormat } from '../src/protocol.js';

type Equal<X, Y> = (<T>() => T extends X ? 1 : 2) extends <T>() => T extends Y ? 1 : 2 ? true : false;
type Assert<T extends true> = T;
type _SourceFormatMatchesDocFormat = Assert<Equal<SourceFormat, DocFormat>>;

const plan: FontPlan = {
  contractVersion: 1,
  manifestHash: 'a'.repeat(64),
  entries: [{
    requestId: 'run-1',
    selector: { type: 'named', name: 'Calibri' },
    resolvedFamily: 'Carlito',
    internalFamily: '__meerrec_carlito_regular',
    fallbackChain: ['Carlito'],
    faces: [{
      assetId: 'carlito-regular', weight: 400, style: 'normal', stretch: 'normal',
      sha256: 'b'.repeat(64), format: 'ttf', status: 'loaded',
    }],
    encodingStatus: 'unicode',
  }],
  missing: [],
  warnings: [],
};

const evidenceBase: Omit<LayoutEvidence, 'layoutHash'> = {
  contractVersion: 1,
  engineVersion: '2.4.4',
  manifestHash: 'a'.repeat(64),
  documentHash: 'c'.repeat(64),
  fontPlanHash: 'd'.repeat(64),
  sourceFormat: 'docx',
  units: [{
    unitId: 'page-1', kind: 'page', width: 800, height: 1000,
    runs: [{
      runId: 'run-1', requestId: 'run-1', text: 'A😀', glyphIds: new Uint32Array([1, 2]),
      resolvedFamily: 'Carlito', assetId: 'carlito-regular', weight: 400, style: 'normal',
      advance: 20.5, offsetX: 10, offsetY: 20, bounds: [10, 20, 21, 12], diagnostics: [],
    }],
  }],
};

describe('A02 source and request contracts', () => {
  it('keeps SourceFormat exactly compatible with the existing DocFormat', () => {
    const formats: readonly DocFormat[] = ['docx', 'xlsx', 'pptx', 'odt', 'ods', 'odp', 'xlsb'];
    const contracts: readonly SourceFormat[] = formats;
    expect(contracts).toHaveLength(7);
  });

  it('normalizes overlapping, duplicate and adjacent Unicode ranges', () => {
    expect(normalizeCodePointRanges([
      [0x41, 0x5a], [0x30, 0x39], [0x41, 0x41], [0x5b, 0x5f], [0x1f600, 0x1f600],
    ])).toEqual([[0x30, 0x39], [0x41, 0x5f], [0x1f600, 0x1f600]]);
    expect(() => normalizeCodePointRanges([[2, 1]])).toThrow(/invalid code point range/);
    expect(() => normalizeCodePointRanges([[0, 0x110000]])).toThrow(/invalid code point range/);
  });

  it('keeps the font package independent from production format parsers', () => {
    const coreIndex = readFileSync(fileURLToPath(new URL('../src/index.ts', import.meta.url)), 'utf8');
    expect(coreIndex).not.toContain('font_contract');
    const schema = JSON.parse(readFileSync(
      fileURLToPath(new URL('../../fonts/assets/schema.json', import.meta.url)), 'utf8',
    )) as Record<string, unknown>;
    expect(schema.$schema).toBe('https://json-schema.org/draft/2020-12/schema');
    expect(schema.required).toContain('verification');
  });
});

describe('A02 canonical serialization and hashes', () => {
  it('sorts object keys and normalizes typed arrays', () => {
    const first = canonicalJson({ z: 1, a: new Uint8Array([0, 1, 255]), text: 'Кириллица 😀' });
    const second = canonicalJson({ text: 'Кириллица 😀', a: [0, 1, 255], z: 1 });
    expect(first).toBe(second);
    expect(first).toBe('{"a":[0,1,255],"text":"Кириллица 😀","z":1}');
    expect(canonicalJson({ zero: -0 })).toBe('{"zero":0}');
    expect(canonicalJson({ '𐀀': 1, '\u{e000}': 2 })).toBe('{"\u{e000}":2,"𐀀":1}');
  });

  it('rejects ambiguous canonical values', () => {
    const cyclic: { self?: unknown } = {};
    cyclic.self = cyclic;
    expect(() => canonicalJson(cyclic)).toThrow(/cyclic/);
    expect(() => canonicalJson({ value: Number.NaN })).toThrow(/non-finite/);
    expect(() => canonicalJson({ value: new Map() })).toThrow(/non-plain object/);
    expect(() => canonicalJson({ value: new DataView(new ArrayBuffer(1)) })).toThrow(/DataView/);
    expect(() => canonicalJson({ value: '\ud800' })).toThrow(/lone high surrogate/);
    expect(() => canonicalJson([undefined])).toThrow(/undefined array item/);
  });

  it('hashes equivalent manifests identically and detects asset changes', async () => {
    const left = await manifestHash({ families: [{ id: 'carlito', faces: [400, 700] }] });
    const right = await manifestHash({ families: [{ faces: [400, 700], id: 'carlito' }] });
    expect(left).toBe(right);
    expect(left).toMatch(/^[0-9a-f]{64}$/);
    const changed = await manifestHash({ families: [{ id: 'carlito', faces: [400] }] });
    expect(changed).not.toBe(left);
    expect(() => assertManifestMatch(left, changed)).toThrowError(expect.objectContaining({ code: 'manifest-mismatch' }));
    expect(() => assertManifestMatch(left, left)).not.toThrow();
  });

  it('normalizes FontPlan entry and face order before hashing', async () => {
    const first = plan.entries[0]!;
    const second = { ...first, requestId: 'run-0' };
    const bold = { ...first.faces[0]!, assetId: 'carlito-bold', weight: 700 };
    const ordered: FontPlan = { ...plan, entries: [{ ...first, faces: [first.faces[0]!, bold] }, second] };
    const reversed: FontPlan = { ...plan, entries: [second, { ...first, faces: [bold, first.faces[0]!] }] };
    expect(await fontPlanHash(ordered)).toBe(await fontPlanHash(reversed));
  });

  it('hashes FontPlan and LayoutEvidence without DisplayList coupling', async () => {
    const planHash = await fontPlanHash(plan);
    expect(planHash).toMatch(/^[0-9a-f]{64}$/);
    const layoutHash = await layoutEvidenceHash(evidenceBase);
    expect(layoutHash).toMatch(/^[0-9a-f]{64}$/);
    expect(layoutHash).not.toBe(planHash);
    const evidence: LayoutEvidence = { ...evidenceBase, layoutHash };
    expect(evidence.units[0]?.kind).toBe('page');
    expect(canonicalJson(evidence)).toContain('"layoutHash"');
  });
});
