// Динамические `await import()` здесь — намеренная изоляция модульной границы:
// каждый тест задаёт свои `vi.doMock`/`vi.resetModules` перед импортом модуля.
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { beforeEach, describe, expect, it, vi } from 'vitest';

const loadRuntimeMock = vi.fn();
const loadAssetBytesMock = vi.fn();
const extraFontAssetMock = vi.fn();
const loadExtraFontsMock = vi.fn();
const loadDocxWasmMock = vi.fn();
const loadXlsxWasmMock = vi.fn();
const loadPdfWasmMock = vi.fn();

vi.mock('@meerrec/fonts', () => ({ extraFontAsset: extraFontAssetMock }));
vi.mock('@meerrec/core', () => ({
  toDiagnostic: (_error: unknown, overrides: Record<string, unknown>) => ({ ...overrides }),
}));

function asset(family: string, file: string, face: string = 'regular') {
  return {
    family,
    face,
    file,
    license: 'OFL.txt',
    substitute: family,
    metricCompatible: true,
  };
}

const FOUR_FACE_PREFIX: Readonly<Record<string, string>> = {
  arial: 'arimo',
  'times new roman': 'tinos',
};
const FACE_SUFFIX: Readonly<Record<string, string>> = {
  regular: 'regular',
  bold: 'bold',
  italic: 'italic',
  'bold-italic': 'bolditalic',
};

function manifestAsset(family: string, face: string = 'regular'): unknown {
  const lower = family.toLowerCase();
  const prefix = FOUR_FACE_PREFIX[lower];
  if (prefix !== undefined && FACE_SUFFIX[face] !== undefined) {
    return asset(prefix === 'arimo' ? 'Arial' : 'Times New Roman', `${prefix}-${FACE_SUFFIX[face]}.ttf`, face);
  }
  if (lower === 'symbol' && face === 'regular') {
    return {
      ...asset('Symbol', 'opensymbol-regular.ttf'),
      substitute: 'OpenSymbol',
    };
  }
  if (lower === 'liberation sans' && face === 'regular') {
    return asset('Liberation Sans', 'liberationsans-regular.ttf');
  }
  return undefined;
}

beforeEach(() => {
  vi.resetModules();
  vi.resetAllMocks();
  extraFontAssetMock.mockImplementation(manifestAsset);
  vi.doUnmock('../src/runtime.js');
  vi.doUnmock('../src/fonts.js');
  vi.doUnmock('../src/wasm.js');
});

function mockRuntime(): void {
  loadRuntimeMock.mockResolvedValue({ loadAssetBytes: loadAssetBytesMock });
  vi.doMock('../src/runtime.js', () => ({ loadRuntime: loadRuntimeMock }));
}

function mockAllWasm(overrides: Record<string, unknown>): void {
  vi.doMock('../src/wasm.js', () => ({
    loadDocxWasm: loadDocxWasmMock,
    loadXlsxWasm: loadXlsxWasmMock,
    loadOdpWasm: vi.fn(),
    loadOdtWasm: vi.fn(),
    loadPdfWasm: loadPdfWasmMock,
    loadPptxPdfWasm: vi.fn(),
    loadPptxWasm: vi.fn(),
    ...overrides,
  }));
}

describe('loadExtraFonts', () => {
  it('игнорирует built-in/unknown и не инициализирует runtime без совпадений', async () => {
    mockRuntime();
    const { loadExtraFonts } = await import('../src/fonts.js');

    await expect(loadExtraFonts(['Carlito', 'CARLITO', 'Unknown Family'])).resolves.toEqual([]);
    expect(loadRuntimeMock).not.toHaveBeenCalled();
    expect(loadAssetBytesMock).not.toHaveBeenCalled();
  });

  it('грузит все четыре лица Arimo с weight/style и начинает их чтения параллельно', async () => {
    mockRuntime();
    // Node 20 / lib ES2023: `Promise.withResolvers` недоступен по целевой платформе.
    const pending = new Map<string, (bytes: Uint8Array) => void>();
    loadAssetBytesMock.mockImplementation(
      (specifier: string) =>
        new Promise<Uint8Array>((resolve) => {
          pending.set(specifier, resolve);
        }),
    );
    const { loadExtraFonts } = await import('../src/fonts.js');

    const loading = loadExtraFonts(['aRiAl', 'Arial']);
    // Все 4 файла запрошены сразу (без ожидания первого), дубликат семейства схлопнут.
    await vi.waitFor(() => expect(loadAssetBytesMock).toHaveBeenCalledTimes(4));
    expect(loadAssetBytesMock.mock.calls.map(([specifier]) => specifier)).toEqual([
      '@meerrec/fonts/fonts/arimo-regular.ttf',
      '@meerrec/fonts/fonts/arimo-bold.ttf',
      '@meerrec/fonts/fonts/arimo-italic.ttf',
      '@meerrec/fonts/fonts/arimo-bolditalic.ttf',
    ]);

    pending.get('@meerrec/fonts/fonts/arimo-bolditalic.ttf')?.(Uint8Array.of(4));
    pending.get('@meerrec/fonts/fonts/arimo-bold.ttf')?.(Uint8Array.of(2));
    pending.get('@meerrec/fonts/fonts/arimo-italic.ttf')?.(Uint8Array.of(3));
    pending.get('@meerrec/fonts/fonts/arimo-regular.ttf')?.(Uint8Array.of(1));
    await expect(loading).resolves.toEqual([
      { family: 'Arial', bytes: Uint8Array.of(1), weight: 400, style: 'normal' },
      { family: 'Arial', bytes: Uint8Array.of(2), weight: 700, style: 'normal' },
      { family: 'Arial', bytes: Uint8Array.of(3), weight: 400, style: 'italic' },
      { family: 'Arial', bytes: Uint8Array.of(4), weight: 700, style: 'italic' },
    ]);
  });

  it('маппит Symbol на OpenSymbol regular под именем семейства Symbol', async () => {
    mockRuntime();
    loadAssetBytesMock.mockResolvedValue(Uint8Array.of(5, 6));
    const { loadExtraFonts } = await import('../src/fonts.js');

    await expect(loadExtraFonts(['symbol'])).resolves.toEqual([
      { family: 'Symbol', bytes: Uint8Array.of(5, 6), weight: 400, style: 'normal' },
    ]);
    expect(loadAssetBytesMock).toHaveBeenCalledTimes(1);
    expect(loadAssetBytesMock).toHaveBeenCalledWith('@meerrec/fonts/fonts/opensymbol-regular.ttf');
  });

  it('для семейства с одним regular в манифесте возвращает одно лицо regular', async () => {
    mockRuntime();
    loadAssetBytesMock.mockResolvedValue(Uint8Array.of(7));
    const { loadExtraFonts } = await import('../src/fonts.js');

    await expect(loadExtraFonts(['Liberation Sans'])).resolves.toEqual([
      { family: 'Liberation Sans', bytes: Uint8Array.of(7), weight: 400, style: 'normal' },
    ]);
    expect(loadAssetBytesMock).toHaveBeenCalledTimes(1);
  });

  it('читает общий файл один раз, но возвращает отдельные family entries', async () => {
    extraFontAssetMock.mockImplementation((family: string, face: string = 'regular') => {
      if (face !== 'regular') return undefined;
      if (family.toLowerCase() === 'verdana') return asset('Verdana', 'dejavusans-regular.ttf');
      if (family.toLowerCase() === 'aptos') return asset('Aptos', 'dejavusans-regular.ttf');
      return undefined;
    });
    mockRuntime();
    const bytes = Uint8Array.of(7);
    loadAssetBytesMock.mockResolvedValue(bytes);
    const { loadExtraFonts } = await import('../src/fonts.js');

    const fonts = await loadExtraFonts(['VERDANA', 'Aptos']);
    expect(fonts).toEqual([
      { family: 'Verdana', bytes, weight: 400, style: 'normal' },
      { family: 'Aptos', bytes, weight: 400, style: 'normal' },
    ]);
    expect(fonts[0]?.bytes).toBe(fonts[1]?.bytes);
    await loadExtraFonts(['verdana']);
    expect(loadAssetBytesMock).toHaveBeenCalledTimes(1);
  });

  it('удаляет rejected Promise из кэша и разрешает повторное чтение', async () => {
    mockRuntime();
    loadAssetBytesMock
      .mockRejectedValueOnce(new Error('read failed'))
      .mockResolvedValueOnce(Uint8Array.of(3));
    const { loadExtraFonts } = await import('../src/fonts.js');

    await expect(loadExtraFonts(['Liberation Sans'])).rejects.toThrow('read failed');
    await expect(loadExtraFonts(['Liberation Sans'])).resolves.toEqual([
      { family: 'Liberation Sans', bytes: Uint8Array.of(3), weight: 400, style: 'normal' },
    ]);
    expect(loadAssetBytesMock).toHaveBeenCalledTimes(2);
  });
});

describe('PDF font pipeline', () => {
  it('DOCX → PDF передаёт weight/style каждого лица в export_docx_pdf_with', async () => {
    const events: string[] = [];
    const fontBytes = Uint8Array.of(9);
    const docxFontFamilies = vi.fn((bytes: Uint8Array) => {
      events.push('families');
      expect(Array.from(bytes)).toEqual([1, 2, 3]);
      return ['Arial'];
    });
    const exportDocxPdf = vi.fn(() => {
      events.push('export');
      return Uint8Array.of(4, 5);
    });
    loadDocxWasmMock.mockImplementation(async () => {
      events.push('loadDocx');
      return { docx_font_families: docxFontFamilies };
    });
    loadExtraFontsMock.mockImplementation(async (families: readonly string[]) => {
      events.push('loadFonts');
      expect(families).toEqual(['Arial']);
      return [{ family: 'Arial', bytes: fontBytes, weight: 700, style: 'italic' }];
    });
    loadPdfWasmMock.mockImplementation(async () => {
      events.push('loadPdf');
      return { export_docx_pdf_with: exportDocxPdf };
    });
    vi.doMock('../src/fonts.js', () => ({ loadExtraFonts: loadExtraFontsMock }));
    mockAllWasm({});

    const directory = await mkdtemp(join(tmpdir(), 'doc-converter-fonts-test-'));
    try {
      const input = join(directory, 'input.docx');
      const output = join(directory, 'output.pdf');
      await writeFile(input, Uint8Array.of(1, 2, 3));
      const { convertFile } = await import('../src/convert.js');
      await convertFile({ input, output, format: 'pdf', pdf: {} });

      expect(events).toEqual(['loadDocx', 'families', 'loadFonts', 'loadPdf', 'export']);
      expect(exportDocxPdf).toHaveBeenCalledWith(
        expect.any(Uint8Array),
        {},
        undefined,
        [{ family: 'Arial', bytes: fontBytes, weight: 700, style: 'italic' }],
      );
      expect(Array.from(await readFile(output))).toEqual([4, 5]);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });

  it('XLSX → PDF передаёт weight/style всех лиц в export_pdf_book_with_fonts', async () => {
    const bold = Uint8Array.of(11);
    const regular = Uint8Array.of(10);
    loadXlsxWasmMock.mockResolvedValue({ xlsx_font_families: vi.fn(() => ['Arial']) });
    loadExtraFontsMock.mockResolvedValue([
      { family: 'Arial', bytes: regular, weight: 400, style: 'normal' },
      { family: 'Arial', bytes: bold, weight: 700, style: 'normal' },
    ]);
    const exportBook = vi.fn(() => Uint8Array.of(1));
    loadPdfWasmMock.mockResolvedValue({ export_pdf_book_with_fonts: exportBook });
    vi.doMock('../src/fonts.js', () => ({ loadExtraFonts: loadExtraFontsMock }));
    mockAllWasm({});

    const directory = await mkdtemp(join(tmpdir(), 'doc-converter-xlsx-fonts-test-'));
    try {
      const input = join(directory, 'input.xlsx');
      const output = join(directory, 'output.pdf');
      await writeFile(input, Uint8Array.of(1, 2));
      const { convertFile } = await import('../src/convert.js');
      await convertFile({ input, output, format: 'pdf', pdf: {} });

      expect(exportBook).toHaveBeenCalledWith(
        expect.any(Uint8Array),
        {},
        undefined,
        [
          { family: 'Arial', bytes: regular, weight: 400, style: 'normal' },
          { family: 'Arial', bytes: bold, weight: 700, style: 'normal' },
        ],
      );
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});
