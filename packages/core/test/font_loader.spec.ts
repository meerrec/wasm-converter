import { afterEach, describe, expect, it, vi } from 'vitest';

import { loadFontsForDocument, type FontTarget } from '../src/font_loader.js';

/** Вьюер-заглушка: запоминает регистрации и отдаёт заданный список недостающих. */
function fakeTarget(missing: string[]): {
  target: FontTarget;
  registered: { family: string; bytes: Uint8Array }[];
  failOn: Set<string>;
} {
  const registered: { family: string; bytes: Uint8Array }[] = [];
  const failOn = new Set<string>();
  const target: FontTarget = {
    get missingFonts() {
      return missing;
    },
    registerFont: (family, bytes) => {
      if (failOn.has(family)) return Promise.reject(new Error('bad font'));
      registered.push({ family, bytes: bytes as Uint8Array });
      return Promise.resolve([]);
    },
  };
  return { target, registered, failOn };
}

/** Ответ `fetch` с заданными байтами. */
function okResponse(bytes: number[]): Response {
  return {
    ok: true,
    status: 200,
    statusText: 'OK',
    arrayBuffer: () => Promise.resolve(new Uint8Array(bytes).buffer),
  } as unknown as Response;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('loadFontsForDocument', () => {
  it('fetches every missing family and registers it', async () => {
    const { target, registered } = fakeTarget(['Noto Naskh Arabic', 'Arial']);
    const urls: string[] = [];
    vi.stubGlobal('fetch', (url: string) => {
      urls.push(url);
      return Promise.resolve(okResponse([1, 2, 3]));
    });

    const result = await loadFontsForDocument(target, (family) => `/fonts/${family}.ttf`);

    expect(urls.sort()).toEqual(['/fonts/Arial.ttf', '/fonts/Noto Naskh Arabic.ttf']);
    expect(registered.map((r) => r.family).sort()).toEqual(['Arial', 'Noto Naskh Arabic']);
    expect(result.loaded.sort()).toEqual(['Arial', 'Noto Naskh Arabic']);
    expect(result.failed).toEqual([]);
  });

  it('skips a family whose resolver returns null without a request', async () => {
    const { target, registered } = fakeTarget(['Missing']);
    const fetchSpy = vi.fn();
    vi.stubGlobal('fetch', fetchSpy);

    const result = await loadFontsForDocument(target, () => null);

    expect(fetchSpy).not.toHaveBeenCalled();
    expect(registered).toEqual([]);
    expect(result.failed).toEqual(['Missing']);
  });

  it('keeps going when one font fails to download', async () => {
    const { target, registered } = fakeTarget(['Good', 'Bad']);
    vi.stubGlobal('fetch', (url: string) =>
      url.includes('Bad')
        ? Promise.resolve({ ok: false, status: 404, statusText: 'Not Found' } as Response)
        : Promise.resolve(okResponse([9])),
    );
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);

    const result = await loadFontsForDocument(target, (family) => `/fonts/${family}.ttf`);

    expect(registered.map((r) => r.family)).toEqual(['Good']);
    expect(result.loaded).toEqual(['Good']);
    expect(result.failed).toEqual(['Bad']);
    expect(warn).toHaveBeenCalledOnce();
  });

  it('reports a font the engine rejects as failed', async () => {
    const { target, failOn } = fakeTarget(['Broken']);
    failOn.add('Broken');
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([0])));
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);

    const result = await loadFontsForDocument(target, () => '/fonts/broken.ttf');

    expect(result.loaded).toEqual([]);
    expect(result.failed).toEqual(['Broken']);
  });

  it('rethrows the first error when onError is throw', async () => {
    const { target } = fakeTarget(['Bad']);
    vi.stubGlobal('fetch', () =>
      Promise.resolve({ ok: false, status: 500, statusText: 'Server Error' } as Response),
    );

    await expect(
      loadFontsForDocument(target, () => '/fonts/bad.ttf', { onError: 'throw' }),
    ).rejects.toThrow(/500/);
  });

  it('deduplicates repeated family names', async () => {
    const { target, registered } = fakeTarget(['Arial', 'Arial']);
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([1])));

    await loadFontsForDocument(target, () => '/fonts/a.ttf');

    expect(registered).toHaveLength(1);
  });
});
