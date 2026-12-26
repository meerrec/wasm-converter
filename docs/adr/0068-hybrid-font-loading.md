# ADR-0068: Гибридная загрузка шрифтов — пакетный fallback по умолчанию, системные при `granted` или явном жесте

**Статус:** Принято
**Дата:** 26.12.2026
**Связанные ADR:** [ADR-0009](0009-font-subsetting.md),
[ADR-0060](0060-runtime-font-loading.md), [ADR-0061](0061-font-asset-package.md),
[ADR-0062](0062-on-demand-cjk-and-font-previews.md),
[ADR-0063](0063-auto-font-loading-and-xlsx.md),
[ADR-0064](0064-system-fonts-preview.md)

---

## Контекст

- ADR-0063 закрепил автоматическую сетевую загрузку шрифтов из `@meerrec/fonts`,
  а ADR-0064 перевёл демо только на системные шрифты через Local Font Access
  (`window.queryLocalFonts`) без сетевого fallback. На практике ветка ADR-0064
  делает обычный первый запуск демо аварийным: системный шрифт не грузится, а
  пакетные заменители остаются лежать неиспользованными.
- Проверка реальных headed Chromium (Google Chrome 159.0.8154.109 и Chrome for
  Testing 153.0.8010.12 на macOS, 26.12.2026; чистые профили, без CDP-grant и
  подмены `queryLocalFonts`, чтения через raw CDP `Runtime.evaluate` с
  `userGesture: false`) подтвердила ограничения самой браузерной модели, а не
  ошибку биндинга (`queryLocalFonts` лежит на `window`, вызов через
  `globalThis` корректен; проверка выполнена локально 26.12.2026 в отдельных
  профилях headed Chrome):
  - При `local-fonts = prompt` вызов `queryLocalFonts()` без **transient user
    activation** мгновенно отклоняется `SecurityError: User activation is
    required.`, и нативный пузырь разрешения **не показывается**.
  - Выбор файла и `await viewer.open(...)` activation не сохраняют: в пути
    через `DOM.setFileInputFiles` `navigator.userActivation.isActive` уже
    `false` на входе в обработчик `change` (и file picker сам потребляет
    activation). Первичный prompt вокруг async `open` обречён.
  - При transient activation в явном клике пузырь показывается. Dismiss/закрытие
    пузыря без Allow может разрешить промис пустым каталогом `[]` при остающемся
    `permission = prompt`; при `denied` повторный prompt через API уже не
    открывается. Ранее начатый и ещё pending запрос не разрешается сам от
    последующей выдачи permission в настройках браузера.
  - При `local-fonts = granted` `queryLocalFonts()` работает **без user
    activation** (проверено на reload и программном открытии с нулём действий),
    но только на **видимой** странице: на скрытой вкладке
    (`document.visibilityState !== 'visible'`) вызов отклоняется
    `SecurityError: Page needs to be visible.`
- Источники нормативных требований: [WICG Local Font Access](https://wicg.github.io/local-font-access/),
  [MDN `Window.queryLocalFonts()`](https://developer.mozilla.org/en-US/docs/Web/API/Window/queryLocalFonts),
  [MDN `UserActivation`](https://developer.mozilla.org/en-US/docs/Web/API/UserActivation),
  [HTML: transient activation](https://html.spec.whatwg.org/multipage/interaction.html#transient-activation).
- Для рендера без синтетического bold/italic и с паритетом метрик нужны четыре
  лица метрических заменителей Arial и Times New Roman, а не только regular.

## Решение

Демо использует **гибридную** модель источника шрифтов. Это пересматривает
только политику выбора источника из ADR-0064 («для демо исключительно системные
шрифты, отказ = ошибка без пакетных шрифтов»). Механизмы ADR-0060/0063/0064
(`loadFontsForDocument` с глобальным byte cache, per-document `FontRegistry`,
`loadSystemFontsForDocument` с заменой умолчания и `substitutions`) сохраняются
без изменения контракта.

### Матрица выбора источника

| Условие | Автоматический путь (без жеста) | Ручной путь (по явному клику пользователя) |
|---|---|---|
| `queryLocalFonts` отсутствует (не Chromium), не secure context, `permission = denied` | **Пакетный fallback** (`@meerrec/fonts`). `queryLocalFonts` не вызывается; никаких сетевых запросов «системных» шрифтов | Повторный пакетный fallback. Системный prompt не запрашивается: при `denied` он всё равно не откроется |
| `permission = prompt` | **Пакетный fallback** сразу после открытия документа. `queryLocalFonts()` автоматически **не вызывается** — обречённый `SecurityError` не превращается в ошибку `#status` | Кнопка «Системные шрифты» / «догрузить»: **синхронно в trusted click-обработчике** при `navigator.userActivation.isActive === true` начать `queryLocalFonts()` (prefetch каталога), показать нативный пузырь. Не откладывать вызов за `await viewer.open` или файловый диалог |
| `permission = granted` И `document.visibilityState === 'visible'` | **Системные шрифты** через `loadSystemFontsForDocument` автоматически, без user gesture | После успешной загрузки действие не требуется (`fontAction = null`, кнопка отключена); повтор по кнопке доступен только после ошибки, а не как постоянная перезагрузка |
| `permission = granted`, но вкладка скрыта | Системный API **не вызывается** (`SecurityError: Page needs to be visible.` исключён заранее); остаётся уже загруженный набор или пакетный fallback. При `visibilitychange` → `visible` системная загрузка перезапускается автоматически | Не вызывать системный API со скрытой вкладки |

Дополнительные правила:

1. **Пакетный fallback — полноценный успешный результат, а не авария.**
   Неудача/отказ системной ветки (`SecurityError`, `NotAllowedError`, пустой
   каталог `[]` после dismissal, отсутствие пригодного TrueType для умолчания)
   обрабатывается как переключение на пакетный fallback для оставшихся
   недостающих семейств, а не оставляет документ неразрешённым на встроенном
   Carlito с ложной ошибкой шрифтов. Если и пакет не закрыл часть имён
   (`UNSUPPORTED_FAMILIES`, например Aptos, или CJK без ассета), `missingFonts`
   и панель шрифтов показывают именно этот остаток, а не «все шрифты на месте».
2. **Системная загрузка никогда не идёт в сеть.** `loadSystemFontsForDocument`
   читает только локальный каталог; сетевой `fetch` выполняет только пакетный
   загрузчик и только для ассетов пакета. Бинарники Microsoft в пакет и репозиторий
   не попадают (ADR-0061).
3. **Мультиначертанная пакетная загрузка.**
   `loadFontsForDocument(target, resolve, { faces })` принимает
   `faces?: readonly FontFaceKind[]` (`'regular' | 'bold' | 'italic' |
   'bold-italic'`, по умолчанию ровно `['regular']`). Resolver вызывается как
   `resolve(family, face)` для каждого запрошенного начертания без привязки к
   `Function.length`; старые одноаргументные `(family) => url` игнорируют второй
   аргумент и потому работают без изменений. `regular`
   регистрируется через `target.registerFont`, остальные — только через `target.registerFontFace`
   с парой `(700, 'normal')`, `(400, 'italic')`, `(700, 'italic')`; при
   отсутствии `registerFontFace` у цели regular-байты не подменяют bold/italic —
   семейство честно попадает в `failed`. Fetch идёт параллельно, регистрация —
   последовательно по снимку семейств; `loaded` содержит только семейства, где
   зарегистрированы все запрошенные лица; `missing` — фактический
   `target.missingFonts` после операции; abort реджектит вызов и не маскируется
   в `failed`.
4. **Пакетные ассеты: четыре лица только у метрических заменителей.**
   В `@meerrec/fonts` добавлены только шесть файлов для Arial → Arimo и Times
   New Roman → Tinos:
   `arimo-{bold,italic,bolditalic}.ttf` и `tinos-{bold,italic,bolditalic}.ttf`.
   Все источники берутся из того же pinned-коммита Google Fonts
   `3be84ecb1cb6f259e6766badc72d86fcb28f5232` с проверкой sha256, подрезаются
   общим набором `UNICODES` и фиксированным `head.modified = 0` в
   `scripts/fetch-font-assets.sh`. Arimo Bold инстансируется из upright
   `Arimo[wght].ttf` при `wght=700`, Italic и Bold Italic — из
   `Arimo-Italic[wght].ttf` при `wght=400` и `wght=700`; Tinos — статические
   TTF. Вариативные `fvar`/`gvar` удаляются инстанцированием, имена `nameID`
   (1/2/3/4/6/16/17) и `OS/2.usWeightClass`/`head.macStyle`/`fsSelection`
   приводятся к настоящему лицу `Arimo`/`Tinos`. Все шесть файлов —
   `metricCompatible: true`, проверяется advance-гардом против эталонных
   таблиц Arial 5.01 и Times New Roman 5.01 соответствующего начертания.
   Carlito в `EXTRA_FONTS` по-прежнему не добавляется: в `FontRegistry` по
   умолчанию вшит только её regular-сабсет (чтобы не дублировать TTF в
   wasm-модулях), а полный 4-face набор Carlito демо регистрирует в рантайме
   через `fontAsset('Carlito', face)`.
5. **PDF-паритет и скоуп** не меняются: runtime-контур относится к DOCX и XLSX;
   PDF-экспорт получает байты зарегистрированных семейств/лиц из реестра, как в
   ADR-0060/0064. Только single-face TrueType встраивается в PDF — это свойство
   системного loader'а сохраняется.

## Последствия

- Первый запуск демо без единого клика (`local-fonts = prompt`) сразу даёт
  читаемый документ на детерминированных пакетных заменителях, без нативного
  пузыря в неподходящий момент и без красного статуса ошибки. Пользователь, желающий
  точные локальные гарнитуры, нажимает одну кнопку, видит нативный пузырь и после
  одного Allow получает автоматическую системную загрузку при всех последующих
  reload и открытиях на видимой вкладке.
- Пользователь с отозванным/заблокированным разрешением (`denied`) или в
  браузере без Local Font Access получает тот же рабочий пакетный путь, а не
  отказ рендера шрифтов.
- Тестирование чистого baseline в Chromium обязано исключать `userGesture: true`
  от Playwright `page.evaluate` и CDP-grant разрешений: проверяются отдельно
  ветка `prompt` без жеста (0 вызовов `queryLocalFonts`, пакетный успех), ветка
  явного клика (пузырь), ветка `granted` после reload без gesture и ветка
  скрытой вкладки.
