import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { beforeEach, describe, expect, it, vi } from 'vitest';

const loadRuntimeMock = vi.fn();
const loadAssetBytesMock = vi.fn();
const extraFontAssetMock = vi.fn();
const loadExtraFontsMock = vi.fn();
const loadDocxWasmMock = vi.fn();
const loadPdfWasmMock = vi.fn();

vi.mock('@meerrec/fonts', () => ({ extraFontAsset: extraFontAssetMock }));
vi.mock('@meerrec/core', () => ({
  toDiagnostic: (_error: unknown, overrides: Record<string, unknown>) => ({ ...overrides }),
}));

function asset(family: string, file: string) {
  return {
    family,
    face: 'regular',
    file,
    license: 'OFL.txt',
    substitute: family,
    metricCompatible: true,
  };
}

function manifestAsset(family: string) {
  switch (family.toLowerCase()) {
    case 'arial':
      return asset('Arial', 'arimo-regular.ttf');
    case 'times new roman':
      return asset('Times New Roman', 'tinos-regular.ttf');
    default:
      return undefined;
  }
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

describe('loadExtraFonts', () => {
  it('игнорирует built-in/unknown и не инициализирует runtime без совпадений', async () => {
    mockRuntime();
    const { loadExtraFonts } = await import('../src/fonts.js');

    await expect(loadExtraFonts(['Carlito', 'CARLITO', 'Unknown Family'])).resolves.toEqual([]);
    expect(loadRuntimeMock).not.toHaveBeenCalled();
    expect(loadAssetBytesMock).not.toHaveBeenCalled();
  });

  it('резолвит имена без учёта регистра и начинает matched чтения параллельно', async () => {
    mockRuntime();
    const pending = new Map<string, (bytes: Uint8Array) => void>();
    loadAssetBytesMock.mockImplementation(
      (specifier: string) =>
        new Promise<Uint8Array>((resolve) => {
          pending.set(specifier, resolve);
        }),
    );
    const { loadExtraFonts } = await import('../src/fonts.js');

    const loading = loadExtraFonts(['aRiAl', 'tImEs NeW rOmAn', 'Unknown Family']);
    await vi.waitFor(() => expect(loadAssetBytesMock).toHaveBeenCalledTimes(2));
    const arimo = '@meerrec/fonts/fonts/arimo-regular.ttf';
    const tinos = '@meerrec/fonts/fonts/tinos-regular.ttf';
    expect(loadAssetBytesMock.mock.calls.map(([specifier]) => specifier)).toEqual([arimo, tinos]);

    pending.get(arimo)?.(Uint8Array.of(1));
    pending.get(tinos)?.(Uint8Array.of(2));
    await expect(loading).resolves.toEqual([
      { family: 'Arial', bytes: Uint8Array.of(1) },
      { family: 'Times New Roman', bytes: Uint8Array.of(2) },
    ]);
  });

  it('читает общий файл один раз, но возвращает отдельные family entries', async () => {
    extraFontAssetMock.mockImplementation((family: string) => {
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
      { family: 'Verdana', bytes },
      { family: 'Aptos', bytes },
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

    await expect(loadExtraFonts(['Arial'])).rejects.toThrow('read failed');
    await expect(loadExtraFonts(['Arial'])).resolves.toEqual([
      { family: 'Arial', bytes: Uint8Array.of(3) },
    ]);
    expect(loadAssetBytesMock).toHaveBeenCalledTimes(2);
  });
});

describe('DOCX → PDF font pipeline', () => {
  it('запрашивает families parse-only, грузит их и передаёт экспортёру', async () => {
    const events: string[] = [];
    const fontBytes = Uint8Array.of(9);
    const docxFontFamilies = vi.fn((bytes: Uint8Array) => {
      events.push('families');
      expect(Array.from(bytes)).toEqual([1, 2, 3]);
      return ['Arial', 'Unknown Family'];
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
      expect(families).toEqual(['Arial', 'Unknown Family']);
      return [{ family: 'Arial', bytes: fontBytes }];
    });
    loadPdfWasmMock.mockImplementation(async () => {
      events.push('loadPdf');
      return { export_docx_pdf_with: exportDocxPdf };
    });
    vi.doMock('../src/fonts.js', () => ({ loadExtraFonts: loadExtraFontsMock }));
    vi.doMock('../src/wasm.js', () => ({
      loadDocxWasm: loadDocxWasmMock,
      loadOdpWasm: vi.fn(),
      loadOdtWasm: vi.fn(),
      loadPdfWasm: loadPdfWasmMock,
      loadPptxPdfWasm: vi.fn(),
      loadPptxWasm: vi.fn(),
    }));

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
        [{ family: 'Arial', bytes: fontBytes }],
      );
      expect(Array.from(await readFile(output))).toEqual([4, 5]);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
});
