# ADR: индекс решений

Архитектурные решения проекта doc-converter. Один ADR — одно решение;
пересмотр решения — это новый ADR, а не правка принятого. Источник истины —
сами файлы в этом каталоге.

| ADR | Тема | Файл |
|---|---|---|
| 0001 | Раскладка ячеек листа — CSR | [`0001-worksheet-csr.md`](0001-worksheet-csr.md) |
| 0002 | Парсинг шрифтов — `skrifa` | [`0002-font-parsing.md`](0002-font-parsing.md) |
| 0003 | Граница `crates/render` | [`0003-render-boundary.md`](0003-render-boundary.md) |
| 0004 | SAB — ускорение, а не обязательное условие | [`0004-sab-acceleration.md`](0004-sab-acceleration.md) |
| 0005 | Источник ширин текста — `skrifa` + таблицы шрифта | [`0005-text-metrics.md`](0005-text-metrics.md) |
| 0006 | Алгоритмы раскладки и переноса строк для DOCX | [`0006-docx-layout-and-text-wrapping.md`](0006-docx-layout-and-text-wrapping.md) |
| 0007 | Граница раскладки PDF — без отдельного крейта `layout-core` | [`0007-pdf-layout-boundary.md`](0007-pdf-layout-boundary.md) |
| 0008 | PDF-библиотека и кодирование текста — `printpdf` | [`0008-pdf-library-and-encoding.md`](0008-pdf-library-and-encoding.md) |
| 0009 | Подрезка шрифтов — четыре подрезанных Carlito | [`0009-font-subsetting.md`](0009-font-subsetting.md) |
| 0010 | Форк printpdf 0.8.2 — сжатие и стриминг | [`0010-printpdf-fork.md`](0010-printpdf-fork.md) |
| 0011 | Геометрия диаграмм, общая для canvas и PDF | [`0011-chart-geometry.md`](0011-chart-geometry.md) |
| 0012 | Tagged PDF — без сертификации PDF/UA | [`0012-tagged-pdf.md`](0012-tagged-pdf.md) |
| 0013 | Каскад стилей DOCX | [`0013-docx-style-cascade.md`](0013-docx-style-cascade.md) |
| 0014 | `mc:AlternateContent` | [`0014-alternate-content.md`](0014-alternate-content.md) |
| 0015 | Лимиты ZIP для OOXML | [`0015-ooxml-zip-limits.md`](0015-ooxml-zip-limits.md) |
| 0016 | Политика ошибок парсинга DOCX | [`0016-docx-error-policy.md`](0016-docx-error-policy.md) |
| 0017 | Strict vs Transitional OOXML | [`0017-strict-vs-transitional.md`](0017-strict-vs-transitional.md) |
| 0018 | Границы редактирования в v1 | [`0018-editing-boundaries.md`](0018-editing-boundaries.md) |
| 0019 | NodeId | [`0019-node-id.md`](0019-node-id.md) |
| 0020 | Границы парсера и writer | [`0020-parser-writer-boundary.md`](0020-parser-writer-boundary.md) |
| 0021 | Два транспорта кадра: SAB и ArrayBuffer | [`0021-frame-transports.md`](0021-frame-transports.md) |
| 0022 | Свой PDF-бэкенд вместо форка printpdf | [`0022-own-pdf-backend.md`](0022-own-pdf-backend.md) |
| 0023 | LibreOffice-WASM как «точный» бэкенд — no-go | [`0023-libreoffice-wasm-exact-backend.md`](0023-libreoffice-wasm-exact-backend.md) |
| 0024 | x2t (ONLYOFFICE) как рисующий бэкенд — no-go | [`0024-x2t-rendering-backend.md`](0024-x2t-rendering-backend.md) |
| 0025 | Граница раскладки XLSX — без отдельного крейта `xlsx-layout` | [`0025-xlsx-layout-boundary.md`](0025-xlsx-layout-boundary.md) |
| 0026 | Дистрибуция Rust-крейтов: GitHub Packages + ассеты релиза, crates.io — non-goal | [`0026-rust-crates-distribution.md`](0026-rust-crates-distribution.md) |
| 0027 | Реестры npm: npmjs.org — основной, GitHub Packages — зеркало | [`0027-npmjs-primary-registry.md`](0027-npmjs-primary-registry.md) |
| 0028 | Типизированный wire-протокол — Rust как источник истины | [`0028-typed-wire-protocol.md`](0028-typed-wire-protocol.md) |
| 0029 | Рендер на main-потоке без OffscreenCanvas | [`0029-main-thread-render-backend.md`](0029-main-thread-render-backend.md) |
| 0030 | Trait-слой форматов | [`0030-format-plugin-traits.md`](0030-format-plugin-traits.md) |
| 0031 | Потоковый ZIP и `ReadableStream`-вход | [`0031-streaming-zip.md`](0031-streaming-zip.md) |
| 0032 | Отмена операций — кооперативный флаг и `AbortSignal` | [`0032-cancellation.md`](0032-cancellation.md) |
| 0033 | PPTX-плагин — просмотр, PDF, PNG и текст по общему trait-слою | [`0033-pptx-plugin.md`](0033-pptx-plugin.md) |
| 0034 | Strict OOXML — поддержка для DOCX и XLSX | [`0034-strict-ooxml.md`](0034-strict-ooxml.md) |
| 0037 | OpenTelemetry-инструментация — opt-in и только API | [`0037-opentelemetry.md`](0037-opentelemetry.md) |
| 0038 | Вынос AGPL-части в `meerrec/eurooffice-demo` | [`0038-agpl-separation.md`](0038-agpl-separation.md) |
| 0039 | Отмена non-goal'ов v1 | [`0039-cancel-v1-non-goals.md`](0039-cancel-v1-non-goals.md) |
| 0040 | Bidi — UAX #9 через `unicode-bidi`, без `rustybuzz` в Спринте 2 | [`0040-bidi-strategy.md`](0040-bidi-strategy.md) |
| 0041 | TextLayer и DOM-overlay — доступность без изменения `DisplayList` | [`0041-text-layer-dom-overlay.md`](0041-text-layer-dom-overlay.md) |
| 0042 | Покрытие RTL-шрифтов — системный fallback и ленивый сабсет | [`0042-rtl-font-coverage.md`](0042-rtl-font-coverage.md) |
| 0043 | Правка текста в рантайме — слой правок в модели, без writer'а | [`0043-runtime-text-edits.md`](0043-runtime-text-edits.md) |
| 0044 | Единый путь исполнения кадра: TransportAdapter и RenderAdapter | [`0044-unified-execution-path.md`](0044-unified-execution-path.md) |
| 0045 | Единая диагностика браузера и CLI: `Diagnostic`, `ViewerError`, JSON-вывод | [`0045-diagnostics.md`](0045-diagnostics.md) |
| 0046 | Расширяемый FormatPlugin: паспорт, семейные модели и TS-дескриптор | [`0046-format-plugin-contract.md`](0046-format-plugin-contract.md) |
| 0047 | ODF-плагин: `.odt`/`.ods`/`.odp` в семейные модели | [`0047-odf-plugin.md`](0047-odf-plugin.md) |
| 0048 | XLSB-плагин: BIFF12 в модель XLSX | [`0048-xlsb-plugin.md`](0048-xlsb-plugin.md) |
| 0049 | Поток в wasm поштучно, без ожидания ленивого модуля | [`0049-stream-chunk-append.md`](0049-stream-chunk-append.md) |
| 0050 | Контракты кадра и SAB — валидация `DisplayList` и единый источник раскладки кольца | [`0050-cross-language-contracts.md`](0050-cross-language-contracts.md) |
| 0051 | Шрифты Carlito — ленивый общий ассет | [`0051-font-assets.md`](0051-font-assets.md) |
| 0052 | PDF — бэкенд без знания форматов и отдельные адаптеры экспорта | [`0052-pdf-backend-boundary.md`](0052-pdf-backend-boundary.md) |
| 0053 | Единый runtime вьюеров — запросы, ошибки и отмена | [`0053-viewer-runtime.md`](0053-viewer-runtime.md) |
| 0054 | Локальный OOXML-редактор — patch исходного ZIP в отдельном Worker | [`0054-ooxml-editor.md`](0054-ooxml-editor.md) |
| 0055 | Выделение ячеек XLSX — полный лист и Excel-взаимодействие | [`0055-xlsx-cell-selection.md`](0055-xlsx-cell-selection.md) |
| 0056 | Захват эталона strict-viewer — COM-автоматизация локального Word/Excel; конверт manifest с `office-desktop` | [`0056-capture-automation-com.md`](0056-capture-automation-com.md) |
| 0057 | Несоответствие desktop-захвата и конверта manifest — экранные режимы, среда и синтетический `capture-only` | [`0057-desktop-capture-envelope-mismatch.md`](0057-desktop-capture-envelope-mismatch.md) |
| 0058 | Шрифт эталона strict-viewer — Carlito в среде захвата и проверка `pdffonts` | [`0058-reference-font-environment.md`](0058-reference-font-environment.md) |
| 0059 | Чтение `visual-diff` текста — глифовое расхождение ожидаемо, вёрстка нет | [`0059-glyph-diff-expectation.md`](0059-glyph-diff-expectation.md) |
| 0060 | Шрифты в рантайме — регистрация семейства из JS вместо вшивания в бинарник | [`0060-runtime-font-loading.md`](0060-runtime-font-loading.md) |
| 0061 | `@meerrec/fonts` — пакет шрифтовых ассетов и открытые заменители гарнитур Microsoft | [`0061-font-asset-package.md`](0061-font-asset-package.md) |
| 0062 | Полные CJK по требованию, font previews и доступный выбор гарнитуры | [`0062-on-demand-cjk-and-font-previews.md`](0062-on-demand-cjk-and-font-previews.md) |
| 0063 | Автоматическая загрузка шрифтов, глобальный byte cache и XLSX fonts | [`0063-auto-font-loading-and-xlsx.md`](0063-auto-font-loading-and-xlsx.md) |
| 0064 | Системные шрифты демо через Local Font Access вместо сетевых ассетов | [`0064-system-fonts-preview.md`](0064-system-fonts-preview.md) |
| 0065 | Общий источник кернинга пар в `crates/render` и порог `w:kern` для DOCX PDF | [`0065-shared-pair-kerning.md`](0065-shared-pair-kerning.md) |
| 0066 | `w:jc` в PDF-экспорте DOCX, операторный паритет и `w:kern` в canvas | [`0066-docx-pdf-justify-and-kern-canvas.md`](0066-docx-pdf-justify-and-kern-canvas.md) |
| 0067 | Линейные метрики DOCX — reference device LibreOffice MSO1 (8640 DPI, `MapTwip`) | [`0067-mso1-reference-device-line-metrics.md`](0067-mso1-reference-device-line-metrics.md) |
| 0068 | Гибридная загрузка шрифтов: пакетный fallback по умолчанию, системные — при `granted` или явном жесте | [`0068-hybrid-font-loading.md`](0068-hybrid-font-loading.md) |
| 0069 | Раскладка `w:sdt` (read-only проекция при `Unknown` в модели) и кэшированные результаты невычисляемых полей | [`0069-docx-sdt-projection-and-cached-fields.md`](0069-docx-sdt-projection-and-cached-fields.md) |
| 0070 | Нумерация списков DOCX (`w:numPr`) в пред-проходе раскладки и приоритет `w:ind` маркера — пересмотр части ADR-0013 | [`0070-docx-list-numbering-and-indent-cascade.md`](0070-docx-list-numbering-and-indent-cascade.md) |
| 0071 | Печатный паритет DOCX и XLSX, кэш полей и начертания шрифтов PDF поверх ADR-0069 | [`0071-docx-xlsx-print-parity-and-pdf-fonts.md`](0071-docx-xlsx-print-parity-and-pdf-fonts.md) |
| 0072 | `w:ind` метки списка при стилевом `numPr`, полоса переноса с префиксом и выключка без сжатия пробелов — пересмотр части ADR-0070 §2 | [`0072-docx-list-label-style-ind-and-justify-guard.md`](0072-docx-list-label-style-ind-and-justify-guard.md) |
| 0073 | Универсальный font scope, каталог, license/provenance/embedded policies и бюджеты | [`0073-universal-font-scope-and-policy.md`](0073-universal-font-scope-and-policy.md) |
| 0074 | FontRequest, FontPlan, canonical manifestHash и LayoutEvidence sidecar | [`0074-font-request-plan-layout-evidence.md`](0074-font-request-plan-layout-evidence.md) |

ADR-0057 — предложение: фиксирует долг из ADR-0056, расширение схемы отложено
до отдельного решения. ADR-0058 — принято: фикстуры объявляют Carlito,
эталон проверяется по `pdffonts`.
ADR-0059 — предложение: правило разбора `visual-diff` — сглаживание текста
ожидаемо, сдвиг вёрстки нет.

ADR-0050…0053 — предложения по итогам архитектурного аудита 23.10.2026
(`docs/analysis/architecture-audit-2026-10-23.md`); они ещё не приняты.
Статус ADR-0055 — принято, реализация ведётся по этапам из документа.

Сводка принятых решений по спринтам — `ROADMAP.md` §11.
