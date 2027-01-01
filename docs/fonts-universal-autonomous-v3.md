# Универсальная font-подсистема: автономный план v3

**Статус:** нормативный план после A00-аудита.  
**Источник:** `fonts-universal-autonomous-v2`, адаптированный к `main@bc44aed80ce16d0cac2cf0d3396dcba5294b4263`.  
**Integration branch:** `agent/fonts-universal-autonomous-v2` (имя сохранено для совместимости с исходным запуском).  
**Машинный источник DAG:** `tools/fonts-orchestrator/dag.json`.

При расхождении прозы и машинного DAG зависимые задачи останавливаются. Документ и DAG исправляются отдельным изменением до продолжения. Исполнитель не выбирает более удобную интерпретацию самостоятельно.

## 1. Цель

Создать лицензионно проверенную, воспроизводимую и лениво загружаемую систему разрешения шрифтов для всех фактических входов и выходов продукта:

- DOCX/DOCM, XLSX/XLSM/XLTX/XLTM и PPTX/PPTM в viewer;
- DOCX, XLSX, PPTX, ODT, ODS, ODP и XLSB в CLI;
- DisplayList/screen, PNG текущего кадра, PDF и существующие Markdown/HTML/TXT exports;
- demo OOXML editor учитывается как отдельный контур, но не становится частью опубликованного engine API.

Система обязана:

1. Сохранить семейные модели Pages/Sheets/Slides и существующие FormatPlugin/Viewer API.
2. Извлекать font requirements с происхождением объекта, стиля, языка, начертания и фактического текста.
3. Использовать один версионированный источник assets для TypeScript, Rust/WASM, CLI, canvas и PDF.
4. Сверять `manifestHash` до использования документа.
5. Регистрировать `FontFace` в том `FontFaceSet`, который принадлежит активному render backend.
6. Делать замены, missing glyphs/faces, synthesis и capability fallback видимыми в диагностике.
7. Подтверждать metric/layout статусы программными проверками и версиями references.
8. Сохранять lazy WASM modules и утверждённые бюджеты.
9. Выполняться независимыми задачами с pathsAllowlist, receipts и проверками после rebase.

## 2. Границы

### 2.1. Что не подменяется

- `DisplayList` остаётся единственным frame command contract.
- `FormatPlugin`, `PluginInfo` и существующие `DocumentModel` сохраняются.
- Worker-per-format и ленивые WASM modules не заменяются единым eager router.
- ODT/ODS/ODP/XLSB продолжают использовать семейные layout/render/export paths.
- `packages/core/src/protocol.ts`, `InMsg/OutMsg` и Rust wire payloads не заменяются новым протоколом без ADR и migration plan.
- `packages/*/pkg`, `packages/core/src/generated` и `docs/api` не редактируются вручную.

### 2.2. Новые входы

PDF input, RTF, binary DOC/XLS/PPT, HTML/SVG, EML/MHTML/EPUB, TXT/CSV/Markdown input в текущем репозитории отсутствуют. Они не входят в A00–A20 как выдуманные adapters.

Добавление такого входа требует отдельного extension ADR, реального parser/viewer path, fixtures, security limits и расширения DAG. Font-only задача не может объявить формат поддержанным.

### 2.3. Прочие non-goals

- Нет юридического решения модели по неизвестной лицензии.
- Нет передачи приватных документов, proprietary reference fonts или секретов внешним сервисам.
- Нет второго CSS/PDF/layout engine ради унификации.
- Нет обязательного SharedArrayBuffer или многопоточного WASM.
- Нет повышения бюджетов и ослабления tests ради завершения задачи.

## 3. Целевая архитектура

```text
Существующий parser входа
  → семейная DocumentModel: Pages | Sheets | Slides
  → FontAdapter формата
       FontRequest[] + EmbeddedFontRef[] + diagnostics
  → общий FontResolver
       FontPlan + manifestHash + asset/face integrity
  → TypeScript runtime
       fetch/cache + FontFaceSet + capability report
  → Rust/WASM family layout
       существующий DisplayList + LayoutEvidence sidecar
  → screen / PNG / PDF / text export
```

### 3.1. FontAdapter

FontAdapter не создаёт новый документный IR. Он читает существующую семейную модель и возвращает универсальные font requirements.

Минимальное происхождение запроса:

- `sourceFormat`, `documentPart`, `objectKind`, `objectId`;
- `styleId`, `themeId`, `role`, `language`, `writingMode` там, где применимо;
- weight/style/stretch и variation/feature settings при поддержке движком;
- Unicode ranges либо glyph/legacy mapping, если соответствующий input реально существует.

`@meerrec/fonts` не импортирует parser конкретного формата. Зависимость направлена от adapter к font API.

### 3.2. FontRequest и FontPlan

`FontRequest` описывает selector, текст/glyph requirements, начертание и происхождение. Повторяющиеся ranges нормализуются. Для текущих OOXML/ODF/XLSB inputs основным обязательным режимом является Unicode; glyph-only режим добавляется только вместе с реальным input backend, который его производит.

`FontPlan` содержит:

- `contractVersion`, `manifestHash`, entries и fallback chains;
- asset/face IDs, descriptors, SHA-256, format и load status;
- resolved internal family без коллизии с локальным шрифтом;
- missing/warnings с машинной причиной;
- результаты integrity/capability checks.

Сетевой сбой не классифицируется как unsupported family. Unknown license не разрешается моделью. Unknown family не получает молчаливый metric-compatible статус.

### 3.3. LayoutEvidence

`LayoutEvidence` (допустимо имя `LayoutIR` в wire contract) является диагностическим sidecar, а не заменой DisplayList. Он включает:

- engine/contract versions, document/manifest/fontPlan hashes;
- страницы/листы/слайды, lines/runs и resolved faces;
- advances, offsets, bounds, line/page positions;
- cell/shape autofit и print settings там, где применимо;
- missing glyphs, fallbacks, synthesis и encoding warnings;
- стабильный hash канонической сериализации.

Native/WASM parity сравнивает LayoutEvidence при одинаковом engine и inputs. Пиксельный diff не маскирует расхождение геометрии.

### 3.4. Worker и canvas

- Worker использует `self.fonts`, main adapter использует `document.fonts`.
- Каждый worker владеет своим FontFace registry.
- Ключ cache включает asset ID, face descriptors и SHA-256.
- Rejected Promise удаляется, concurrent requests дедуплицируются.
- Abort отменяет ожидание конкретного вызова; общий fetch не отменяется без владельца.
- Resize, DPR, dispose и повторная инициализация проверяются.
- Canvas measureText не становится независимым источником line/page breaking внутренних семейных движков.

### 3.5. PDF output

Существующий backend продолжает создавать FontFile2 subsets, Type0/Identity-H, CIDFontType2 и ToUnicode. A11 подключает его к общему FontPlan и расширяет golden evidence по BaseFont, glyph mapping, text extraction и layout parity.

План не обещает PDF input, Base 14 input substitution, static PDF reflow, forms/annotations import или reembed чужого embedded font без отдельной программы.

## 4. Assets и verification

### 4.1. Источник истины

Человек редактирует только fragments:

```text
packages/fonts/
  assets/
    schema.json
    families/*.json
    substitutions/*.json
  verification/*.json
  quarantine/*.json
```

TypeScript manifest, Rust manifest, assets index и notices генерируются. Generated files не входят в allowlist обычной feature-задачи. После merge генератор выполняется заново и обязан дать пустой diff.

Каждый face фиксирует:

- stable asset ID, family/substitute и descriptors;
- source URL с immutable revision, version и license/notice hashes;
- source SHA-256, bytes и sfnt format;
- derivation tool/version/parameters для subset/instance;
- coverage и verification status;
- policy `allow` или `quarantine`.

### 4.2. Статусы

- `metric`: заявленная совместимость с конкретным reference version.
- `verified`: доказана для перечисленных faces/ranges/format scenarios.
- `partial`: доказана только для явного подмножества сценариев.
- `unverified`: доказательств недостаточно.
- `quarantined`: кандидат исключён policy/security проверкой.

Текущий boolean `metricCompatible` мигрируется в records с provenance. Существующие tests с reference advances сохраняются как часть evidence, но не считаются универсальным cross-format verified статусом без layout сценариев.

### 4.3. Метрики

Advance сравнивается после нормализации по UPM. Общий допуск 1 % запрещён. Каждое исключение содержит кодпоинт, face, reference version, величину и причину. Missing glyph отличается от zero-width glyph.

Проверяются font identity, coverage, glyph widths, vertical metrics, strings, shaping при поддержке engine, line/page breaks, cell/shape autofit, PDF output mapping и native/WASM LayoutEvidence.

### 4.4. Лицензии и embedded fonts

- Неизвестная лицензия или provenance ведёт в quarantine.
- URW Base35 не входит в стандартный allowlist без новой политики.
- DejaVu допускается только с обязательными Bitstream Vera/Arev notices.
- OpenSymbol сохраняет Apache LICENSE и NOTICE.
- Render, convert и reembed permissions разделяются.
- Embedded font program, если поддержан parser, идентифицируется по document/font hashes и не заменяется внешним стилистическим кандидатом без policy.

## 5. Автономное исполнение

### 5.1. Изоляция

1. Каждая задача получает base SHA, отдельный worktree/branch и pathsAllowlist.
2. Два активных исполнителя не получают пересекающиеся пути записи.
3. Generated files создаются после merge назначенной командой.
4. Публичный contract change требует ADR, contract version, migration note и повторного запуска dependents.
5. Изменения workflows запрещены этой программе.
6. Расширение scope оформляется новой задачей, а не скрытой правкой соседнего файла.

### 5.2. Состояния

```text
queued → ready → running → verifying → reviewing → merging → done
                    │          │           │
                    │          │           └→ repair → running
                    │          └→ retrying ───┘
                    └→ blocked
                         или quarantined
```

Максимум два repair attempts. После rebase affected gates повторяются. `done` означает commit в integration branch, зелёные обязательные checks, independent approval и сохранённый receipt.

### 5.3. Receipt

Receipt связывает task ID, base/commit SHA, contract versions, changed files, checks, review, metrics, assumptions и blockers. Отсутствующая метрика записывается как `notMeasured` с причиной. Нулевые placeholders запрещены.

### 5.4. Возможности планировщика A00

Реализованный A00 planner проверяет DAG, states, gates, paths и готовность задач. Он не запускает внешние модели, не ставит approvals и не выполняет merge сам. Исполнитель агента и independent reviewer подключаются отдельным orchestration слоем до A02. Отсутствие этого слоя не разрешает выдавать задачу за автономно завершённую.

## 6. Нормативный DAG

| Задача | Depends on | Результат |
|---|---|---|
| A00 Audit | — | inventory, baseline, command map, reviewed plan, planner |
| A01 Policy/scope | A00 | catalog v1, license/provenance/embedded policies, numeric budgets, scope ADR |
| A02 Contracts | A01 | FontRequest/Plan, LayoutEvidence, manifestHash, compatibility tests |
| A03 Fixtures/census | A00 | synthetic corpus всех фактических inputs/outputs, census, golden harness |
| A04 Assets | A02 | fragments, Node downloader, generators, license/offline verify |
| A05 Rust core | A02 | coverage, metrics, encoding maps, Rust FontPlan |
| A06 Worker runtime | A02 | versioned runtime, cache, capabilities, per-worker lifecycle |
| A07 Kernel slice | A03–A06 | Pages/Sheets/Slides E2E, offline tarball, native/WASM evidence |
| A08 DOCX adapter | A07 | DOCX/DOCM requests, themes, roles, embedded diagnostics |
| A09 XLSX adapter | A07 | XLSX family requests, rich text, autofit, charts, print |
| A10 PPTX adapter | A07 | PPTX/PPTM requests, masters, themes, shape autofit |
| A11 PDF output | A07 | FontPlan consumer, subsets, glyph mapping, PDF golden |
| A12 ODF adapters | A07 | ODT/ODS/ODP requests и family parity |
| A13 XLSB adapter | A07 | BIFF12 styles/fonts и Sheets parity |
| A14 Core Latin | A08–A13 | core fragments и cross-format verification |
| A15 New candidates | A14 | comparisons, approved/quarantined records |
| A16 RTL/Indic | A14 | fallbacks, bidi/shaping evidence |
| A17 CJK | A14 | packs, vertical writing, lazy loading |
| A18 Special fonts | A14 | PUA/symbol/math/emoji capability matrix |
| A19 Hardening | A15–A18 | memory, latency, fuzz, dispose, mixed formats |
| A20 Release | A19 | notices, coverage, changelog, semver, idempotency |

A14 начинается только после всех adapters A08–A13. Массовое расширение каталога до сквозного family coverage запрещено.

## 7. Gates и CI

`tools/fonts-orchestrator/commands.json` разделяет существующие команды и известные пробелы. Каждый пробел имеет owning task. Нельзя заменить отсутствующий gate абстрактной пометкой `passed`.

Обязательные существующие контуры:

- cargo fmt/clippy/doc/workspace tests;
- девять WASM builds и существующие wasm-bindgen browser tests;
- JS typecheck/test/build;
- Playwright Chromium/Firefox/WebKit для затронутых viewer paths;
- size-limit и PDF/DOCX memory gates;
- cargo deny/audit;
- DAG/path-policy tests;
- npm tarball и offline checks после A04.

Новые gates вводятся вместе с owning task. До этого dependent task остаётся blocked или получает честный `notReady`, но не ослабляет требование.

## 8. Бюджеты и отчётность

A01 утверждает числа на воспроизводимом A00/CI baseline:

- core manifest raw/gzip, отдельно lazy packs;
- generated Rust manifest и вклад в каждый WASM;
- npm tarball и bytes/document cold/warm;
- font bytes, WASM memory, canvas buffers и worker pool;
- init, resolution, first render и conversion latency;
- repository asset size.

Текущий ESM manifest baseline: 1 354 байта gzip при лимите 5 КБ. Текущий assets baseline: 28 532 447 байта, из них около 89,2 % в двух CJK TTF. Эти значения являются отправной точкой, а не разрешением повысить WASM budgets.

Coverage report A20 содержит все фактические inputs/outputs, статусы adapter, verified/partial/unverified/quarantined, faces/ranges/scenarios, missing glyphs/faces, layout parity, sizes, latency и причины quarantine.

## 9. Критерии готовности программы

- [ ] Чистый checkout запускает DAG, а повторный запуск не создаёт diff или повторную загрузку.
- [ ] PathsAllowlist, forbidden paths, retries, quarantine, resume и receipts покрыты tests.
- [ ] Все фактические viewer/CLI inputs и outputs входят в coverage report.
- [ ] DisplayList и family architecture сохранены; LayoutEvidence не стал вторым frame protocol.
- [ ] `packages/fonts` не зависит от format parsers.
- [ ] Pages, Sheets и Slides проходят сквозной offline FontPlan E2E.
- [ ] DOCX, XLSX, PPTX, ODT/ODS/ODP и XLSB имеют собственные adapter tests.
- [ ] PDF output проверен по subsets, BaseFont, ToUnicode, glyph mapping и layout parity.
- [ ] TypeScript/Rust manifests получены из одних fragments и имеют одинаковый hash.
- [ ] Каждый asset имеет provenance, per-face integrity, license/notice и verification status.
- [ ] Ни один verified статус не присвоен без версий, ranges, faces и format scenarios.
- [ ] Worker cache, rejected Promise, retry, abort, dispose и repeated init проверены.
- [ ] Mixed formats не загрязняют FontFace/embedded caches друг друга.
- [ ] CJK, RTL/Indic, symbols/math/emoji имеют отдельные evidence records.
- [ ] Все существующие budgets зелёные; новые budgets основаны на измерениях.
- [ ] Independent review завершено, P0/P1 findings отсутствуют.
- [ ] Tarball/offline install, notices, changelog, semver и idempotency подтверждены.

## 10. Порядок поставки

| Wave | Задачи | Выход |
|---|---|---|
| 0 | A00–A02 | фактический scope, политика, contracts, budgets |
| 1 | A03–A06 | corpus, assets, Rust core, worker runtime |
| 2 | A07 | сквозное ядро Pages/Sheets/Slides |
| 3 | A08–A13 | все текущие adapters и PDF output |
| 4 | A14–A18 | расширенный catalog и special scripts |
| 5 | A19 | performance/security/memory hardening |
| 6 | A20 | release candidate и итоговый PR в main |

В `main` попадает только проверенный release candidate. Промежуточный draft PR используется для видимости A00 и не считается завершением всей программы.
