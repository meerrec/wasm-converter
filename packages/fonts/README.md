# @meerrec/fonts

Шрифтовые ассеты для просмотрщиков [`@meerrec/core`](../core/README.md):
подрезанные Carlito (четыре начертания), Noto Naskh Arabic, полные Liberation,
Noto Sans/Serif SC и OpenSymbol, а также открытые заменители других гарнитур
Microsoft/Lucida, каждый со своим текстом лицензии.

Движок несёт только Carlito: документ, назвавший другую гарнитуру, меряется и
рисуется ими, и ширины расходятся молча. Вьюер отдаёт список недостающих
семейств (`missingFonts`), вызывающий берёт файл из этого пакета и регистрирует
его — раскладка пересчитывается уже настоящим лицом
([ADR-0060](https://github.com/meerrec/wasm-converter/blob/main/docs/adr/0060-runtime-font-loading.md)).
Пакет отвечает на вопрос «откуда взять файл»
([ADR-0061](https://github.com/meerrec/wasm-converter/blob/main/docs/adr/0061-font-asset-package.md)).

## Установка

```bash
npm install @meerrec/fonts
```

## Что внутри

| Семейство в документе | Заменитель | Файл | Метрики |
|---|---|---|---|
| Carlito | Carlito | `fonts/carlito-subset.ttf` | совпадают |
| Carlito (bold) | Carlito | `fonts/carlito-bold-subset.ttf` | совпадают |
| Carlito (italic) | Carlito | `fonts/carlito-italic-subset.ttf` | совпадают |
| Carlito (bold-italic) | Carlito | `fonts/carlito-bolditalic-subset.ttf` | совпадают |
| Noto Naskh Arabic | Noto Naskh Arabic | `fonts/NotoNaskhArabic-Regular.ttf` | — |
| Arial | Arimo | `fonts/arimo-regular.ttf` | совпадают |
| Arial (bold) | Arimo | `fonts/arimo-bold.ttf` | совпадают |
| Arial (italic) | Arimo | `fonts/arimo-italic.ttf` | совпадают |
| Arial (bold-italic) | Arimo | `fonts/arimo-bolditalic.ttf` | совпадают |
| Times New Roman | Tinos | `fonts/tinos-regular.ttf` | совпадают |
| Times New Roman (bold) | Tinos | `fonts/tinos-bold.ttf` | совпадают |
| Times New Roman (italic) | Tinos | `fonts/tinos-italic.ttf` | совпадают |
| Times New Roman (bold-italic) | Tinos | `fonts/tinos-bolditalic.ttf` | совпадают |
| Georgia | Gelasio | `fonts/gelasio-regular.ttf` | совпадают |
| Segoe UI | Selawik | `fonts/selawik-regular.ttf` | совпадают |
| Cambria | Caladea | `fonts/caladea-regular.ttf` | расходятся |
| Verdana | DejaVu Sans | `fonts/dejavusans-regular.ttf` | расходятся |
| Garamond | EB Garamond | `fonts/ebgaramond-regular.ttf` | расходятся |
| Liberation Mono | Liberation Mono | `fonts/liberationmono-regular.ttf` | — |
| Liberation Sans | Liberation Sans | `fonts/liberationsans-regular.ttf` | — |
| Liberation Serif | Liberation Serif | `fonts/liberationserif-regular.ttf` | — |
| Lucida Sans | DejaVu Sans | `fonts/dejavusans-regular.ttf` | расходятся |
| Microsoft YaHei | Noto Sans SC | `fonts/notosanssc-regular.ttf` | расходятся |
| NSimSun | Noto Serif SC | `fonts/notoserifsc-regular.ttf` | расходятся |
| SimSun | Noto Serif SC | `fonts/notoserifsc-regular.ttf` | расходятся |
| OpenSymbol | OpenSymbol | `fonts/opensymbol-regular.ttf` | — |
| Symbol | OpenSymbol | `fonts/opensymbol-regular.ttf` | расходятся |
| Courier New | Cousine | `fonts/cousine-regular.ttf` | совпадают |
| Consolas | Cascadia Mono | `fonts/cascadiamono-regular.ttf` | расходятся |
| Comic Sans MS | Comic Neue | `fonts/comicneue-regular.ttf` | расходятся |
| Impact | Anton | `fonts/anton-regular.ttf` | расходятся |
| Arial Black | Archivo Black | `fonts/archivoblack-regular.ttf` | расходятся |

Гарнитуры Microsoft несвободны, поэтому в пакете их открытые заменители.
Заменитель регистрируется под именем семейства из документа
(`register_font_family('Arial', arimoBytes)`), и `w:rFonts` находит его без
правок движка. У метрически совместимых заменителей advance совпадает до
единицы: переносы и ширина колонок те же, что в Word, отличается только рисунок
глифа. У Cambria, Verdana, Garamond, Lucida Sans и CJK-заменителей совпадения
нет — это осознанный выбор: похожий шрифт с другими переносами лучше, чем
Calibri с чужим рисунком. Lucida Sans и Verdana намеренно используют один
файл DejaVu Sans, но регистрируются под разными исходными family. SimSun и
NSimSun так же делят один Noto Serif SC без слияния исходных имён.

Совместимость не декларация, а проверка: `test/fonts.spec.ts` читает `cmap` и
`hmtx` каждого файла и сверяет advance 40 символов с эталонными таблицами
оригиналов. Флаг `metricCompatible: true` без совпадения advance роняет тест.

**Aptos не поддержан.** Открытого клона с теми же advance не существует;
семейство остаётся в `missingFonts`, а не закрывается подменой.

Carlito — те же байты, что вшиты в `doc-converter-render` (подрезка
`scripts/subset-fonts.sh`, ADR-0009): экран и PDF меряют одним файлом. Noto
Naskh Arabic — полный файл: арабский набор кодпоинтов заранее неизвестен, а
грузится он по требованию и в бандл не попадает. Arimo и Tinos лежат во всех
четырёх начертаниях (regular, bold, italic, bold-italic — статические файлы
без `fvar/gvar`, ADR-0068), чтобы гибридная загрузка давала честные лица без
синтеза bold/italic; остальные заменители (Gelasio, Caladea, Selawik,
DejaVu Sans и EB Garamond) пока только regular. Все они подрезаны
`scripts/fetch-font-assets.sh` до того же набора символов, что и Carlito.
Liberation 2.1.5 и OpenSymbol сохранены байт в байт: у Liberation это исключает
проблему reserved font name при модификации, у OpenSymbol — потерю symbol/PUA
глифов. Полные Noto Sans SC (10 595 896 Б) и Noto Serif SC (14 854 684 Б)
инстанцируются в static Regular без `fvar/gvar` и загружаются только для CJK-
документов. Для подписей меню рядом лежат previews по 2 760 и 3 964 Б
([ADR-0062](../../docs/adr/0062-on-demand-cjk-and-font-previews.md)); они не
входят в runtime-манифест и не заменяют полные файлы документа.

Лицензии лежат рядом с файлами: `fonts/OFL.txt` (Carlito),
`fonts/OFL-NotoNaskhArabic.txt`, `fonts/OFL-Arimo.txt`, `fonts/OFL-Tinos.txt`,
`fonts/OFL-Gelasio.txt`, `fonts/OFL-Caladea.txt`, `fonts/OFL-Selawik.txt`,
`fonts/OFL-EBGaramond.txt`, `fonts/LICENSE-DejaVu.txt`,
`fonts/LICENSE-Liberation.txt`, `fonts/OFL-NotoSansSC.txt`,
`fonts/OFL-NotoSerifSC.txt`, `fonts/LICENSE-OpenSymbol.txt`,
`fonts/NOTICE-OpenSymbol.txt`, `fonts/OFL-Cousine.txt`,
`fonts/OFL-CascadiaMono.txt`, `fonts/OFL-ComicNeue.txt`, `fonts/OFL-Anton.txt`
и `fonts/OFL-ArchivoBlack.txt`. OFL требует распространять текст лицензии
вместе со шрифтом; Apache-2.0 copyright/NOTICE OpenSymbol также сохранены в
тарболе.

## Использование

Манифест говорит, какой файл соответствует семейству и начертанию:

```ts
import { fontAsset, fontFamilies, UNSUPPORTED_FAMILIES } from '@meerrec/fonts';

fontAsset('Times New Roman')?.file; // 'tinos-regular.ttf'
fontAsset('Times New Roman')?.metricCompatible; // true
fontFamilies(); // ['Carlito', 'Noto Naskh Arabic', 'Arial', …]
UNSUPPORTED_FAMILIES; // ['Aptos']
```

Байты пакет не импортирует: файл берётся по URL, иначе шрифты попали бы в
бандл потребителя — ровно то, чего рантайм-загрузка избегает. В Vite URL
разворачивается в ассет импортом с `?url`:

```ts
import arimoUrl from '@meerrec/fonts/fonts/arimo-regular.ttf?url';
```

Дальше — загрузчик `@meerrec/core`:

```ts
import { loadFontsForDocument } from '@meerrec/core';
import { extraFontAsset } from '@meerrec/fonts';

await loadFontsForDocument(viewer, (family) => {
  const asset = extraFontAsset(family);
  return asset === undefined ? null : urls[asset.file] ?? null;
});
```

В Node файл читается с диска: `createRequire(import.meta.url).resolve('@meerrec/fonts/fonts/…')`
даёт путь, `readFile` — байты. Так делает `@meerrec/cli`, экспортируя DOCX в
PDF с настоящими гарнитурами документа.

## Лицензия

Код пакета — Apache-2.0. Шрифты — SIL OFL 1.1 (DejaVu Sans — Bitstream Vera,
OpenSymbol — Apache-2.0 с NOTICE), тексты лицензий лежат рядом с файлами.
