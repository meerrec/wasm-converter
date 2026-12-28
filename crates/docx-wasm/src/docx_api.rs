//! WASM-обвязка DOCX: открыть документ, померить страницы, собрать кадр.
//!
//! Раскладка считается один раз при открытии ([`docx_open`]): она дорогая —
//! каскад стилей и перенос строк по метрикам шрифта, — а документ после
//! открытия не меняется, и кадр любой страницы собирается из готового
//! [`PageLayout`]. Как и у XLSX, документ живёт в `thread_local!` воркера:
//! воркер однопоточный и обслуживает одно окно, а команды кадра уезжают прямо
//! в слот ring'а, минуя `postMessage`.
//!
//! Форма статистики сборки и разбор окна — общие с XLSX: payload'ы живут в
//! `doc_converter_core::wire` и генерируются в TS из одного источника.

use std::cell::Cell;
use std::cell::RefCell;

use doc_converter_core::wire::{DocxRunEditWire, ImageInfoWire, PageInfoWire};
use doc_converter_docx::layout::{half_points_to_px, layout_document_with_cancel_sdt};
use doc_converter_docx::Inline;
use doc_converter_docx::{BlockItem, Document, LayoutError, LayoutOptions, MediaPart, PageLayout};
use doc_converter_render::display_list::DisplayList;
use doc_converter_render::font::{FontRegistry, DEFAULT_FONT_CACHE};
use doc_converter_render::viewport::Viewport;
use doc_converter_wasm_common::frame;
use wasm_bindgen::prelude::*;

thread_local! {
    /// Открытый документ: `None`, пока ничего не открыто.
    static DOC: RefCell<Option<OpenDoc>> = const { RefCell::new(None) };
    /// Буфер кадра: переиспользуется, чтобы не аллоцировать на каждый кадр.
    static FRAME: RefCell<DisplayList> = RefCell::new(DisplayList::new());
    /// Байты кадра: сериализация тоже переиспользует буфер.
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Флаг отмены тяжёлой операции (ADR-0032): взводит сообщение `cancel`.
    static CANCEL: Cell<bool> = const { Cell::new(false) };
}

/// Взвести или снять флаг кооперативной отмены (ADR-0032).
///
/// Раскладка проверяет его между блоками тела. Флаг одноразовый: операция,
/// которая его заметила, гасит его сама, — иначе отмена, пришедшая после
/// операции, ждала бы следующую.
#[wasm_bindgen]
pub fn set_cancel(flag: bool) {
    CANCEL.with(|cancel| cancel.set(flag));
}

/// Открытый документ: разобранная модель, реестр шрифтов и готовая раскладка.
pub(crate) struct OpenDoc {
    /// Модель документа: кадру она не нужна — раскладка уже посчитана, — но
    /// [`docx_images`] и [`docx_image_bytes`] берут из неё медиачасти, а
    /// поиску по тексту она понадобится дальше.
    pub(crate) document: Document,
    /// Реестр, которым мерялась раскладка; остаётся, чтобы повторная раскладка
    /// (правка текста, динамически загруженный шрифт) не регистрировала шрифты
    /// заново.
    pub(crate) fonts: FontRegistry,
    /// Раскладка страниц: из неё собирается каждый кадр.
    pub(crate) layout: PageLayout,
}

/// Открыть документ из байтов: разобрать, разложить по страницам, запомнить.
///
/// Раскладка (`LayoutOptions::default()`) считается здесь и один раз: ширина
/// полосы набора задана страницей документа, а не окном, поэтому окно и зум
/// на неё не влияют и приходят только с кадром. Предыдущий документ
/// закрывается.
///
/// # Errors
/// Если байты не OOXML-пакет, `word/document.xml` не разбирается или раскладка
/// упирается в [`doc_converter_docx::LayoutError`].
#[wasm_bindgen]
pub fn docx_open(bytes: Vec<u8>) -> Result<JsValue, JsValue> {
    let document = doc_converter_docx::open(bytes).map_err(to_js)?;
    install_document(document)
}

/// Применяет порог `w:kern` документа к реестру (общий с PDF источник
/// `doc_converter_render::kern::w_kern_min_half_points`). Без `w:kern`
/// кернинг остаётся выключенным, как у LibreOffice.
pub(crate) fn apply_w_kern_threshold(document: &Document, fonts: &mut FontRegistry) {
    let mut unknowns: Vec<&[(String, String)]> = Vec::new();
    unknowns.push(&document.styles.doc_defaults.r_pr.unknown);
    for style in document
        .styles
        .paragraph
        .values()
        .map(|style| &style.rpr)
        .chain(document.styles.character.values().map(|style| &style.rpr))
        .chain(document.styles.table.values().map(|style| &style.rpr))
    {
        unknowns.push(&style.unknown);
    }
    for hf in document.headers.values().chain(document.footers.values()) {
        kern_unknown_blocks(&hf.body.items, &mut unknowns);
    }
    for note in document.footnotes.iter().chain(document.endnotes.iter()) {
        kern_unknown_blocks(&note.body, &mut unknowns);
    }
    kern_unknown_blocks(&document.body.items, &mut unknowns);
    if let Some(min_half_points) = doc_converter_render::kern::w_kern_min_half_points(unknowns) {
        fonts.set_pair_kerning_min_size(half_points_to_px(min_half_points));
    }
}

fn kern_unknown_blocks<'a>(items: &'a [BlockItem], out: &mut Vec<&'a [(String, String)]>) {
    for item in items {
        match item {
            BlockItem::Paragraph(paragraph) => {
                out.push(&paragraph.mark_rpr.unknown);
                kern_unknown_inlines(&paragraph.runs, out);
            }
            BlockItem::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        kern_unknown_blocks(&cell.items, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn kern_unknown_inlines<'a>(inlines: &'a [Inline], out: &mut Vec<&'a [(String, String)]>) {
    for inline in inlines {
        match inline {
            Inline::Run(run) => out.push(&run.rpr.unknown),
            Inline::Hyperlink(link) => kern_unknown_inlines(&link.runs, out),
            Inline::Field(field) => kern_unknown_inlines(&field.result, out),
            _ => {}
        }
    }
}

/// Раскладывает готовый документ, ставит его в `DOC` и сериализует ответ
/// открытия — общий хвост `docx_open` и `stream_open_docx` (ADR-0031).
pub(crate) fn install_document(document: Document) -> Result<JsValue, JsValue> {
    // Размер LRU-кэша метрик — общий `DEFAULT_FONT_CACHE` из
    // `doc_converter_render::font`.
    let mut fonts = FontRegistry::new(DEFAULT_FONT_CACHE);
    // Шрифты, загруженные до открытия, обязаны участвовать в первом же расчёте
    // переносов: иначе документ открылся бы на Carlito, а правильный вид
    // появился бы только после явной перераскладки.
    crate::font_api::apply_pending(&mut fonts);
    // Порог `w:kern` — тот же, что у PDF-экспорта, и ставится до первой
    // раскладки: превью и PDF обязаны получить одни и те же переносы.
    apply_w_kern_threshold(&document, &mut fonts);
    let laid_out = CANCEL.with(|cancelled| {
        layout_document_with_cancel_sdt(&document, &LayoutOptions::default(), &mut fonts, cancelled)
    });
    // Флаг одноразовый (ADR-0032): попытка раскладки его гасит — иначе
    // отменённое открытие отменяло бы и следующее.
    CANCEL.with(|cancelled| cancelled.set(false));
    let layout = laid_out.map_err(|e| {
        if matches!(e, LayoutError::Cancelled) {
            JsValue::from_str("[cancelled] operation cancelled")
        } else {
            to_js(e)
        }
    })?;
    let pages = page_infos(&layout);

    DOC.with(|doc| {
        *doc.borrow_mut() = Some(OpenDoc {
            document,
            fonts,
            layout,
        })
    });
    serde_wasm_bindgen::to_value(&pages).map_err(to_js)
}

/// Размеры страниц раскладки — общий вид `PageInfoWire` для открытия и
/// [`docx_pages`].
fn page_infos(layout: &PageLayout) -> Vec<PageInfoWire> {
    layout
        .pages
        .iter()
        .map(|page| PageInfoWire {
            width: page.width,
            height: page.height,
        })
        .collect()
}

/// Закрыть документ и освободить память.
#[wasm_bindgen]
pub fn docx_close() {
    CANCEL.with(|cancel| cancel.set(false));
    DOC.with(|doc| *doc.borrow_mut() = None);
    FRAME.with(|frame| frame.borrow_mut().clear());
}

/// Открыт ли документ. Нужно интерфейсу, чтобы не рисовать пустоту.
#[wasm_bindgen]
pub fn docx_is_open() -> bool {
    DOC.with(|doc| doc.borrow().is_some())
}

/// Заменить текст run'а открытого документа и перераскладывать его.
///
/// Адрес `(paragraph, run)` — модельный: индекс абзаца в теле и индекс run'а в
/// его потоке (тот же адрес несёт текстовый слой). Правка ложится в слой
/// правок документа, после чего раскладка считается заново
/// ([`layout_document_with_cancel_sdt`]) тем же реестром шрифтов, которым документ
/// был открыт, и заменяет готовую: кадр и текстовый слой читают новый текст.
/// Правка живёт до следующего открытия документа.
///
/// # Errors
/// Если документ не открыт; если абзаца с таким индексом нет
/// (`paragraph {n} out of range`) или в абзаце нет run'а с таким индексом
/// (`run {n} out of range`); если перераскладка отменена или не собралась.
#[wasm_bindgen]
pub fn docx_set_run_text(paragraph: u32, run: u32, text: String) -> Result<(), JsValue> {
    DOC.with(|doc| {
        let mut doc = doc.borrow_mut();
        let open = doc
            .as_mut()
            .ok_or_else(|| to_js("no docx document is open"))?;
        open.document
            .set_run_text(paragraph, run, text)
            .map_err(to_js)?;
        let laid_out = CANCEL.with(|cancelled| {
            layout_document_with_cancel_sdt(
                &open.document,
                &LayoutOptions::default(),
                &mut open.fonts,
                cancelled,
            )
        });
        // Флаг одноразовый (ADR-0032): попытка раскладки его гасит.
        CANCEL.with(|cancelled| cancelled.set(false));
        let layout = laid_out.map_err(|e| {
            if matches!(e, LayoutError::Cancelled) {
                JsValue::from_str("[cancelled] operation cancelled")
            } else {
                to_js(e)
            }
        })?;
        open.layout = layout;
        Ok(())
    })
}

/// Размеры страниц текущей раскладки — перечитываются после правки.
///
/// # Errors
/// Если документ не открыт.
#[wasm_bindgen]
pub fn docx_pages() -> Result<JsValue, JsValue> {
    DOC.with(|doc| {
        let doc = doc.borrow();
        let open = doc
            .as_ref()
            .ok_or_else(|| to_js("no docx document is open"))?;
        serde_wasm_bindgen::to_value(&page_infos(&open.layout)).map_err(to_js)
    })
}

/// Снимок правок открытого документа — для экспортёра PDF, который разбирает
/// байты заново. Порядок детерминирован: абзац, затем run.
///
/// # Errors
/// Если документ не открыт.
#[wasm_bindgen]
pub fn docx_edits() -> Result<JsValue, JsValue> {
    DOC.with(|doc| {
        let doc = doc.borrow();
        let open = doc
            .as_ref()
            .ok_or_else(|| to_js("no docx document is open"))?;
        let edits: Vec<DocxRunEditWire> = open
            .document
            .run_edits()
            .into_iter()
            .map(|(paragraph, run, text)| DocxRunEditWire {
                paragraph,
                run,
                text,
            })
            .collect();
        serde_wasm_bindgen::to_value(&edits).map_err(to_js)
    })
}

/// Картинка документа в том виде, в каком её видит интерфейс: id, MIME и размер.
fn image_info(part: &MediaPart) -> ImageInfoWire {
    ImageInfoWire {
        id: part.id,
        mime: part.mime.clone(),
        byte_length: u32::try_from(part.bytes.len()).unwrap_or(u32::MAX),
    }
}

/// Картинки открытого документа: id, MIME-тип и длина байтов.
///
/// Байты в список не входят: их забирает [`docx_image_bytes`] по одному id,
/// чтобы не копировать разом всю media документа. В списке только части, на
/// которые ссылается хотя бы один рисунок: остальные разбор не читает.
///
/// # Errors
/// Если документ не открыт.
#[wasm_bindgen]
pub fn docx_images() -> Result<JsValue, JsValue> {
    DOC.with(|doc| {
        let doc = doc.borrow();
        let open = doc.as_ref().ok_or_else(|| to_js("no document is open"))?;
        let images: Vec<ImageInfoWire> = open.document.media().iter().map(image_info).collect();
        serde_wasm_bindgen::to_value(&images).map_err(to_js)
    })
}

/// Байты картинки по её id.
///
/// Возвращается `Uint8Array` — копия байтов из памяти wasm; буфер принадлежит
/// интерфейсу, и дальше его можно отдать `postMessage` с transferables.
///
/// # Errors
/// Если документ не открыт или картинки с таким id нет.
#[wasm_bindgen]
pub fn docx_image_bytes(id: u32) -> Result<js_sys::Uint8Array, JsValue> {
    DOC.with(|doc| {
        let doc = doc.borrow();
        let open = doc.as_ref().ok_or_else(|| to_js("no document is open"))?;
        let part = open
            .document
            .media_part(id)
            .ok_or_else(|| to_js(format!("image {id} does not exist")))?;
        Ok(js_sys::Uint8Array::from(part.bytes.as_slice()))
    })
}

/// Собрать кадр стопки страниц в `frame` и вернуть число команд.
///
/// Кадр несёт страницы вокруг окна, а не одну текущую: прокрутка отсчитывается
/// от верха стопки, страницы стоят друг под другом через `gap` (см.
/// [`doc_converter_docx::render::build_stack`]). Пустой документ даёт пустой
/// кадр, а не ошибку. Сериализация и транспорт общие с XLSX/PPTX —
/// `doc_converter_wasm_common::frame`, — сюда входит только сборка формата.
///
/// # Errors
/// Если документ не открыт.
fn build_frame(viewport: Viewport, gap: f32, frame: &mut DisplayList) -> Result<u32, JsValue> {
    DOC.with(|doc| {
        let doc = doc.borrow();
        let open = doc.as_ref().ok_or_else(|| to_js("no document is open"))?;
        doc_converter_docx::render::build_stack(&open.layout, viewport, gap, frame);
        Ok(u32::try_from(frame.len()).unwrap_or(u32::MAX))
    })
}

/// Собрать кадр стопки страниц сразу в слот ring'а.
///
/// Возвращает `written: false`, если свободного слота не было: кадр теряется,
/// но следующий за ним рисуется — так и задумано, догонять прокрутку
/// устаревшими кадрами незачем. Второй случай `written: false` — кадр больше
/// слота: `bytes` скажет, насколько.
///
/// # Errors
/// Если документ не открыт, окно описано неверно или SAB не тот.
#[wasm_bindgen]
pub fn docx_build_display_list_sab(
    sab: js_sys::SharedArrayBuffer,
    slot_capacity: u32,
    viewport: JsValue,
    gap: f32,
) -> Result<JsValue, JsValue> {
    let viewport = viewport_of(viewport)?;
    let stats = frame::build_sab(sab, slot_capacity, &FRAME, &SCRATCH, |frame| {
        build_frame(viewport, gap, frame)
    })?;
    serde_wasm_bindgen::to_value(&stats).map_err(to_js)
}

/// Собрать кадр стопки страниц в буфер вызывающего — путь без `SharedArrayBuffer`.
///
/// Байты пишутся в готовый массив: воркер держит два и заполняет то один, то
/// другой, поэтому на кадр нет ни аллокации под сам кадр, ни копии из памяти
/// wasm в JS (копия в память painter'а неизбежна: он живёт в другом модуле).
/// `written: false` вместе с `bytes` больше длины буфера означает, что буфер
/// мал: воркер вырастит его и повторит сборку.
///
/// # Errors
/// Если документ не открыт или окно описано неверно.
#[wasm_bindgen]
pub fn docx_build_display_list_into(
    out: &js_sys::Uint8Array,
    viewport: JsValue,
    gap: f32,
) -> Result<JsValue, JsValue> {
    let viewport = viewport_of(viewport)?;
    let stats = frame::build_into(out, &FRAME, &SCRATCH, |frame| {
        build_frame(viewport, gap, frame)
    })?;
    serde_wasm_bindgen::to_value(&stats).map_err(to_js)
}

/// Открыть документ из байтов, отдав их без копирования.
///
/// # Errors
/// То же, что у [`docx_open`].
#[wasm_bindgen]
pub fn docx_open_bytes(bytes: js_sys::Uint8Array) -> Result<JsValue, JsValue> {
    docx_open(bytes.to_vec())
}

/// Ошибка разбора — сообщением для человека: показывать её будет интерфейс.
///
/// Общая с [`crate::export_api`]: у обоих путей ошибки одного вида.
pub(crate) fn to_js(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}

/// Доступ к открытому документу целиком — для [`crate::font_api`].
///
/// `None` — документ не открыт. Замыкание выполняется под заимствованием
/// `DOC`: вызывающий не должен сам трогать `DOC` внутри.
pub(crate) fn with_open<T>(read: impl FnOnce(&mut OpenDoc) -> T) -> Option<T> {
    DOC.with(|doc| doc.borrow_mut().as_mut().map(read))
}

/// Доступ к реестру шрифтов открытого документа — для [`crate::font_api`].
///
/// `None` — документ не открыт: тогда шрифт копится в ожидающих.
pub(crate) fn with_open_fonts<T>(write: impl FnOnce(&mut FontRegistry) -> T) -> Option<T> {
    with_open(|open| write(&mut open.fonts))
}

/// Выполнить операцию под флагом отмены (ADR-0032).
pub(crate) fn cancel_flag<T>(run: impl FnOnce(&Cell<bool>) -> T) -> T {
    CANCEL.with(run)
}

/// Погасить флаг отмены: он одноразовый (ADR-0032).
pub(crate) fn reset_cancel() {
    CANCEL.with(|cancelled| cancelled.set(false));
}

/// Размеры страниц раскладки — для [`crate::font_api`].
pub(crate) fn page_infos_of(layout: &PageLayout) -> Vec<PageInfoWire> {
    page_infos(layout)
}

/// Доступ к раскладке открытого документа — для [`crate::text_api`].
///
/// `None` — документ не открыт. Замыкание выполняется под заимствованием
/// `DOC`: вызывающий не должен сам трогать `DOC` внутри.
pub(crate) fn with_layout<T>(read: impl FnOnce(&PageLayout) -> T) -> Option<T> {
    DOC.with(|doc| doc.borrow().as_ref().map(|doc| read(&doc.layout)))
}

/// Перевести окно из JS в представление рендера. Форма окна общая с XLSX/PPTX,
/// разбор — общий в `doc_converter_wasm_common::frame`.
///
/// У DOCX `scrollY` отсчитывается от верха стопки страниц, а не от верха
/// текущей: страницы стоят друг под другом, и кадр несёт те из них, что видны.
fn viewport_of(value: JsValue) -> Result<Viewport, JsValue> {
    frame::viewport_of(value)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};
    use zip::write::SimpleFileOptions;

    wasm_bindgen_test_configure!(run_in_browser);

    fn minimal_docx(kern_val: Option<i32>) -> Vec<u8> {
        let kern = kern_val
            .map(|v| format!("<w:kern w:val=\"{v}\"/>"))
            .unwrap_or_default();
        let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#;
        let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
        let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;
        let styles = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/>{kern}</w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
</w:styles>"#
        );
        let document = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:r><w:rPr><w:rFonts w:ascii="Carlito" w:hAnsi="Carlito"/><w:sz w:val="24"/></w:rPr><w:t>AV AV AV AV</w:t></w:r></w:p>
</w:body></w:document>"#;

        let cursor = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(cursor);
        let options = SimpleFileOptions::default();
        for (name, content) in [
            ("[Content_Types].xml", content_types.to_owned()),
            ("_rels/.rels", rels.to_owned()),
            ("word/_rels/document.xml.rels", doc_rels.to_owned()),
            ("word/styles.xml", styles),
            ("word/document.xml", document.to_owned()),
        ] {
            zip.start_file(name, options).expect("start zip entry");
            zip.write_all(content.as_bytes()).expect("write zip entry");
        }
        zip.finish().expect("finish zip").into_inner()
    }

    #[wasm_bindgen_test]
    fn open_applies_w_kern_threshold_before_first_layout() {
        let bytes = minimal_docx(Some(20));
        let document = doc_converter_docx::open(bytes).expect("минимальный DOCX открывается");
        let mut expected_fonts = FontRegistry::new(DEFAULT_FONT_CACHE);
        apply_w_kern_threshold(&document, &mut expected_fonts);
        assert!(
            expected_fonts.pair_kerning_applies(16.0),
            "12 pt выше порога 10 pt"
        );
        assert!(
            !expected_fonts.pair_kerning_applies(8.0),
            "8 pt ниже порога 10 pt"
        );

        install_document(document).expect("open succeeds");
        DOC.with(|cell| {
            let mut borrowed = cell.borrow_mut();
            let open = borrowed.as_mut().expect("document installed");
            assert!(open.fonts.pair_kerning_applies(16.0));
            assert!(!open.fonts.pair_kerning_applies(8.0));
            let kerned = open
                .fonts
                .measure_face(
                    doc_converter_render::font::DEFAULT_FONT_ID,
                    doc_converter_render::font::FontFaceKey::REGULAR,
                    16.0,
                    "AV",
                )
                .width;
            let separate = open
                .fonts
                .measure_face(
                    doc_converter_render::font::DEFAULT_FONT_ID,
                    doc_converter_render::font::FontFaceKey::REGULAR,
                    16.0,
                    "A",
                )
                .width
                + open
                    .fonts
                    .measure_face(
                        doc_converter_render::font::DEFAULT_FONT_ID,
                        doc_converter_render::font::FontFaceKey::REGULAR,
                        16.0,
                        "V",
                    )
                    .width;
            assert!(kerned < separate, "кернинг пары AV влияет на ширину");
        });
    }

    #[wasm_bindgen_test]
    fn open_without_w_kern_keeps_kerning_off() {
        let bytes = minimal_docx(None);
        let document = doc_converter_docx::open(bytes).expect("минимальный DOCX открывается");
        install_document(document).expect("open succeeds");
        DOC.with(|cell| {
            let borrowed = cell.borrow();
            let open = borrowed.as_ref().expect("document installed");
            assert!(!open.fonts.pair_kerning_applies(16.0));
        });
    }
}
