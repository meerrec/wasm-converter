// URL-ы шрифтовых ассетов демо.
//
// Файлы приходят из пакета `@meerrec/fonts` (ADR-0061), а не из `public/`:
// манифест пакета — единственный источник истины о том, какой файл закрывает
// какое семейство, и демо не должно держать вторую копию таблицы.
//
// Импорт с `?url` — единственная форма, которую Vite разворачивает в ассет и
// при этом не втягивает в бандл: `new URL('@meerrec/fonts/fonts/…')` со
// шаблонной строкой статически не разбирается, а голый импорт TTF положил бы
// байты в JS. Список явный: имя файла в манифесте и здесь обязаны совпадать, и
// расхождение ловит тест пакета, а не пользователь.

import antonUrl from '@meerrec/fonts/fonts/anton-regular.ttf?url';
import archivoblackUrl from '@meerrec/fonts/fonts/archivoblack-regular.ttf?url';
import arimoUrl from '@meerrec/fonts/fonts/arimo-regular.ttf?url';
import caladeaUrl from '@meerrec/fonts/fonts/caladea-regular.ttf?url';
import cascadiamonoUrl from '@meerrec/fonts/fonts/cascadiamono-regular.ttf?url';
import comicneueUrl from '@meerrec/fonts/fonts/comicneue-regular.ttf?url';
import cousineUrl from '@meerrec/fonts/fonts/cousine-regular.ttf?url';
import dejavuUrl from '@meerrec/fonts/fonts/dejavusans-regular.ttf?url';
import ebgaramondUrl from '@meerrec/fonts/fonts/ebgaramond-regular.ttf?url';
import gelasioUrl from '@meerrec/fonts/fonts/gelasio-regular.ttf?url';
import notoUrl from '@meerrec/fonts/fonts/NotoNaskhArabic-Regular.ttf?url';
import selawikUrl from '@meerrec/fonts/fonts/selawik-regular.ttf?url';
import tinosUrl from '@meerrec/fonts/fonts/tinos-regular.ttf?url';
import { extraFontAsset } from '@meerrec/fonts';

/** Имя файла в `@meerrec/fonts/fonts/` → URL собранного ассета. */
const FILE_URLS: Readonly<Record<string, string>> = {
  'NotoNaskhArabic-Regular.ttf': notoUrl,
  'anton-regular.ttf': antonUrl,
  'archivoblack-regular.ttf': archivoblackUrl,
  'arimo-regular.ttf': arimoUrl,
  'caladea-regular.ttf': caladeaUrl,
  'cascadiamono-regular.ttf': cascadiamonoUrl,
  'comicneue-regular.ttf': comicneueUrl,
  'cousine-regular.ttf': cousineUrl,
  'dejavusans-regular.ttf': dejavuUrl,
  'ebgaramond-regular.ttf': ebgaramondUrl,
  'gelasio-regular.ttf': gelasioUrl,
  'selawik-regular.ttf': selawikUrl,
  'tinos-regular.ttf': tinosUrl,
};

/**
 * URL шрифта для семейства из `w:rFonts`; `null` — файла для него нет.
 *
 * Carlito не отдаётся: он вшит в движок, и регистрация подменила бы regular.
 * Aptos тоже `null` — открытого заменителя не существует, и семейство остаётся
 * в списке недостающих, а не закрывается чужим рисунком.
 *
 * @param family — имя семейства из `w:rFonts`
 */
export function fontUrl(family: string): string | null {
  const asset = extraFontAsset(family);
  return asset === undefined ? null : (FILE_URLS[asset.file] ?? null);
}

/** Есть ли у демо файл для семейства. */
export function hasFont(family: string): boolean {
  return fontUrl(family) !== null;
}
