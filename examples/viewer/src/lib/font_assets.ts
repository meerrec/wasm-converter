// URL-ы пакетных шрифтов и их регистрация в открытом документе (ADR-0068).
//
// Файлы приходят из `@meerrec/fonts` и разворачиваются Vite через явные `?url`
// импорты: ни template `new URL`, ни inline TTF в JS-бандле. Список покрывает
// каждый `.file` манифеста `FONTS`, включая четыре лица Carlito и полные наборы
// Arimo (для Arial) и Tinos (для Times New Roman).

import { loadFontsForDocument } from '@meerrec/core';
import type {
  FontFaceKind,
  FontTarget,
  LoadFontsOptions,
  LoadFontsResult,
} from '@meerrec/core';
import { fontAsset } from '@meerrec/fonts';

import antonRegularUrl from '@meerrec/fonts/fonts/anton-regular.ttf?url';
import archivoBlackRegularUrl from '@meerrec/fonts/fonts/archivoblack-regular.ttf?url';
import arimoRegularUrl from '@meerrec/fonts/fonts/arimo-regular.ttf?url';
import arimoBoldUrl from '@meerrec/fonts/fonts/arimo-bold.ttf?url';
import arimoItalicUrl from '@meerrec/fonts/fonts/arimo-italic.ttf?url';
import arimoBoldItalicUrl from '@meerrec/fonts/fonts/arimo-bolditalic.ttf?url';
import caladeaRegularUrl from '@meerrec/fonts/fonts/caladea-regular.ttf?url';
import carlitoRegularUrl from '@meerrec/fonts/fonts/carlito-subset.ttf?url';
import carlitoBoldUrl from '@meerrec/fonts/fonts/carlito-bold-subset.ttf?url';
import carlitoItalicUrl from '@meerrec/fonts/fonts/carlito-italic-subset.ttf?url';
import carlitoBoldItalicUrl from '@meerrec/fonts/fonts/carlito-bolditalic-subset.ttf?url';
import cascadiaMonoRegularUrl from '@meerrec/fonts/fonts/cascadiamono-regular.ttf?url';
import comicNeueRegularUrl from '@meerrec/fonts/fonts/comicneue-regular.ttf?url';
import cousineRegularUrl from '@meerrec/fonts/fonts/cousine-regular.ttf?url';
import dejavuSansRegularUrl from '@meerrec/fonts/fonts/dejavusans-regular.ttf?url';
import ebGaramondRegularUrl from '@meerrec/fonts/fonts/ebgaramond-regular.ttf?url';
import gelasioRegularUrl from '@meerrec/fonts/fonts/gelasio-regular.ttf?url';
import liberationMonoRegularUrl from '@meerrec/fonts/fonts/liberationmono-regular.ttf?url';
import liberationSansRegularUrl from '@meerrec/fonts/fonts/liberationsans-regular.ttf?url';
import liberationSerifRegularUrl from '@meerrec/fonts/fonts/liberationserif-regular.ttf?url';
import notoSansScRegularUrl from '@meerrec/fonts/fonts/notosanssc-regular.ttf?url';
import notoSerifScRegularUrl from '@meerrec/fonts/fonts/notoserifsc-regular.ttf?url';
import notoNaskhArabicRegularUrl from '@meerrec/fonts/fonts/NotoNaskhArabic-Regular.ttf?url';
import openSymbolRegularUrl from '@meerrec/fonts/fonts/opensymbol-regular.ttf?url';
import selawikRegularUrl from '@meerrec/fonts/fonts/selawik-regular.ttf?url';
import tinosRegularUrl from '@meerrec/fonts/fonts/tinos-regular.ttf?url';
import tinosBoldUrl from '@meerrec/fonts/fonts/tinos-bold.ttf?url';
import tinosItalicUrl from '@meerrec/fonts/fonts/tinos-italic.ttf?url';
import tinosBoldItalicUrl from '@meerrec/fonts/fonts/tinos-bolditalic.ttf?url';

/** Имя файла в `@meerrec/fonts/fonts/` → URL собранного ассета. */
const FILE_URLS: Readonly<Record<string, string>> = {
  'anton-regular.ttf': antonRegularUrl,
  'archivoblack-regular.ttf': archivoBlackRegularUrl,
  'arimo-regular.ttf': arimoRegularUrl,
  'arimo-bold.ttf': arimoBoldUrl,
  'arimo-italic.ttf': arimoItalicUrl,
  'arimo-bolditalic.ttf': arimoBoldItalicUrl,
  'caladea-regular.ttf': caladeaRegularUrl,
  'carlito-subset.ttf': carlitoRegularUrl,
  'carlito-bold-subset.ttf': carlitoBoldUrl,
  'carlito-italic-subset.ttf': carlitoItalicUrl,
  'carlito-bolditalic-subset.ttf': carlitoBoldItalicUrl,
  'cascadiamono-regular.ttf': cascadiaMonoRegularUrl,
  'comicneue-regular.ttf': comicNeueRegularUrl,
  'cousine-regular.ttf': cousineRegularUrl,
  'dejavusans-regular.ttf': dejavuSansRegularUrl,
  'ebgaramond-regular.ttf': ebGaramondRegularUrl,
  'gelasio-regular.ttf': gelasioRegularUrl,
  'liberationmono-regular.ttf': liberationMonoRegularUrl,
  'liberationsans-regular.ttf': liberationSansRegularUrl,
  'liberationserif-regular.ttf': liberationSerifRegularUrl,
  'notosanssc-regular.ttf': notoSansScRegularUrl,
  'notoserifsc-regular.ttf': notoSerifScRegularUrl,
  'NotoNaskhArabic-Regular.ttf': notoNaskhArabicRegularUrl,
  'opensymbol-regular.ttf': openSymbolRegularUrl,
  'selawik-regular.ttf': selawikRegularUrl,
  'tinos-regular.ttf': tinosRegularUrl,
  'tinos-bold.ttf': tinosBoldUrl,
  'tinos-italic.ttf': tinosItalicUrl,
  'tinos-bolditalic.ttf': tinosBoldItalicUrl,
};

/** Пакетная загрузка всегда просит все четыре начертания в стабильном порядке. */
export const PACKAGE_FONT_FACES: readonly FontFaceKind[] = [
  'regular',
  'bold',
  'italic',
  'bold-italic',
];

/**
 * URL пакетного файла для семейства и лица (`Calibri` → `Carlito` манифеста).
 *
 * Передаётся в `loadFontsForDocument` вместе с явным `options.faces` (все 4
 * начертания), поэтому resolver вызывается как `(family, face)`. Несуществующее
 * лицо получает regular-файл ТОГО ЖЕ семейства манифеста. `Aptos` и неизвестные
 * семейства не получают выдуманного alias и дают `null`.
 */
export function packageFontUrl(family: string, face: FontFaceKind): string | null {
  const manifestFamily = family.trim().toLowerCase() === 'calibri' ? 'Carlito' : family;
  const asset = fontAsset(manifestFamily, face) ??
    (face !== 'regular' ? fontAsset(manifestFamily, 'regular') : undefined);
  return asset === undefined ? null : (FILE_URLS[asset.file] ?? null);
}

/**
 * FontTarget со snapshot списка семейств и прямым делегированием методов вьюеру.
 * Snapshot фиксируется до регистраций: `registerFont` перераскладывает документ
 * и меняет `target.missingFonts` на лету.
 */
export function fontTargetWithFamilies(
  target: FontTarget,
  families: readonly string[],
): FontTarget {
  const adapter: FontTarget = {
    missingFonts: [...families],
    registerFont: (family, bytes) => target.registerFont(family, bytes),
  };
  const registerFace = target.registerFontFace;
  if (registerFace !== undefined) {
    adapter.registerFontFace = (family, weight, style, bytes) =>
      registerFace.call(target, family, weight, style, bytes);
  }
  const registerBatch = target.registerFontFaceBatch;
  if (registerBatch !== undefined) {
    adapter.registerFontFaceBatch = (family, weight, style, bytes) =>
      registerBatch.call(target, family, weight, style, bytes);
  }
  const relayoutBatch = target.relayoutFonts;
  if (relayoutBatch !== undefined) {
    adapter.relayoutFonts = () => relayoutBatch.call(target);
  }
  return adapter;
}

/**
 * Загрузить пакетные шрифты документа одним core-проходом (общий byte cache и
 * отмена по `signal`). В список всегда входят `Calibri`/`Carlito` (оба ведут на
 * пакетные 4 лица Carlito), даже когда `target.missingFonts` пуст.
 */
export async function loadPackagedFontsForDocument(
  target: FontTarget,
  options: LoadFontsOptions = {},
): Promise<LoadFontsResult> {
  const families = [...new Set(['Calibri', 'Carlito', ...target.missingFonts])];
  const result = await loadFontsForDocument(
    fontTargetWithFamilies(target, families),
    packageFontUrl,
    { ...options, faces: PACKAGE_FONT_FACES },
  );
  // Для внешнего результата missing читаем живьём у вьюера после перераскладок,
  // а не из служебного snapshot адаптера.
  return { ...result, missing: [...target.missingFonts] };
}
