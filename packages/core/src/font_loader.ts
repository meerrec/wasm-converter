// Загрузка шрифтов, которых нет в движке.
//
// В `FontRegistry` по умолчанию вшит только regular-сабсет Carlito: документ,
// назвавший другую гарнитуру (или non-regular лицо Carlito до регистрации),
// меряется и рисуется этим regular — ширины и глифы расходятся молча.
// Вшивать все шрифты мира нельзя (бюджеты `.size-limit.mjs`), поэтому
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
  /**
   * Зарегистрировать лицо семейства: `weight` — 400 или 700, `style` —
   * `normal` или `italic`. Необязателен: без него загрузчик регистрирует
   * только regular через {@link FontTarget.registerFont}.
   */
  registerFontFace?(
    family: string,
    weight: 400 | 700,
    style: 'normal' | 'italic',
    bytes: ArrayBuffer | Uint8Array,
  ): Promise<unknown>;
  /**
   * Пакетная регистрация одного лица БЕЗ перераскладки документа. Используется
   * только вместе с {@link FontTarget.relayoutFonts}: загрузчик регистрирует
   * весь пакет и делает одну перераскладку в конце, а не на каждое начертание.
   */
  registerFontFaceBatch?(
    family: string,
    weight: 400 | 700,
    style: 'normal' | 'italic',
    bytes: ArrayBuffer | Uint8Array,
  ): Promise<unknown>;
  /** Одна перераскладка после серии `registerFontFaceBatch`. */
  relayoutFonts?(): Promise<unknown>;
}

/** Начертание семейства, запрашиваемое у {@link loadFontsForDocument}. */
export type FontFaceKind = 'regular' | 'bold' | 'italic' | 'bold-italic';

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
  /**
   * Начертания, которые нужно загрузить для каждого недостающего семейства.
   * По умолчанию — ровно `['regular']` (поведение до введения `faces`).
   * Non-regular начертания регистрируются через `target.registerFontFace`;
   * если у цели его нет, семейство считается неудачно загруженным, а regular
   * не записывается под видом bold/italic.
   */
  faces?: readonly FontFaceKind[];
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

const NON_REGULAR_FACE_PARAMS: Record<
  Exclude<FontFaceKind, 'regular'>,
  { weight: 400 | 700; style: 'normal' | 'italic' }
> = {
  bold: { weight: 700, style: 'normal' },
  italic: { weight: 400, style: 'italic' },
  'bold-italic': { weight: 700, style: 'italic' },
};

/**
 * Скачать и зарегистрировать шрифты для недостающих семейств документа.
 *
 * Для каждого имени из снимка `target.missingFonts` (без дублей, снятого до
 * начала регистраций) вызывается `resolve(family, face)` для каждого начертания
 * из `options.faces` (по умолчанию — ровно `['regular']`). Старые
 * одноаргументные `resolve(family)` компилируются и работают без изменений:
 * второй аргумент они игнорируют. `null`/`undefined`/`''` от resolver означают,
 * что шрифта нет: имя попадает в `failed` без запроса.
 *
 * Загрузка всех URL идёт параллельно; регистрация — последовательно по одному
 * лицу, потому что каждая перераскладывает документ. `regular` идёт через
 * `registerFont`, остальные — через `registerFontFace` с соответствующими
 * `weight`/`style`. Одинаковые resolved URL используют общий запрос и байты,
 * но регистрируются независимо. Перед каждой регистрацией байты копируются,
 * чтобы transfer или мутация не повредили кэш и других получателей.
 *
 * Семейство попадает в `loaded` только если все запрошенные начертания
 * зарегистрированы; если хотя бы одно не удалось или не найдено, семейство
 * попадает в `failed` (один раз), даже если остальные лица успели зарегистрироваться.
 * Отмена не считается ошибкой шрифта и не маскируется в `failed`/`warn`.
 *
 * @param target — вьюер: `missingFonts`, `registerFont` и (для non-regular) `registerFontFace`
 * @param resolve — (семейство, начертание) → URL шрифта (или `null`); legacy — `(family) => URL`
 * @param options — начертания, отмена и политика ошибок
 * @returns что загружено целиком, что не удалось и что документ всё ещё требует
 */
export async function loadFontsForDocument(
  target: FontTarget,
  resolve: (family: string, face: FontFaceKind) => string | null | undefined,
  options: LoadFontsOptions = {},
): Promise<LoadFontsResult> {
  throwIfFontLoadAborted(options.signal);
  const families = [...new Set(target.missingFonts)];
  // Отсутствие options.faces — признак старого вызова: запрашивается только
  // regular, одноаргументный resolver игнорирует второй аргумент 'regular'.
  const requestedFaces = options.faces;
  const faces: readonly FontFaceKind[] =
    requestedFaces === undefined
      ? ['regular']
      : requestedFaces.length > 0
        ? [...new Set(requestedFaces)]
        : ['regular'];

  const loaded: string[] = [];
  const failed: string[] = [];
  const onError = options.onError ?? 'warn';

  const fetched = await Promise.all(
    families.map(async (family) => {
      throwIfFontLoadAborted(options.signal);
      const faceResults = await Promise.all(
        faces.map(async (face) => {
          const url = resolve(family, face);
          if (url === null || url === undefined || url === '') return { face, bytes: null };
          try {
            const bytes = await waitForFontBytes(getSharedFontBytes(url), options.signal);
            throwIfFontLoadAborted(options.signal);
            return { face, bytes };
          } catch (error) {
            if (options.signal?.aborted === true) throwIfFontLoadAborted(options.signal);
            if (onError === 'throw') throw error;
            return { face, bytes: null, error };
          }
        }),
      );
      return { family, faceResults };
    }),
  );

  // Пакетный режим вьюера: N начертаний иначе вызывали бы N полных раскладок,
  // сбрасывая DOM TextLayer и заставляя воркер лейаутить заново на каждое лицо.
  const registerBatch = target.registerFontFaceBatch?.bind(target);
  const relayoutBatch = target.relayoutFonts?.bind(target);
  const canBatch = registerBatch !== undefined && relayoutBatch !== undefined;
  let registeredAny = false;

  let thrownInTry = false;
  try {
    for (const { family, faceResults } of fetched) {
      throwIfFontLoadAborted(options.signal);
      let familyFailed = false;
      let firstError: unknown;

      for (const { face, bytes, error } of faceResults) {
        throwIfFontLoadAborted(options.signal);
        if (bytes === null) {
          familyFailed = true;
          if (error !== undefined && firstError === undefined) firstError = error;
          continue;
        }
        try {
          throwIfFontLoadAborted(options.signal);
          if (canBatch) {
            const { weight, style } =
              face === 'regular'
                ? { weight: 400 as const, style: 'normal' as const }
                : NON_REGULAR_FACE_PARAMS[face];
            await registerBatch(family, weight, style, bytes.slice());
            registeredAny = true;
          } else if (face === 'regular') {
            await target.registerFont(family, bytes.slice());
          } else {
            const registerFace = target.registerFontFace;
            if (registerFace === undefined) {
              throw new Error(
                `registerFontFace is required for non-regular face "${face}" of ${family}`,
              );
            }
            const { weight, style } = NON_REGULAR_FACE_PARAMS[face];
            await registerFace.call(target, family, weight, style, bytes.slice());
          }
          throwIfFontLoadAborted(options.signal);
        } catch (error) {
          if (options.signal?.aborted === true) throwIfFontLoadAborted(options.signal);
          if (onError === 'throw') throw error;
          familyFailed = true;
          if (firstError === undefined) firstError = error;
        }
      }

      if (familyFailed) {
        failed.push(family);
        if (onError === 'warn' && firstError !== undefined) {
          console.warn(`[fonts] ${family} не загружен целиком: ${String(firstError)}`);
        }
      } else {
        loaded.push(family);
      }
    }
  } catch (error) {
    thrownInTry = true;
    throw error;
  } finally {
    // При отмене старого поколения relayout не зовём: его результат всё равно
    // игнорируется поколением, а поздний relayout мог бы переразложить новый open.
    if (canBatch && registeredAny && options.signal?.aborted !== true) {
      try {
        await relayoutBatch();
      } catch (relayoutError) {
        // Исходная ошибка (например, отклонённая регистрация) важнее ошибки
        // финального relayout: не маскируем её вторичным исключением.
        if (!thrownInTry) throw relayoutError;
      }
    }
  }

  throwIfFontLoadAborted(options.signal);
  return { loaded, failed, missing: [...target.missingFonts] };
}
