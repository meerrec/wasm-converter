---
"@meerrec/cli": patch
"@meerrec/core": patch
"@meerrec/wasm": patch
"@meerrec/wasm-docx": patch
"@meerrec/wasm-pdf": patch
"@meerrec/wasm-pptx-pdf": patch
"@meerrec/wasm-odt": patch
---

Экспорт PDF передаёт в рендерер все начертания шрифтов (regular, bold, italic, bold-italic),
в том числе в CLI.

Печатная раскладка DOCX и XLSX приведена ближе к LibreOffice: нумерация и отступы списков,
поля (`REF`, оглавление), таблицы и колонтитулы, маркеры сносок и обрезание текста ячеек XLSX.
