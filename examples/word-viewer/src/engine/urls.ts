// URL-ы воркера и wasm-модулей собственного движка doc-converter.
// Схема повторяет examples/viewer монорепозитория: воркер подключается
// суффиксом `?worker&url`, wasm отдаётся URL-ами, чтобы не попасть
// в основной бандл до открытия документа.
import docxWorkerFileUrl from './docx_worker.ts?worker&url'

export const docxWorkerUrl = docxWorkerFileUrl

/** Бинарь основного wasm-модуля (painter) — воркер забирает его fetch-ем. */
export const mainWasmBinaryUrl = new URL(
  '@meerrec/wasm/pkg/doc_converter_wasm_bg.wasm',
  import.meta.url,
).href

/** JS-обвязка ленивого DOCX-модуля: воркер импортирует её при открытии. */
export const docxWasmModuleUrl = new URL(
  '@meerrec/wasm-docx/pkg/doc_converter_docx_wasm.js',
  import.meta.url,
).href

/** Бинарь DOCX-модуля: рядом с JS при сборке не оказывается, передаём явно. */
export const docxWasmBinaryUrl = new URL(
  '@meerrec/wasm-docx/pkg/doc_converter_docx_wasm_bg.wasm',
  import.meta.url,
).href
