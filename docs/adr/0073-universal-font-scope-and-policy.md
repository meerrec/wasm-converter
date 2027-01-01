# ADR-0073: Универсальный font scope, каталог и policy gates

**Статус:** Принято  
**Дата:** 02.01.2027  
**Связанные ADR:** [ADR-0002](0002-font-parsing.md), [ADR-0030](0030-format-plugin-traits.md), [ADR-0046](0046-format-plugin-contract.md), [ADR-0060](0060-runtime-font-loading.md), [ADR-0061](0061-font-asset-package.md), [ADR-0068](0068-hybrid-font-loading.md)  
**Аудит:** [A00 inventory](../analysis/fonts-universal-inventory-2027-01-02.json)

## Контекст

`@meerrec/fonts`, runtime registration и PDF embedding уже существуют, но support status распределён между TypeScript manifest, shell downloader и тестами. Исходный универсальный план предполагал несуществующие PDF/RTF/HTML input pipelines и не учитывал XLSB. Без машинной политики adapter мог бы объявить формат или metric compatibility поддержанными на основании одного названия семейства.

Текущий boolean `metricCompatible` проверен ограниченным набором advance references. Он не содержит полного списка ranges, format scenarios и layout evidence, поэтому не может служить универсальным `verified` статусом.

## Решение

1. **Scope программы ограничен реальными путями продукта.** Viewer: DOCX/DOCM, XLSX/XLSM/XLTX/XLTM, PPTX/PPTM, ODT/ODS/ODP и XLSB. CLI использует семь основных расширений. Outputs: DisplayList/screen, PNG текущего кадра, PDF и существующие Markdown/HTML/TXT exports. Demo OOXML editor остаётся отдельным контуром.
2. **Новые input форматы требуют отдельного ADR.** PDF input, RTF, binary DOC/XLS/PPT, HTML/SVG, EML/MHTML/EPUB и plain-data inputs не создаются как пустые font adapters. Сначала появляется реальный parser/viewer path, затем расширяется font DAG.
3. **Семейная архитектура сохраняется.** FontAdapter читает Pages/Sheets/Slides model. DisplayList остаётся единственным frame command protocol, LayoutEvidence является sidecar. Worker-per-format и lazy WASM modules сохраняются.
4. **Каталог и политики машинные.** `packages/fonts/policy/catalog-v1.json` фиксирует selectors, substitutes, faces, scenarios и limitations. `license-policy.json`, `provenance-policy.json`, `embedded-policy.json` и `budgets-v1.json` являются обязательными gates.
5. **Статусы не повышаются автоматически.** Текущие записи получают только `partial` или `unverified`. `verified` требует exact reference versions, faces, ranges/glyph IDs и format scenarios. Stylistic classification не скрывает отсутствие metric проверки.
6. **Quarantine по умолчанию.** Неизвестная лицензия, provenance, SHA mismatch и неопределённые embedded permissions исключают кандидата без остановки независимых задач. Модель не принимает юридическое решение.
7. **Render/convert/reembed разделены.** Embedded identity строится по document/font hashes. Subset prefix не превращается в имя внешнего заменителя. Reembed по умолчанию quarantine.
8. **Бюджеты без скрытого роста.** Существующие `.size-limit.mjs` и memory limits не повышаются. Asset directory и npm tarball получают no-growth ceilings от A00 baseline. Четырёхлицевый Latin cold payload ограничен 400 000 байтами при текущих 377 616 для Carlito. Font-specific memory/latency остаются `notMeasured` до воспроизводимых замеров.

## Альтернативы

- **Создать новый UnifiedDocumentIR и общий worker router:** отклонено, это дублирует ADR-0030/0046 и разрушает lazy module boundaries.
- **Объявить текущие metric pairs универсально verified:** отклонено, limited advance test не доказывает line/page/cell/shape layout.
- **Разрешить любой font с найденной OFL-подобной лицензией:** отклонено, происхождение, notices и immutable revision проверяются машинно.
- **Увеличить budgets заранее для будущего каталога:** отклонено, сначала lazy packs и измерения.

## Последствия

- A02 описывает FontRequest/FontPlan и LayoutEvidence поверх существующих моделей.
- A03 создаёт synthetic corpus только для реальных inputs/outputs и сообщает unsupported capabilities явно.
- A04 обязан воспроизвести per-face provenance и offline verification для уже существующих assets, включая DejaVu notices и OpenSymbol NOTICE.
- A07 не считается готовым без cold/warm payload measurements для Pages/Sheets/Slides.
- A14 не повышает verification status без cross-format evidence.
- PDF Base 14 и CSS generic selectors остаются reserved до появления соответствующего input engine.
