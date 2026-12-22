// Предпросмотры гарнитур в списке ленты.
//
// Это отдельный загрузчик от runtime-шрифтов документа: здесь `FontFace`
// регистрируется в `document.fonts` главной страницы, а не воркера. CJK берёт
// маленькие preview-файлы; полные CJK нужны только раскладке документа и
// импортируются исключительно в `font_assets.ts`.

import antonUrl from '@meerrec/fonts/fonts/anton-regular.ttf?url';
import archivoblackUrl from '@meerrec/fonts/fonts/archivoblack-regular.ttf?url';
import arimoUrl from '@meerrec/fonts/fonts/arimo-regular.ttf?url';
import caladeaUrl from '@meerrec/fonts/fonts/caladea-regular.ttf?url';
import carlitoUrl from '@meerrec/fonts/fonts/carlito-subset.ttf?url';
import cascadiamonoUrl from '@meerrec/fonts/fonts/cascadiamono-regular.ttf?url';
import comicneueUrl from '@meerrec/fonts/fonts/comicneue-regular.ttf?url';
import cousineUrl from '@meerrec/fonts/fonts/cousine-regular.ttf?url';
import dejavuUrl from '@meerrec/fonts/fonts/dejavusans-regular.ttf?url';
import ebgaramondUrl from '@meerrec/fonts/fonts/ebgaramond-regular.ttf?url';
import gelasioUrl from '@meerrec/fonts/fonts/gelasio-regular.ttf?url';
import liberationMonoUrl from '@meerrec/fonts/fonts/liberationmono-regular.ttf?url';
import liberationSansUrl from '@meerrec/fonts/fonts/liberationsans-regular.ttf?url';
import liberationSerifUrl from '@meerrec/fonts/fonts/liberationserif-regular.ttf?url';
import notoSansPreviewUrl from '@meerrec/fonts/fonts/notosanssc-preview.ttf?url';
import notoSerifPreviewUrl from '@meerrec/fonts/fonts/notoserifsc-preview.ttf?url';
import openSymbolUrl from '@meerrec/fonts/fonts/opensymbol-regular.ttf?url';
import selawikUrl from '@meerrec/fonts/fonts/selawik-regular.ttf?url';
import tinosUrl from '@meerrec/fonts/fonts/tinos-regular.ttf?url';

/** Видимое семейство → файл, достаточный для короткой подписи в списке. */
const PREVIEW_URLS: Readonly<Record<string, string>> = {
  // Carlito намеренно прямой импорт: общий `fontUrl()` его не отдаёт, чтобы
  // runtime-регистрация не подменила вшитый в движок regular.
  Carlito: carlitoUrl,
  Caladea: caladeaUrl,
  Tinos: tinosUrl,
  Arimo: arimoUrl,
  Gelasio: gelasioUrl,
  'Cascadia Mono': cascadiamonoUrl,
  Cousine: cousineUrl,
  'Comic Neue': comicneueUrl,
  Anton: antonUrl,
  'Archivo Black': archivoblackUrl,
  Selawik: selawikUrl,
  'DejaVu Sans': dejavuUrl,
  'EB Garamond': ebgaramondUrl,
  'Liberation Mono': liberationMonoUrl,
  'Liberation Sans': liberationSansUrl,
  'Liberation Serif': liberationSerifUrl,
  'Noto Sans SC': notoSansPreviewUrl,
  'Noto Serif SC': notoSerifPreviewUrl,
  OpenSymbol: openSymbolUrl,
};

/** Один Promise на семейство: повторное открытие и DejaVu-дубли не дают fetch. */
const FACE_PROMISES = new Map<string, Promise<FontFace>>();

/**
 * Загрузить и зарегистрировать лицо предпросмотра в главном документе.
 *
 * Параллельные вызовы делят Promise. Неудачная загрузка удаляется из кэша,
 * поэтому следующий вызов повторяет сеть; успешная остаётся до конца страницы.
 * Для неизвестного семейства файла нет и resolved `null` не создаёт ложное лицо.
 */
export function loadFontPreview(family: string): Promise<FontFace | null> {
  const cached = FACE_PROMISES.get(family);
  if (cached !== undefined) return cached;
  const url = PREVIEW_URLS[family];
  if (url === undefined) return Promise.resolve(null);

  const promise = (async (): Promise<FontFace> => {
    const face = new FontFace(family, `url("${url}") format("truetype")`, {
      style: 'normal',
      weight: '400',
    });
    const loaded = await face.load();
    document.fonts.add(loaded);
    return loaded;
  })();
  FACE_PROMISES.set(family, promise);
  promise.catch((error) => {
    if (FACE_PROMISES.get(family) === promise) FACE_PROMISES.delete(family);
    console.warn(`[fonts] preview ${family} не загружен: ${String(error)}`);
  });
  return promise;
}
