# @doc-converter/cli

## 2.4.4

### Patch Changes

- Updated dependencies
  - @meerrec/core@2.4.4
  - @meerrec/fonts@2.4.4
  - @meerrec/wasm@2.4.4
  - @meerrec/wasm-docx@2.4.4
  - @meerrec/wasm-pdf@2.4.4
  - @meerrec/wasm-odt@2.4.4
  - @meerrec/wasm-odp@2.4.4
  - @meerrec/wasm-pptx@2.4.4
  - @meerrec/wasm-pptx-pdf@2.4.4

## 2.4.3

### Patch Changes

- Updated dependencies [c868476]
  - @meerrec/wasm-pdf@2.4.3
  - @meerrec/wasm-docx@2.4.3
  - @meerrec/wasm@2.4.3
  - @meerrec/core@2.4.3
  - @meerrec/fonts@2.4.3
  - @meerrec/wasm-odt@2.4.3
  - @meerrec/wasm-odp@2.4.3
  - @meerrec/wasm-pptx@2.4.3
  - @meerrec/wasm-pptx-pdf@2.4.3

## 2.4.2

### Patch Changes

- 46dd43e: Экспорт PDF передаёт в рендерер все начертания шрифтов (regular, bold, italic, bold-italic),
  в том числе в CLI.

  Печатная раскладка DOCX и XLSX приведена ближе к LibreOffice: нумерация и отступы списков,
  поля (`REF`, оглавление), таблицы и колонтитулы, маркеры сносок и обрезание текста ячеек XLSX.

- Updated dependencies [46dd43e]
  - @meerrec/core@2.4.2
  - @meerrec/wasm@2.4.2
  - @meerrec/wasm-docx@2.4.2
  - @meerrec/wasm-pdf@2.4.2
  - @meerrec/wasm-pptx-pdf@2.4.2
  - @meerrec/wasm-odt@2.4.2
  - @meerrec/fonts@2.4.2
  - @meerrec/wasm-odp@2.4.2
  - @meerrec/wasm-pptx@2.4.2

## 2.4.1

### Patch Changes

- Updated dependencies [8fc00ae]
  - @meerrec/core@2.4.1

## 2.4.0

### Minor Changes

- ee8dd1c: DOCX: шрифты грузятся в рантайме (ADR-0060). `viewer.missingFonts` перечисляет
  семейства, которых нет в документе, `viewer.registerFont(family, bytes)`
  регистрирует файл и пересчитывает раскладку, `loadFontsForDocument` скачивает
  недостающее по резолверу. Экспорт в PDF встраивает загруженные семейства
  (`export_docx_pdf_with`), а не только вшитый Carlito.

  Новый пакет `@meerrec/fonts` (ADR-0061) — шрифтовые ассеты и манифест
  «семейство → файл»: Carlito, Noto Naskh Arabic и открытые метрические
  заменители гарнитур Microsoft (Arial → Arimo, Times New Roman → Tinos,
  Georgia → Gelasio, Segoe UI → Selawik, Cambria → Caladea, Verdana → DejaVu
  Sans, Garamond → EB Garamond). Заменители регистрируются под именем семейства
  из документа. Aptos не поддержан — открытого клона нет. CLI встраивает
  заменители в DOCX→PDF.

  Набор расширен (ADR-0062): Liberation Mono/Sans/Serif и OpenSymbol поставляются
  как настоящие открытые семейства; Lucida Sans использует DejaVu Sans, Microsoft
  YaHei и NSimSun — полные Noto Sans SC и Noto Serif SC. Полные CJK загружаются
  только для документов, которые называют эти семейства: CLI сначала получает их
  через parse-only `docx_font_families`, а байты кэширует по файлу. Демо
  использует маленькие CJK previews и доступный custom listbox, который рисует
  каждую подпись её реальной гарнитурой, не смешивая preview с шрифтом документа.

  DOCX и XLSX догружают названные документом шрифты автоматически после каждого
  open/reopen, сохраняя ручной retry после ошибки (ADR-0063). Общий глобальный
  byte cache по URL делит in-flight и готовые байты между вьюерами; отмена одного
  open не отменяет общий fetch, а `clearFontByteCache()` освобождает память.
  SimSun использует тот же Noto Serif SC, что NSimSun. XLSX получает per-open
  реестр семейств, font-aware раскладку/canvas и PDF/CLI-экспорт с настоящими
  байтами; relayout сохраняет текущий лист, выделение и прокрутку.

### Patch Changes

- Updated dependencies [526aaee]
- Updated dependencies [78054db]
- Updated dependencies [ee8dd1c]
- Updated dependencies [8670cf9]
  - @meerrec/fonts@2.4.0
  - @meerrec/core@2.4.0
  - @meerrec/wasm@2.4.0
  - @meerrec/wasm-docx@2.4.0
  - @meerrec/wasm-pdf@2.4.0
  - @meerrec/wasm-odt@2.4.0
  - @meerrec/wasm-odp@2.4.0
  - @meerrec/wasm-pptx@2.4.0
  - @meerrec/wasm-pptx-pdf@2.4.0

## 2.3.1

### Patch Changes

- Updated dependencies
  - @meerrec/core@2.3.1
  - @meerrec/wasm-docx@2.3.1
  - @meerrec/wasm-pdf@2.3.1
  - @meerrec/wasm-odt@2.3.1
  - @meerrec/wasm-odp@2.3.1
  - @meerrec/wasm-pptx@2.3.1
  - @meerrec/wasm-pptx-pdf@2.3.1

## 2.3.0

### Patch Changes

- Updated dependencies [8a5c02a]
  - @meerrec/core@2.3.0

## 2.2.0

### Minor Changes

- Исправления после 2.1.0: висящие hit-test/hyperlink при destroy и ошибке
  воркера, пробелы в текстовых XLSX, парные теги нумерации DOCX, выравнивание
  DisplayList; xlsx больше не зависит от chrono.

### Patch Changes

- Updated dependencies
- Updated dependencies [d6d0adb]
  - @meerrec/core@2.2.0
  - @meerrec/wasm-docx@2.2.0
  - @meerrec/wasm-pdf@2.2.0
  - @meerrec/wasm-odt@2.2.0
  - @meerrec/wasm-odp@2.2.0
  - @meerrec/wasm-pptx@2.2.0
  - @meerrec/wasm-pptx-pdf@2.2.0

## 2.1.0

### Minor Changes

- ccac422: Четыре ленивых wasm-модуля (XLSB, ODS, ODT, ODP) и фабрики
  `createXlsbViewer`/`createOdsViewer`/`createOdtViewer`/`createOdpViewer`:
  воркер на формат, модуль грузится по URL при открытии файла.
  CLI понимает `.xlsb`, `.ods`, `.odt`, `.odp` на входе.

### Patch Changes

- Updated dependencies [ccac422]
- Updated dependencies
- Updated dependencies [ce41287]
  - @meerrec/core@2.1.0
  - @meerrec/wasm-odt@2.1.0
  - @meerrec/wasm-odp@2.1.0
  - @meerrec/wasm-docx@2.1.0
  - @meerrec/wasm-pdf@2.1.0
  - @meerrec/wasm-pptx@2.1.0
  - @meerrec/wasm-pptx-pdf@2.1.0

## 2.0.2

### Patch Changes

- внутренние зависимости больше не публикуются как workspace:\* — npm install ставит пакеты без ошибки “Unsupported URL Type”.

## 2.0.1

### Patch Changes

- исправлена запись кадра в SAB-слот: copy_from требовал равенства длин и
  паниковал на кадре меньше слота (теперь через subarray).

## 2.0.0

### Major Changes

- Мажорный релиз 2.0.0 — lockstep для всех десяти пакетов.
- Дедупликация: общие примитивы core (`ns`/`xml`/`units`) вынесены в крейт
  `doc-converter-wasm-common`, общий `WorkerCore`/`viewer_core` в TypeScript;
  удалён мёртвый код.
- Оптимизации: кэши раскладки и форматов XLSX (5,63 → 3,98 мс на условном
  форматировании), SAB-транспорт — три → две копии кадра, painter без
  аллокаций на команду, PDF быстрее за счёт владения контентом (6,08 → 5,03
  мс), кэш блобов диаграмм PPTX.
- `PdfCliOptions` заменён на `PdfOptions` из `@meerrec/core`.

## 1.4.3

### Patch Changes

- 49c896c: DOCX: подсветка текста и высокий подвал, который больше не накрывает тело.

  - Подсветка (`w:highlight` и заливка знака `w:rPr/w:shd`) рисуется фоном под
    текстом — в просмотрщике и в PDF. Палитра `ST_HighlightColor` — шестнадцать
    цветов Word; заливка знака берёт цвет из `w:fill`.
  - Нижний колонтитул выше нижнего поля поднимает низ полосы набора: раньше
    таблица в конце страницы печаталась поверх подписи в подвале.

- Updated dependencies [49c896c]
  - @meerrec/wasm-docx@1.4.3
  - @meerrec/wasm-pdf@1.4.3

## 1.4.2

### Patch Changes

- 58ef75e: PDF-экспорт XLSX: «вся книга» печатает только видимые листы, без белых страниц.

  - `exportPdf({ allSheets: true })` пропускает скрытые и очень скрытые листы —
    как Excel и LibreOffice. Явно выбранный через `sheetIndex` лист печатается
    независимо от состояния.
  - Пустые ячейки с остатками форматирования (шрифт, формат числа) больше не
    создают страницу: раньше такие ячейки за концом данных давали полностью
    белые страницы. Формулы остаются содержимым листа, как и раньше.

- Updated dependencies [58ef75e]
  - @meerrec/wasm-docx@1.4.2
  - @meerrec/wasm-pdf@1.4.2

## 1.4.1

### Patch Changes

- d8c59e7: PDF-экспорт XLSX: перенос текста ячейки больше не ломается масштабом печати.

  Вёрстка мерила текст уменьшенным кеглем, а ширину ячейки брала в
  немасштабированных пикселях раскладки. При `fitToWidth`/`fitToPage`, листовом
  `scale` и CLI `--scale` перенос решался по ширине в несколько раз больше
  реальной: строки не переносились и наезжали на соседние ячейки. Теперь перенос
  считается при 100 %, как в canvas-пути, а масштаб применяется к координатам и
  кеглю при записи PDF.

- Updated dependencies [d8c59e7]
  - @meerrec/wasm-docx@1.4.1
  - @meerrec/wasm-pdf@1.4.1

## 1.4.0

### Minor Changes

- 43ebe72: XLSX → PDF: `fitToPage`, `fitToWidth` и `fitToHeight`.

  - `exportPdf({ fitToPage: true })` укладывает лист на одну страницу;
    явные `fitToWidth`/`fitToHeight` сильнее флага, `0` — без ограничения.
  - CLI: `--fit-to-page`, `--fit-to-width <n>`, `--fit-to-height <n>`.
  - Семантика — как у Excel: fit-поля перебивают ручной `scale`;
    для DOCX/PPTX поля не действуют.

### Patch Changes

- Updated dependencies [43ebe72]
  - @meerrec/wasm-docx@1.4.0
  - @meerrec/wasm-pdf@1.4.0

## 1.3.0

### Minor Changes

- 6b6f38d: DOCX: доступный TextLayer, bidi UAX #9 и флаг `a11y`.

  - `createDocxViewer(host, { a11y: true })` включает прозрачный DOM-слой с
    нативным выделением и ARIA-деревом; по умолчанию выключен.
  - Новые методы `getTextLayer(page)` и `getFullTextLayer()` отдают
    позиционированные runs с bbox, стилем, табличным контекстом и bidi-уровнями.
  - `createXlsxViewer` принимает `a11y` для минимальной обвязки (`role=document`,
    canvas `aria-hidden`).
  - Бюджет `wasm (docx)` поднят 410 → 420 КБ: UAX #9 и TextLayer (ADR-0040/0041).

### Patch Changes

- Updated dependencies [6b6f38d]
  - @meerrec/wasm-docx@1.3.0
  - @meerrec/wasm-pdf@1.3.0

## 1.2.0

### Minor Changes

- 16b9b1c: Обёртки фреймворков, телеметрия и рантаймы CLI

  - Новые пакеты `@meerrec/react`, `@meerrec/vue` и `@meerrec/svelte`:
    компоненты `XlsxViewer` и хуки/composable/store поверх `@meerrec/core`.
  - `@meerrec/core` — телеметрия на OpenTelemetry (ADR-0037) и обновлённые
    просмотрщики DOCX/XLSX.
  - `@meerrec/cli` — рантаймы Deno и Bun, общий пул воркеров.

## 1.1.0

### Minor Changes

- Релиз v1.1.0: синхронный подъём версии с `@meerrec/core` — гейт
  `release.yml` требует единую версию npm-пятёрки и крейта
  `doc-converter-core`. Содержимое пакета: LICENSE, README и метаданные
  (repository/homepage/bugs) для публикации в npmjs.org.

### Patch Changes

- Updated dependencies
- Updated dependencies
  - @meerrec/wasm-docx@1.1.0
  - @meerrec/wasm-pdf@1.1.0

## 1.0.0

### Major Changes

- c9a8236: Первый стабильный релиз: просмотр XLSX и DOCX в OffscreenCanvas-воркере
  (транспорты SAB и bytes), экспорт XLSX/DOCX в PDF, конвертация DOCX в
  Markdown/HTML/текст, CLI `convert`/`batch` с пулом воркеров. Подробности —
  в CHANGELOG пакетов и `docs/sprint-12/`.

### Patch Changes

- Updated dependencies [c9a8236]
  - @doc-converter/wasm-docx@1.0.0
  - @doc-converter/wasm-pdf@1.0.0
