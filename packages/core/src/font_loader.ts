// Загрузка шрифтов, которых нет в движке.
//
// В `doc-converter-render` вшиты только сабсеты Carlito: документ, назвавший
// другую гарнитуру, меряется и рисуется Carlito — ширины и глифы расходятся
// молча. Вшивать все шрифты мира нельзя (бюджеты `.size-limit.mjs`), поэтому
// шрифт приходит из сети: вьюер отдаёт список недостающих семейств
// (`missingFonts`), вызывающий решает, откуда их взять, а эта функция
// скачивает, регистрирует и перераскладывает документ.
//
// Загрузки и успешно полученные байты делятся глобально по resolved URL. Кэш
// переживает отдельные открытия и `destroy` вьюеров, поэтому хост управляет его
// временем жизни через `clearFontByteCache`; неудачные загрузки из него удаляются.

/** Что загрузчику нужно от вьюера: список недостающих семейств и регистрация. */
export interface FontTarget {
  /** Семейства, которых документ требует, а движок не знает. */
  readonly missingFonts: readonly string[];
  /**
   * Зарегистрировать шрифт и перераскладывать документ. Возвращает новые
   * размеры страниц; неверные байты отклоняют промис.
   */
  registerFont(family: string, bytes: ArrayBuffer | Uint8Array): Promise<unknown>;
}

/** Настройки загрузки. */
export interface LoadFontsOptions {
  /**
   * Отмена прекращает ожидание этого вызова и его дальнейшие регистрации, но не
   * отменяет общий `fetch`: тем же запросом могут пользоваться другие вьюеры.
   * Уже загруженные шрифты остаются зарегистрированными — откатывать регистрацию
   * дороже, чем она стоит.
   */
  signal?: AbortSignal;
  /**
   * Что делать с семейством, которое не удалось загрузить или разобрать.
   * По умолчанию — `console.warn` и продолжение: один недоступный шрифт не
   * должен ронять остальные. `throw` — отклонить промис первой ошибкой.
   */
  onError?: 'warn' | 'throw';
}

/** Итог загрузки: что зарегистрировано и что осталось недоступным. */
export interface LoadFontsResult {
  /** Семейства, зарегистрированные и учтённые перераскладкой. */
  loaded: string[];
  /** Семейства, которые загрузить или разобрать не удалось. */
  failed: string[];
  /** Семейства, которых документ всё ещё требует после перераскладки. */
  missing: string[];
}

const fontByteCache = new Map<string, Promise<Uint8Array>>();

/**
 * Очистить глобальный кэш загруженных и загружаемых шрифтов.
 *
 * Успешные байты удерживаются без ограничения по времени и общими для всех
 * вьюеров и открытий документов, пока хост или тест не вызовет эту функцию.
 * Неудачные промисы удаляются автоматически, чтобы следующий вызов мог
 * повторить запрос. Очистка не отменяет уже идущие `fetch` и не мешает их
 * текущим ожиданиям завершиться, но освобождает ссылки кэша на их промисы.
 */
export function clearFontByteCache(): void {
  fontByteCache.clear();
}

/** Chrome 90-compatible аналог более позднего `AbortSignal.throwIfAborted`. */
function throwIfFontLoadAborted(signal: AbortSignal | undefined): void {
  if (signal?.aborted === true) {
    throw signal.reason ?? new DOMException('Font loading aborted', 'AbortError');
  }
}

/** Получить общий запрос; `AbortSignal` намеренно не пробрасывается в `fetch`. */
function getSharedFontBytes(url: string): Promise<Uint8Array> {
  const cached = fontByteCache.get(url);
  if (cached !== undefined) return cached;

  const pending = (async () => {
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`font request failed: ${response.status} ${response.statusText} (${url})`);
    }
    return new Uint8Array(await response.arrayBuffer());
  })();
  fontByteCache.set(url, pending);
  void pending.catch(() => {
    // После clear/retry в Map может уже быть новый запрос — его не удаляем.
    if (fontByteCache.get(url) === pending) fontByteCache.delete(url);
  });
  return pending;
}

/** Ожидать общий запрос только до отмены этого конкретного вызова. */
function waitForFontBytes(
  pending: Promise<Uint8Array>,
  signal: AbortSignal | undefined,
): Promise<Uint8Array> {
  if (signal === undefined) return pending;
  throwIfFontLoadAborted(signal);

  return new Promise((resolve, reject) => {
    const onAbort = () => {
      signal.removeEventListener('abort', onAbort);
      reject(signal.reason);
    };
    signal.addEventListener('abort', onAbort, { once: true });
    void pending.then(
      (bytes) => {
        signal.removeEventListener('abort', onAbort);
        if (signal.aborted) {
          reject(signal.reason);
          return;
        }
        resolve(bytes);
      },
      (error: unknown) => {
        signal.removeEventListener('abort', onAbort);
        if (signal.aborted) {
          reject(signal.reason);
          return;
        }
        reject(error);
      },
    );
  });
}

/**
 * Скачать и зарегистрировать шрифты для недостающих семейств документа.
 *
 * Для каждого имени из `target.missingFonts` вызывается `resolve(family)` —
 * он отдаёт URL шрифта либо `null`, если шрифта для этого семейства нет
 * (тогда имя попадает в `failed` без сетевого запроса). Загрузка идёт
 * параллельно; регистрация — по одному шрифту, потому что каждая
 * перераскладывает документ. Одинаковые resolved URL используют общий запрос и
 * байты даже для разных семейств и вьюеров, но регистрируются независимо.
 * Перед каждой регистрацией байты копируются, чтобы transfer или мутация в
 * `registerFont` не повредили кэш и других получателей.
 *
 * Ошибка одного шрифта не отменяет остальные: документ остаётся читаемым на
 * Carlito, а имя возвращается в `failed` и снова в `missing`. Отмена не считается
 * ошибкой шрифта и не сопровождается предупреждением.
 *
 * @param target — вьюер: `missingFonts` и `registerFont`
 * @param resolve — имя семейства → URL шрифта (или `null`)
 * @param options — отмена и политика ошибок
 * @returns что загружено, что не удалось и что документ всё ещё требует
 */
export async function loadFontsForDocument(
  target: FontTarget,
  resolve: (family: string) => string | null | undefined,
  options: LoadFontsOptions = {},
): Promise<LoadFontsResult> {
  throwIfFontLoadAborted(options.signal);
  const families = [...new Set(target.missingFonts)];
  const loaded: string[] = [];
  const failed: string[] = [];
  const onError = options.onError ?? 'warn';

  const fetched = await Promise.all(
    families.map(async (family) => {
      throwIfFontLoadAborted(options.signal);
      const url = resolve(family);
      if (url === null || url === undefined || url === '') return { family, bytes: null };
      try {
        const bytes = await waitForFontBytes(getSharedFontBytes(url), options.signal);
        throwIfFontLoadAborted(options.signal);
        return { family, bytes };
      } catch (error) {
        if (options.signal?.aborted === true) throwIfFontLoadAborted(options.signal);
        if (onError === 'throw') throw error;
        console.warn(`[fonts] ${family} не загружен: ${String(error)}`);
        return { family, bytes: null };
      }
    }),
  );

  for (const { family, bytes } of fetched) {
    throwIfFontLoadAborted(options.signal);
    if (bytes === null) {
      failed.push(family);
      continue;
    }
    try {
      throwIfFontLoadAborted(options.signal);
      await target.registerFont(family, bytes.slice());
      throwIfFontLoadAborted(options.signal);
      loaded.push(family);
    } catch (error) {
      if (options.signal?.aborted === true) throwIfFontLoadAborted(options.signal);
      if (onError === 'throw') throw error;
      console.warn(`[fonts] ${family} не зарегистрирован: ${String(error)}`);
      failed.push(family);
    }
  }

  throwIfFontLoadAborted(options.signal);
  return { loaded, failed, missing: [...target.missingFonts] };
}
