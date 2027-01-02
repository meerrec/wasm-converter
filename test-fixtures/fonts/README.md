# Font corpus specifications

Этот каталог содержит только текстовые specs и golden manifests. Документы генерируются в `target/font-fixtures/`:

```bash
npx tsx scripts/generate_font_fixtures.ts
node tools/font-census/cli.mjs verify
```

- `specs.json`: нормативные входы и ожидаемые семейства.
- `manifest.json`: bytes и SHA-256 каждого deterministic документа.
- `census-expected.json`: SHA-256 полного census и summary; полный отчёт с семействами, Unicode ranges, text hashes и warnings создаётся в `target/font-fixtures/census.json`.

Не редактируйте golden ради прохождения проверки. Изменение corpus должно обновлять specs, генератор и golden одним объяснённым diff. Подробности и границы verification: `docs/testing/fonts-universal.md`.
