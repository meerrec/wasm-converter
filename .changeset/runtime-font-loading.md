---
'@meerrec/core': minor
'@meerrec/fonts': minor
'@meerrec/cli': minor
'@meerrec/wasm-docx': minor
'@meerrec/wasm': minor
'@meerrec/wasm-pdf': minor
---

DOCX: шрифты грузятся в рантайме (ADR-0060). `viewer.missingFonts` перечисляет
семейства, которых нет в документе, `viewer.registerFont(family, bytes)`
регистрирует файл и пересчитывает раскладку, `loadFontsForDocument` скачивает
недостающее по резолверу. Экспорт в PDF встраивает загруженные семейства
(`export_docx_pdf_with`), а не только вшитый Carlito.

Новый пакет `@meerrec/fonts` (ADR-0061) — шрифтовые ассеты и манифест
«семейство → файл»: Carlito, Noto Naskh Arabic и открытые метрические
заменители гарнитур Microsoft (Arial → Arimo, Times New Roman → Tinos,
Georgia → Gelasio, Segoe UI → Selawik, Cambria → Caladea, Verdana → DejaVu
Sans, Garamond → EB Garamond). Заменители регистрируются под именем семейства
из документа. Aptos не поддержан — открытого клона нет. CLI встраивает
заменители в DOCX→PDF.

Набор расширен (ADR-0062): Liberation Mono/Sans/Serif и OpenSymbol поставляются
как настоящие открытые семейства; Lucida Sans использует DejaVu Sans, Microsoft
YaHei и NSimSun — полные Noto Sans SC и Noto Serif SC. Полные CJK загружаются
только для документов, которые называют эти семейства: CLI сначала получает их
через parse-only `docx_font_families`, а байты кэширует по файлу. Демо
использует маленькие CJK previews и доступный custom listbox, который рисует
каждую подпись её реальной гарнитурой, не смешивая preview с шрифтом документа.

DOCX и XLSX догружают названные документом шрифты автоматически после каждого
open/reopen, сохраняя ручной retry после ошибки (ADR-0063). Общий глобальный
byte cache по URL делит in-flight и готовые байты между вьюерами; отмена одного
open не отменяет общий fetch, а `clearFontByteCache()` освобождает память.
SimSun использует тот же Noto Serif SC, что NSimSun. XLSX получает per-open
реестр семейств, font-aware раскладку/canvas и PDF/CLI-экспорт с настоящими
байтами; relayout сохраняет текущий лист, выделение и прокрутку.
