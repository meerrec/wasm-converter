# @doc-converter/core

## 2.4.4

### Patch Changes

- Новый пример `examples/word-viewer` — просмотрщик DOCX в духе Word Online на `createDocxViewer`: открытие файла и drag-and-drop, оглавление и поиск по TextLayer с подсветкой поверх canvas, зум и автоподгон ширины страниц, счётчик страниц; автозагрузка шрифтов из `@meerrec/fonts` плюс дополнительный манифест из 24 гарнитур (PT Sans Narrow, STIX Two Math, Noto Sans Symbols, Noto Sans Bengali и алиасы). Пример публикуется на GitHub Pages по адресу `/word-viewer/` рядом с основным демо (PR #100).
  - @meerrec/wasm@2.4.4

## 2.4.3

### Patch Changes

- Updated dependencies [c868476]
  - @meerrec/wasm@2.4.3

## 2.4.2

### Patch Changes

- 46dd43e: Экспорт PDF передаёт в рендерер все начертания шрифтов (regular, bold, italic, bold-italic),
  в том числе в CLI.

  Печатная раскладка DOCX и XLSX приведена ближе к LibreOffice: нумерация и отступы списков,
  поля (`REF`, оглавление), таблицы и колонтитулы, маркеры сносок и обрезание текста ячеек XLSX.

- Updated dependencies [46dd43e]
  - @meerrec/wasm@2.4.2

## 2.4.1

### Patch Changes

- 8fc00ae: Воркерный `OffscreenCanvas` создаёт 2D-контекст с `willReadFrequently: true` вместо
  `desynchronized: true`: кадры холста воркера читаются через `exportPng`, а
  GPU-контекст на Linux WebKit (WPE, Skia Ganesh/llvmpipe) вызывал падения процесса
  при открытии документов. Холст на CPU-поверхности сохраняет отрисовку и снимает
  эти нативные падения.

  Ускорены повторные измерения текста: при полном попадании в LRU-кэш ширин
  глифов `FontRegistry::measure_face` больше не разбирает таблицы шрифта;
  поиск в `cmap` выполняется только при промахе или для кернинга. Результаты
  холодного и кэшированного замеров совпадают, включая кернинг и Symbol fallback.

## 2.4.0

### Minor Changes

- 78054db: Гибридная загрузка шрифтов и четыре лица метрических заменителей (ADR-0064–0068).

  `@meerrec/core` добавляет `loadSystemFontsForDocument`, `clearSystemFontCache`
  и типы системной подстановки, расширяет `loadFontsForDocument` и вьюеры DOCX/XLSX
  методом `registerFontFace` (опциональные `weight`/`style` в `register-font`) и
  пакетными методами `registerFontFaceBatch`/`relayoutFonts` (опциональные хуки
  `FontTarget`): пакетные и системные загрузчики регистрируют серию лиц с одной
  перераскладкой в конце вместо полного relayout на каждое начертание. При отмене
  старого поколения уборка не делает повторный relayout и не маскирует исходный
  `AbortError`/ошибку регистрации ошибкой финального relayout. Доступный слой
  DOCX принимает мышь на боксе страницы (выделение не схлопывается на пустых полях
  между строками), а в демо фоновая загрузка шрифтов обновляет число страниц в
  статусе и не затирает статус завершённого экспорта.
  `@meerrec/fonts` поставляет bold, italic и bold-italic файлы Arimo и Tinos в
  `FONTS`/`fontAsset`. WASM-биндинги DOCX и XLSX добавляют
  `register_font_face`, а `docx_fonts` и `export_docx_pdf_with` несут
  `weight`/`style` лица с обратной совместимостью regular 400 по умолчанию.

  В раскладке DOCX абзац без `w:pStyle` наследует стиль абзаца по умолчанию
  (`w:default="1"`), `w:tblHeader` на всех строках таблицы игнорируется (как в
  Word и LibreOffice), а табулятор с остановкой за правым полем полосы больше не
  разбивает абзац пустой строкой из одних пробелов. Содержимое `w:sdt/w:sdtContent`
  (например, оглавление) раскладывается через read-only проекцию существующего
  парсера без изменения `BlockItem::Unknown` и round-trip модели, поля которые
  движок не вычисляет (`PAGEREF`, `DATE` и др.) показывают кэшированный результат
  `separate`…`end` (при пересчёте `PAGE`/`NUMPAGES`), поддержаны правые/центральные
  табуляторы с лидерами `w:leader` и отключён пустой разрыв `w:pageBreakBefore`
  на странице из одних пустых абзацев (ADR-0069).

  В XLSX добавлена поддержка печатных областей `_xlnm.Print_Area` (несколько областей
  выводятся с новых страниц, учитываются отступы верхнего/нижнего колонтитула) и
  авто-подбор высот строк без `customHeight` по содержимому с метриками LibreOffice
  и квантованием в целые пиксели 96 dpi. Единый пересчёт авто-высот применяется и в
  превью (кадр canvas, hit-test и кэш разделяют одну раскладку), и в печати/экспорте
  PDF, при смене поколения шрифтов высоты пересчитываются автоматически. Семейство
  `Symbol` добавлено в `@meerrec/fonts` как заменитель на OpenSymbol (регистрация под
  именем `Symbol` и сопоставление символьной кодировки на canvas/PDF), а текст на
  насыщенных заливках получает автоконтрастный цвет.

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

- 8670cf9: Исправлена готовность regular, bold, italic и bold italic шрифтов перед первым кадром DOCX/XLSX: регистрация сабсетов теперь дожидается не только разбора FontFace, но и реальной видимости canvas-матчеру (замер по канарейке), а прогрев контекста повторяет строки `ctx.font` посимвольно в формате painter'а — иначе первый кадр в headless-Chromium мог уйти в системную подстановку fontconfig и закрепить её в кэше строк холста.
- Updated dependencies [78054db]
- Updated dependencies [ee8dd1c]
  - @meerrec/wasm@2.4.0

## 2.3.1

### Patch Changes

- Релиз 2.3.1: код пакетов не менялся — версии подняты lockstep вместе с
  инфраструктурой эталонов строгого просмотрщика в репозитории: корпус из 76
  фикстур (`test-fixtures/strict-viewer/corpus.json`), harness захвата эталона на
  macOS, Windows и в Office Online, инструмент `visual-oracle` для SSIM-сверки
  кадров (ADR-0056–0059). Умолчание фикстур DOCX переведено на Carlito, чтобы
  эталон снимался тем же лицом, которым рисует вьюер.
- Updated dependencies
  - @meerrec/wasm@2.3.1

## 2.3.0

### Minor Changes

- 8a5c02a: XLSX: выделение ячеек и диапазонов как в Excel — мышь, клавиатура, полные строки,
  столбцы и весь лист до `XFD1048576`, несмежные диапазоны, закрепления, объединённые
  и скрытые ячейки. Добавлены `getSelection`/`setSelection`/`restoreSelection`,
  `clearSelection`, `scrollCellIntoView` и `onSelectionChange`. Полный лист использует
  виртуальную прокрутку, подсветка рисуется тем же DisplayList в worker/main режимах;
  выделение не меняет книгу и не попадает в PDF (ADR-0055).

## 2.2.0

### Minor Changes

- Исправления после 2.1.0: висящие hit-test/hyperlink при destroy и ошибке
  воркера, пробелы в текстовых XLSX, парные теги нумерации DOCX, выравнивание
  DisplayList; xlsx больше не зависит от chrono.

### Patch Changes

- d6d0adb: Исправлены висящие промисы `hitTest`/`hyperlinkAt`: при `destroy` и ошибке
  воркера запросы отклоняются, а клик по гиперссылке больше не оставляет
  unhandled rejection.
- Updated dependencies
  - @meerrec/wasm@2.2.0

## 2.1.0

### Minor Changes

- ccac422: Четыре ленивых wasm-модуля (XLSB, ODS, ODT, ODP) и фабрики
  `createXlsbViewer`/`createOdsViewer`/`createOdtViewer`/`createOdpViewer`:
  воркер на формат, модуль грузится по URL при открытии файла.
  CLI понимает `.xlsb`, `.ods`, `.odt`, `.odp` на входе.

### Patch Changes

- ce41287: Потоковое открытие отдаёт чанки в wasm сразу, не дожидаясь загрузки ленивого
  модуля (ADR-0049): пока модуль грузится, байты копятся в записи потока, а после
  загрузки догоняются по порядку и дальше идут поштучно. На main чанк, владеющий
  своим `ArrayBuffer`, уезжает transfer'ом без копии — прежний `buffer.slice()`
  копировал документ целиком на каждый чанк. Пик памяти не меняется, но копия в
  wasm распределена по загрузке, и парс начинается раньше. Публичный API не
  меняется: `OpenStreamEntry` наружу не экспортируется.
- Updated dependencies
  - @meerrec/wasm@2.1.0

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
- BREAKING: удалены legacy offscreen-экспорты (`createViewer`/`initOffscreen`/
  `supportsOffscreen`/`assertFallbackAvailable`, типы `ViewerHandle`/
  `ViewerOptions`) и `VERSION`.

## 1.4.3

### Patch Changes

- 49c896c: DOCX: подсветка текста и высокий подвал, который больше не накрывает тело.

  - Подсветка (`w:highlight` и заливка знака `w:rPr/w:shd`) рисуется фоном под
    текстом — в просмотрщике и в PDF. Палитра `ST_HighlightColor` — шестнадцать
    цветов Word; заливка знака берёт цвет из `w:fill`.
  - Нижний колонтитул выше нижнего поля поднимает низ полосы набора: раньше
    таблица в конце страницы печаталась поверх подписи в подвале.

- Updated dependencies [49c896c]
  - @meerrec/wasm@1.4.3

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
  - @meerrec/wasm@1.4.2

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
  - @meerrec/wasm@1.4.1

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
  - @meerrec/wasm@1.4.0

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
  - @meerrec/wasm@1.3.0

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

- 3caea59: Фаза 1 архитектурного аудита: подготовка публикации в npmjs.org (ADR-0027), wire-типы Rust → TS через ts-rs (ADR-0028) и рендер на main-потоке без OffscreenCanvas (ADR-0029). Появились опция `renderMode`, адресные ошибки IPC с `id`/`code`, коррелированный `open` и экспорт `init_painter_main`; `Viewport` и остальной публичный API не изменились.

### Patch Changes

- Updated dependencies [3caea59]
  - @meerrec/wasm@1.1.0

## 1.0.0

### Major Changes

- c9a8236: Первый стабильный релиз: просмотр XLSX и DOCX в OffscreenCanvas-воркере
  (транспорты SAB и bytes), экспорт XLSX/DOCX в PDF, конвертация DOCX в
  Markdown/HTML/текст, CLI `convert`/`batch` с пулом воркеров. Подробности —
  в CHANGELOG пакетов и `docs/sprint-12/`.

### Patch Changes

- Updated dependencies [c9a8236]
  - @doc-converter/wasm@1.0.0
