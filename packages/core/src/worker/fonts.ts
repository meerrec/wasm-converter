// Регистрация сабсетов Carlito в области видимости воркера.
//
// Painter ставит canvas'у `ctx.font` с именем семейства из кадра, а имя там
// каноническое — `Carlito` (`crates/render/src/font.rs::DEFAULT_FONT_FAMILY`).
// Системного Carlito нет ни на одной целевой платформе, поэтому без
// `FontFace` браузер подставляет своё семейство, и ширины строк предпросмотра
// расходятся с метриками раскладки и с PDF, куда встроены те же сабсеты.
// Проверять `document.fonts.check` для этого бесполезно: она возвращает
// `true` и при отсутствующем шрифте — единственная надёжная проверка — сам
// замер ширины (её и гоняет e2e).

/**
 * Минимум wasm-модуля, нужный регистрации: байты сабсета по номеру лица.
 *
 * Тип структурный, а не `typeof import('@meerrec/wasm')`: регистрации
 * нужен один экспорт, и она не должна зависеть от свежести сгенерированных
 * `pkg/*.d.ts`.
 */
export interface FontBytesSource {
  /** 0 — regular, 1 — bold, 2 — italic, 3 — bold-italic (`crates/wasm/src/font_api.rs`). */
  font_bytes(face: number): Uint8Array;
}

/** Имя семейства: ровно то, что уезжает в `ctx.font` из кадров painter'а. */
const FAMILY = 'Carlito';

/** Лица сабсета: номер в wasm и дескрипторы `FontFace`, под которыми регистрируем. */
const FACES: readonly {
  readonly face: number;
  readonly style: 'normal' | 'italic';
  readonly weight: '400' | '700';
}[] = [
  { face: 0, style: 'normal', weight: '400' },
  { face: 1, style: 'normal', weight: '700' },
  { face: 2, style: 'italic', weight: '400' },
  { face: 3, style: 'italic', weight: '700' },
];

/**
 * Зарегистрировать сабсеты Carlito в `self.fonts` воркера либо в
 * `document.fonts`, если функция зовётся на main-потоке. У `Window` свойства
 * `fonts` нет — набор шрифтов документа живёт в `document.fonts`.
 *
 * Возвращает `true`, только если все четыре лица добавлены и разобраны:
 * тогда `ctx.font = "…px Carlito"` разрешается в настоящий сабсет, а ширины
 * предпросмотра сходятся с раскладкой и PDF.
 *
 * Не падает там, где API нет (недоверенные рантаймы, области видимости без
 * `FontFace`/`self.fonts`): возвращается `false` — «не зарегистрировано», и
 * предпросмотр остаётся на подстановке браузера, как до этой функции.
 *
 * Звать до первого кадра: в Chromium промах по конкретной строке `ctx.font`
 * (семейство и кегль) запоминается на сессию воркера и после регистрации уже
 * не пересматривается — текст, нарисованный до вызова, так и останется на
 * метриках подстановки.
 *
 * @param mod — wasm-модуль с экспортом байтов (`font_bytes`, см.
 *   `crates/wasm/src/font_api.rs`); байты копируются в JS-память
 * @returns `false` — лица не зарегистрированы целиком (нет API, не отдались
 *   байты или разбор не прошёл): предпросмотр рисует подстановкой браузера
 */
export async function registerPaintFonts(mod: FontBytesSource): Promise<boolean> {
  const scope = globalThis as {
    fonts?: FontFaceSet;
    FontFace?: typeof FontFace;
  };
  const FaceCtor = scope.FontFace;
  // В воркере — `self.fonts`, на main — `document.fonts`: у `Window` свойства
  // `fonts` нет, и без второй ветки main-режим всегда рисовал бы подстановкой.
  const fonts =
    scope.fonts ?? (typeof document === 'undefined' ? undefined : document.fonts);
  if (!FaceCtor || !fonts) {
    console.warn(
      '[fonts] FontFace/fonts недоступны: предпросмотр рисует текст подстановкой браузера',
    );
    return false;
  }

  try {
    // Сначала собираем все лица, и только потом добавляем: сломанный модуль
    // или незнакомый номер лица не должны оставить набор наполовину.
    const faces = FACES.map((spec) => {
      // Приведение к `BufferSource`: типы lib различают `ArrayBuffer` и
      // `SharedArrayBuffer` (`Uint8Array<ArrayBufferLike>`), а `FontFace`
      // ждёт не shared-вариант. wasm-bindgen отдаёт обычный буфер.
      const bytes = mod.font_bytes(spec.face) as BufferSource;
      return new FaceCtor(FAMILY, bytes, { style: spec.style, weight: spec.weight });
    });
    for (const face of faces) fonts.add(face);
    // Первый кадр может собраться сразу после `init`: без этого ожидания
    // строка первого кадра ушла бы в подстановку ещё раз. Ориентир на
    // `status`/`loaded` тот же — `load()` резолвится разобранным лицом.
    await Promise.all(faces.map((face) => face.load()));
    return true;
  } catch (error) {
    console.warn('[fonts] сабсеты Carlito не зарегистрированы:', String(error));
    return false;
  }
}

/**
 * Зарегистрировать в `self.fonts` лицо семейства, пришедшего в рантайме.
 *
 * Раскладка уже меряет текст настоящим файлом (его байты уехали в wasm), но
 * canvas рисует по имени семейства из кадра: без `FontFace` браузер подставит
 * системный шрифт, и картинка разойдётся с переносами. Имя — ровно то, что
 * документ написал в `w:rFonts`: под ним шрифт и зарегистрирован в реестре.
 *
 * Одно лицо на семейство: у заменителей из `@meerrec/fonts` один файл, а
 * полужирный и курсив canvas синтезирует из regular. Ошибка разбора не
 * фатальна — раскладка и PDF уже получили байты, страдает только предпросмотр.
 *
 * @param family — имя семейства из `w:rFonts`
 * @param bytes — те же байты, что ушли в `register_font_family`
 * @returns `true`, если лицо добавлено и разобрано
 */
export async function registerFamilyFace(
  family: string,
  bytes: Uint8Array,
): Promise<boolean> {
  const scope = globalThis as {
    fonts?: FontFaceSet;
    FontFace?: typeof FontFace;
  };
  const FaceCtor = scope.FontFace;
  const fonts =
    scope.fonts ?? (typeof document === 'undefined' ? undefined : document.fonts);
  if (!FaceCtor || !fonts) return false;
  try {
    const face = new FaceCtor(family, bytes as BufferSource, { style: 'normal', weight: '400' });
    fonts.add(face);
    await face.load();
    return true;
  } catch (error) {
    console.warn(`[fonts] ${family} не зарегистрирован для canvas:`, String(error));
    return false;
  }
}
