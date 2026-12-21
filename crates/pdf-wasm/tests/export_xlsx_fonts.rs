#![cfg(target_arch = "wasm32")]

//! Дополнительные гарнитуры XLSX не меняют прежний экспорт, если их не передали.

use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

const TABLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/xlsx/content-table.xlsx"
));

#[wasm_bindgen_test]
fn undefined_and_empty_fonts_keep_sheet_byte_identical() {
    let plain = doc_converter_pdf_wasm::export_pdf(TABLE, 0, JsValue::UNDEFINED)
        .expect("старый путь листа экспортируется");
    for fonts in [JsValue::UNDEFINED, js_sys::Array::new().into()] {
        let actual = doc_converter_pdf_wasm::export_pdf_with_fonts(
            TABLE,
            0,
            JsValue::UNDEFINED,
            JsValue::UNDEFINED,
            fonts,
        )
        .expect("новый путь листа экспортируется");
        assert_eq!(actual, plain, "пустой список изменил PDF листа");
    }
}

#[wasm_bindgen_test]
fn undefined_and_empty_fonts_keep_book_byte_identical() {
    let plain = doc_converter_pdf_wasm::export_pdf_book(TABLE, JsValue::UNDEFINED)
        .expect("старый путь книги экспортируется");
    for fonts in [JsValue::UNDEFINED, js_sys::Array::new().into()] {
        let actual = doc_converter_pdf_wasm::export_pdf_book_with_fonts(
            TABLE,
            JsValue::UNDEFINED,
            JsValue::UNDEFINED,
            fonts,
        )
        .expect("новый путь книги экспортируется");
        assert_eq!(actual, plain, "пустой список изменил PDF книги");
    }
}
