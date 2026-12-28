// Загрузка системных шрифтов (Local Font Access API) в реестр документа.
//
// В `FontRegistry` по умолчанию вшит только regular-сабсет Carlito: документ,
// назвавший другую гарнитуру, до регистрации меряется и рисуется им — ширины
// и глифы расходятся молча. Сетевой загрузчик (`font_loader.ts`) решает это
// пакетом шрифтов, но на машине пользователя нужные файлы уже есть:
// `queryLocalFonts` отдаёт их байты, и этот модуль регистрирует их под
// именами из `w:rFonts`.
//
// Дополнительно заменяется само умолчание: встроенный Carlito — не настоящий
// Calibri, поэтому при наличии системного Calibri (или метрически близкой
// замены из списка fallback) реестр получает его байты, а PDF — те же байты
// через `extra_families()`. Так экран и экспорт не расходятся.
//
// Каталог системных шрифтов и их байты кэшируются глобально: каталог один на
// машину, а `blob()` одного лица нужен и для замены умолчания, и для явно
// названного семейства. Неудачные промисы удаляются, чтобы следующий вызов
// мог повторить запрос; хост управляет временем жизни через
// `clearSystemFontCache`.

import { type FontTarget, type LoadFontsOptions, type LoadFontsResult } from './font_loader.js';
import { registerFamilyFace } from './worker/fonts.js';

/** Лицо системного шрифта, как его отдаёт Local Font Access API. */
export interface SystemFontData {
  /** Семейство (`Arial`). */
  readonly family: string;
  /** Полное имя (`Arial Bold`). */
  readonly fullName: string;
  /** PostScript-имя (`Arial-BoldMT`). */
  readonly postscriptName: string;
  /** Начертание (`Regular`, `Bold Italic`). */
  readonly style: string;
  /** Байты файла шрифта. */
  blob(): Promise<Blob>;
}

/** Подстановка: какое системное семейство реально зарегистрировано. */
export interface SystemFontSubstitution {
  /** Имя, под которым документ ждёт шрифт. */
  readonly requested: string;
  /** Системное семейство, чьи байты зарегистрированы. */
  readonly resolved: string;
}

/** Итог системной загрузки: сетевой результат + явные подстановки. */
export interface SystemFontLoadResult extends LoadFontsResult {
  /** Чем заменили недостающие семейства и умолчание. */
  substitutions: SystemFontSubstitution[];
}

/** Настройки системной загрузки. */
export interface LoadSystemFontsOptions extends LoadFontsOptions {
  /**
   * Кандидаты на замену умолчания, если системных Calibri/Carlito нет.
   * Порядок — приоритет; по умолчанию распространённые гротески.
   */
  fallbackFamilies?: readonly string[];
  /**
   * Источник каталога системных шрифтов. По умолчанию —
   * `globalThis.queryLocalFonts`. Параметр нужен тестам и хостам со своим
   * доступом к шрифтам.
   */
  queryLocalFonts?: () => Promise<readonly SystemFontData[]>;
}

/** Семейства, под которыми документы ждут встроенное умолчание. */
const DEFAULT_FAMILIES = ['Calibri', 'Carlito'] as const;

/** Кандидаты на замену умолчания, если ни Calibri, ни Carlito не установлены. */
const DEFAULT_FALLBACK_FAMILIES: readonly string[] = [
  'Arial',
  'Helvetica',
  'Liberation Sans',
  'DejaVu Sans',
  'Noto Sans',
  'Segoe UI',
];

/** Первые четыре байта файла, который PDF-backend умеет встроить. */
function isSingleFaceTrueType(bytes: Uint8Array): boolean {
  return (
    bytes.length >= 4 &&
    ((bytes[0] === 0 && bytes[1] === 1 && bytes[2] === 0 && bytes[3] === 0) ||
      (bytes[0] === 0x74 && bytes[1] === 0x72 && bytes[2] === 0x75 && bytes[3] === 0x65))
  );
}

/** Chrome 90-compatible аналог более позднего `AbortSignal.throwIfAborted`. */
function throwIfAborted(signal: AbortSignal | undefined): void {
  if (signal?.aborted === true) {
    throw signal.reason ?? new DOMException('Font loading aborted', 'AbortError');
  }
}

let catalogCache: Promise<readonly SystemFontData[]> | null = null;
const blobCache = new Map<string, Promise<Uint8Array>>();

/**
 * Очистить глобальный кэш системного каталога и байтов шрифтов.
 *
 * Кэш общий для всех вьюеров и открытий документов; неудачные промисы
 * удаляются автоматически. Очистка не отменяет уже идущие `blob()`-чтения.
 */
export function clearSystemFontCache(): void {
  catalogCache = null;
  blobCache.clear();
}

/**
 * Каталог системных шрифтов — один запрос на процесс; rejected и отменённый
 * ожиданием pending удаляются, чтобы следующее открытие могло начать запрос.
 */
function systemFontCatalog(
  query: () => Promise<readonly SystemFontData[]>,
  signal: AbortSignal | undefined,
): Promise<readonly SystemFontData[]> {
  throwIfAborted(signal);
  if (catalogCache !== null) return waitForCatalog(catalogCache, signal);
  const pending = query();
  catalogCache = pending;
  void pending.catch(() => {
    if (catalogCache === pending) catalogCache = null;
  });
  return waitForCatalog(pending, signal);
}

/** Ожидать общий каталог до его завершения или отмены этого вызова. */
function waitForCatalog(
  pending: Promise<readonly SystemFontData[]>,
  signal: AbortSignal | undefined,
): Promise<readonly SystemFontData[]> {
  if (signal === undefined) return pending;
  throwIfAborted(signal);

  return new Promise((resolve, reject) => {
    const onAbort = () => {
      signal.removeEventListener('abort', onAbort);
      // Сам query не отменяется, но его зависший Promise нельзя отдавать
      // следующему открытию. Поздний reject старого pending уже обработан выше.
      if (catalogCache === pending) catalogCache = null;
      reject(signal.reason ?? new DOMException('Font loading aborted', 'AbortError'));
    };
    signal.addEventListener('abort', onAbort, { once: true });
    void pending.then(
      (catalog) => {
        signal.removeEventListener('abort', onAbort);
        if (signal.aborted) {
          onAbort();
          return;
        }
        resolve(catalog);
      },
      (error: unknown) => {
        signal.removeEventListener('abort', onAbort);
        if (signal.aborted) {
          onAbort();
          return;
        }
        reject(error);
      },
    );
  });
}

/** Байты лица по PostScript-имени: rejected из кэша удаляется для retry. */
function systemFontBytes(font: SystemFontData): Promise<Uint8Array> {
  const key = font.postscriptName;
  const cached = blobCache.get(key);
  if (cached !== undefined) return cached;
  const pending = font.blob().then(async (blob) => new Uint8Array(await blob.arrayBuffer()));
  blobCache.set(key, pending);
  void pending.catch(() => {
    if (blobCache.get(key) === pending) blobCache.delete(key);
  });
  return pending;
}

/** Сравнение имён без учёта регистра и окружающих пробелов. */
function sameName(left: string, right: string): boolean {
  return left.trim().toLowerCase() === right.trim().toLowerCase();
}

/** Лицо подходит под запрошенное имя по любому из его имён. */
function matches(font: SystemFontData, name: string): boolean {
  return (
    sameName(font.family, name) ||
    sameName(font.fullName, name) ||
    sameName(font.postscriptName, name)
  );
}

/**
 * Лицо системного шрифта в терминах реестра: вес 400/700 и начертание.
 *
 * `style` Local Font Access API — человекочитаемое имя (`Regular`, `Bold`,
 * `Bold Italic`, `SemiBold`). Полужирным считается только `bold`/`semibold`:
 * документ выражает лишь «полужирный/нет», и промежуточный вес реестр всё
 * равно свёл бы к 700.
 */
function faceKey(font: SystemFontData): { weight: 400 | 700; style: 'normal' | 'italic' } {
  const name = font.style.trim().toLowerCase();
  return {
    weight: /bold/.test(name) ? 700 : 400,
    style: /italic|oblique/.test(name) ? 'italic' : 'normal',
  };
}

/** Среди лиц одного семейства предпочесть обычное начертание. */
function preferredFace(faces: readonly SystemFontData[]): SystemFontData | undefined {
  return (
    faces.find((font) => /^(normal|regular)$/i.test(font.style.trim())) ??
    faces.find((font) => /normal|regular/i.test(font.style)) ??
    faces[0]
  );
}

/** Найти лицо для имени; `undefined`, если система такого семейства не знает. */
function findFace(catalog: readonly SystemFontData[], name: string): SystemFontData | undefined {
  return preferredFace(catalog.filter((font) => matches(font, name)));
}

/**
 * Найти и прочитать замену умолчания: Calibri → Carlito → fallback-список.
 *
 * Кандидаты с неподдерживаемым контейнером (CFF/OTF `OTTO`, коллекции `ttcf`)
 * пропускаются: PDF-backend встраивает только single-face TrueType, поэтому
 * «нашли, но не сможем отдать в PDF» хуже, чем следующий кандидат.
 */
async function defaultSourceBytes(
  catalog: readonly SystemFontData[],
  fallbacks: readonly string[],
  signal: AbortSignal | undefined,
): Promise<{ face: SystemFontData; bytes: Uint8Array } | null> {
  for (const name of [...DEFAULT_FAMILIES, ...fallbacks]) {
    throwIfAborted(signal);
    const face = findFace(catalog, name);
    if (face === undefined) continue;
    try {
      const bytes = await systemFontBytes(face);
      if (!isSingleFaceTrueType(bytes)) continue;
      return { face, bytes };
    } catch (error) {
      if (signal?.aborted === true) throwIfAborted(signal);
      console.warn(`[fonts] системный ${name} не прочитан: ${String(error)}`);
    }
  }
  return null;
}

/**
 * Зарегистрировать системные шрифты для недостающих семейств документа.
 *
 * Порядок регистрации: сначала замена умолчания (`Calibri`, затем `Carlito` —
 * каноническим именем в реестре становится последнее), затем исходные
 * `missingFonts`, снятые в snapshot до регистраций, без повторов. Точное
 * совпадение имени (family, fullName или
 * postscriptName, без учёта регистра) регистрируется под собой; если точного
 * нет, семейство получает байты выбранной замены умолчания — детерминированная
 * подстановка вместо молчаливого Carlito. Лица с неподдерживаемым контейнером
 * (`OTTO`/`ttcf`) отклоняются per-font ошибкой: такие байты PDF-backend не
 * встроит, а `registerFont` остаётся финальной валидацией.
 *
 * После успешной регистрации в реестре те же байты заводятся как `FontFace` в
 * `document.fonts` (если API доступен): DOM TextLayer на главной странице
 * рисуется по имени семейства и иначе остался бы на другом fallback. В Node и
 * worker-окружении без `FontFace` этот шаг молча пропускается.
 *
 * Отмена не маскируется: `AbortError` пробрасывается, а не попадает в `failed`.
 * Если каталог пуст или ни один кандидат не даёт пригодный TrueType для замены
 * умолчания, промис отклоняется `Error` до любой регистрации: оставлять вшитый
 * Carlito при выбранном системном режиме нельзя.
 *
 * @param target — вьюер: `missingFonts` и `registerFont`
 * @param options — отмена, политика ошибок, fallback-список, источник каталога
 * @returns что загружено, что не удалось, что требуется и чем заменено
 */
export async function loadSystemFontsForDocument(
  target: FontTarget,
  options: LoadSystemFontsOptions = {},
): Promise<SystemFontLoadResult> {
  throwIfAborted(options.signal);
  // `registerFont` перераскладывает документ и меняет `missingFonts`: обходим
  // исходный список, а итоговый `missing` читаем заново в конце.
  const requestedFonts = [...target.missingFonts];
  // Local Font Access API пока не входит в lib.dom: доступ через `in`, а не
  // через утверждение формы `globalThis`.
  const scope: object = globalThis;
  const globalQuery =
    'queryLocalFonts' in scope && typeof scope.queryLocalFonts === 'function'
      ? (scope.queryLocalFonts as () => Promise<readonly SystemFontData[]>)
      : undefined;
  const query = options.queryLocalFonts ?? globalQuery;
  if (query === undefined) {
    throw new Error(
      'Local Font Access API недоступен: нужен Chromium в secure context ' +
        'и разрешение local-fonts (или передайте options.queryLocalFonts)',
    );
  }
  const onError = options.onError ?? 'warn';
  const fallbacks = options.fallbackFamilies ?? DEFAULT_FALLBACK_FAMILIES;
  const loaded: string[] = [];
  const failed: string[] = [];
  const substitutions: SystemFontSubstitution[] = [];
  // Лицо регистрируется отдельно, но результат отчитывается по семействам:
  // четыре файла Arial — одна запись Arial, а не четыре одинаковые строки.
  const pushUnique = (families: string[], family: string): void => {
    if (!families.some((known) => sameName(known, family))) families.push(family);
  };

  const catalog = await systemFontCatalog(query, options.signal);
  throwIfAborted(options.signal);
  const source = await defaultSourceBytes(catalog, fallbacks, options.signal);
  if (source === null) {
    throw new Error(
      'Не найден пригодный системный TrueType-шрифт для замены умолчания (Calibri/Carlito)',
    );
  }

  /**
   * Зарегистрировать байты под именем и, при наличии API, в `document.fonts`.
   *
   * `weight`/`style` — лицо; regular 400 идёт прежним `registerFont`, остальные
   * лица — `registerFontFace` (без него вьюер знает только regular).
   */
  const canBatch =
    target.registerFontFaceBatch !== undefined && target.relayoutFonts !== undefined;
  const registerBatch = target.registerFontFaceBatch?.bind(target);
  const relayoutBatch = target.relayoutFonts?.bind(target);
  let batchRegistered = false;

  async function register(
    family: string,
    bytes: Uint8Array,
    weight: 400 | 700 = 400,
    style: 'normal' | 'italic' = 'normal',
  ): Promise<boolean> {
    try {
      throwIfAborted(options.signal);
      // Копия: registerFont может transfer'ить буфер, а он ещё нужен FontFace.
      if (canBatch && registerBatch !== undefined) {
        await registerBatch(family, weight, style, bytes.slice());
        batchRegistered = true;
      } else if (weight === 400 && style === 'normal') {
        await target.registerFont(family, bytes.slice());
      } else if (target.registerFontFace !== undefined) {
        await target.registerFontFace(family, weight, style, bytes.slice());
      } else {
        return false;
      }
      throwIfAborted(options.signal);
      pushUnique(loaded, family);
      // Необязательный шаг: в Node/тестах без FontFace он отсутствует.
      await registerFamilyFace(family, bytes, weight, style);
      return true;
    } catch (error) {
      if (options.signal?.aborted === true) throwIfAborted(options.signal);
      if (onError === 'throw') throw error;
      console.warn(`[fonts] ${family} не зарегистрирован: ${String(error)}`);
      pushUnique(failed, family);
      return false;
    }
  }

  /**
   * Зарегистрировать все лица семейства, которые система отдала.
   *
   * LibreOffice берёт полужирный и курсив из отдельных файлов, а не
   * синтезирует их: без них экран и PDF расходятся с эталоном. Regular идёт
   * первым — он же замена умолчания и подстановка; остальные лица
   * регистрируются после, чтобы раскладка уже знала семейство. Лицо с
   * неподдерживаемым контейнером пропускается: PDF-backend встроит regular.
   */
  async function registerFamily(family: string, faces: readonly SystemFontData[]): Promise<boolean> {
    // Порядок лиц — regular, bold, italic, bold italic: он же порядок
    // `extra_faces()` в реестре, поэтому список шрифтов PDF стабилен.
    const rank = (font: SystemFontData): number => {
      const key = faceKey(font);
      return (key.weight === 700 ? 1 : 0) + (key.style === 'italic' ? 2 : 0);
    };
    const ordered = [...faces].sort((left, right) => rank(left) - rank(right));
    let registered = false;
    for (const face of ordered) {
      throwIfAborted(options.signal);
      const { weight, style } = faceKey(face);
      try {
        const bytes = await systemFontBytes(face);
        throwIfAborted(options.signal);
        if (!isSingleFaceTrueType(bytes)) continue;
        if (await register(family, bytes, weight, style)) registered = true;
      } catch (error) {
        if (options.signal?.aborted === true) throwIfAborted(options.signal);
        if (onError === 'throw') throw error;
        console.warn(`[fonts] ${family} ${face.style} не загружен: ${String(error)}`);
      }
    }
    return registered;
  }

  let thrownInTry = false;
  try {
    // Замена умолчания: оба алиаса указывают на одни байты, каноническим именем
    // становится последнее зарегистрированное (Carlito). Лица берутся у
    // семейства, чей regular выбран заменой: полужирный и курсив умолчания
    // нужны документу так же, как regular.
    const sourceFaces = catalog.filter((font) => sameName(font.family, source.face.family));
    for (const alias of DEFAULT_FAMILIES) {
      if ((await registerFamily(alias, sourceFaces)) && !sameName(source.face.family, alias)) {
        substitutions.push({ requested: alias, resolved: source.face.family });
      }
    }

    // Явно названные семейства: без дублей (регистр не значит) и без алиасов
    // умолчания — они уже зарегистрированы выше.
    const seen = new Set<string>(DEFAULT_FAMILIES.map((name) => name.toLowerCase()));
    for (const family of requestedFonts) {
      throwIfAborted(options.signal);
      const key = family.trim().toLowerCase();
      if (seen.has(key)) continue;
      seen.add(key);

      const face = findFace(catalog, family);
      if (face !== undefined) {
        // Точное совпадение: регистрируем под собой все лица семейства,
        // неподдерживаемый контейнер — per-font ошибка, а не молчаливая
        // подмена другим шрифтом.
        try {
          const bytes = await systemFontBytes(face);
          throwIfAborted(options.signal);
          if (!isSingleFaceTrueType(bytes)) {
            throw new Error(`unsupported font container for ${face.postscriptName}: not a single-face TrueType`);
          }
          const faces = catalog.filter((font) => sameName(font.family, face.family));
          if ((await registerFamily(family, faces)) && !sameName(face.family, family)) {
            substitutions.push({ requested: family, resolved: face.family });
          }
        } catch (error) {
          if (options.signal?.aborted === true) throwIfAborted(options.signal);
          if (onError === 'throw') throw error;
          console.warn(`[fonts] ${family} не загружен: ${String(error)}`);
          pushUnique(failed, family);
        }
        continue;
      }

      // Точного совпадения нет: подставляем все лица выбранной замены умолчания.
      if (await registerFamily(family, sourceFaces)) {
        substitutions.push({ requested: family, resolved: source.face.family });
      }
    }
  } catch (error) {
    thrownInTry = true;
    throw error;
  } finally {
    if (canBatch && batchRegistered && relayoutBatch !== undefined && options.signal?.aborted !== true) {
      try {
        await relayoutBatch();
      } catch (relayoutError) {
        // Исходная ошибка уже летит наружу: ошибка финального relayout её не перекрывает.
        if (!thrownInTry) throw relayoutError;
      }
    }
  }

  throwIfAborted(options.signal);
  return { loaded, failed, missing: [...target.missingFonts], substitutions };
}
