// Единственное место, где ответы wasm-bindgen (`any`) сужаются до wire-типов.
// Сами типы сгенерированы из Rust (`packages/core/src/generated/wire.ts`), а
// их форма сверяется с публичными типами в `wire_assertions.ts`. Касты вне
// этого файла — признак того, что граница поехала: возвращайте их сюда.
import {
  paint_display_list_bytes,
  paint_display_list_sab,
  register_font_family,
  register_font_face,
  stream_open_xlsx,
  xlsx_build_display_list_into,
  xlsx_build_display_list_sab,
  xlsx_cell_rect,
  xlsx_current_region,
  xlsx_edits,
  xlsx_fonts,
  xlsx_hit_test,
  xlsx_navigate_selection,
  xlsx_normalize_selection,
  xlsx_page_selection,
  xlsx_sheet_hit_test,
  xlsx_hyperlink_at,
  xlsx_images,
  xlsx_missing_fonts,
  xlsx_open,
  xlsx_relayout,
  xlsx_set_cell_text,
} from '@meerrec/wasm';
import type {
  BBoxWire,
  BuildStatsWire,
  CellAddressWire,
  CellRangeWire,
  HyperlinkInfoWire,
  ImageInfoWire,
  PageInfoWire,
  PaintStatsWire,
  PdfOptionsWire,
  RenderOptionsWire,
  SelectionWire,
  SheetHitWire,
  SheetInfoWire,
  SlideInfoWire,
  TextLayerWire,
  ViewportWire,
} from '../generated/wire.js';

/** Тип ленивого DOCX-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type DocxWasm = typeof import('@meerrec/wasm-docx');

/** Тип ленивого PPTX-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type PptxWasm = typeof import('@meerrec/wasm-pptx');

/** Тип ленивого PPTX-PDF-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type PptxPdfWasm = typeof import('@meerrec/wasm-pptx-pdf');

/** Тип ленивого PDF-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type PdfWasm = typeof import('@meerrec/wasm-pdf');

/** Тип ленивого XLSB-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type XlsbWasm = typeof import('@meerrec/wasm-xlsb');

/** Тип ленивого ODS-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type OdsWasm = typeof import('@meerrec/wasm-ods');

/** Тип ленивого ODP-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type OdpWasm = typeof import('@meerrec/wasm-odp');

/** Тип ленивого ODT-модуля берём у сгенерированных wasm-bindgen деклараций. */
export type OdtWasm = typeof import('@meerrec/wasm-odt');

/** Открыть книгу XLSX: список листов с размерами раскладки. */
export const openXlsx = (bytes: Uint8Array): SheetInfoWire[] =>
  xlsx_open(bytes) as unknown as SheetInfoWire[];

/** Открыть документ DOCX: размеры страниц раскладки. Модуль ленивый. */
export const openDocx = (mod: DocxWasm, bytes: Uint8Array): PageInfoWire[] =>
  mod.docx_open_bytes(bytes) as unknown as PageInfoWire[];

/** Завершить поток XLSX: разобрать накопленный буфер, ответ — список листов. */
export const openXlsxStream = (streamId: number): SheetInfoWire[] =>
  stream_open_xlsx(streamId) as unknown as SheetInfoWire[];

/** Зарегистрировать семейство в per-open реестре книги. */
export const xlsxRegisterFont = (family: string, bytes: Uint8Array): void => {
  register_font_family(family, bytes);
};

/** Зарегистрировать лицо семейства в per-open реестре книги. */
export const xlsxRegisterFontFace = (
  family: string,
  weight: 400 | 700,
  style: 'normal' | 'italic',
  bytes: Uint8Array,
): void => {
  register_font_face(family, weight, style, bytes);
};

/** Семейства книги, которых реестр ещё не знает. */
export const xlsxMissingFonts = (): string[] =>
  (xlsx_missing_fonts?.() ?? []) as unknown as string[];

/** Пересчитать sheet info после регистрации без повторного open. */
export const xlsxRelayout = (): SheetInfoWire[] => xlsx_relayout() as unknown as SheetInfoWire[];

/** Снимок runtime-шрифтов книги для независимого PDF-модуля. */
export const xlsxFonts = (): DocxFont[] => xlsx_fonts?.() ?? [];

/** Завершить поток DOCX: разобрать накопленный буфер, ответ — страницы. */
export const openDocxStream = (mod: DocxWasm, streamId: number): PageInfoWire[] =>
  mod.stream_open_docx(streamId) as unknown as PageInfoWire[];

/** TextLayer одной страницы открытого DOCX. Модуль ленивый. */
export const docxTextLayer = (mod: DocxWasm, page: number): TextLayerWire =>
  mod.docx_get_text_layer(page) as unknown as TextLayerWire;

/** TextLayer всего документа — для семантического дерева и Ctrl+A. */
export const docxFullTextLayer = (mod: DocxWasm): TextLayerWire =>
  mod.docx_get_full_text_layer() as unknown as TextLayerWire;

/**
 * DOCX-модуль с правками run'ов. Каст живёт здесь же, в граничном файле: срез
 * появится в сгенерированных биндингах после сборки wasm
 * (`scripts/build-wasm.sh`).
 */
type DocxEditWasm = DocxWasm & {
  docx_set_run_text(paragraph: number, run: number, text: string): void;
  docx_pages(): unknown;
  docx_edits(): unknown;
};

/** Привести ленивый DOCX-модуль к срезу правок. */
function withRunEdits(mod: DocxWasm): DocxEditWasm {
  return mod as DocxEditWasm;
}

/** Правка run'а: снимок для экспортёра PDF, поля — как в Rust `DocxRunEditWire`. */
export interface DocxRunEdit {
  paragraph: number;
  run: number;
  text: string;
}

/** Заменить текст run'а и перераскладывать документ. Ошибки wasm — исключения JS. */
export const docxSetRunText = (mod: DocxWasm, paragraph: number, run: number, text: string): void => {
  withRunEdits(mod).docx_set_run_text(paragraph, run, text);
};

/** Размеры страниц после перераскладки — их несёт ответ `docx-edited`. */
export const docxPages = (mod: DocxWasm): PageInfoWire[] =>
  withRunEdits(mod).docx_pages() as unknown as PageInfoWire[];

/** Все правки открытого документа, для экспортёра PDF. */
export const docxEdits = (mod: DocxWasm): DocxRunEdit[] => {
  // Старый wasm-модуль без экспорта правок даёт пустой снимок: путь без
  // правок остаётся байт-в-байт, как до фичи.
  const edits = withRunEdits(mod).docx_edits?.();
  return (edits ?? []) as unknown as DocxRunEdit[];
};

/**
 * DOCX-модуль с динамическими шрифтами. Каст живёт здесь же, в граничном
 * файле: срез появится в сгенерированных биндингах после сборки wasm
 * (`scripts/build-wasm.sh`).
 */
type DocxFontWasm = DocxWasm & {
  register_font_family(family: string, bytes: Uint8Array): void;
  register_font_face(
    family: string,
    weight: number,
    style: string,
    bytes: Uint8Array,
  ): void;
  register_virtual_font(path: string, bytes: Uint8Array): void;
  docx_missing_fonts(): unknown;
  docx_relayout(): unknown;
  docx_fonts(): DocxFont[];
};

/** Привести ленивый DOCX-модуль к срезу динамических шрифтов. */
function withFonts(mod: DocxWasm): DocxFontWasm {
  return mod as DocxFontWasm;
}

/**
 * Зарегистрировать шрифт под именем семейства из `w:rFonts`. Ошибка разбора
 * байтов — исключение JS; раскладку пересчитывает {@link docxRelayout}.
 */
export const docxRegisterFont = (mod: DocxWasm, family: string, bytes: Uint8Array): void => {
  withFonts(mod).register_font_family(family, bytes);
};

/**
 * Зарегистрировать лицо семейства из `w:rFonts`: `weight` — 400 или 700,
 * `style` — `normal` или `italic`. Ошибка разбора байтов — исключение JS.
 */
export const docxRegisterFontFace = (
  mod: DocxWasm,
  family: string,
  weight: 400 | 700,
  style: 'normal' | 'italic',
  bytes: Uint8Array,
): void => {
  withFonts(mod).register_font_face(family, weight, style, bytes);
};

/** Зарегистрировать шрифт под путём-именем — для вызывающих без имени семейства. */
export const docxRegisterVirtualFont = (mod: DocxWasm, path: string, bytes: Uint8Array): void => {
  withFonts(mod).register_virtual_font(path, bytes);
};

/** Семейства, которых документ требует, а движок не знает. */
export const docxMissingFonts = (mod: DocxWasm): string[] =>
  (withFonts(mod).docx_missing_fonts() ?? []) as unknown as string[];

/** Перераскладывать документ после регистрации шрифтов; ответ — размеры страниц. */
export const docxRelayout = (mod: DocxWasm): PageInfoWire[] =>
  withFonts(mod).docx_relayout() as unknown as PageInfoWire[];

/**
 * Шрифты, зарегистрированные в рантайме, — для экспорта PDF.
 *
 * Экспортёр разбирает документ заново в своём модуле, поэтому шрифты
 * передаются ему списком; нетронутого умолчания в списке нет — у экспортёра
 * оно своё. Явно заменённое умолчание (системная подстановка) входит одной
 * записью под каноническим именем: иначе PDF собрал бы документ другим
 * шрифтом, чем экран.
 */
export const docxFonts = (mod: DocxWasm): DocxFont[] =>
  withFonts(mod).docx_fonts?.() ?? [];

/** Открыть презентацию PPTX: слайды с именами и размерами раскладки. */
export const openPptx = (mod: PptxWasm, bytes: Uint8Array): SlideInfoWire[] =>
  mod.pptx_open_bytes(bytes) as unknown as SlideInfoWire[];

/** Завершить поток PPTX: разобрать накопленный буфер, ответ — слайды. */
export const openPptxStream = (mod: PptxWasm, streamId: number): SlideInfoWire[] =>
  mod.stream_open_pptx(streamId) as unknown as SlideInfoWire[];

/** Открыть книгу XLSB: список листов с размерами раскладки. Модуль ленивый. */
export const openXlsb = (mod: XlsbWasm, bytes: Uint8Array): SheetInfoWire[] =>
  mod.xlsb_open_bytes(bytes) as unknown as SheetInfoWire[];

/** Завершить поток XLSB: разобрать накопленный буфер, ответ — список листов. */
export const openXlsbStream = (mod: XlsbWasm, streamId: number): SheetInfoWire[] =>
  mod.stream_open_xlsb(streamId) as unknown as SheetInfoWire[];

/** Открыть книгу ODS: список листов с размерами раскладки. Модуль ленивый. */
export const openOds = (mod: OdsWasm, bytes: Uint8Array): SheetInfoWire[] =>
  mod.ods_open_bytes(bytes) as unknown as SheetInfoWire[];

/** Завершить поток ODS: разобрать накопленный буфер, ответ — список листов. */
export const openOdsStream = (mod: OdsWasm, streamId: number): SheetInfoWire[] =>
  mod.stream_open_ods(streamId) as unknown as SheetInfoWire[];

/** Открыть презентацию ODP: слайды с именами и размерами раскладки. */
export const openOdp = (mod: OdpWasm, bytes: Uint8Array): SlideInfoWire[] =>
  mod.odp_open_bytes(bytes) as unknown as SlideInfoWire[];

/** Завершить поток ODP: разобрать накопленный буфер, ответ — слайды. */
export const openOdpStream = (mod: OdpWasm, streamId: number): SlideInfoWire[] =>
  mod.stream_open_odp(streamId) as unknown as SlideInfoWire[];

/** Открыть документ ODT: размеры страниц раскладки. Модуль ленивый. */
export const openOdt = (mod: OdtWasm, bytes: Uint8Array): PageInfoWire[] =>
  mod.odt_open_bytes(bytes) as unknown as PageInfoWire[];

/** Завершить поток ODT: разобрать накопленный буфер, ответ — страницы. */
export const openOdtStream = (mod: OdtWasm, streamId: number): PageInfoWire[] =>
  mod.stream_open_odt(streamId) as unknown as PageInfoWire[];

/** TextLayer одной страницы открытого ODT. Модуль ленивый. */
export const odtTextLayer = (mod: OdtWasm, page: number): TextLayerWire =>
  mod.odt_get_text_layer(page) as unknown as TextLayerWire;

/** TextLayer всего документа ODT — для семантического дерева и Ctrl+A. */
export const odtFullTextLayer = (mod: OdtWasm): TextLayerWire =>
  mod.odt_get_full_text_layer() as unknown as TextLayerWire;

/** Список картинок: id, MIME и длина байтов. */
export const images = (value: unknown): ImageInfoWire[] => value as unknown as ImageInfoWire[];

/** Ячейка под точкой окна. */
export const hitTest = (
  sheet: number,
  viewport: ViewportWire,
  x: number,
  y: number,
): [number, number] => xlsx_hit_test(sheet, viewport, x, y) as unknown as [number, number];

/** Зона листа под точкой окна с учётом заголовков. */
export const sheetHitTest = (
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
  x: number,
  y: number,
): SheetHitWire => xlsx_sheet_hit_test(sheet, viewport, options, x, y) as unknown as SheetHitWire;

/** Нормализация диапазонов по объединённым ячейкам. */
export const normalizeSelection = (sheet: number, selection: SelectionWire): SelectionWire =>
  xlsx_normalize_selection(sheet, selection) as unknown as SelectionWire;

/** Цель клавиатурной навигации по модели книги. */
export const navigateSelection = (
  sheet: number,
  active: CellAddressWire,
  command: string,
): CellAddressWire => xlsx_navigate_selection(sheet, active, command) as unknown as CellAddressWire;

/** Переход на один видимый экран по фактической раскладке. */
export const pageSelection = (
  sheet: number,
  active: CellAddressWire,
  viewport: ViewportWire,
  options: RenderOptionsWire,
  horizontal: boolean,
  backward: boolean,
): CellAddressWire =>
  xlsx_page_selection(sheet, active, viewport, options, horizontal, backward) as unknown as CellAddressWire;

/** Область данных вокруг активной ячейки либо `null`. */
export const currentRegion = (sheet: number, active: CellAddressWire): CellRangeWire | null =>
  xlsx_current_region(sheet, active) as unknown as CellRangeWire | null;

/** Границы ячейки или объединения в пикселях раскладки. */
export const cellRect = (sheet: number, active: CellAddressWire): BBoxWire =>
  xlsx_cell_rect(sheet, active) as unknown as BBoxWire;

/** Правка ячейки: снимок для экспортёра PDF, поля — как в Rust `CellEditWire`. */
export interface CellEdit {
  sheet: number;
  row: number;
  col: number;
  text: string;
}

/** Заменить показ ячейки сырым текстом. Ошибки wasm — исключения JS. */
export const setCellText = (sheet: number, row: number, col: number, text: string): void => {
  xlsx_set_cell_text(sheet, row, col, text);
};

/** Все правки открытой книги, для экспортёра PDF. */
export const cellEdits = (): CellEdit[] => xlsx_edits() as unknown as CellEdit[];

/** Гиперссылка под точкой окна либо `null`, если её нет. */
export const hyperlinkAt = (
  sheet: number,
  viewport: ViewportWire,
  x: number,
  y: number,
): HyperlinkInfoWire | null =>
  xlsx_hyperlink_at(sheet, viewport, x, y) as unknown as HyperlinkInfoWire | null;

/** Собрать кадр в буфер ring'а или вызывающего: статистика сборки. */
export const buildStats = (build: () => unknown): BuildStatsWire =>
  build() as unknown as BuildStatsWire;

/** Нарисовать готовый кадр: статистика отрисовки. */
export const paintStats = (paint: () => unknown): PaintStatsWire =>
  paint() as unknown as PaintStatsWire;

/** XLSX-кадр в буфер вызывающего. */
export const buildXlsxInto = (
  out: Uint8Array,
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
): BuildStatsWire =>
  buildStats(() => xlsx_build_display_list_into(out, sheet, viewport, options));

/** XLSX-кадр в слот ring'а. */
export const buildXlsxSab = (
  sab: SharedArrayBuffer,
  slotCapacity: number,
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
): BuildStatsWire =>
  buildStats(() => xlsx_build_display_list_sab(sab, slotCapacity, sheet, viewport, options));

/** DOCX-кадр в буфер вызывающего. Модуль ленивый. */
export const buildDocxInto = (
  mod: DocxWasm,
  out: Uint8Array,
  viewport: ViewportWire,
  gap: number,
): BuildStatsWire =>
  buildStats(() => mod.docx_build_display_list_into(out, viewport, gap));

/** DOCX-кадр в слот ring'а. Модуль ленивый. */
export const buildDocxSab = (
  mod: DocxWasm,
  sab: SharedArrayBuffer,
  slotCapacity: number,
  viewport: ViewportWire,
  gap: number,
): BuildStatsWire =>
  buildStats(() => mod.docx_build_display_list_sab(sab, slotCapacity, viewport, gap));

/** PPTX-кадр в буфер вызывающего. Модуль ленивый. */
export const buildPptxInto = (
  mod: PptxWasm,
  out: Uint8Array,
  slide: number,
  viewport: ViewportWire,
): BuildStatsWire =>
  buildStats(() => mod.pptx_build_display_list_into(out, viewport, slide));

/** PPTX-кадр в слот ring'а. Модуль ленивый. */
export const buildPptxSab = (
  mod: PptxWasm,
  sab: SharedArrayBuffer,
  slotCapacity: number,
  slide: number,
  viewport: ViewportWire,
): BuildStatsWire =>
  buildStats(() => mod.pptx_build_display_list_sab(sab, slotCapacity, viewport, slide));

/** XLSB-кадр в буфер вызывающего. Модуль ленивый. */
export const buildXlsbInto = (
  mod: XlsbWasm,
  out: Uint8Array,
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
): BuildStatsWire =>
  buildStats(() => mod.xlsb_build_display_list_into(out, sheet, viewport, options));

/** XLSB-кадр в слот ring'а. Модуль ленивый. */
export const buildXlsbSab = (
  mod: XlsbWasm,
  sab: SharedArrayBuffer,
  slotCapacity: number,
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
): BuildStatsWire =>
  buildStats(() => mod.xlsb_build_display_list_sab(sab, slotCapacity, sheet, viewport, options));

/** ODS-кадр в буфер вызывающего. Модуль ленивый. */
export const buildOdsInto = (
  mod: OdsWasm,
  out: Uint8Array,
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
): BuildStatsWire =>
  buildStats(() => mod.ods_build_display_list_into(out, sheet, viewport, options));

/** ODS-кадр в слот ring'а. Модуль ленивый. */
export const buildOdsSab = (
  mod: OdsWasm,
  sab: SharedArrayBuffer,
  slotCapacity: number,
  sheet: number,
  viewport: ViewportWire,
  options: RenderOptionsWire,
): BuildStatsWire =>
  buildStats(() => mod.ods_build_display_list_sab(sab, slotCapacity, sheet, viewport, options));

/** ODP-кадр в буфер вызывающего. Модуль ленивый. */
export const buildOdpInto = (
  mod: OdpWasm,
  out: Uint8Array,
  slide: number,
  viewport: ViewportWire,
): BuildStatsWire =>
  buildStats(() => mod.odp_build_display_list_into(out, viewport, slide));

/** ODP-кадр в слот ring'а. Модуль ленивый. */
export const buildOdpSab = (
  mod: OdpWasm,
  sab: SharedArrayBuffer,
  slotCapacity: number,
  slide: number,
  viewport: ViewportWire,
): BuildStatsWire =>
  buildStats(() => mod.odp_build_display_list_sab(sab, slotCapacity, viewport, slide));

/** ODT-кадр в буфер вызывающего. Модуль ленивый. */
export const buildOdtInto = (
  mod: OdtWasm,
  out: Uint8Array,
  viewport: ViewportWire,
  gap: number,
): BuildStatsWire =>
  buildStats(() => mod.odt_build_display_list_into(out, viewport, gap));

/** ODT-кадр в слот ring'а. Модуль ленивый. */
export const buildOdtSab = (
  mod: OdtWasm,
  sab: SharedArrayBuffer,
  slotCapacity: number,
  viewport: ViewportWire,
  gap: number,
): BuildStatsWire =>
  buildStats(() => mod.odt_build_display_list_sab(sab, slotCapacity, viewport, gap));

/** Painter: байты DisplayList (путь без SAB). */
export const paintBytes = (frame: Uint8Array): PaintStatsWire =>
  paintStats(() => paint_display_list_bytes(frame));

/** Painter: самый свежий слот ring'а (SAB-путь). */
export const paintSab = (sab: SharedArrayBuffer, slotCapacity: number): PaintStatsWire =>
  paintStats(() => paint_display_list_sab(sab, slotCapacity));

/** Экспортировать лист книги в PDF; `edits` — правки интерфейса, если есть. */
export const exportPdf = (
  mod: PdfWasm,
  bytes: Uint8Array,
  sheet: number,
  options: PdfOptionsWire,
  edits: CellEdit[] = [],
  fonts: DocxFont[] = [],
): Uint8Array => {
  if (fonts.length > 0) {
    return withFontsPdf(mod).export_pdf_with_fonts(bytes, sheet, options, edits, fonts);
  }
  // Без правок и runtime-шрифтов путь прежний — байт-в-байт, как до фичи.
  if (edits.length === 0) return mod.export_pdf(bytes, sheet, options);
  return withEditsPdf(mod).export_pdf_edits(bytes, sheet, options, edits);
};

/** Экспортировать всю книгу в один PDF; `edits` — правки интерфейса, если есть. */
export const exportPdfBook = (
  mod: PdfWasm,
  bytes: Uint8Array,
  options: PdfOptionsWire,
  edits: CellEdit[] = [],
  fonts: DocxFont[] = [],
): Uint8Array => {
  if (fonts.length > 0) {
    return withFontsPdf(mod).export_pdf_book_with_fonts(bytes, options, edits, fonts);
  }
  // Без правок и runtime-шрифтов путь прежний — байт-в-байт, как до фичи.
  if (edits.length === 0) return mod.export_pdf_book(bytes, options);
  return withEditsPdf(mod).export_pdf_book_edits(bytes, options, edits);
};

/**
 * PDF-модуль с правками ячеек. Каст живёт здесь же, в граничном файле: срез
 * появится в сгенерированных биндингах после сборки wasm
 * (`scripts/build-wasm.sh`).
 */
function withEditsPdf(mod: PdfWasm): PdfWasm & {
  export_pdf_edits(
    bytes: Uint8Array,
    sheet: number,
    options: PdfOptionsWire,
    edits: CellEdit[],
  ): Uint8Array;
  export_pdf_book_edits(bytes: Uint8Array, options: PdfOptionsWire, edits: CellEdit[]): Uint8Array;
} {
  return mod as PdfWasm & {
    export_pdf_edits(
      bytes: Uint8Array,
      sheet: number,
      options: PdfOptionsWire,
      edits: CellEdit[],
    ): Uint8Array;
    export_pdf_book_edits(
      bytes: Uint8Array,
      options: PdfOptionsWire,
      edits: CellEdit[],
    ): Uint8Array;
  };
}

/** PDF-модуль с семействами XLSX; сгенерированные декларации появляются после build:wasm. */
function withFontsPdf(mod: PdfWasm): PdfWasm & {
  export_pdf_with_fonts(
    bytes: Uint8Array,
    sheet: number,
    options: PdfOptionsWire,
    edits: CellEdit[],
    fonts: DocxFont[],
  ): Uint8Array;
  export_pdf_book_with_fonts(
    bytes: Uint8Array,
    options: PdfOptionsWire,
    edits: CellEdit[],
    fonts: DocxFont[],
  ): Uint8Array;
} {
  return mod as PdfWasm & {
    export_pdf_with_fonts(
      bytes: Uint8Array,
      sheet: number,
      options: PdfOptionsWire,
      edits: CellEdit[],
      fonts: DocxFont[],
    ): Uint8Array;
    export_pdf_book_with_fonts(
      bytes: Uint8Array,
      options: PdfOptionsWire,
      edits: CellEdit[],
      fonts: DocxFont[],
    ): Uint8Array;
  };
}

/**
 * Гарнитура, загруженная интерфейсом: имя семейства, лицо и байты TTF.
 * Текущие `docx_fonts`/`xlsx_fonts` всегда пишут `weight`/`style`, но снимок
 * старого wasm и вход `export_*_pdf_with` могут их не содержать — тогда
 * `pdf-wasm` трактует запись как regular 400 (`normal`).
 */
export interface DocxFont {
  family: string;
  weight?: 400 | 700;
  style?: 'normal' | 'italic';
  bytes: Uint8Array;
}

/**
 * Экспортировать документ DOCX в PDF; `edits` — правки интерфейса, `fonts` —
 * шрифты, загруженные в рантайме (ADR-0060).
 *
 * Экспортёр разбирает документ заново в своём модуле и реестра просмотрщика не
 * видит, поэтому шрифты передаются ему списком: без них PDF встроил бы один
 * Carlito и разошёлся бы с кадром.
 */
export const exportDocxPdf = (
  mod: PdfWasm,
  bytes: Uint8Array,
  options: PdfOptionsWire,
  edits: DocxRunEdit[] = [],
  fonts: DocxFont[] = [],
): Uint8Array => {
  // Без правок и шрифтов путь прежний — байт-в-байт, как до фичи.
  if (edits.length === 0 && fonts.length === 0) return mod.export_docx_pdf(bytes, options);
  return withDocxEditsPdf(mod).export_docx_pdf_with(bytes, options, edits, fonts);
};

/**
 * PDF-модуль с правками run'ов DOCX и динамическими шрифтами. Каст живёт в
 * граничном файле: срез появится в сгенерированных биндингах после сборки wasm
 * (`scripts/build-wasm.sh`).
 */
function withDocxEditsPdf(mod: PdfWasm): PdfWasm & {
  export_docx_pdf_with(
    bytes: Uint8Array,
    options: PdfOptionsWire,
    edits: DocxRunEdit[],
    fonts: DocxFont[],
  ): Uint8Array;
} {
  return mod as PdfWasm & {
    export_docx_pdf_with(
      bytes: Uint8Array,
      options: PdfOptionsWire,
      edits: DocxRunEdit[],
      fonts: DocxFont[],
    ): Uint8Array;
  };
}

/** Экспортировать презентацию PPTX в PDF. Модуль ленивый и свой у формата. */
export const exportPptxPdf = (
  mod: PptxPdfWasm,
  bytes: Uint8Array,
  options: PdfOptionsWire,
): Uint8Array => mod.export_pptx_pdf(bytes, options);

/** Экспортировать презентацию PPTX в текст: формат выбирает воркер. */
export const exportPptxText = (
  mod: PptxWasm,
  bytes: Uint8Array,
  format: 'markdown' | 'html' | 'text',
): string => {
  if (format === 'markdown') return mod.pptx_export_markdown(bytes);
  if (format === 'html') return mod.pptx_export_html(bytes);
  return mod.pptx_export_text(bytes);
};

/** Экспортировать презентацию ODP в текст: формат выбирает воркер. */
export const exportOdpText = (
  mod: OdpWasm,
  bytes: Uint8Array,
  format: 'markdown' | 'html' | 'text',
): string => {
  if (format === 'markdown') return mod.odp_export_markdown(bytes);
  if (format === 'html') return mod.odp_export_html(bytes);
  return mod.odp_export_text(bytes);
};

/** Экспортировать документ ODT в текст: формат выбирает воркер. */
export const exportOdtText = (
  mod: OdtWasm,
  bytes: Uint8Array,
  format: 'markdown' | 'html' | 'text',
): string => {
  if (format === 'markdown') return mod.odt_export_markdown(bytes);
  if (format === 'html') return mod.odt_export_html(bytes);
  return mod.odt_export_text(bytes);
};
