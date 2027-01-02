# ADR-0074: FontRequest, FontPlan, manifestHash и LayoutEvidence

**Статус:** Предложено  
**Дата:** 02.01.2027  
**Связанные ADR:** [ADR-0003](0003-render-boundary.md), [ADR-0028](0028-typed-wire-protocol.md), [ADR-0030](0030-format-plugin-traits.md), [ADR-0046](0046-format-plugin-contract.md), [ADR-0073](0073-universal-font-scope-and-policy.md)

## Контекст

A01 зафиксировал каталог и политики, A03 дал deterministic corpus с фактическими font names и Unicode ranges. До A02 эти данные не имели общего контракта: DOCX/XLSX discovery возвращает список имён, Rust реестр решает substitution самостоятельно, а PPTX/ODF/XLSB не имеют общего discovery API.

Прямое изменение `InMsg/OutMsg` или `crates/core/src/wire.rs` потребовало бы migration и регенерации wire types. A02 должен проверить контракт без скрытого изменения публичного API и generated files.

## Решение

1. **Внутренний contract v1.** `packages/fonts/src/contracts.ts` описывает SourceFormat, FontRequest, TextRequirement, EmbeddedFontRef, FontPlan, FontDiagnostic и LayoutEvidence. `packages/core/src/font_contract.ts` является временным мостом только для tests. Публичные index entries их не импортируют.
2. **SourceFormat совпадает с текущим DocFormat.** Только DOCX, XLSX, PPTX, ODT, ODS, ODP и XLSB. Compile-time compatibility test запрещает незаметное расхождение. PDF input и web-only source kinds не добавляются.
3. **FontRequest сохраняет происхождение.** Format, document part, object kind/id, style/theme, role, language/writing mode и face descriptors входят в контракт. Unicode ranges, glyph IDs и legacy bytes разделены; поддержка режима должна быть доказана конкретным input backend.
4. **FontPlan содержит evidence.** Manifest hash, resolved/internal/embedded family, fallback chain, per-face integrity/load status, encoding status, missing и warnings являются частью результата.
5. **LayoutEvidence является sidecar.** Units сохраняют page/sheet/slide semantics, runs содержат glyph IDs, resolved asset, advance, offsets, bounds и diagnostics. DisplayList и его версия не меняются. Порядок units/runs семантический и не сортируется.
6. **Каноническая сериализация детерминирована.** Object keys сортируются по UTF-8 bytes, typed arrays преобразуются в числовые массивы, non-finite numbers/cycles/lone surrogates запрещены, `-0` нормализуется в `0`. FontPlan entries сортируются по requestId, faces по asset/descriptors, diagnostics по canonical UTF-8 JSON.
7. **Хэши имеют domain separation.** SHA-256 считается над `meerrec-font-manifest-v1`, `meerrec-font-plan-v1` или `meerrec-layout-evidence-v1` плюс NUL и canonical JSON. Layout hash не входит в собственный input.
8. **Rust contract не добавляет crate.** `crates/render/src/font_contract.rs` воспроизводит ranges и canonical JSON внутренними `pub(crate)` типами. Модуль не экспортируется публично. A05 может предложить wire/public integration и dependency ADR для SHA-256/serde после проверки contracts.
9. **Asset JSON Schema versioned.** `packages/fonts/assets/schema.json` фиксирует per-face source/provenance/derivation/license/verification и запрещает moving URLs и path traversal. A04 реализует полный schema/offline validator.

## Альтернативы

- **Немедленно изменить generated wire и worker protocol:** отклонено для A02, сначала compatibility и canonical evidence.
- **Сортировать LayoutEvidence runs для удобства:** отклонено, порядок чтения и геометрия являются частью результата.
- **Использовать обычный JSON.stringify:** отклонено, порядок ключей, typed arrays и нечисловые значения не дают стабильного cross-language контракта.
- **Добавить serde/sha2 в render сразу:** отклонено, dependency policy требует отдельного решения.

## Последствия

- A04 использует schema и canonical manifest hash для generated TS/Rust manifests.
- A05 подключает Rust FontPlan и предлагает публичный API/wire migration с необходимыми approvals.
- A06 потребляет asset IDs, descriptors и hashes в worker cache.
- A07 сравнивает native/WASM LayoutEvidence без изменения DisplayList.
- Публикация этих types из package entry points является отдельным изменением публичного API и не разрешена этим предложением автоматически.
