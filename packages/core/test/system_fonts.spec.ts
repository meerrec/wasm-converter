import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { FontTarget } from '../src/font_loader.js';
import {
  clearSystemFontCache,
  loadSystemFontsForDocument,
  type SystemFontData,
} from '../src/system_fonts.js';

/** Валидная sfnt-сигнатура single-face TrueType (`0x00010000`). */
const TTF = [0, 1, 0, 0];

/** Лицо-заглушка: байты отдаются по PostScript-имени, вызовы `blob` считаются. */
function fakeFont(
  family: string,
  options: { fullName?: string; postscriptName?: string; style?: string; bytes?: number[] } = {},
): { data: SystemFontData; blobCalls: () => number } {
  const postscriptName = options.postscriptName ?? family.replace(/\s+/g, '') + '-Regular';
  let calls = 0;
  const bytes = options.bytes ?? TTF;
  return {
    data: {
      family,
      fullName: options.fullName ?? family,
      postscriptName,
      style: options.style ?? 'Regular',
      blob: () => {
        calls += 1;
        return Promise.resolve(new Blob([new Uint8Array(bytes)]));
      },
    },
    blobCalls: () => calls,
  };
}

/** Вьюер-заглушка: запоминает регистрации и отдаёт заданный список недостающих. */
function fakeTarget(missing: string[]): {
  target: FontTarget;
  registered: { family: string; weight: 400 | 700; style: 'normal' | 'italic'; bytes: Uint8Array }[];
  failOn: Set<string>;
} {
  const registered: {
    family: string;
    weight: 400 | 700;
    style: 'normal' | 'italic';
    bytes: Uint8Array;
  }[] = [];
  const failOn = new Set<string>();
  const target: FontTarget = {
    get missingFonts() {
      return missing;
    },
    registerFont: (family, bytes) => {
      if (failOn.has(family)) return Promise.reject(new Error('bad font'));
      registered.push({ family, weight: 400, style: 'normal', bytes: bytes as Uint8Array });
      return Promise.resolve([]);
    },
    registerFontFace: (family, weight, style, bytes) => {
      if (failOn.has(family)) return Promise.reject(new Error('bad font'));
      registered.push({ family, weight, style, bytes: bytes as Uint8Array });
      return Promise.resolve([]);
    },
  };
  return { target, registered, failOn };
}

/** Лицо-заглушка `FontFace` для проверки регистрации на главной странице. */
class FakeFontFace {
  static created: FakeFontFace[] = [];
  readonly family: string;
  readonly source: Uint8Array | string;
  readonly style: string;
  readonly weight: string;

  constructor(
    family: string,
    source: Uint8Array | string,
    descriptors: { style?: string; weight?: string } = {},
  ) {
    this.family = family;
    this.source = source;
    this.style = descriptors.style ?? 'normal';
    this.weight = descriptors.weight ?? '400';
    FakeFontFace.created.push(this);
  }

  load(): Promise<FontFace> {
    return Promise.resolve(this as unknown as FontFace);
  }
}

beforeEach(() => {
  FakeFontFace.created = [];
});

afterEach(() => {
  clearSystemFontCache();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('loadSystemFontsForDocument', () => {
  it('использует пакетную регистрацию с одним relayoutFonts на всю серию лиц', async () => {
    const arial = fakeFont('Arial');
    const { target } = fakeTarget([]);
    const batch: string[] = [];
    const regularSpy = vi.spyOn(target, 'registerFont');
    target.registerFontFaceBatch = (_family, weight, style) => {
      batch.push(`${weight}:${style}`);
      return Promise.resolve();
    };
    target.relayoutFonts = () => {
      batch.push('relayout');
      return Promise.resolve();
    };

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([arial.data]),
    });

    expect(regularSpy).not.toHaveBeenCalled();
    expect(batch).toEqual(['400:normal', '400:normal', 'relayout']);
    expect(result.substitutions.some((s) => s.requested === 'Calibri')).toBe(true);
  });

  it('при отмене старого пакета не делает relayout и не подменяет AbortError ошибкой relayout', async () => {
    const controller = new AbortController();
    const reason = new DOMException('cancelled by new source', 'AbortError');
    const arial = fakeFont('Arial');
    const { target } = fakeTarget([]);
    const relayoutSpy = vi.fn(() => Promise.reject(new Error('relayout rejected')));
    target.registerFontFaceBatch = () => {
      controller.abort(reason);
      return Promise.resolve();
    };
    target.relayoutFonts = relayoutSpy;

    const pending = loadSystemFontsForDocument(target, {
      signal: controller.signal,
      queryLocalFonts: () => Promise.resolve([arial.data]),
    });

    await expect(pending).rejects.toBe(reason);
    expect(relayoutSpy).not.toHaveBeenCalled();
  });

  it('без Local Font Access API бросает понятную ошибку', async () => {
    const { target } = fakeTarget([]);

    await expect(loadSystemFontsForDocument(target)).rejects.toThrow(/Local Font Access/);
  });

  it('точное совпадение регистрируется под именем из документа', async () => {
    const arial = fakeFont('Arial');
    const aptos = fakeFont('Aptos');
    const catalog: readonly SystemFontData[] = [arial.data, aptos.data];
    const { target, registered } = fakeTarget(['Aptos']);

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve(catalog),
    });

    // Readonly-каталог допустим; Aptos регистрируется после замены умолчания.
    expect(registered.map((r) => r.family)).toEqual(['Calibri', 'Carlito', 'Aptos']);
    expect(result.loaded).toEqual(['Calibri', 'Carlito', 'Aptos']);
    expect(result.failed).toEqual([]);
    expect(result.substitutions).toEqual([
      { requested: 'Calibri', resolved: 'Arial' },
      { requested: 'Carlito', resolved: 'Arial' },
    ]);
  });

  it('совпадение по fullName/postscriptName без учёта регистра', async () => {
    const arial = fakeFont('Arial');
    const noto = fakeFont('Noto Naskh Arabic', {
      fullName: 'Noto Naskh Arabic Regular',
      postscriptName: 'NotoNaskhArabic-Regular',
    });
    const { target, registered } = fakeTarget(['notonaskharabic-regular']);

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([arial.data, noto.data]),
    });

    expect(registered.map((r) => r.family)).toEqual([
      'Calibri',
      'Carlito',
      'notonaskharabic-regular',
    ]);
    expect(result.substitutions).toEqual([
      { requested: 'Calibri', resolved: 'Arial' },
      { requested: 'Carlito', resolved: 'Arial' },
      { requested: 'notonaskharabic-regular', resolved: 'Noto Naskh Arabic' },
    ]);
  });

  it('системный Calibri заменяет умолчание под обоими алиасами', async () => {
    const calibri = fakeFont('Calibri');
    const { target, registered } = fakeTarget([]);

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([calibri.data]),
    });

    // Сначала Calibri, затем Carlito: каноническим именем становится последнее.
    expect(registered.map((r) => r.family)).toEqual(['Calibri', 'Carlito']);
    expect(result.substitutions).toEqual([{ requested: 'Carlito', resolved: 'Calibri' }]);
    expect(result.loaded).toEqual(['Calibri', 'Carlito']);
    expect(result.failed).toEqual([]);
  });

  it('без Calibri/Carlito умолчание заменяется первым доступным fallback', async () => {
    const arial = fakeFont('Arial');
    const liberation = fakeFont('Liberation Sans');
    const { target, registered } = fakeTarget([]);

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([liberation.data, arial.data]),
    });

    expect(registered.map((r) => r.family)).toEqual(['Calibri', 'Carlito']);
    expect(result.substitutions).toEqual([
      { requested: 'Calibri', resolved: 'Arial' },
      { requested: 'Carlito', resolved: 'Arial' },
    ]);
  });

  it('недостающее семейство без точного совпадения получает байты замены умолчания', async () => {
    const arial = fakeFont('Arial');
    const { target, registered } = fakeTarget(['Aptos']);

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([arial.data]),
    });

    expect(registered.map((r) => r.family)).toEqual(['Calibri', 'Carlito', 'Aptos']);
    expect(result.substitutions).toContainEqual({ requested: 'Aptos', resolved: 'Arial' });
    expect(result.failed).toEqual([]);
  });

  it('обходит snapshot исходных missingFonts после перераскладки при регистрации', async () => {
    const arial = fakeFont('Arial');
    let missing = ['Aptos'];
    const registered: string[] = [];
    const target: FontTarget = {
      get missingFonts() {
        return missing;
      },
      registerFont: (family) => {
        registered.push(family);
        // Реальный вьюер после регистрации перераскладывает документ и может
        // сразу убрать имена из missingFonts.
        missing = [];
        return Promise.resolve([]);
      },
    };

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([arial.data]),
    });

    expect(registered).toEqual(['Calibri', 'Carlito', 'Aptos']);
    expect(result.loaded).toEqual(registered);
    expect(result.substitutions).toContainEqual({ requested: 'Aptos', resolved: 'Arial' });
    // Итоговый missing, наоборот, читается после всех регистраций.
    expect(result.missing).toEqual([]);
  });

  it('пустой каталог отклоняет загрузку до регистраций даже при пустом missing', async () => {
    const { target, registered } = fakeTarget([]);
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});

    await expect(
      loadSystemFontsForDocument(target, { queryLocalFonts: () => Promise.resolve([]) }),
    ).rejects.toThrow(/пригодный системный TrueType/);

    expect(registered).toEqual([]);
    expect(warn).not.toHaveBeenCalled();
  });

  it('exact-only каталог без пригодного default не оставляет вшитый Carlito', async () => {
    const aptos = fakeFont('Aptos');
    const { target, registered } = fakeTarget(['Aptos']);

    await expect(
      loadSystemFontsForDocument(target, {
        queryLocalFonts: () => Promise.resolve([aptos.data]),
      }),
    ).rejects.toThrow(/пригодный системный TrueType/);

    // Даже точное совпадение не регистрируется без обязательной замены default.
    expect(registered).toEqual([]);
  });

  it('OTTO/ttcf отклоняются per-font, умолчание берёт следующий TrueType-кандидат', async () => {
    const calibriOtto = fakeFont('Calibri', { bytes: [0x4f, 0x54, 0x54, 0x4f] });
    const arial = fakeFont('Arial');
    const aptosCollection = fakeFont('Aptos', { bytes: [0x74, 0x74, 0x63, 0x66] });
    const { target, registered } = fakeTarget(['Aptos']);
    vi.spyOn(console, 'warn').mockImplementation(() => {});

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([calibriOtto.data, arial.data, aptosCollection.data]),
    });

    // Умолчание: Calibri-OTTO пропущен, выбран Arial.
    expect(registered.map((r) => r.family)).toEqual(['Calibri', 'Carlito']);
    expect(result.substitutions).toEqual([
      { requested: 'Calibri', resolved: 'Arial' },
      { requested: 'Carlito', resolved: 'Arial' },
    ]);
    // Точное совпадение Aptos — коллекция: per-font ошибка, без подмены байтами Arial.
    expect(result.failed).toEqual(['Aptos']);
  });

  it('каталог и байты кэшируются: повторный вызов не читает их заново', async () => {
    const calibri = fakeFont('Calibri');
    const arial = fakeFont('Arial');
    let queries = 0;
    const query = () => {
      queries += 1;
      return Promise.resolve([calibri.data, arial.data]);
    };

    await loadSystemFontsForDocument(fakeTarget(['Arial']).target, { queryLocalFonts: query });
    await loadSystemFontsForDocument(fakeTarget(['Arial']).target, { queryLocalFonts: query });

    expect(queries).toBe(1);
    expect(calibri.blobCalls()).toBe(1);
    expect(arial.blobCalls()).toBe(1);
  });

  it('отклонённый каталог не кэшируется: следующий вызов повторяет запрос', async () => {
    const arial = fakeFont('Arial');
    let attempt = 0;
    const query = () => {
      attempt += 1;
      return attempt === 1
        ? Promise.reject(new Error('permission denied'))
        : Promise.resolve([arial.data]);
    };

    await expect(
      loadSystemFontsForDocument(fakeTarget([]).target, { queryLocalFonts: query }),
    ).rejects.toThrow('permission denied');
    const result = await loadSystemFontsForDocument(fakeTarget([]).target, {
      queryLocalFonts: query,
    });

    expect(attempt).toBe(2);
    expect(result.loaded).toEqual(['Calibri', 'Carlito']);
  });

  it('отклонённый blob не кэшируется: следующий вызов повторяет чтение', async () => {
    const calibri = fakeFont('Calibri');
    const originalBlob = calibri.data.blob;
    let attempt = 0;
    const flaky: SystemFontData = {
      ...calibri.data,
      blob: () => {
        attempt += 1;
        return attempt === 1 ? Promise.reject(new Error('io error')) : originalBlob();
      },
    };
    vi.spyOn(console, 'warn').mockImplementation(() => {});

    await expect(
      loadSystemFontsForDocument(fakeTarget([]).target, {
        queryLocalFonts: () => Promise.resolve([flaky]),
      }),
    ).rejects.toThrow(/пригодный системный TrueType/);
    const result = await loadSystemFontsForDocument(fakeTarget([]).target, {
      queryLocalFonts: () => Promise.resolve([flaky]),
    });

    expect(attempt).toBe(2);
    expect(result.loaded).toEqual(['Calibri', 'Carlito']);
  });

  it('отмена пробрасывается, а не попадает в failed', async () => {
    const arial = fakeFont('Arial');
    const { target } = fakeTarget(['Aptos']);
    const controller = new AbortController();
    controller.abort(new DOMException('stop', 'AbortError'));

    await expect(
      loadSystemFontsForDocument(target, {
        signal: controller.signal,
        queryLocalFonts: () => Promise.resolve([arial.data]),
      }),
    ).rejects.toThrow('stop');
  });

  it('отмена pending каталога позволяет следующему открытию начать новый запрос', async () => {
    const arial = fakeFont('Arial');
    let queries = 0;
    const query = (): Promise<readonly SystemFontData[]> => {
      queries += 1;
      return queries === 1
        ? new Promise<readonly SystemFontData[]>(() => {})
        : Promise.resolve([arial.data]);
    };
    const controller = new AbortController();
    const first = loadSystemFontsForDocument(fakeTarget([]).target, {
      signal: controller.signal,
      queryLocalFonts: query,
    });

    expect(queries).toBe(1);
    controller.abort(new DOMException('stop', 'AbortError'));
    await expect(first).rejects.toThrow('stop');

    const result = await loadSystemFontsForDocument(fakeTarget([]).target, {
      queryLocalFonts: query,
    });

    expect(queries).toBe(2);
    expect(result.loaded).toEqual(['Calibri', 'Carlito']);
  });

  it('ошибка регистрации одного семейства не роняет остальные', async () => {
    const calibri = fakeFont('Calibri');
    const arial = fakeFont('Arial');
    const { target, registered, failOn } = fakeTarget(['Arial']);
    failOn.add('Carlito');
    vi.spyOn(console, 'warn').mockImplementation(() => {});

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([calibri.data, arial.data]),
    });

    expect(result.loaded).toEqual(['Calibri', 'Arial']);
    expect(result.failed).toEqual(['Carlito']);
    expect(registered.map((r) => r.family)).toEqual(['Calibri', 'Arial']);
  });

  it('onError: throw отклоняет промис первой ошибкой регистрации', async () => {
    const calibri = fakeFont('Calibri');
    const { target, failOn } = fakeTarget([]);
    failOn.add('Calibri');

    await expect(
      loadSystemFontsForDocument(target, {
        onError: 'throw',
        queryLocalFonts: () => Promise.resolve([calibri.data]),
      }),
    ).rejects.toThrow('bad font');
  });

  it('заводит все лица семейства: полужирный и курсив отдельными файлами', async () => {
    const regular = fakeFont('Arial', { postscriptName: 'ArialMT' });
    const bold = fakeFont('Arial', {
      fullName: 'Arial Bold',
      postscriptName: 'Arial-BoldMT',
      style: 'Bold',
      bytes: [0, 1, 0, 0, 1],
    });
    const italic = fakeFont('Arial', {
      fullName: 'Arial Italic',
      postscriptName: 'Arial-ItalicMT',
      style: 'Italic',
      bytes: [0, 1, 0, 0, 2],
    });
    const boldItalic = fakeFont('Arial', {
      fullName: 'Arial Bold Italic',
      postscriptName: 'Arial-BoldItalicMT',
      style: 'Bold Italic',
      bytes: [0, 1, 0, 0, 3],
    });
    const { target, registered } = fakeTarget(['Arial']);

    await loadSystemFontsForDocument(target, {
      queryLocalFonts: () =>
        Promise.resolve([boldItalic.data, italic.data, bold.data, regular.data]),
    });

    // Regular идёт первым: он же подстановка умолчания и замена Aptos.
    expect(
      registered
        .filter((entry) => entry.family === 'Arial')
        .map((entry) => [entry.weight, entry.style]),
    ).toEqual([
      [400, 'normal'],
      [700, 'normal'],
      [400, 'italic'],
      [700, 'italic'],
    ]);
  });

  it('подстановка регистрирует четыре лица, а loaded содержит семейство один раз', async () => {
    const regular = fakeFont('Arial', { postscriptName: 'ArialMT' });
    const bold = fakeFont('Arial', {
      fullName: 'Arial Bold',
      postscriptName: 'Arial-BoldMT',
      style: 'Bold',
      bytes: [0, 1, 0, 0, 1],
    });
    const italic = fakeFont('Arial', {
      fullName: 'Arial Italic',
      postscriptName: 'Arial-ItalicMT',
      style: 'Italic',
      bytes: [0, 1, 0, 0, 2],
    });
    const boldItalic = fakeFont('Arial', {
      fullName: 'Arial Bold Italic',
      postscriptName: 'Arial-BoldItalicMT',
      style: 'Bold Italic',
      bytes: [0, 1, 0, 0, 3],
    });
    const { target, registered } = fakeTarget(['Aptos']);

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () =>
        Promise.resolve([boldItalic.data, italic.data, bold.data, regular.data]),
    });

    expect(
      registered
        .filter((entry) => entry.family === 'Aptos')
        .map((entry) => [entry.weight, entry.style]),
    ).toEqual([
      [400, 'normal'],
      [700, 'normal'],
      [400, 'italic'],
      [700, 'italic'],
    ]);
    expect(result.loaded).toEqual(['Calibri', 'Carlito', 'Aptos']);
    expect(result.failed).toEqual([]);
    expect(result.substitutions).toContainEqual({ requested: 'Aptos', resolved: 'Arial' });
  });

  it('не дублирует failed, когда у семейства упали несколько лиц', async () => {
    const regular = fakeFont('Arial');
    const bold = fakeFont('Arial', {
      fullName: 'Arial Bold',
      postscriptName: 'Arial-BoldMT',
      style: 'Bold',
    });
    const italic = fakeFont('Arial', {
      fullName: 'Arial Italic',
      postscriptName: 'Arial-ItalicMT',
      style: 'Italic',
    });
    const { target, failOn } = fakeTarget([]);
    failOn.add('Calibri');
    vi.spyOn(console, 'warn').mockImplementation(() => {});

    const result = await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([regular.data, bold.data, italic.data]),
    });

    expect(result.failed).toEqual(['Calibri']);
    expect(result.loaded).toEqual(['Carlito']);
  });

  it('регистрирует page FontFace на главной странице, когда API доступен', async () => {
    const arial = fakeFont('Arial');
    const live = new Set<FakeFontFace>();
    const set = {
      add: (face: FakeFontFace) => {
        live.add(face);
        return set;
      },
      delete: (face: FakeFontFace) => live.delete(face),
      [Symbol.iterator]: () => live.values(),
    };
    vi.stubGlobal('FontFace', FakeFontFace);
    vi.stubGlobal('document', { fonts: set });
    const { target } = fakeTarget(['Aptos']);

    await loadSystemFontsForDocument(target, {
      queryLocalFonts: () => Promise.resolve([arial.data]),
    });

    // Подстановка Aptos→Arial заводится и в document.fonts под именем Aptos:
    // DOM TextLayer рисуется по имени семейства из кадра.
    expect(FakeFontFace.created.map((face) => face.family)).toEqual([
      'Calibri',
      'Carlito',
      'Aptos',
    ]);
  });
});
