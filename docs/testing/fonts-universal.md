# Universal font fixtures и census

A03 создаёт синтетический corpus для фактических форматов продукта без приватных документов и proprietary reference fonts.

## Команды

```bash
npx tsx scripts/generate_font_fixtures.ts
node tools/font-census/cli.mjs census
node tools/font-census/cli.mjs verify
node --test tools/font-census/test/font-census.test.mjs
```

Генератор пишет файлы в `target/font-fixtures/` (git-ignored). Бинарные fixtures не редактируются вручную и не коммитируются. Checked-in источники:

- `test-fixtures/fonts/specs.json`: тексты, форматы, ожидаемые семейства и capabilities;
- `test-fixtures/fonts/manifest.json`: deterministic bytes/SHA-256 golden;
- `test-fixtures/fonts/census-expected.json`: SHA-256 полного детерминированного census и сводка по форматам/семействам. Полный человекочитаемый отчёт создаётся в `target/font-fixtures/census.json`.

`update-golden` используется только при намеренном изменении corpus и требует отдельного объяснения diff. Он не применяется для принятия случайного результата.

## Покрытие

| Fixture | Форматные возможности | Текущий статус |
|---|---|---|
| DOCX | styles, theme, rFonts roles, bold/italic, fontTable altName | parser verification ожидает A08 |
| XLSX | styles, DXF, wrap, dimensions, merged cells, print scaling | parser verification ожидает A09 |
| PPTX | master/layout/theme, text boxes, shape bounds | parser verification ожидает A10 |
| ODT | font-face declarations, automatic/default styles | parser verification ожидает A12 |
| ODS | font-face declarations, table cells | parser verification ожидает A12 |
| ODP | font-face declarations, draw page/text boxes | parser verification ожидает A12 |
| XLSB | BIFF12 workbook/shared strings, default StyleTable | BrtFont и adapter ожидают A13 |

Во всех fixtures есть Latin, Cyrillic, Arabic, Indic, CJK, math, symbols, emoji и supplementary-plane text. Каждый содержит 68 уникальных кодпоинтов после фактического извлечения текста.

## Детерминизм и безопасность

- ZIP Stored, фиксированная DOS-дата 1980-01-01, стабильный порядок entries.
- CRC32, размеры, bounded entry count/size и запрет path traversal проверяются при чтении.
- BIFF12 records используют те же IDs и XLWideString layout, что Rust test utilities.
- Повторная генерация в двух независимых каталогах обязана дать одинаковые manifest и census.
- SHA mismatch останавливает verify и не приводит к автоматическому обновлению golden.

## Диагностика каталога

Census соединяет имена с `packages/fonts/policy/catalog-v1.json`:

- `cataloged`: substitute и verification status взяты из A01;
- `unsupported`: например Aptos;
- `unknown` + `unknown-family`: например Aptos Display и Nirmala UI.

XLSB сообщает Calibri как **default-style projection**, а не как извлечённый BrtFont. Предупреждение об этом является обязательной частью golden.

## Граница A03

Структурный ZIP/XML/BIFF12 census не доказывает, что production parser правильно откроет документ или сохранит layout. Поэтому все семь fixtures имеют `parserVerification=unverified`. A07–A13 обязаны подключить реальные parsers, render/export и LayoutEvidence, после чего статус меняется отдельным проверенным изменением.
