import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  clearFontByteCache,
  loadFontsForDocument,
  type FontFaceKind,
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

describe('loadFontsForDocument с faces', () => {
  const FOUR_FACES: readonly FontFaceKind[] = ['regular', 'bold', 'italic', 'bold-italic'];
  const BYTES_BY_URL: Record<string, number[]> = {
    '/fonts/Arial-regular.ttf': [10],
    '/fonts/Arial-bold.ttf': [20],
    '/fonts/Arial-italic.ttf': [30],
    '/fonts/Arial-bold-italic.ttf': [40],
    '/fonts/Times-bold.ttf': [21],
  };

  function faceTarget(missing: string[]) {
    const calls: {
      kind: 'regular' | 'face';
      family: string;
      weight?: 400 | 700;
      style?: 'normal' | 'italic';
      bytes: Uint8Array;
    }[] = [];
    const failFaces = new Set<string>();
    let liveMissing = [...missing];
    let beforeRegister: (() => Promise<void>) | undefined;

    const runGate = async () => {
      const gate = beforeRegister;
      beforeRegister = undefined;
      if (gate !== undefined) await gate();
    };

    const target: FontTarget = {
      get missingFonts() {
        return liveMissing;
      },
      registerFont: async (family, bytes) => {
        await runGate();
        if (failFaces.has(`${family}:regular`)) throw new Error('regular rejected');
        const copy = bytes as Uint8Array;
        calls.push({ kind: 'regular', family, bytes: copy });
      },
      registerFontFace: async (family, weight, style, bytes) => {
        await runGate();
        const face: FontFaceKind =
          weight === 700 && style === 'normal'
            ? 'bold'
            : weight === 400 && style === 'italic'
              ? 'italic'
              : 'bold-italic';
        if (failFaces.has(`${family}:${face}`)) throw new Error('face rejected');
        const copy = bytes as Uint8Array;
        calls.push({ kind: 'face', family, weight, style, bytes: copy });
      },
    };

    return {
      target,
      calls,
      failFaces,
      gateNextRegistration: (gate: () => Promise<void>) => {
        beforeRegister = gate;
      },
      setMissingFonts: (next: string[]) => {
        liveMissing = next;
      },
    };
  }

  function stubFaceFetch() {
    const urls: string[] = [];
    vi.stubGlobal('fetch', (url: string) => {
      urls.push(url);
      return Promise.resolve(okResponse(BYTES_BY_URL[url] ?? [99]));
    });
    return urls;
  }

  it('legacy: default faces is exactly regular, registerFontFace is not touched', async () => {
    const { target, calls } = faceTarget(['Arial']);
    const urls = stubFaceFetch();
    const registerFaceSpy = vi.spyOn(target, 'registerFontFace');
    const legacyResolve = vi.fn((family: string) => `/fonts/${family}-regular.ttf`);

    const result = await loadFontsForDocument(target, legacyResolve);

    expect(urls).toEqual(['/fonts/Arial-regular.ttf']);
    expect(legacyResolve).toHaveBeenCalledTimes(1);
    expect(legacyResolve).toHaveBeenCalledWith('Arial', 'regular');
    expect(registerFaceSpy).not.toHaveBeenCalled();
    expect(calls).toEqual([
      { kind: 'regular', family: 'Arial', bytes: new Uint8Array([10]) },
    ]);
    expect(result).toEqual({ loaded: ['Arial'], failed: [], missing: ['Arial'] });
  });

  it('explicit faces [regular] calls a one-arg resolver with (family, face) safely', async () => {
    const { target, calls } = faceTarget(['Arial']);
    stubFaceFetch();
    const legacyResolve = vi.fn((family: string) => `/fonts/${family}-regular.ttf`);

    const result = await loadFontsForDocument(target, legacyResolve, { faces: ['regular'] });

    expect(legacyResolve).toHaveBeenCalledWith('Arial', 'regular');
    expect(calls).toHaveLength(1);
    expect(result.loaded).toEqual(['Arial']);
    expect(result.failed).toEqual([]);
  });

  it('resolver with default second parameter or rest args receives all non-regular faces', async () => {
    for (const rest of [false, true] as const) {
      const { target, calls } = faceTarget(['Arial']);
      stubFaceFetch();
      const seen: [string, FontFaceKind][] = [];
      const record = (family: string, face: FontFaceKind) => {
        seen.push([family, face]);
        return `/fonts/${family}-${face}.ttf`;
      };
      const resolver = rest
        ? (...args: [string, FontFaceKind]) => record(args[0], args[1])
        : (family: string, face: FontFaceKind = 'regular') => record(family, face);

      const result = await loadFontsForDocument(target, resolver, { faces: FOUR_FACES });

      expect(seen).toEqual([
        ['Arial', 'regular'],
        ['Arial', 'bold'],
        ['Arial', 'italic'],
        ['Arial', 'bold-italic'],
      ]);
      expect(calls).toHaveLength(4);
      expect(result).toEqual({ loaded: ['Arial'], failed: [], missing: ['Arial'] });
    }
  });

  it('4-face: resolves (family, face), fetches parallel, registers sequentially with exact params, bytes and copies', async () => {
    const { target, calls, gateNextRegistration } = faceTarget(['Arial']);
    const fetchDeferreds: Record<
      string,
      { promise: Promise<Response>; resolve: (value: Response) => void }
    > = {};
    for (const url of Object.keys(BYTES_BY_URL)) {
      fetchDeferreds[url] = deferred<Response>();
    }
    const started: string[] = [];
    vi.stubGlobal('fetch', (url: string) => {
      started.push(url);
      return fetchDeferreds[url]!.promise;
    });
    const resolveSpy = vi.fn(
      (family: string, face: FontFaceKind) => `/fonts/${family}-${face}.ttf`,
    );
    const firstEntered = deferred<void>();
    const releaseFirst = deferred<void>();
    gateNextRegistration(() => {
      firstEntered.resolve();
      return releaseFirst.promise;
    });

    const loading = loadFontsForDocument(target, resolveSpy, { faces: FOUR_FACES });
    // Все 4 fetch стартуют до разрешения любого ответа и до первой регистрации.
    expect(started.sort()).toEqual(
      Object.keys(BYTES_BY_URL)
        .filter((u) => u.includes('Arial'))
        .sort(),
    );
    expect(calls).toEqual([]);

    for (const url of started) {
      fetchDeferreds[url]!.resolve(okResponse(BYTES_BY_URL[url]!));
    }
    await firstEntered.promise;
    // Первая регистрация ещё не завершилась — остальные лица не начинались.
    expect(calls).toEqual([]);
    releaseFirst.resolve();
    const result = await loading;

    expect(resolveSpy.mock.calls).toEqual([
      ['Arial', 'regular'],
      ['Arial', 'bold'],
      ['Arial', 'italic'],
      ['Arial', 'bold-italic'],
    ]);
    expect(calls).toEqual([
      { kind: 'regular', family: 'Arial', bytes: new Uint8Array([10]) },
      { kind: 'face', family: 'Arial', weight: 700, style: 'normal', bytes: new Uint8Array([20]) },
      { kind: 'face', family: 'Arial', weight: 400, style: 'italic', bytes: new Uint8Array([30]) },
      {
        kind: 'face',
        family: 'Arial',
        weight: 700,
        style: 'italic',
        bytes: new Uint8Array([40]),
      },
    ]);
    expect(new Set(calls.map((c) => c.bytes)).size).toBe(4);
    expect(result.loaded).toEqual(['Arial']);
    expect(result.failed).toEqual([]);

    // Повторный вызов берёт те же байты из кэша, но получает свежие копии.
    calls[0]!.bytes[0] = 77;
    const countBefore = calls.length;
    const second = await loadFontsForDocument(
      target,
      resolveSpy,
      { faces: FOUR_FACES },
    );
    expect(second.loaded).toEqual(['Arial']);
    expect(calls.length).toBe(countBefore + 4);
    expect(calls[countBefore]!.bytes[0]).toBe(10);
    expect(calls[countBefore]!.bytes).not.toBe(calls[0]!.bytes);
  });

  it('missing is the actual target.missingFonts after registrations', async () => {
    const { target, setMissingFonts } = faceTarget(['Arial']);
    stubFaceFetch();
    const originalRegister = target.registerFont.bind(target);
    target.registerFont = async (family, bytes) => {
      await originalRegister(family, bytes);
      setMissingFonts([]);
    };

    const result = await loadFontsForDocument(target, (family, face) => `/fonts/${family}-${face}.ttf`);

    expect(result.loaded).toEqual(['Arial']);
    expect(result.missing).toEqual([]);
  });

  it('one failed face (fetch 404, null URL or registerFontFace reject) fails the family once without duplicates', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    for (const failure of ['fetch', 'null-url', 'register'] as const) {
      const { target, failFaces } = faceTarget(['Arial', 'Times']);
      vi.stubGlobal('fetch', (url: string) =>
        failure === 'fetch' && url === '/fonts/Arial-italic.ttf'
          ? Promise.resolve({ ok: false, status: 404, statusText: 'Not Found' } as Response)
          : Promise.resolve(okResponse(BYTES_BY_URL[url] ?? [55, 66])),
      );
      if (failure === 'register') failFaces.add('Arial:bold');

      const result = await loadFontsForDocument(
        target,
        (family, face) =>
          failure === 'null-url' && family === 'Arial' && face === 'bold-italic'
            ? null
            : family === 'Arial'
              ? `/fonts/${family}-${face}.ttf`
              : '/fonts/Times-bold.ttf',
        { faces: FOUR_FACES },
      );

      expect(result.failed, failure).toEqual(['Arial']);
      expect(result.loaded, failure).toEqual(['Times']);
      expect(new Set(result.failed).size).toBe(result.failed.length);
    }
  });

  it('abort during 4-face registration rejects and never marks family failed', async () => {
    const controller = new AbortController();
    const { target, calls } = faceTarget(['Arial']);
    stubFaceFetch();
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const originalFace = target.registerFontFace!.bind(target);
    target.registerFontFace = async (family, weight, style, bytes) => {
      await originalFace(family, weight, style, bytes);
      controller.abort();
    };

    await expect(
      loadFontsForDocument(target, (family, face) => `/fonts/${family}-${face}.ttf`, {
        faces: FOUR_FACES,
        signal: controller.signal,
      }),
    ).rejects.toMatchObject({ name: 'AbortError' });

    expect(calls).toHaveLength(2);
    expect(warn).not.toHaveBeenCalled();
  });

  it('without registerFontFace non-regular is an honest failure and regular bytes are never written as bold', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const registered: { family: string; bytes: Uint8Array }[] = [];
    const target: FontTarget = {
      missingFonts: ['Arial'],
      registerFont: (family, bytes) => {
        registered.push({ family, bytes: bytes as Uint8Array });
        return Promise.resolve([]);
      },
    };
    stubFaceFetch();

    const result = await loadFontsForDocument(
      target,
      (family, face) => `/fonts/${family}-${face}.ttf`,
      { faces: ['bold', 'regular', 'bold-italic'] },
    );

    expect(registered).toEqual([{ family: 'Arial', bytes: new Uint8Array([10]) }]);
    expect(result.loaded).toEqual([]);
    expect(result.failed).toEqual(['Arial']);
    expect(warn).toHaveBeenCalledOnce();
  });

  it('four-face families with missingFonts snapshot are not re-entered when registerFont mutates target.missingFonts', async () => {
    const missing = ['Arial'];
    const seen: string[] = [];
    const target: FontTarget = {
      get missingFonts() {
        return missing;
      },
      registerFont: () => {
        missing.push('LateFamily');
        return Promise.resolve([]);
      },
    };
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([1])));

    await loadFontsForDocument(
      target,
      (family) => {
        seen.push(family);
        return `/fonts/${family}.ttf`;
      },
    );

    expect(seen).toEqual(['Arial']);
  });

  it('batch hooks register all faces without per-face relayout and flush once at end', async () => {
    const { target, calls, setMissingFonts } = faceTarget(['Arial', 'Calibri']);
    stubFaceFetch();
    const batchCalls: string[] = [];
    target.registerFontFaceBatch = (family, weight, style) => {
      batchCalls.push(`${family}:${weight}:${style}`);
      return Promise.resolve();
    };
    target.relayoutFonts = () => {
      batchCalls.push('relayout');
      setMissingFonts([]);
      return Promise.resolve();
    };

    const result = await loadFontsForDocument(
      target,
      (family, face) => `/fonts/${family}-${face}.ttf`,
      { faces: ['regular', 'bold'] },
    );

    expect(calls).toEqual([]);
    expect(batchCalls).toEqual([
      'Arial:400:normal',
      'Arial:700:normal',
      'Calibri:400:normal',
      'Calibri:700:normal',
      'relayout',
    ]);
    expect(result).toEqual({ loaded: ['Arial', 'Calibri'], failed: [], missing: [] });
  });

  it('batch mode flushes relayout once after partial failure and keeps family failure once', async () => {
    const { target, setMissingFonts } = faceTarget(['Arial', 'Calibri']);
    stubFaceFetch();
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const batchCalls: string[] = [];
    target.registerFontFaceBatch = (family, weight, style) => {
      batchCalls.push(`${family}:${weight}:${style}`);
      if (family === 'Arial' && weight === 700) return Promise.reject(new Error('bad bold'));
      return Promise.resolve();
    };
    target.relayoutFonts = () => {
      batchCalls.push('relayout');
      setMissingFonts(['Arial']);
      return Promise.resolve();
    };

    const result = await loadFontsForDocument(
      target,
      (family, face) => `/fonts/${family}-${face}.ttf`,
      { faces: ['regular', 'bold'] },
    );

    expect(batchCalls).toEqual([
      'Arial:400:normal',
      'Arial:700:normal',
      'Calibri:400:normal',
      'Calibri:700:normal',
      'relayout',
    ]);
    expect(result).toEqual({ loaded: ['Calibri'], failed: ['Arial'], missing: ['Arial'] });
    expect(warn).toHaveBeenCalledOnce();
  });

  it('batch mode on abort does not relayout stale generation and never masks AbortError', async () => {
    const controller = new AbortController();
    const reason = new DOMException('new generation started', 'AbortError');
    const relayoutSpy = vi.fn(() => Promise.reject(new Error('viewer destroyed by new open')));
    const target: FontTarget = {
      missingFonts: ['Arial', 'Calibri'],
      registerFont: () => Promise.resolve([]),
      registerFontFaceBatch: () => {
        controller.abort(reason);
        return Promise.resolve();
      },
      relayoutFonts: relayoutSpy,
    };
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([1])));

    const pending = loadFontsForDocument(
      target,
      (family, face) => `/fonts/${family}-${face}.ttf`,
      { faces: ['regular'], signal: controller.signal },
    );

    await expect(pending).rejects.toBe(reason);
    expect(relayoutSpy).not.toHaveBeenCalled();
  });

  it('batch mode keeps original registration error when cleanup relayout also fails', async () => {
    const relayoutSpy = vi.fn(() => Promise.reject(new Error('relayout failed')));
    const target: FontTarget = {
      missingFonts: ['Arial'],
      registerFont: () => Promise.resolve([]),
      registerFontFaceBatch: (_family, weight) =>
        weight === 400 ? Promise.resolve() : Promise.reject(new Error('bad ttf')),
      relayoutFonts: relayoutSpy,
    };
    vi.stubGlobal('fetch', () => Promise.resolve(okResponse([1])));

    await expect(loadFontsForDocument(
      target,
      (family, face) => `/fonts/${family}-${face}.ttf`,
      { faces: ['regular', 'bold'], onError: 'throw' },
    )).rejects.toThrow('bad ttf');
  });
});
