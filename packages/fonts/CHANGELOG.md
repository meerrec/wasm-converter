# @meerrec/fonts

## 2.4.4

## 2.4.3

## 2.4.2

## 2.4.1

### Patch Changes

- Синхронный lockstep-релиз `2.4.1` вместе с `@meerrec/core@2.4.1`; ассеты и код пакета не менялись.

## 2.4.0

### Minor Changes

- 526aaee: Расширен каталог открытых заменителей гарнитур: Consolas → Cascadia Mono,
  Courier New → Cousine (метрически совместим), Comic Sans MS → Comic Neue,
  Impact → Anton и Arial Black → Archivo Black. Каждый файл подрезан
  `scripts/fetch-font-assets.sh`, текст лицензии OFL лежит рядом в пакете.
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
