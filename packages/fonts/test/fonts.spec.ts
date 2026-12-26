import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

import { describe, expect, it } from 'vitest';

import {
  EXTRA_FONTS,
  FONTS,
  UNSUPPORTED_FAMILIES,
  extraFontAsset,
  fontAsset,
  fontFamilies,
} from '../src/index.js';

/** Каталог `fonts/` пакета и копия Carlito в Rust-крейте — источник истины. */
const fontsDir = fileURLToPath(new URL('../fonts/', import.meta.url));
const renderFontsDir = fileURLToPath(new URL('../../../crates/render/src/fonts/', import.meta.url));

/** Байты файла как `Uint8Array`: `readFile` отдаёт `Buffer`, а он тянет свои типы. */
async function readBytes(path: string): Promise<Uint8Array> {
  return new Uint8Array(await readFile(path));
}

/** Совпадают ли два набора байтов. */
function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) if (a[i] !== b[i]) return false;
  return true;
}

/** Первые байты TTF/OTF: `0x00010000`, `OTTO` (CFF) или `true` (старый Apple). */
function isFontFile(bytes: Uint8Array): boolean {
  const tag = String.fromCharCode(...bytes.subarray(0, 4));
  return (
    tag === 'OTTO' ||
    tag === 'true' ||
    (bytes[0] === 0 && bytes[1] === 1 && bytes[2] === 0 && bytes[3] === 0)
  );
}

/** Строка `name` с заданным `nameID` из шрифта (Windows UTF-16BE или Mac Latin-1). */
function nameValue(bytes: Uint8Array, targetNameId: number): string {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const numTables = view.getUint16(4);
  let nameOffset = -1;
  for (let i = 0; i < numTables; i += 1) {
    const record = 12 + i * 16;
    const tag = String.fromCharCode(...bytes.subarray(record, record + 4));
    if (tag === 'name') {
      nameOffset = view.getUint32(record + 8);
      break;
    }
  }
  if (nameOffset < 0) throw new Error('шрифт без таблицы name');
  const count = view.getUint16(nameOffset + 2);
  const strings = nameOffset + view.getUint16(nameOffset + 4);
  for (let i = 0; i < count; i += 1) {
    const record = nameOffset + 6 + i * 12;
    const platform = view.getUint16(record);
    const nameId = view.getUint16(record + 6);
    if (nameId !== targetNameId) continue;
    const length = view.getUint16(record + 8);
    const offset = strings + view.getUint16(record + 10);
    const raw = bytes.subarray(offset, offset + length);
    // Windows-платформа пишет UTF-16BE, Mac — однобайтовую Latin-1.
    if (platform === 3) {
      let out = '';
      for (let j = 0; j < raw.length; j += 2) {
        out += String.fromCharCode((raw[j]! << 8) | raw[j + 1]!);
      }
      return out;
    }
    return String.fromCharCode(...raw);
  }
  throw new Error(`шрифт без nameID ${targetNameId}`);
}

describe('манифест шрифтов', () => {
  it('каждый файл манифеста лежит в fonts/ и разбирается как шрифт', async () => {
    for (const asset of FONTS) {
      const bytes = await readBytes(`${fontsDir}${asset.file}`);
      expect(bytes.byteLength, asset.file).toBeGreaterThan(1000);
      expect(isFontFile(bytes), asset.file).toBe(true);
    }
  });

  it('рядом с каждым файлом лежит текст лицензии', async () => {
    for (const asset of FONTS) {
      const text = await readFile(`${fontsDir}${asset.license}`, 'utf8');
      // DejaVu — Bitstream Vera, OpenSymbol — Apache 2.0, остальные — SIL OFL 1.1.
      expect(text, asset.license).toMatch(/SIL Open Font License|Bitstream Vera|Apache License/);
      if (asset.notice !== undefined) {
        const notice = await readFile(`${fontsDir}${asset.notice}`, 'utf8');
        expect(notice, asset.notice).toContain('Apache OpenOffice');
      }
    }
  });

  it('имя семейства в файле совпадает с заявленным заменителем', async () => {
    // Расхождение означало бы, что PDF назовёт `/BaseFont` не тем шрифтом,
    // которым нарисован текст.
    for (const asset of FONTS) {
      const bytes = await readBytes(`${fontsDir}${asset.file}`);
      expect(nameValue(bytes, 1), asset.file).toBe(asset.substitute);
    }
  });

  it('Liberation 2.1.5 и OpenSymbol сохранены байт в байт из pinned-источников', async () => {
    const expected: Readonly<Record<string, string>> = {
      'liberationmono-regular.ttf': 'f2b83c763e8afd21709333370bed4774337fae82267937e2b5aea7e2fbd922c1',
      'liberationsans-regular.ttf': '76d04c18ea243f426b7de1f3ad208e927008f961dc5945e5aad352d0dfde8ee8',
      'liberationserif-regular.ttf': '058ea80864aef09a23f45cbec2bb5400bc3dfbdea01c3f10538a21fcb497fb74',
      'opensymbol-regular.ttf': '86f6a40ca61adfc5942fb4d2fc360ffba9abd972a7e21c1ee91e494299ff0cbc',
    };
    for (const [file, hash] of Object.entries(expected)) {
      const actual = createHash('sha256').update(await readBytes(`${fontsDir}${file}`)).digest('hex');
      expect(actual, file).toBe(hash);
    }
  });

  it('Carlito пакета — те же байты, что вшиты в crates/render', async () => {
    // Расхождение означало бы, что экран и PDF меряют разными файлами: ширины
    // и переносы разъехались бы молча.
    for (const asset of FONTS.filter((entry) => entry.family === 'Carlito')) {
      const shipped = await readBytes(`${fontsDir}${asset.file}`);
      const compiled = await readBytes(`${renderFontsDir}${asset.file}`);
      expect(sameBytes(shipped, compiled), asset.file).toBe(true);
    }
  });

  it('находит файл по семейству без учёта регистра и по начертанию', () => {
    expect(fontAsset('Noto Naskh Arabic')?.file).toBe('NotoNaskhArabic-Regular.ttf');
    expect(fontAsset('noto naskh arabic')?.file).toBe('NotoNaskhArabic-Regular.ttf');
    expect(fontAsset('Carlito', 'bold')?.file).toBe('carlito-bold-subset.ttf');
    expect(fontAsset('Carlito', 'bold-italic')?.file).toBe('carlito-bolditalic-subset.ttf');
    expect(fontAsset('Carlito', 'italic')?.file).toBe('carlito-italic-subset.ttf');
    expect(fontAsset('times new roman')?.file).toBe('tinos-regular.ttf');
    expect(fontAsset('Arial', 'bold')?.file).toBe('arimo-bold.ttf');
    expect(fontAsset('arial', 'italic')?.file).toBe('arimo-italic.ttf');
    expect(fontAsset('Arial', 'bold-italic')?.file).toBe('arimo-bolditalic.ttf');
    expect(fontAsset('Times New Roman', 'bold')?.file).toBe('tinos-bold.ttf');
    expect(fontAsset('times new roman', 'italic')?.file).toBe('tinos-italic.ttf');
    expect(fontAsset('Times New Roman', 'bold-italic')?.file).toBe('tinos-bolditalic.ttf');
    expect(extraFontAsset('Arial', 'bold')?.file).toBe('arimo-bold.ttf');
    expect(extraFontAsset('Times New Roman', 'bold-italic')?.file).toBe('tinos-bolditalic.ttf');
    expect(fontAsset('Liberation Mono')?.file).toBe('liberationmono-regular.ttf');
    expect(fontAsset('liberation sans')?.file).toBe('liberationsans-regular.ttf');
    expect(fontAsset('Liberation Serif')?.file).toBe('liberationserif-regular.ttf');
    expect(fontAsset('Lucida Sans')?.file).toBe('dejavusans-regular.ttf');
    expect(fontAsset('Lucida Sans')?.metricCompatible).toBe(false);
    expect(fontAsset('Microsoft YaHei')?.file).toBe('notosanssc-regular.ttf');
    expect(fontAsset('microsoft yahei')?.preview).toBe('notosanssc-preview.ttf');
    expect(fontAsset('NSimSun')?.file).toBe('notoserifsc-regular.ttf');
    expect(fontAsset('nsimsun')?.preview).toBe('notoserifsc-preview.ttf');
    expect(fontAsset('SimSun')?.file).toBe('notoserifsc-regular.ttf');
    expect(fontAsset('simsun')?.preview).toBe('notoserifsc-preview.ttf');
    expect(fontAsset('SimSun')?.substitute).toBe('Noto Serif SC');
    expect(fontAsset('SimSun')?.metricCompatible).toBe(false);
    expect(fontAsset('OpenSymbol')?.notice).toBe('NOTICE-OpenSymbol.txt');
    expect(fontAsset('Symbol')?.file).toBe('opensymbol-regular.ttf');
    expect(fontAsset('Symbol')?.substitute).toBe('OpenSymbol');
    expect(fontAsset('Symbol')?.notice).toBe('NOTICE-OpenSymbol.txt');
    expect(fontAsset('Aptos')).toBeUndefined();
  });

  it('перечисляет семейства без повторов', () => {
    expect(fontFamilies()).toEqual([
      'Carlito',
      'Noto Naskh Arabic',
      'Arial',
      'Times New Roman',
      'Georgia',
      'Cambria',
      'Segoe UI',
      'Verdana',
      'Garamond',
      'Liberation Mono',
      'Liberation Sans',
      'Liberation Serif',
      'Lucida Sans',
      'Microsoft YaHei',
      'NSimSun',
      'SimSun',
      'OpenSymbol',
      'Symbol',
      'Courier New',
      'Consolas',
      'Comic Sans MS',
      'Impact',
      'Arial Black',
    ]);
  });

  it('Carlito не попадает в список шрифтов для рантайм-регистрации', () => {
    // Регистрация Carlito подменила бы вшитый regular другим начертанием.
    expect(EXTRA_FONTS.map((asset) => asset.family)).not.toContain('Carlito');
    expect(extraFontAsset('Carlito')).toBeUndefined();
    expect(extraFontAsset('Noto Naskh Arabic')?.file).toBe('NotoNaskhArabic-Regular.ttf');
    expect(extraFontAsset('Arial')?.file).toBe('arimo-regular.ttf');
    expect(extraFontAsset('SimSun')?.file).toBe('notoserifsc-regular.ttf');
  });

  it('Aptos назван неподдержанным, а не подменён молча', () => {
    expect(UNSUPPORTED_FAMILIES).toContain('Aptos');
    expect(fontAsset('Aptos')).toBeUndefined();
  });
});

/** Смещение таблицы в файле: `null`, если её нет. */
function tableOffset(bytes: Uint8Array, tag: string): number | null {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const numTables = view.getUint16(4);
  for (let i = 0; i < numTables; i += 1) {
    const record = 12 + i * 16;
    if (String.fromCharCode(...bytes.subarray(record, record + 4)) === tag) {
      return view.getUint32(record + 8);
    }
  }
  return null;
}

/** Номер глифа по кодпоинту: подтаблица `cmap` формата 4 (BMP). */
function glyphId(bytes: Uint8Array, code: number): number {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const cmap = tableOffset(bytes, 'cmap');
  if (cmap === null) throw new Error('шрифт без таблицы cmap');
  const count = view.getUint16(cmap + 2);
  let sub = -1;
  for (let i = 0; i < count; i += 1) {
    const record = cmap + 4 + i * 8;
    const platform = view.getUint16(record);
    const encoding = view.getUint16(record + 2);
    if (platform === 3 && (encoding === 1 || encoding === 0)) {
      sub = cmap + view.getUint32(record + 4);
      break;
    }
  }
  if (sub < 0) throw new Error('шрифт без Windows-подтаблицы cmap');
  if (view.getUint16(sub) !== 4) throw new Error('cmap не формата 4');
  const segCount = view.getUint16(sub + 6) / 2;
  const ends = sub + 14;
  const starts = ends + segCount * 2 + 2;
  const deltas = starts + segCount * 2;
  const ranges = deltas + segCount * 2;
  for (let i = 0; i < segCount; i += 1) {
    const end = view.getUint16(ends + i * 2);
    const start = view.getUint16(starts + i * 2);
    if (code < start || code > end) continue;
    const delta = view.getInt16(deltas + i * 2);
    const range = view.getUint16(ranges + i * 2);
    if (range === 0) return (code + delta) & 0xffff;
    const at = ranges + i * 2 + range + (code - start) * 2;
    const gid = view.getUint16(at);
    return gid === 0 ? 0 : (gid + delta) & 0xffff;
  }
  return 0;
}

/** Advance символа в долях em — то, чем меряется текст в раскладке. */
function advanceEm(bytes: Uint8Array, code: number): number {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const head = tableOffset(bytes, 'head');
  const hhea = tableOffset(bytes, 'hhea');
  const hmtx = tableOffset(bytes, 'hmtx');
  if (head === null || hhea === null || hmtx === null) throw new Error('шрифт без метрик');
  const upm = view.getUint16(head + 18);
  const metrics = view.getUint16(hhea + 34);
  const gid = glyphId(bytes, code);
  if (gid === 0) throw new Error(`нет глифа для U+${code.toString(16)}`);
  // За пределами `numberOfHMetrics` advance последнего моноширинного глифа.
  const index = Math.min(gid, metrics - 1);
  return view.getUint16(hmtx + index * 4) / upm;
}

describe('полные CJK и маленькие preview', () => {
  it('CJK — полные static TrueType без fvar/gvar, preview покрывает только подпись', async () => {
    for (const [family, label] of [
      ['Microsoft YaHei', 'Noto Sans SC'],
      ['NSimSun', 'Noto Serif SC'],
    ] as const) {
      const asset = fontAsset(family)!;
      const full = await readBytes(`${fontsDir}${asset.file}`);
      // Размер отсекает случайную замену полного файла общим сабсетом.
      expect(full.byteLength, asset.file).toBeGreaterThan(1_000_000);
      expect(tableOffset(full, 'glyf'), asset.file).not.toBeNull();
      expect(tableOffset(full, 'fvar'), asset.file).toBeNull();
      expect(tableOffset(full, 'gvar'), asset.file).toBeNull();
      expect(glyphId(full, 0x4e2d), asset.file).not.toBe(0);

      expect(asset.preview, family).toBeDefined();
      const preview = await readBytes(`${fontsDir}${asset.preview!}`);
      expect(preview.byteLength, asset.preview).toBeGreaterThan(1000);
      expect(preview.byteLength, asset.preview).toBeLessThan(64 * 1024);
      expect(nameValue(preview, 1), asset.preview).toBe(label);
      for (const ch of new Set(label)) {
        expect(glyphId(preview, ch.codePointAt(0)!), `${asset.preview}: ${ch}`).not.toBe(0);
      }
      // Подпись ASCII не должна тянуть иероглифы документа в preview.
      expect(glyphId(preview, 0x4e2d), asset.preview).toBe(0);
    }
  });
});

describe('полные 4-face наборы Arimo и Tinos', () => {
  it('все четыре лица — статические TTF без fvar/gvar с корректными именами и стилем', async () => {
    const expectedFaces = [
      ['regular', 'Regular', 'Regular', 400, 0, '-regular'],
      ['bold', 'Bold', 'Bold', 700, 1, '-bold'],
      ['italic', 'Italic', 'Italic', 400, 2, '-italic'],
      ['bold-italic', 'Bold Italic', 'BoldItalic', 700, 3, '-bolditalic'],
    ] as const;
    for (const [family, substitute, filePrefix] of [
      ['Arial', 'Arimo', 'arimo'],
      ['Times New Roman', 'Tinos', 'tinos'],
    ] as const) {
      for (const [face, subfamily, psSuffix, weightClass, macStyle, suffix] of expectedFaces) {
        const asset = fontAsset(family, face);
        expect(asset, `${family} ${face}`).toBeDefined();
        expect(asset!.file).toBe(`${filePrefix}${suffix}.ttf`);
        expect(asset!.substitute).toBe(substitute);
        expect(asset!.metricCompatible).toBe(true);
        const bytes = await readBytes(`${fontsDir}${asset!.file}`);
        expect(tableOffset(bytes, 'fvar'), asset!.file).toBeNull();
        expect(tableOffset(bytes, 'gvar'), asset!.file).toBeNull();
        expect(tableOffset(bytes, 'glyf'), asset!.file).not.toBeNull();
        expect(nameValue(bytes, 1), `${asset!.file} nameID 1`).toBe(substitute);
        expect(nameValue(bytes, 2), `${asset!.file} nameID 2`).toBe(subfamily);
        expect(nameValue(bytes, 4), `${asset!.file} nameID 4`).toBe(`${substitute} ${subfamily}`);
        expect(nameValue(bytes, 6), `${asset!.file} nameID 6`).toBe(`${substitute}-${psSuffix}`);
        const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
        const os2 = tableOffset(bytes, 'OS/2')!;
        const head = tableOffset(bytes, 'head')!;
        expect(view.getUint16(os2 + 4), `${asset!.file} usWeightClass`).toBe(weightClass);
        expect(view.getUint16(head + 44), `${asset!.file} macStyle`).toBe(macStyle);
      }
    }
  });
});

/** Строка, на которой сверяются метрики: 40 разных символов, включая широкие. */
const METRIC_TEXT = 'The quick brown fox jumps over the lazy dog 0123456789 WWMMii';

/**
 * Advance'ы оригиналов Microsoft в долях em — эталон совместимости.
 *
 * Сняты с Arial 5.01, Times New Roman 5.01, Georgia 5.00, Segoe UI 1.29,
 * Calibri 6.90i, Cambria 6.90i и Verdana 5.01 (`fontTools`, `hmtx`/`head`).
 * В репозитории их нет: гарнитуры несвободны, поэтому таблица — единственный
 * способ проверить обещание `metricCompatible` без них. Garamond в таблице
 * нет — на машине замера его не было, и пара остаётся непроверенной.
 */
const REFERENCE_ADVANCES: Readonly<Record<string, readonly number[]>> = {
  Arial: [0.6108, 0.5562, 0.5562, 0.2778, 0.5562, 0.5562, 0.2222, 0.5, 0.5, 0.5562, 0.333, 0.5562, 0.7222, 0.5562, 0.2778, 0.5, 0.2222, 0.833, 0.5562, 0.5, 0.5, 0.2778, 0.2222, 0.5562, 0.5, 0.5, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.9438, 0.833],
  'Times New Roman': [0.6108, 0.5, 0.4438, 0.25, 0.5, 0.5, 0.2778, 0.4438, 0.5, 0.5, 0.333, 0.5, 0.7222, 0.5, 0.333, 0.5, 0.2778, 0.7778, 0.5, 0.3892, 0.5, 0.2778, 0.2778, 0.4438, 0.4438, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.9438, 0.8892],
  Georgia: [0.6187, 0.582, 0.4834, 0.2412, 0.5596, 0.5752, 0.293, 0.4541, 0.5356, 0.5601, 0.4097, 0.5391, 0.7373, 0.5908, 0.3252, 0.5049, 0.292, 0.8809, 0.5713, 0.4321, 0.4966, 0.3452, 0.2861, 0.5039, 0.4438, 0.4922, 0.5742, 0.5093, 0.6138, 0.4297, 0.5586, 0.5518, 0.5649, 0.5283, 0.5659, 0.5024, 0.5962, 0.5659, 0.9756, 0.9272],
  'Segoe UI': [0.5239, 0.5659, 0.5229, 0.2739, 0.5889, 0.5659, 0.2422, 0.4619, 0.4971, 0.5879, 0.3477, 0.5859, 0.7227, 0.5659, 0.313, 0.459, 0.2422, 0.8613, 0.5879, 0.4243, 0.479, 0.3389, 0.2422, 0.5088, 0.4521, 0.4839, 0.5889, 0.5889, 0.5391, 0.5391, 0.5391, 0.5391, 0.5391, 0.5391, 0.5391, 0.5391, 0.5391, 0.5391, 0.9341, 0.8979],
  Calibri: [0.4873, 0.5254, 0.4976, 0.2261, 0.5254, 0.5254, 0.2295, 0.4229, 0.4546, 0.5254, 0.3486, 0.5273, 0.7148, 0.5254, 0.3052, 0.4331, 0.2393, 0.7988, 0.5254, 0.3911, 0.4517, 0.335, 0.2295, 0.479, 0.395, 0.4526, 0.5254, 0.4707, 0.5068, 0.5068, 0.5068, 0.5068, 0.5068, 0.5068, 0.5068, 0.5068, 0.5068, 0.5068, 0.8896, 0.855],
  // Ниже — пары, где совместимости нет: эталон нужен, чтобы `false` в
  // манифесте тоже был проверен, а не принят на слово.
  Cambria: [0.5928, 0.5518, 0.4878, 0.2202, 0.5469, 0.5522, 0.2778, 0.4409, 0.5244, 0.5474, 0.4136, 0.5308, 0.7744, 0.5581, 0.3027, 0.4834, 0.2661, 0.832, 0.5562, 0.4297, 0.5039, 0.3384, 0.2715, 0.4883, 0.4546, 0.5039, 0.5547, 0.4941, 0.5537, 0.5537, 0.5537, 0.5537, 0.5537, 0.5537, 0.5537, 0.5537, 0.5537, 0.5537, 0.9214, 0.8154],
  Verdana: [0.6162, 0.6328, 0.5957, 0.3516, 0.623, 0.6328, 0.2744, 0.521, 0.5918, 0.623, 0.4268, 0.6069, 0.8184, 0.6328, 0.3516, 0.5918, 0.3442, 0.9727, 0.623, 0.521, 0.5918, 0.394, 0.2744, 0.6006, 0.5254, 0.5918, 0.623, 0.623, 0.6357, 0.6357, 0.6357, 0.6357, 0.6357, 0.6357, 0.6357, 0.6357, 0.6357, 0.6357, 0.9888, 0.8428],
  'Courier New': Array.from({ length: 40 }, () => 0.6),
  // Эталоны тех же оригиналов для non-regular лиц (Arial 5.01/5.00, Times New
  // Roman 5.01/5.00 — те же версии, что у regular таблиц выше).
  'Arial\u0000bold': [0.6108, 0.6108, 0.5562, 0.2778, 0.6108, 0.6108, 0.2778, 0.5562, 0.5562, 0.6108, 0.3892, 0.6108, 0.7778, 0.6108, 0.333, 0.5562, 0.2778, 0.8892, 0.6108, 0.5562, 0.5562, 0.333, 0.2778, 0.5562, 0.5, 0.5562, 0.6108, 0.6108, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.9438, 0.833],
  'Arial\u0000italic': [0.6108, 0.5562, 0.5562, 0.2778, 0.5562, 0.5562, 0.2222, 0.5, 0.5, 0.5562, 0.333, 0.5562, 0.7222, 0.5562, 0.2778, 0.5, 0.2222, 0.833, 0.5562, 0.5, 0.5, 0.2778, 0.2222, 0.5562, 0.5, 0.5, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.9438, 0.833],
  'Arial\u0000bold-italic': [0.6108, 0.6108, 0.5562, 0.2778, 0.6108, 0.6108, 0.2778, 0.5562, 0.5562, 0.6108, 0.3892, 0.6108, 0.7778, 0.6108, 0.333, 0.5562, 0.2778, 0.8892, 0.6108, 0.5562, 0.5562, 0.333, 0.2778, 0.5562, 0.5, 0.5562, 0.6108, 0.6108, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.5562, 0.9438, 0.833],
  'Times New Roman\u0000bold': [0.667, 0.5562, 0.4438, 0.25, 0.5562, 0.5562, 0.2778, 0.4438, 0.5562, 0.5562, 0.4438, 0.5, 0.7222, 0.5562, 0.333, 0.5, 0.333, 0.833, 0.5562, 0.3892, 0.5, 0.333, 0.2778, 0.5, 0.4438, 0.5, 0.5562, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 1.0, 0.9438],
  'Times New Roman\u0000italic': [0.5562, 0.5, 0.4438, 0.25, 0.5, 0.5, 0.2778, 0.4438, 0.4438, 0.5, 0.3892, 0.5, 0.667, 0.5, 0.2778, 0.4438, 0.2778, 0.7222, 0.5, 0.3892, 0.4438, 0.2778, 0.2778, 0.5, 0.3892, 0.4438, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.833, 0.833],
  'Times New Roman\u0000bold-italic': [0.6108, 0.5562, 0.4438, 0.25, 0.5, 0.5562, 0.2778, 0.4438, 0.5, 0.5, 0.3892, 0.5, 0.667, 0.5562, 0.333, 0.5, 0.2778, 0.7778, 0.5, 0.3892, 0.4438, 0.2778, 0.2778, 0.5, 0.3892, 0.4438, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.8892, 0.8892],
};

describe('метрики заменителей', () => {
  it('обещанная совместимость подтверждается ширинами advance, а не заявлением', async () => {
    // `metricCompatible: true` — обещание потребителю: переносы и ширина
    // колонок совпадут с документом. Ошибка в флаге молча развела бы
    // предпросмотр с Word, поэтому таблица оригиналов сверяется с файлами.
    for (const asset of EXTRA_FONTS) {
      const referenceKey = asset.face === 'regular' ? asset.family : `${asset.family}\u0000${asset.face}`;
      const reference = REFERENCE_ADVANCES[referenceKey];
      if (reference === undefined) continue;
      const bytes = await readBytes(`${fontsDir}${asset.file}`);
      // По одному кодпоинту на символ: таблица эталона — уникальные символы.
      const codes = [...new Set(METRIC_TEXT)].map((ch) => ch.codePointAt(0)!);
      const measured = codes.map((code) => advanceEm(bytes, code));
      const maxDiff = Math.max(...measured.map((value, i) => Math.abs(value - reference[i]!)));
      if (asset.metricCompatible) {
        expect(maxDiff, `${asset.family} → ${asset.substitute}`).toBeLessThan(0.0002);
      } else {
        expect(maxDiff, `${asset.family} → ${asset.substitute}`).toBeGreaterThan(0.01);
      }
    }
  });
});
