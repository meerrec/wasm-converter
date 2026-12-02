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

import arimoUrl from '@meerrec/fonts/fonts/arimo-regular.ttf?url';
import caladeaUrl from '@meerrec/fonts/fonts/caladea-regular.ttf?url';
import dejavuUrl from '@meerrec/fonts/fonts/dejavusans-regular.ttf?url';
import ebgaramondUrl from '@meerrec/fonts/fonts/ebgaramond-regular.ttf?url';
import gelasioUrl from '@meerrec/fonts/fonts/gelasio-regular.ttf?url';
import liberationMonoUrl from '@meerrec/fonts/fonts/liberationmono-regular.ttf?url';
import liberationSansUrl from '@meerrec/fonts/fonts/liberationsans-regular.ttf?url';
import liberationSerifUrl from '@meerrec/fonts/fonts/liberationserif-regular.ttf?url';
import notoSansUrl from '@meerrec/fonts/fonts/notosanssc-regular.ttf?url';
import notoSerifUrl from '@meerrec/fonts/fonts/notoserifsc-regular.ttf?url';
import notoUrl from '@meerrec/fonts/fonts/NotoNaskhArabic-Regular.ttf?url';
import openSymbolUrl from '@meerrec/fonts/fonts/opensymbol-regular.ttf?url';
import selawikUrl from '@meerrec/fonts/fonts/selawik-regular.ttf?url';
import tinosUrl from '@meerrec/fonts/fonts/tinos-regular.ttf?url';
import { extraFontAsset } from '@meerrec/fonts';

/** Имя файла в `@meerrec/fonts/fonts/` → URL собранного ассета. */
const FILE_URLS: Readonly<Record<string, string>> = {
  'NotoNaskhArabic-Regular.ttf': notoUrl,
  'arimo-regular.ttf': arimoUrl,
  'tinos-regular.ttf': tinosUrl,
  'gelasio-regular.ttf': gelasioUrl,
  'caladea-regular.ttf': caladeaUrl,
  'selawik-regular.ttf': selawikUrl,
  'dejavusans-regular.ttf': dejavuUrl,
  'ebgaramond-regular.ttf': ebgaramondUrl,
  'liberationmono-regular.ttf': liberationMonoUrl,
  'liberationsans-regular.ttf': liberationSansUrl,
  'liberationserif-regular.ttf': liberationSerifUrl,
  'notosanssc-regular.ttf': notoSansUrl,
  'notoserifsc-regular.ttf': notoSerifUrl,
  'opensymbol-regular.ttf': openSymbolUrl,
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
