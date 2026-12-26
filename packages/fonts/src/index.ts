// Манифест шрифтовых ассетов.
//
// Движок (`doc-converter-render`) несёт только подрезанные Carlito: документ,
// назвавший другую гарнитуру, меряется и рисуется ими — ширины и глифы
// расходятся молча. Шрифт приходит извне: вьюер отдаёт список недостающих
// семейств, вызывающий берёт файл и регистрирует его (ADR-0060). Этот пакет —
// откуда файл берётся (ADR-0061).
//
// Гарнитуры Microsoft (Arial, Times New Roman, Georgia, Cambria, Segoe UI,
// Verdana, Garamond, Aptos) несвободны, поэтому здесь лежат их открытые
// заменители. Заменитель регистрируется под именем семейства из документа:
// `register_font_family('Arial', arimoBytes)` — и `w:rFonts` находит его без
// правок движка. Ширины advance у метрически совместимых заменителей те же,
// поэтому переносы и ширина колонок совпадают с документом; рисунок глифа
// отличается, и это видно в PDF по `/BaseFont`.
//
// Байты здесь не импортируются: пакет отдаёт файлы по URL (`./fonts/*` в
// `exports`), а манифест говорит, какой файл соответствует семейству и
// начертанию. Импорт TTF втянул бы шрифты в бандл потребителя — ровно то, чего
// рантайм-загрузка избегает.

/** Начертание шрифта — то же деление, что у `Face` в PDF-экспортёре. */
export type FontFace = 'regular' | 'bold' | 'italic' | 'bold-italic';

/** Один файл пакета: семейство, начертание, имя файла и текст лицензии. */
export interface FontAsset {
  /** Имя семейства ровно так, как его пишет документ в `w:rFonts`. */
  readonly family: string;
  readonly face: FontFace;
  /** Имя файла в каталоге `fonts/` пакета. */
  readonly file: string;
  /** Текст лицензии рядом с файлом: лицензия распространяется вместе со шрифтом. */
  readonly license: string;
  /** NOTICE Apache-лицензии, если источник требует его отдельно от LICENSE. */
  readonly notice?: string;
  /** Маленький файл только для подписи семейства в UI; для документа не подходит. */
  readonly preview?: string;
  /**
   * Настоящее имя гарнитуры в файле. Совпадает с `family` у Carlito и Noto;
   * у заменителя отличается — по нему PDF-экспортёр называет `/BaseFont`.
   */
  readonly substitute: string;
  /**
   * Совпадают ли advance'ы с оригиналом до единицы.
   *
   * `true` — переносы и ширина колонок те же, что в Word. `false` — заменитель
   * только похож по рисунку: строки перельются иначе, и это осознанный выбор
   * (лучше похожий шрифт с другими переносами, чем Calibri с чужим рисунком).
   */
  readonly metricCompatible: boolean;
}

/**
 * Что лежит в `fonts/`.
 *
 * Carlito — те же байты, что `crates/render/src/fonts/*.ttf` (подрезка
 * `scripts/subset-fonts.sh`, ADR-0009): Rust пока компилирует свою копию, и
 * расхождение поймает тест пакета. Noto Naskh Arabic — полный файл, а не
 * сабсет: набор кодпоинтов заранее неизвестен, а грузится он по требованию и
 * в бандл не попадает. Полными остаются также Liberation, OpenSymbol и
 * статические CJK Noto Sans/Serif SC; маленькие `*-preview.ttf` последних
 * содержат только символы подписей в UI. Латинские заменители Microsoft из
 * `scripts/fetch-font-assets.sh` подрезаны до набора символов Carlito.
 */
export const FONTS: readonly FontAsset[] = [
  {
    family: 'Carlito',
    face: 'regular',
    file: 'carlito-subset.ttf',
    license: 'OFL.txt',
    substitute: 'Carlito',
    metricCompatible: true,
  },
  {
    family: 'Carlito',
    face: 'bold',
    file: 'carlito-bold-subset.ttf',
    license: 'OFL.txt',
    substitute: 'Carlito',
    metricCompatible: true,
  },
  {
    family: 'Carlito',
    face: 'italic',
    file: 'carlito-italic-subset.ttf',
    license: 'OFL.txt',
    substitute: 'Carlito',
    metricCompatible: true,
  },
  {
    family: 'Carlito',
    face: 'bold-italic',
    file: 'carlito-bolditalic-subset.ttf',
    license: 'OFL.txt',
    substitute: 'Carlito',
    metricCompatible: true,
  },
  {
    family: 'Noto Naskh Arabic',
    face: 'regular',
    file: 'NotoNaskhArabic-Regular.ttf',
    license: 'OFL-NotoNaskhArabic.txt',
    substitute: 'Noto Naskh Arabic',
    metricCompatible: true,
  },
  {
    family: 'Arial',
    face: 'regular',
    file: 'arimo-regular.ttf',
    license: 'OFL-Arimo.txt',
    substitute: 'Arimo',
    metricCompatible: true,
  },
  {
    family: 'Arial',
    face: 'bold',
    file: 'arimo-bold.ttf',
    license: 'OFL-Arimo.txt',
    substitute: 'Arimo',
    metricCompatible: true,
  },
  {
    family: 'Arial',
    face: 'italic',
    file: 'arimo-italic.ttf',
    license: 'OFL-Arimo.txt',
    substitute: 'Arimo',
    metricCompatible: true,
  },
  {
    family: 'Arial',
    face: 'bold-italic',
    file: 'arimo-bolditalic.ttf',
    license: 'OFL-Arimo.txt',
    substitute: 'Arimo',
    metricCompatible: true,
  },
  {
    family: 'Times New Roman',
    face: 'regular',
    file: 'tinos-regular.ttf',
    license: 'OFL-Tinos.txt',
    substitute: 'Tinos',
    metricCompatible: true,
  },
  {
    family: 'Times New Roman',
    face: 'bold',
    file: 'tinos-bold.ttf',
    license: 'OFL-Tinos.txt',
    substitute: 'Tinos',
    metricCompatible: true,
  },
  {
    family: 'Times New Roman',
    face: 'italic',
    file: 'tinos-italic.ttf',
    license: 'OFL-Tinos.txt',
    substitute: 'Tinos',
    metricCompatible: true,
  },
  {
    family: 'Times New Roman',
    face: 'bold-italic',
    file: 'tinos-bolditalic.ttf',
    license: 'OFL-Tinos.txt',
    substitute: 'Tinos',
    metricCompatible: true,
  },
  {
    family: 'Georgia',
    face: 'regular',
    file: 'gelasio-regular.ttf',
    license: 'OFL-Gelasio.txt',
    substitute: 'Gelasio',
    metricCompatible: true,
  },
  {
    family: 'Cambria',
    face: 'regular',
    file: 'caladea-regular.ttf',
    license: 'OFL-Caladea.txt',
    substitute: 'Caladea',
    metricCompatible: false,
  },
  {
    family: 'Segoe UI',
    face: 'regular',
    file: 'selawik-regular.ttf',
    license: 'OFL-Selawik.txt',
    substitute: 'Selawik',
    metricCompatible: true,
  },
  {
    family: 'Verdana',
    face: 'regular',
    file: 'dejavusans-regular.ttf',
    license: 'LICENSE-DejaVu.txt',
    substitute: 'DejaVu Sans',
    metricCompatible: false,
  },
  {
    family: 'Garamond',
    face: 'regular',
    file: 'ebgaramond-regular.ttf',
    license: 'OFL-EBGaramond.txt',
    substitute: 'EB Garamond',
    metricCompatible: false,
  },
  {
    family: 'Liberation Mono',
    face: 'regular',
    file: 'liberationmono-regular.ttf',
    license: 'LICENSE-Liberation.txt',
    substitute: 'Liberation Mono',
    metricCompatible: true,
  },
  {
    family: 'Liberation Sans',
    face: 'regular',
    file: 'liberationsans-regular.ttf',
    license: 'LICENSE-Liberation.txt',
    substitute: 'Liberation Sans',
    metricCompatible: true,
  },
  {
    family: 'Liberation Serif',
    face: 'regular',
    file: 'liberationserif-regular.ttf',
    license: 'LICENSE-Liberation.txt',
    substitute: 'Liberation Serif',
    metricCompatible: true,
  },
  {
    family: 'Lucida Sans',
    face: 'regular',
    file: 'dejavusans-regular.ttf',
    license: 'LICENSE-DejaVu.txt',
    substitute: 'DejaVu Sans',
    metricCompatible: false,
  },
  {
    family: 'Microsoft YaHei',
    face: 'regular',
    file: 'notosanssc-regular.ttf',
    preview: 'notosanssc-preview.ttf',
    license: 'OFL-NotoSansSC.txt',
    substitute: 'Noto Sans SC',
    metricCompatible: false,
  },
  {
    family: 'NSimSun',
    face: 'regular',
    file: 'notoserifsc-regular.ttf',
    preview: 'notoserifsc-preview.ttf',
    license: 'OFL-NotoSerifSC.txt',
    substitute: 'Noto Serif SC',
    metricCompatible: false,
  },
  {
    family: 'SimSun',
    face: 'regular',
    file: 'notoserifsc-regular.ttf',
    preview: 'notoserifsc-preview.ttf',
    license: 'OFL-NotoSerifSC.txt',
    substitute: 'Noto Serif SC',
    metricCompatible: false,
  },
  {
    family: 'OpenSymbol',
    face: 'regular',
    file: 'opensymbol-regular.ttf',
    license: 'LICENSE-OpenSymbol.txt',
    notice: 'NOTICE-OpenSymbol.txt',
    substitute: 'OpenSymbol',
    metricCompatible: true,
  },
  {
    // Устаревшая символьная гарнитура Word/Excel: LibreOffice подставляет на ней
    // OpenSymbol (символьные коды, не имеющие глифа в Unicode-cmap, движок
    // сопоставляет таблицей Symbol-кодировки). Регистрируется под именем `Symbol`.
    family: 'Symbol',
    face: 'regular',
    file: 'opensymbol-regular.ttf',
    license: 'LICENSE-OpenSymbol.txt',
    notice: 'NOTICE-OpenSymbol.txt',
    substitute: 'OpenSymbol',
    metricCompatible: false,
  },
  {
    family: 'Courier New',
    face: 'regular',
    file: 'cousine-regular.ttf',
    license: 'OFL-Cousine.txt',
    substitute: 'Cousine',
    metricCompatible: true,
  },
  {
    family: 'Consolas',
    face: 'regular',
    file: 'cascadiamono-regular.ttf',
    license: 'OFL-CascadiaMono.txt',
    substitute: 'Cascadia Mono',
    metricCompatible: false,
  },
  {
    family: 'Comic Sans MS',
    face: 'regular',
    file: 'comicneue-regular.ttf',
    license: 'OFL-ComicNeue.txt',
    substitute: 'Comic Neue',
    metricCompatible: false,
  },
  {
    family: 'Impact',
    face: 'regular',
    file: 'anton-regular.ttf',
    license: 'OFL-Anton.txt',
    substitute: 'Anton',
    metricCompatible: false,
  },
  {
    family: 'Arial Black',
    face: 'regular',
    file: 'archivoblack-regular.ttf',
    license: 'OFL-ArchivoBlack.txt',
    substitute: 'Archivo Black',
    metricCompatible: false,
  },
];

/**
 * Семейства, которых в движке нет: их и регистрируют в рантайме.
 *
 * Carlito исключён: он вшит в `doc-converter-render`, а `register_family`
 * заменяет байты семейства — регистрация полужирного под тем же именем
 * подменила бы regular. Остальные семейства движок не знает, и без
 * регистрации документ с ними меряется Carlito.
 */
export const EXTRA_FONTS: readonly FontAsset[] = FONTS.filter(
  (asset) => asset.family !== 'Carlito',
);

/**
 * Семейства, для которых заменителя нет вовсе.
 *
 * Aptos — новый шрифт по умолчанию в Word (2023+), открытого клона с теми же
 * advance не существует. Документ с ним остаётся на Carlito, а имя приходит в
 * `missingFonts`: вызывающий видит, что гарнитура не закрыта, и не получает
 * молчаливой подмены под видом загрузки.
 */
export const UNSUPPORTED_FAMILIES: readonly string[] = ['Aptos'];

/** Ключ поиска: семейство без учёта регистра, как у `FontRegistry::has_family`. */
function key(family: string, face: FontFace): string {
  return `${family.toLowerCase()}\u0000${face}`;
}

const BY_KEY: ReadonlyMap<string, FontAsset> = new Map(
  FONTS.map((asset) => [key(asset.family, asset.face), asset]),
);

const EXTRA_BY_KEY: ReadonlyMap<string, FontAsset> = new Map(
  EXTRA_FONTS.map((asset) => [key(asset.family, asset.face), asset]),
);

/**
 * Файл семейства и начертания; `undefined` — такого шрифта в пакете нет.
 *
 * Семейство сравнивается без учёта регистра: документ пишет `Times New Roman`,
 * а вызывающий может прийти с любым регистром. Начертание по умолчанию —
 * regular. У Arimo (Arial) и Tinos (Times New Roman) есть все четыре
 * начертания (ADR-0068); у остальных заменителей других файлов нет, и их
 * полужирный/курсив синтезируется из regular.
 *
 * @param family — имя семейства из `w:rFonts`
 * @param face — начертание, по умолчанию regular
 */
export function fontAsset(family: string, face: FontFace = 'regular'): FontAsset | undefined {
  return BY_KEY.get(key(family, face));
}

/**
 * То же, но только для семейств, которых нет в движке ([`EXTRA_FONTS`]).
 *
 * Этим пользуется загрузчик: Carlito регистрировать не нужно, а его
 * регистрация подменила бы вшитый regular другим начертанием.
 *
 * @param family — имя семейства из `w:rFonts`
 * @param face — начертание, по умолчанию regular
 */
export function extraFontAsset(family: string, face: FontFace = 'regular'): FontAsset | undefined {
  return EXTRA_BY_KEY.get(key(family, face));
}

/** Семейства пакета без повторов, в порядке манифеста. */
export function fontFamilies(): string[] {
  return [...new Set(FONTS.map((asset) => asset.family))];
}
