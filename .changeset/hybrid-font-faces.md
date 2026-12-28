---
'@meerrec/core': minor
'@meerrec/fonts': minor
'@meerrec/wasm': minor
'@meerrec/wasm-docx': minor
'@meerrec/wasm-pdf': minor
'@meerrec/wasm-xlsb': minor
'@meerrec/wasm-ods': minor
'@meerrec/wasm-odt': minor
'@meerrec/wasm-odp': minor
'@meerrec/wasm-pptx': minor
'@meerrec/wasm-pptx-pdf': minor
---

Гибридная загрузка шрифтов и четыре лица метрических заменителей (ADR-0064–0068).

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
