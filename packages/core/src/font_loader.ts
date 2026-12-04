// Загрузка шрифтов, которых нет в движке.
//
// В `doc-converter-render` вшиты только сабсеты Carlito: документ, назвавший
// другую гарнитуру, меряется и рисуется Carlito — ширины и глифы расходятся
// молча. Вшивать все шрифты мира нельзя (бюджеты `.size-limit.mjs`), поэтому
// шрифт приходит из сети: вьюер отдаёт список недостающих семейств
// (`missingFonts`), вызывающий решает, откуда их взять, а эта функция
// скачивает, регистрирует и перераскладывает документ.
//
// Кэша здесь нет намеренно: повторный `fetch` того же URL попадает в
// HTTP-кэш браузера, а собственный кэш байтов дублировал бы его и держал
// шрифты в памяти после `destroy`.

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
   * Отмена: `fetch` прерывается, а уже загруженные шрифты остаются
   * зарегистрированными — откатывать регистрацию дороже, чем она стоит.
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

/**
 * Скачать и зарегистрировать шрифты для недостающих семейств документа.
 *
 * Для каждого имени из `target.missingFonts` вызывается `resolve(family)` —
 * он отдаёт URL шрифта либо `null`, если шрифта для этого семейства нет
 * (тогда имя попадает в `failed` без сетевого запроса). Загрузка идёт
 * параллельно; регистрация — по одному шрифту, потому что каждая
 * перераскладывает документ.
 *
 * Ошибка одного шрифта не отменяет остальные: документ остаётся читаемым на
 * Carlito, а имя возвращается в `failed` и снова в `missing`.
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
  const families = [...new Set(target.missingFonts)];
  const loaded: string[] = [];
  const failed: string[] = [];
  const onError = options.onError ?? 'warn';

  const fetched = await Promise.all(
    families.map(async (family) => {
      const url = resolve(family);
      if (url === null || url === undefined || url === '') return { family, bytes: null };
      try {
        const response = await fetch(url, options.signal ? { signal: options.signal } : {});
        if (!response.ok) {
          throw new Error(`font request failed: ${response.status} ${response.statusText} (${url})`);
        }
        return { family, bytes: new Uint8Array(await response.arrayBuffer()) };
      } catch (error) {
        if (options.signal?.aborted === true) throw error;
        if (onError === 'throw') throw error;
        console.warn(`[fonts] ${family} не загружен: ${String(error)}`);
        return { family, bytes: null };
      }
    }),
  );

  for (const { family, bytes } of fetched) {
    if (bytes === null) {
      failed.push(family);
      continue;
    }
    try {
      await target.registerFont(family, bytes);
      loaded.push(family);
    } catch (error) {
      if (onError === 'throw') throw error;
      console.warn(`[fonts] ${family} не зарегистрирован: ${String(error)}`);
      failed.push(family);
    }
  }

  return { loaded, failed, missing: [...target.missingFonts] };
}
