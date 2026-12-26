//! PDF-экспорт: лист XLSX и документ DOCX в страницы PDF.
//!
//! Оба пути (XLSX и DOCX) пишут свой PDF-бэкенд (`pdf`-модуль, ADR-0022).
//!
//! Раскладка берётся у `doc-converter-xlsx` (`SheetLayout` в пикселях при
//! 96 dpi), метрики и перенос текста — у `doc-converter-render` (`FontRegistry`,
//! `text_measure`). Обе стороны общие с canvas-путём, поэтому точки разрыва
//! строк у экрана и в PDF совпадают по построению; граница зафиксирована в
//! ADR-0007, отдельного крейта `layout-core` нет.
//!
//! Форматы вне этого крейта (PPTX, дальше ODF) пишут свои экспортёры поверх
//! публичного постраничного бэкенда: модули `pdf` (сессия и операции),
//! `fonts`, `layout`, `styles` и `chart` открыты наружу ровно в том объёме,
//! который нужен `doc-converter-pptx-pdf` (ADR-0033).
#![forbid(unsafe_code)]
#![deny(clippy::pedantic)]

mod annot;
mod background;
mod border;
pub mod chart;
mod docx;
pub mod fonts;
pub mod image;
pub mod layout;
mod options;
pub mod overlay;
mod pagination;
mod painter;
pub mod pdf;
pub mod styles;
mod text;

pub use options::*;

use std::io::Write;

use doc_converter_core::Result;
use doc_converter_render::font::FontFaceKey;

/// Ошибка PDF-экспорта.
///
/// Публична, потому что постраничный бэкенд (`pdf::session` и операции)
/// возвращает её наружу: экспортёры форматов вне этого крейта
/// (`doc-converter-pptx-pdf`) обязаны её называть.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PdfError {
    /// Лист с таким индексом в книге не найден.
    #[error("sheet index {0} is out of range")]
    NoSuchSheet(usize),
    /// В книге нет ни одного листа.
    #[error("workbook has no sheets")]
    NoSheets,
    /// Раскладка DOCX не собралась.
    #[error("docx layout failed: {0}")]
    DocxLayout(#[from] doc_converter_docx::LayoutError),
    /// Раскладка DOCX не дала ни одной страницы: PDF без страниц невалиден.
    #[error("docx layout has no pages")]
    NoPages,
    /// Шрифт не разобран: битые байты или отказ подрезки.
    #[error("invalid font data: {0}")]
    Font(String),
    /// Картинка не декодирована: неподдержанный mime или битые байты.
    #[error("invalid image data: {0}")]
    Image(String),
    /// Приёмник PDF вернул ошибку записи.
    #[error("write failed: {0}")]
    Io(#[from] std::io::Error),
}

pub struct PdfExporter {
    opts: PdfOptions,
}

impl PdfExporter {
    #[must_use]
    pub fn new(opts: PdfOptions) -> Self {
        Self { opts }
    }

    /// Экспортировать документ DOCX в PDF.
    ///
    /// Страницы берутся готовыми у раскладки `doc-converter-docx`: сколько их
    /// вернул движок, столько попадёт в PDF, и того же размера. Один шрифт на
    /// экран и PDF (Carlito из `doc-converter-render`) — залог совпадения точек
    /// переноса (ADR-0007).
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если раскладка не собралась, не
    /// дала ни одной страницы или PDF не собрался.
    pub fn export_docx(&mut self, doc: &doc_converter_docx::Document) -> Result<Vec<u8>> {
        self.export_docx_with_fonts(doc, &[])
    }

    /// [`PdfExporter::export_docx`] с дополнительными гарнитурами: каждая пара
    /// — `(имя семейства, байты TTF/OTF)`.
    ///
    /// Шрифты регистрируются до раскладки, поэтому строки меряются и
    /// рисуются одним и тем же лицом, а в PDF встраивается подмножество именно
    /// этой гарнитуры. Имя семейства — то, что документ называет в `w:rFonts`;
    /// незарегистрированные гарнитуры по-прежнему выводятся умолчанием.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если байты шрифта не TTF/OTF,
    /// раскладка не собралась, не дала ни одной страницы или PDF не собрался.
    pub fn export_docx_with_fonts(
        &mut self,
        doc: &doc_converter_docx::Document,
        extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
    ) -> Result<Vec<u8>> {
        docx::export(doc, &self.opts, extra_fonts)
            .map_err(|err| doc_converter_core::Error::Export(format!("pdf: {err}")))
    }

    /// Экспортировать лист книги (индекс в `wb.sheets()`) в PDF.
    ///
    /// Лист печатается столько́м страниц, на сколько делят его строки: строка
    /// целиком, страницы без содержимого не создаются. Разбивка по столбцам —
    /// Спринт 7.
    ///
    /// Настройки печати, которые лист несёт сам — ориентация и поля
    /// (`<pageSetup>`, `<pageMargins>`), масштаб `scale` и подбор
    /// `fitToWidth`/`fitToHeight` при `<pageSetUpPr fitToPage>`, повторяемые
    /// заголовки `_xlnm.Print_Titles` — берутся из книги, если вызывающий не
    /// задал свои: так лист печатает Excel.
    ///
    /// Если ни вызывающий, ни лист не задали масштаб, лист печатается в 100 %
    /// и делится полосами столбцов и строк, как печатают `LibreOffice` и Excel.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если листа с таким индексом нет
    /// или PDF не собрался.
    pub fn export_xlsx_sheet(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        sheet: usize,
    ) -> Result<Vec<u8>> {
        self.export_xlsx_sheet_with_fonts(wb, sheet, &[])
    }

    /// [`PdfExporter::export_xlsx_sheet`] с дополнительными гарнитурами:
    /// каждая пара — `(имя семейства из styles.xml, байты TTF/OTF)`.
    ///
    /// Шрифты регистрируются до измерения чисел, переносов и метрик строк;
    /// незарегистрированные семейства по-прежнему выводятся умолчанием.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если листа с таким индексом нет,
    /// байты шрифта не TTF/OTF или PDF не собрался.
    pub fn export_xlsx_sheet_with_fonts(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        sheet: usize,
        extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
    ) -> Result<Vec<u8>> {
        painter::export_with_fonts(wb, sheet, &self.opts, extra_fonts)
            .map_err(|err| doc_converter_core::Error::Export(format!("pdf: {err}")))
    }

    /// Экспортировать лист книги в приёмник байтов: файл, `Vec<u8>`, чанковый
    /// поток.
    ///
    /// Форма — writer ([`Write`]), а не колбэк или чанки: стриминговый
    /// сериализатор (`pdf::session::Session`, ADR-0022) обобщён по `Write`,
    /// приёмнику не нужен seek (xref пишется одной секцией в конце), а колбэк
    /// и чанки выражаются адаптером над `write`, не наоборот.
    ///
    /// Страницы уходят в приёмник по мере сборки, и содержимое страницы
    /// освобождается сразу после записи: сам писатель держит на страницу
    /// только идентификаторы и xref. Это не значит, что память экспорта
    /// постоянна, — замер (`docs/sprint-7/streaming-report.md`) показывает
    /// рабочий набор `≈15,6 КиБ` на страницу сверх разобранной книги, и растёт
    /// он не в писателе, а в модуле `pagination`: `paginate` строит срезы
    /// всех страниц заранее. Пик приёмника — его собственное дело (файл на
    /// диске не буферизуется, `Vec<u8>` — буферизуется целиком). Отличие от
    /// [`PdfExporter::export_xlsx_sheet`] — только в этом.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если листа с таким индексом нет,
    /// PDF не собрался или приёмник вернул ошибку записи.
    pub fn export_xlsx_sheet_to<W: Write>(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        sheet: usize,
        out: &mut W,
    ) -> Result<()> {
        self.export_xlsx_sheet_to_with_fonts(wb, sheet, &[], out)
    }

    /// [`PdfExporter::export_xlsx_sheet_to`] с дополнительными гарнитурами.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если листа с таким индексом нет,
    /// байты шрифта не TTF/OTF, PDF не собрался или приёмник вернул ошибку.
    pub fn export_xlsx_sheet_to_with_fonts<W: Write>(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        sheet: usize,
        extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
        out: &mut W,
    ) -> Result<()> {
        painter::export_to_with_fonts(wb, sheet, &self.opts, extra_fonts, out)
            .map_err(|err| doc_converter_core::Error::Export(format!("pdf: {err}")))
    }

    /// Экспортировать книгу целиком в один PDF: листы идут подряд, закладка
    /// (при `PdfOptions::bookmarks`) ведёт на первую страницу каждого.
    ///
    /// Выход — один документ, а не файл на лист, и не архив: так печатает
    /// книгу Excel («печать всей книги»), закладка на лист остаётся навигацией
    /// по книге, а приём байтов не требует ни zip, ни расшифровки формата на
    /// стороне интерфейса. Свойства страниц у листов общие (настройки
    /// [`PdfOptions`]), кроме тех, что лист несёт сам: ориентация, поля и
    /// масштаб, не заданные вызывающим, берутся из `<pageSetup>`/
    /// `<pageMargins>` листа, включая `scale` и `<pageSetUpPr fitToPage>`, а
    /// повторяемые заголовки — из `_xlnm.Print_Titles` книги, у каждого листа
    /// свои; подбор `fit_to_width`/`fit_to_height` считается на лист. Ничего
    /// не задано — лист печатается в 100 % и делится полосами столбцов, как у
    /// `LibreOffice` и Excel.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если в книге нет листов или
    /// PDF не собрался.
    pub fn export_xlsx_book(&mut self, wb: &doc_converter_xlsx::Workbook) -> Result<Vec<u8>> {
        self.export_xlsx_book_with_fonts(wb, &[])
    }

    /// [`PdfExporter::export_xlsx_book`] с дополнительными гарнитурами.
    ///
    /// Гарнитуры общие для всех листов; подмножества каждой использованной пары
    /// `(семейство, начертание)` встраиваются в общий PDF один раз.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если в книге нет листов, байты
    /// шрифта не TTF/OTF или PDF не собрался.
    pub fn export_xlsx_book_with_fonts(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
    ) -> Result<Vec<u8>> {
        let mut pdf = Vec::new();
        painter::export_book_to(wb, &[], &self.opts, extra_fonts, &mut pdf)
            .map_err(|err| doc_converter_core::Error::Export(format!("pdf: {err}")))?;
        Ok(pdf)
    }

    /// Экспортировать книгу в приёмник байтов.
    ///
    /// Отличие от [`PdfExporter::export_xlsx_book`] — только в том же, в чём у
    /// [`PdfExporter::export_xlsx_sheet_to`]: страницы уходят в приёмник по
    /// мере сборки, и содержимое страницы освобождается сразу после записи.
    /// Пик самого приёмника — его дело (файл не буферизуется, `Vec<u8>` —
    /// буферизуется целиком).
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если в книге нет листов,
    /// PDF не собрался или приёмник вернул ошибку записи.
    pub fn export_xlsx_book_to<W: Write>(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        out: &mut W,
    ) -> Result<()> {
        self.export_xlsx_book_to_with_fonts(wb, &[], out)
    }

    /// [`PdfExporter::export_xlsx_book_to`] с дополнительными гарнитурами.
    ///
    /// # Errors
    /// [`doc_converter_core::Error::Export`], если в книге нет листов, байты
    /// шрифта не TTF/OTF, PDF не собрался или приёмник вернул ошибку.
    pub fn export_xlsx_book_to_with_fonts<W: Write>(
        &mut self,
        wb: &doc_converter_xlsx::Workbook,
        extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
        out: &mut W,
    ) -> Result<()> {
        painter::export_book_to(wb, &[], &self.opts, extra_fonts, out)
            .map_err(|err| doc_converter_core::Error::Export(format!("pdf: {err}")))
    }
}
