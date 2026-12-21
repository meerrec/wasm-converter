import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  clearFontByteCache,
  loadFontsForDocument,
  type FontTarget,
} from '../src/font_loader.js';

/** Вьюер-заглушка: запоминает регистрации и отдаёт заданный список недостающих. */
function fakeTarget(
  missing: string[],
  onRegister?: (family: string) => void,
): {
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
      onRegister?.(family);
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

/** Промис, который тест завершает вручную после проверки промежуточного состояния. */
function deferred<T>(): {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (error: unknown) => void;
} {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

afterEach(() => {
  clearFontByteCache();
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

  it('shares an in-flight fetch across targets but registers SimSun and NSimSun separately', async () => {
    const response = deferred<Response>();
    const fetchSpy = vi.fn(() => response.promise);
    vi.stubGlobal('fetch', fetchSpy);
    const simsun = fakeTarget(['SimSun']);
    const nsimsun = fakeTarget(['NSimSun']);
    const resolve = () => '/fonts/simsun.ttf';

    const first = loadFontsForDocument(simsun.target, resolve);
    const second = loadFontsForDocument(nsimsun.target, resolve);

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledWith('/fonts/simsun.ttf');
    response.resolve(okResponse([4, 5, 6]));
    await Promise.all([first, second]);

    expect(simsun.registered.map((r) => r.family)).toEqual(['SimSun']);
    expect(nsimsun.registered.map((r) => r.family)).toEqual(['NSimSun']);
    expect([...simsun.registered[0]!.bytes]).toEqual([4, 5, 6]);
    expect([...nsimsun.registered[0]!.bytes]).toEqual([4, 5, 6]);
    expect(simsun.registered[0]!.bytes).not.toBe(nsimsun.registered[0]!.bytes);
  });

  it('reuses successful bytes across targets without another request', async () => {
    const fetchSpy = vi.fn(() => Promise.resolve(okResponse([7, 8])));
    vi.stubGlobal('fetch', fetchSpy);
    const firstTarget = fakeTarget(['SimSun']);
    const secondTarget = fakeTarget(['NSimSun']);
    const resolve = () => '/fonts/simsun.ttf';

    await loadFontsForDocument(firstTarget.target, resolve);
    await loadFontsForDocument(secondTarget.target, resolve);

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(secondTarget.registered.map((r) => r.family)).toEqual(['NSimSun']);
    expect([...secondTarget.registered[0]!.bytes]).toEqual([7, 8]);
    expect(firstTarget.registered[0]!.bytes).not.toBe(secondTarget.registered[0]!.bytes);
  });

  it('aborts one waiter without cancelling the shared fetch or another target', async () => {
    const response = deferred<Response>();
    const fetchSpy = vi.fn(() => response.promise);
    vi.stubGlobal('fetch', fetchSpy);
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const controller = new AbortController();
    const abortedTarget = fakeTarget(['SimSun']);
    const otherTarget = fakeTarget(['NSimSun']);
    const resolve = () => '/fonts/simsun.ttf';

    const aborted = loadFontsForDocument(abortedTarget.target, resolve, {
      signal: controller.signal,
    });
    const other = loadFontsForDocument(otherTarget.target, resolve);
    controller.abort();

    await expect(aborted).rejects.toMatchObject({ name: 'AbortError' });
    expect(abortedTarget.registered).toEqual([]);
    expect(warn).not.toHaveBeenCalled();
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledWith('/fonts/simsun.ttf');

    response.resolve(okResponse([3, 2, 1]));
    await other;

    expect(otherTarget.registered.map((r) => r.family)).toEqual(['NSimSun']);
    expect([...otherTarget.registered[0]!.bytes]).toEqual([3, 2, 1]);
    expect(abortedTarget.registered).toEqual([]);
    expect(warn).not.toHaveBeenCalled();
  });

  it('rejects an already-aborted call before fetching or registering', async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal('fetch', fetchSpy);
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const controller = new AbortController();
    controller.abort();
    const { target, registered } = fakeTarget(['SimSun']);

    await expect(
      loadFontsForDocument(target, () => '/fonts/simsun.ttf', { signal: controller.signal }),
    ).rejects.toMatchObject({ name: 'AbortError' });

    expect(fetchSpy).not.toHaveBeenCalled();
    expect(registered).toEqual([]);
    expect(warn).not.toHaveBeenCalled();
  });

  it('stops waiting while the shared response body is still being read', async () => {
    const body = deferred<ArrayBuffer>();
    const arrayBuffer = vi.fn(() => body.promise);
    vi.stubGlobal('fetch', () =>
      Promise.resolve({ ok: true, status: 200, statusText: 'OK', arrayBuffer } as unknown as Response),
    );
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const controller = new AbortController();
    const { target, registered } = fakeTarget(['SimSun']);

    const loading = loadFontsForDocument(target, () => '/fonts/simsun.ttf', {
      signal: controller.signal,
    });
    await vi.waitFor(() => expect(arrayBuffer).toHaveBeenCalledOnce());
    controller.abort();

    await expect(loading).rejects.toMatchObject({ name: 'AbortError' });
    body.resolve(new Uint8Array([1, 2, 3]).buffer);
    await body.promise;

    expect(registered).toEqual([]);
    expect(warn).not.toHaveBeenCalled();
  });

  it('does not start later sequential registrations after abort', async () => {
    const controller = new AbortController();
    const { target, registered } = fakeTarget(['First', 'Second'], () => controller.abort());
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([1])));
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);

    await expect(
      loadFontsForDocument(target, (family) => `/fonts/${family}.ttf`, {
        signal: controller.signal,
      }),
    ).rejects.toMatchObject({ name: 'AbortError' });

    expect(registered.map((r) => r.family)).toEqual(['First']);
    expect(warn).not.toHaveBeenCalled();
  });

  it('isolates cached bytes from registerFont mutation', async () => {
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([1, 2, 3])));
    const firstTarget = fakeTarget(['SimSun'], () => {
      firstTarget.registered[0]!.bytes.fill(99);
    });
    const secondTarget = fakeTarget(['NSimSun']);
    const resolve = () => '/fonts/simsun.ttf';

    await loadFontsForDocument(firstTarget.target, resolve);
    await loadFontsForDocument(secondTarget.target, resolve);

    expect([...firstTarget.registered[0]!.bytes]).toEqual([99, 99, 99]);
    expect([...secondTarget.registered[0]!.bytes]).toEqual([1, 2, 3]);
  });

  it('evicts a failed request so a later call can retry', async () => {
    const fetchSpy = vi
      .fn()
      .mockResolvedValueOnce({ ok: false, status: 500, statusText: 'Server Error' } as Response)
      .mockResolvedValueOnce(okResponse([7]));
    vi.stubGlobal('fetch', fetchSpy);
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const firstTarget = fakeTarget(['SimSun']);
    const secondTarget = fakeTarget(['SimSun']);
    const resolve = () => '/fonts/simsun.ttf';

    const first = await loadFontsForDocument(firstTarget.target, resolve);
    const second = await loadFontsForDocument(secondTarget.target, resolve);

    expect(first.failed).toEqual(['SimSun']);
    expect(second.loaded).toEqual(['SimSun']);
    expect(second.failed).toEqual([]);
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(warn).toHaveBeenCalledOnce();
  });

  it('clearFontByteCache forces a fresh request after successful caching', async () => {
    const fetchSpy = vi.fn(() => Promise.resolve(okResponse([5, 6])));
    vi.stubGlobal('fetch', fetchSpy);
    const firstTarget = fakeTarget(['SimSun']);
    const secondTarget = fakeTarget(['SimSun']);
    const resolve = () => '/fonts/simsun.ttf';

    await loadFontsForDocument(firstTarget.target, resolve);
    clearFontByteCache();
    await loadFontsForDocument(secondTarget.target, resolve);

    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(firstTarget.registered).toHaveLength(1);
    expect(secondTarget.registered).toHaveLength(1);
  });
});
