#![cfg(target_arch = "wasm32")]

//! Проверки wasm-моста экспорта DOCX → PDF: фикстура превращается в PDF.
//!
//! Фикстура вкомпилирована (`include_bytes!`): у теста под wasm нет файловой
//! системы, а путь от `CARGO_MANIFEST_DIR` тот же, что у нативных тестов.

use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

/// Одностраничная фикстура: один абзац «Hello, World!».
const ONE_PARAGRAPH: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/docx/simple/one_paragraph.docx"
));

/// Опции из интерфейса в том же виде, в каком их шлёт воркер.
fn options(fields: &[(&str, &str)]) -> JsValue {
    let object = js_sys::Object::new();
    for (name, value) in fields {
        js_sys::Reflect::set(&object, &JsValue::from_str(name), &JsValue::from_str(value))
            .expect("поле опций записывается");
    }
    object.into()
}

/// Без опций документ собирается с умолчаниями, а не отказывает.
#[wasm_bindgen_test]
fn exports_a_docx_without_options() {
    let pdf = doc_converter_pdf_wasm::export_docx_pdf(ONE_PARAGRAPH, JsValue::UNDEFINED)
        .expect("фикстура экспортируется");
    assert!(pdf.starts_with(b"%PDF"), "файл начинается с %PDF");
    assert!(pdf.len() > 100, "PDF непустой: {} байт", pdf.len());
}

/// Опции разбираются тем же путём, что у `export_pdf`: объект с известными
/// полями не ломает экспорт. Размер и ориентация страниц у документа свои —
/// они берутся из `w:sectPr`, — но разбор полей обязан пройти.
#[wasm_bindgen_test]
fn options_come_from_the_interface() {
    let pdf = doc_converter_pdf_wasm::export_docx_pdf(
        ONE_PARAGRAPH,
        options(&[("pageSize", "A3"), ("orientation", "landscape")]),
    )
    .expect("фикстура экспортируется с опциями");
    assert!(pdf.starts_with(b"%PDF"), "файл начинается с %PDF");
}

/// Документ, назвавший семейство, которого нет в движке.
const ARABIC_NOTO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/docx/rtl/arabic_noto.docx"
));

/// Список шрифтов из интерфейса: массив `{ family, bytes }`, как его собирает
/// воркер из `docx_fonts`.
fn fonts(entries: &[(&str, &[u8])]) -> JsValue {
    let list = js_sys::Array::new();
    for (family, bytes) in entries {
        let entry = js_sys::Object::new();
        js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("family"),
            &JsValue::from_str(family),
        )
        .expect("поле family записывается");
        js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("bytes"),
            &js_sys::Uint8Array::from(*bytes),
        )
        .expect("поле bytes записывается");
        list.push(&entry);
    }
    list.into()
}

/// Пустой список — прежний путь: байт-в-байт тот же PDF, что без аргумента.
#[wasm_bindgen_test]
fn empty_font_list_keeps_the_plain_export() {
    let plain = doc_converter_pdf_wasm::export_docx_pdf(ONE_PARAGRAPH, JsValue::UNDEFINED)
        .expect("фикстура экспортируется");
    let with_empty = doc_converter_pdf_wasm::export_docx_pdf_with(
        ONE_PARAGRAPH,
        JsValue::UNDEFINED,
        JsValue::UNDEFINED,
        fonts(&[]),
    )
    .expect("пустой список не ломает экспорт");
    assert_eq!(plain, with_empty, "без шрифтов PDF не меняется");
}

/// Зарегистрированная гарнитура доходит до экспортёра: PDF отличается от
/// фолбэка, потому что встраивается второе лицо.
#[wasm_bindgen_test]
fn registered_font_reaches_the_exporter() {
    // Роль Noto играет Carlito Bold: для PDF важно, что лицо семейства
    // встроено, а не форма глифов.
    let bold = doc_converter_render::font::bold_font_bytes();
    let with_font = doc_converter_pdf_wasm::export_docx_pdf_with(
        ARABIC_NOTO,
        JsValue::UNDEFINED,
        JsValue::UNDEFINED,
        fonts(&[("Noto Naskh Arabic", bold)]),
    )
    .expect("документ с гарнитурой экспортируется");
    assert!(with_font.starts_with(b"%PDF"), "файл начинается с %PDF");

    let fallback = doc_converter_pdf_wasm::export_docx_pdf(ARABIC_NOTO, JsValue::UNDEFINED)
        .expect("фолбэк экспортируется");
    assert_ne!(
        with_font, fallback,
        "гарнитура попала в PDF: иначе список шрифтов не дошёл"
    );
}

/// Байты не `Uint8Array` — ошибка с сообщением, а не паника и не тихий пропуск.
#[wasm_bindgen_test]
fn font_bytes_must_be_a_uint8_array() {
    let entry = js_sys::Object::new();
    js_sys::Reflect::set(
        &entry,
        &JsValue::from_str("family"),
        &JsValue::from_str("Broken"),
    )
    .expect("поле family записывается");
    js_sys::Reflect::set(
        &entry,
        &JsValue::from_str("bytes"),
        &JsValue::from_str("nope"),
    )
    .expect("поле bytes записывается");
    let list = js_sys::Array::new();
    list.push(&entry);

    let error = doc_converter_pdf_wasm::export_docx_pdf_with(
        ONE_PARAGRAPH,
        JsValue::UNDEFINED,
        JsValue::UNDEFINED,
        list.into(),
    )
    .expect_err("строка вместо байтов — ошибка");
    let message = error.as_string().unwrap_or_default();
    assert!(message.contains("Uint8Array"), "сообщение: {message}");
}

/// Мусор вместо пакета — ошибка с сообщением для интерфейса, а не паника.
#[wasm_bindgen_test]
fn garbage_is_an_error() {
    let error = doc_converter_pdf_wasm::export_docx_pdf(b"not a docx", JsValue::UNDEFINED)
        .expect_err("мусор не экспортируется");
    let message = error.as_string().unwrap_or_default();
    assert!(!message.is_empty(), "ошибка приходит сообщением");
}
