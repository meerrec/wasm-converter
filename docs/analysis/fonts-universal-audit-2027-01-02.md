# A00: аудит универсальной font-подсистемы

**Дата:** 2027-01-02  
**Base SHA:** `bc44aed80ce16d0cac2cf0d3396dcba5294b4263`  
**Ветка интеграции:** `agent/fonts-universal-autonomous-v2`  
**Статус:** аудит исходников и JS-baseline выполнены; свежий Rust/WASM baseline ожидает полный CI/runner. Исторические числа ROADMAP не выдаются за новый замер.

Машинные результаты:

- [инвентарь входов, выходов и font API](fonts-universal-inventory-2027-01-02.json);
- [baseline и явно неизмеренные метрики](fonts-universal-baseline-2027-01-02.json);
- [адаптированный план v3](../fonts-universal-autonomous-v3.md);
- [DAG](../../tools/fonts-orchestrator/dag.json), [command map](../../tools/fonts-orchestrator/commands.json), [состояние](../../tools/fonts-orchestrator/state.json).

## 1. Главный вывод

Исходный план нельзя исполнять буквально. В репозитории уже существуют:

- пакет `@meerrec/fonts` с 32 записями для 23 семейств;
- четыре встроенных лица Carlito и runtime-регистрация внешних TTF/OTF;
- Rust `FontRegistry` на `skrifa`, метрики `hmtx`/`OS/2`/`hhea`, pair kerning и общие байты для раскладки и PDF;
- загрузка `FontFace` в `self.fonts` worker или `document.fonts` main-thread backend;
- DOCX/XLSX font discovery, batch registration и relayout;
- PDF output backend с `FontFile2`, Type0/Identity-H, CIDFontType2 и ToUnicode;
- семейные модели Pages/Sheets/Slides, FormatPlugin, девять ленивых WASM-модулей и прямой протокол Main ↔ Worker.

Поэтому программа должна расширять существующую архитектуру, а не заменять её новым общим движком. Главные пробелы: универсальные per-object/per-range запросы, единый версионированный манифест, PPTX/ODF/XLSB runtime API, machine verification records, offline asset verification и cross-format evidence.

## 2. Метод и границы проверки

Проверены `Cargo.toml`, `package.json`, `rust-toolchain.toml`, `AGENTS.md`, `ROADMAP.md`, `.size-limit.mjs`, CI command definitions, ADR-0030/0046/0047/0048/0060/0061/0062/0063/0068, реализации `packages/fonts`, `packages/core`, `packages/cli`, `crates/render`, форматных font API и PDF output backend.

Свежие проверки на base SHA:

| Проверка | Результат |
|---|---:|
| `@meerrec/fonts` typecheck | passed |
| `@meerrec/fonts` Vitest | 12/12 |
| `@meerrec/fonts` build | passed |
| Core font loader/paint/system fonts Vitest | 65/65 |
| Orchestrator node:test | 10/10 |
| DAG validation | 21 задача, 12 gates, 10 waves |

В audit sandbox отсутствуют `cargo`, `rustc` и `wasm-pack`. Полный бинарный corpus не материализован в частичном checkout. Rust/WASM/browser/memory команды описаны в command map, но не отмечены как локально выполненные.

## 3. Фактические входы

| Вход | Расширения viewer | Family model | Текущий font контур | Основной пробел |
|---|---|---|---|---|
| DOCX | `docx`, `docm` | `docx::Document` | discovery по styles/defaults/theme/rFonts/numbering/частям; 4-face registration и relayout | нет универсального FontRequest, embedded policy и per-run ranges |
| XLSX | `xlsx`, `xlsm`, `xltx`, `xltm` | `xlsx::Workbook` | discovery по styles и DXF; 4-face registration и relayout | rich runs, charts, drawings и per-object requests |
| PPTX | `pptx`, `pptm` | `pptx::Presentation` | theme major/minor fonts разбираются | нет public missing-font discovery и runtime registration |
| ODT | `odt` | Pages после ODF import | семейная раскладка | нет ODF FontAdapter и runtime API |
| ODS | `ods` | Sheets после ODF import | семейная раскладка | font styles и FontAdapter не завершены |
| ODP | `odp` | Slides после ODF import | семейная раскладка | нет FontAdapter и runtime API |
| XLSB | `xlsb` | Sheets после BIFF12 import | использует семейную раскладку | `styles.bin` пока возвращает default StyleTable, `BrtFont` остаётся TODO |

CLI принимает только основные расширения `.docx/.xlsx/.pptx/.odt/.ods/.odp/.xlsb`. Более широкий список viewer-алиасов не должен незаметно считаться CLI-поддержкой.

### Не являются текущими входами

- **PDF:** `crates/pdf` создаёт PDF, но не разбирает и не просматривает входной PDF.
- **RTF и binary DOC/XLS/PPT:** импортёры отсутствуют.
- **HTML/SVG/EML/MHTML/EPUB:** соответствующие viewer input pipelines отсутствуют.
- **TXT/CSV/Markdown как документы:** отсутствуют. Markdown, HTML и TXT существуют как output.

Добавление любого из этих входов является отдельной parser/viewer программой с ADR. Font-задачи не должны создавать видимость поддержки пустым adapter или synthetic fixture без реального input path.

## 4. Фактические выходы

| Выход | Входы | Источник |
|---|---|---|
| DisplayList → screen | все семь family inputs | `crates/render/src/display_list.rs` |
| PNG текущего кадра | viewer inputs | `docs/cookbook/export.md` |
| PDF | DOCX, XLSX, PPTX, ODT, ODS, ODP, XLSB | `packages/cli/src/formats.ts` |
| Markdown/HTML/TXT | DOCX, PPTX, ODT, ODP | `packages/cli/src/formats.ts` |
| OOXML editor save | DOCX/XLSX/PPTX, только demo | ADR-0054 |

PDF output уже содержит subset font program и ToUnicode. Задача A11 проверяет потребление общего FontPlan и расширяет evidence; она не строит PDF parser и не обещает Base 14 input substitution.

## 5. Существующая font-подсистема

### 5.1. Assets

Свежий замер `packages/fonts`:

- 32 manifest records, 23 families;
- 20 records отмечены metric-compatible, 12 stylistic;
- 23 regular, по 3 bold/italic/bold-italic records;
- 31 TTF, 28 356 568 байт; 19 license/notice files, 175 879 байт;
- весь каталог assets: 28 532 447 байт;
- два полных CJK TTF занимают 25 450 580 байт, около 89,2 % каталога;
- ESM manifest: 7 177 байт raw, 1 354 байта gzip при текущем бюджете 5 КБ;
- npm tarball: 16 466 588 байт, 59 файлов.

`packages/fonts/src/index.ts` поддерживается вручную. Нет `assets/families`, `assets/substitutions`, generated Rust manifest, общего `manifestHash` и offline `verify:assets`. Shell pipeline уже использует pinned revisions и SHA-256 для источников, но зависит от `curl`, архиваторов и `uvx`; per-face metadata не публикуется единым машинным манифестом.

### 5.2. Rust и layout

`crates/render/src/font.rs` предоставляет:

- TTF/OTF validation и регистрацию семейства/лица;
- веса 400/700 и normal/italic;
- advance из font tables с нормализацией по UPM;
- line metrics и MSO1 reference-device metrics;
- fallback для unknown family и missing glyph;
- общие `extra_faces` для PDF.

Это основа A05. Нужно дополнить её coverage/diagnostics и универсальными контрактами, не создавая JS-парсер метрик.

### 5.3. Worker и canvas

`packages/core/src/worker/fonts.ts` регистрирует встроенные и runtime faces в правильный `FontFaceSet`, ожидает `load()`, обрабатывает main-thread fallback и проверяет фактическую видимость шрифта canvas-матчеру. `font_loader.ts` дедуплицирует fetch по URL, удаляет rejected Promise, поддерживает abort и batch relayout.

Пробелы A06: ключ кэша пока не включает asset ID и SHA-256, нет общего manifestHash/capability report и универсального per-worker lifecycle для всех форматов.

## 6. Обязательные исправления исходного плана

| Исходное допущение | Факт | Нормативное исправление |
|---|---|---|
| Font subsystem создаётся почти с нуля | assets, loader, Rust metrics и PDF embedding уже есть | сохранить и обобщить существующие API |
| Единый FormatAdapter строит новый UnifiedDocumentIR | уже есть FormatPlugin и три family models | вводится font-facing FontAdapter, семантические модели не заменяются |
| LayoutIR становится общим представлением кадра | DisplayList является единственным frame command contract | LayoutEvidence/LayoutIR — sidecar для parity и диагностики, не второй frame protocol |
| Один общий worker protocol заменяет текущий | worker-per-format и ленивые WASM modules являются архитектурным решением | изменения только аддитивные, с ADR и compatibility tests |
| PDF — вход | есть только PDF output | A11 переименован в PDF export backend |
| RTF/legacy импортёры существуют | их нет | A12 только ODT/ODS/ODP |
| HTML/SVG/plain pipelines существуют | их нет как inputs | не включать в обязательный DAG без нового parser ADR |
| XLSB не учтён | XLSB viewer/PDF существует | A13 назначен XLSB |
| Массовое расширение каталога можно начать рано | PPTX/ODF/XLSB не имеют общего контура | A14 зависит от всех шести adapter tasks A08–A13 |
| Любой неизвестный candidate просто quarantine | уже есть DejaVu и OpenSymbol с notices | A01 фиксирует allowlist, notices, provenance и render/convert/reembed раздельно |

## 7. Command map

Полная карта находится в `tools/fonts-orchestrator/commands.json`. Абстрактный gate не считается полностью покрытым, если в нём остаются записи `missing` с owning task.

| Gate | Уже существующие команды | Недостающий контур и владелец |
|---|---|---|
| schema | DAG validate + node:test | нет |
| assets | fonts typecheck/test/build | verify assets/licenses/offline, A04 |
| rust | fmt, clippy, workspace tests | нет |
| wasm | build + browser wasm-pack tests | manifestHash, A07 |
| worker | core font tests + JS turbo checks | universal runtime, A06 |
| browser | существующий Playwright | universal font matrix, A07 |
| formats | Rust + JS suites | census A03, golden A07 |
| pdf | native PDF tests + PDF WASM tests | output font golden, A11 |
| layout | native + JS suites | native/WASM evidence, A07 |
| security | DAG policy tests, cargo deny/audit | embedded/provenance policy, A01 |
| size | size-limit + PDF/DOCX memory | font payload/memory, A19 |
| release | npm pack dry-run | release/idempotency, A20 |

`pnpm lint` не используется: в репозитории прямо указано, что эта проверка не работает.

## 8. Baseline и неизмеренное

Свежие числа assets и JS-проверок находятся в baseline JSON. ROADMAP §9 даёт исторические ориентиры, включая 500,69 КБ gzip viewer WASM, 433,71 КБ DOCX WASM, 155,50 МиБ DOCX memory и 28,12 МиБ PDF memory. Эти значения сохранены как `existingRepositoryMeasurements`, а не как свежий результат A00.

До A07 обязательны воспроизводимые замеры:

1. размер каждого WASM на текущем integration SHA;
2. cold/warm font bytes для Pages, Sheets и Slides;
3. init/font resolution/first render/conversion latency;
4. число копий font bytes и память каждого worker;
5. census фактических fixtures и их font names/ranges;
6. native/WASM layout evidence на одинаковых inputs.

Отсутствующее измерение остаётся `notMeasured` или `unverified`. Нулевые значения в receipt не подставляются.

## 9. Адаптированный DAG

```text
A00
 ├─ A01 ─ A02 ─ A04/A05/A06 ─ A07 ─ A08/A09/A10/A11/A12/A13 ─ A14
 └─ A03 ───────────────────────┘                                  │
                                                                  ├─ A15 ─┐
                                                                  ├─ A16 ─┤
                                                                  ├─ A17 ─┼─ A19 ─ A20
                                                                  └─ A18 ─┘
```

Планировщик проверяет уникальность ID, отсутствие циклов, реальные dependencies/gates, owning tasks для незакрытых checks, pathsAllowlist и запрещённые generated/workflow paths. Команда `ready` выбирает не более `maxConcurrency` задач без пересечения разрешённых путей.

## 10. Критерий завершения A00

- [x] Все фактические viewer/CLI inputs зарегистрированы.
- [x] Все output paths и demo-only исключение зарегистрированы.
- [x] Rust crates, WASM modules, family models и текущие font APIs инвентаризированы.
- [x] OffscreenCanvas/worker/PDF output paths зафиксированы.
- [x] Абстрактные gates сопоставлены с реальными командами; пробелы имеют владельцев.
- [x] JS/assets baseline измерен на base SHA.
- [x] План и DAG исправлены по фактической архитектуре.
- [ ] Свежий Rust/WASM/browser baseline получен на runner с полным toolchain.
- [ ] Независимое ревью и обязательные CI checks завершены.

До закрытия двух последних пунктов A00 остаётся в `verifying`/`reviewing`. A01 и A03 могут готовить постановки, но не считаются разблокированными оркестратором до `A00=done`.
