#![cfg(target_arch = "wasm32")]

//! Регистрация дополнительных гарнитур XLSX: parse-only список семейств,
//! перераскладка после загрузки и изоляция реестра между открытиями книги.

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

const WORKBOOK: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/xlsx/styles-font-names.xlsx"
));

/// Для проверки регистрации важна валидность sfnt, а не совпадение глифов с
/// заявленным именем: сабсет Carlito закрывает любое тестовое семейство.
const FONT_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../render/src/fonts/carlito-subset.ttf"
));

fn string_array(value: JsValue) -> Vec<String> {
    js_sys::Array::from(&value)
        .iter()
        .map(|item| item.as_string().expect("элемент массива — строка"))
        .collect()
}

fn missing_fonts() -> Vec<String> {
    let value =
        doc_converter_wasm::font_api::xlsx_missing_fonts().expect("книга открыта — список есть");
    string_array(value)
}

fn registered_families() -> Vec<String> {
    doc_converter_wasm::font_api::xlsx_fonts()
        .iter()
        .map(|entry| {
            js_sys::Reflect::get(&entry, &JsValue::from_str("family"))
                .expect("поле family есть")
                .as_string()
                .expect("family — строка")
        })
        .collect()
}

/// Parse-only запрос собирает обычные и conditional-шрифты, но не открывает книгу.
#[wasm_bindgen_test]
fn font_families_parse_bytes_without_opening_a_workbook() {
    doc_converter_wasm::xlsx_api::xlsx_close();

    let families = string_array(
        doc_converter_wasm::font_api::xlsx_font_families(WORKBOOK.to_vec())
            .expect("фикстура разбирается без раскладки"),
    );
    for expected in [
        "Calibri",
        "Arial",
        "Courier New",
        "Georgia",
        "Times New Roman",
    ] {
        assert!(
            families.iter().any(|family| family == expected),
            "нет семейства {expected}: {families:?}"
        );
    }
    assert!(
        !doc_converter_wasm::xlsx_api::xlsx_is_open(),
        "parse-only запрос не должен открывать книгу"
    );

    doc_converter_wasm::xlsx_api::xlsx_close();
}

/// Не-XLSX отвергается публичным API и не меняет состояние открытия.
#[wasm_bindgen_test]
fn font_families_reject_invalid_xlsx_bytes() {
    doc_converter_wasm::xlsx_api::xlsx_close();

    let error = doc_converter_wasm::font_api::xlsx_font_families(b"not a zip".to_vec())
        .expect_err("не OOXML-пакет — ошибка");
    let message = error.as_string().unwrap_or_default();
    assert!(
        message.to_lowercase().contains("zip"),
        "сообщение: {message}"
    );
    assert!(!doc_converter_wasm::xlsx_api::xlsx_is_open());

    doc_converter_wasm::xlsx_api::xlsx_close();
}

/// Регистрация закрывает недостающее семейство после перераскладки, а экспорт
/// получает то же имя и полные байты шрифта.
#[wasm_bindgen_test]
fn registering_a_font_updates_missing_relayout_and_font_list() {
    doc_converter_wasm::xlsx_api::xlsx_close();
    doc_converter_wasm::xlsx_api::xlsx_open(WORKBOOK.to_vec()).expect("фикстура открывается");

    let before = missing_fonts();
    assert!(
        before.iter().any(|family| family == "Arial"),
        "семейство названо книгой: {before:?}"
    );

    doc_converter_wasm::font_api::register_font_family("Arial".to_owned(), FONT_BYTES.to_vec())
        .expect("валидный TTF регистрируется");

    let sheets = doc_converter_wasm::font_api::xlsx_relayout().expect("перераскладка проходит");
    assert!(js_sys::Array::is_array(&sheets), "ответ — массив листов");
    assert!(
        js_sys::Array::from(&sheets).length() > 0,
        "в книге есть хотя бы один лист"
    );

    let after = missing_fonts();
    assert!(
        !after.iter().any(|family| family == "Arial"),
        "семейство закрыто: {after:?}"
    );

    let fonts = doc_converter_wasm::font_api::xlsx_fonts();
    let entry = fonts
        .iter()
        .find(|entry| {
            js_sys::Reflect::get(entry, &JsValue::from_str("family"))
                .ok()
                .and_then(|family| family.as_string())
                .as_deref()
                == Some("Arial")
        })
        .expect("Arial есть в списке зарегистрированных");
    let bytes = js_sys::Reflect::get(&entry, &JsValue::from_str("bytes"))
        .expect("поле bytes есть")
        .dyn_into::<js_sys::Uint8Array>()
        .expect("bytes — Uint8Array");
    assert_eq!(bytes.to_vec(), FONT_BYTES, "байты переданы целиком");

    doc_converter_wasm::xlsx_api::xlsx_close();
}

/// Повреждённые данные не попадают ни в реестр открытой книги, ни в pending.
#[wasm_bindgen_test]
fn invalid_font_bytes_are_rejected() {
    doc_converter_wasm::xlsx_api::xlsx_close();

    let error = doc_converter_wasm::font_api::register_font_family(
        "Xlsx Test Invalid Bytes".to_owned(),
        vec![0; 32],
    )
    .expect_err("не TTF/OTF — ошибка");
    let message = error.as_string().unwrap_or_default();
    assert!(message.contains("invalid font"), "сообщение: {message}");

    doc_converter_wasm::xlsx_api::xlsx_close();
}

/// Имя проверяется после trim: одни пробельные символы не образуют семейство.
#[wasm_bindgen_test]
fn empty_font_family_name_is_rejected() {
    doc_converter_wasm::xlsx_api::xlsx_close();

    let error =
        doc_converter_wasm::font_api::register_font_family(" \t ".to_owned(), FONT_BYTES.to_vec())
            .expect_err("пустое после trim имя — ошибка");
    let message = error.as_string().unwrap_or_default();
    assert!(
        message.contains("font family name is empty"),
        "сообщение: {message}"
    );

    doc_converter_wasm::xlsx_api::xlsx_close();
}

/// Реестр принадлежит одному открытию: регистрация не протекает в новую книгу.
#[wasm_bindgen_test]
fn registered_font_does_not_survive_reopen() {
    const FAMILY: &str = "Xlsx Test Reopen Isolation";

    doc_converter_wasm::xlsx_api::xlsx_close();
    doc_converter_wasm::xlsx_api::xlsx_open(WORKBOOK.to_vec()).expect("первое открытие проходит");
    doc_converter_wasm::font_api::register_font_family(FAMILY.to_owned(), FONT_BYTES.to_vec())
        .expect("валидный TTF регистрируется");
    assert!(registered_families().iter().any(|family| family == FAMILY));

    doc_converter_wasm::xlsx_api::xlsx_open(WORKBOOK.to_vec())
        .expect("повторное открытие проходит");
    let families = registered_families();
    assert!(
        !families.iter().any(|family| family == FAMILY),
        "реестр предыдущего открытия изолирован: {families:?}"
    );

    doc_converter_wasm::xlsx_api::xlsx_close();
}

/// Pending-регистрация применяется к первому следующему открытию и забирается
/// из очереди: ещё одно открытие начинается уже без этого семейства.
#[wasm_bindgen_test]
fn font_registered_before_open_applies_once_and_is_drained() {
    const FAMILY: &str = "Xlsx Test Pending Once";

    doc_converter_wasm::xlsx_api::xlsx_close();
    doc_converter_wasm::font_api::register_font_family(FAMILY.to_owned(), FONT_BYTES.to_vec())
        .expect("до открытия регистрация становится pending");

    doc_converter_wasm::xlsx_api::xlsx_open(WORKBOOK.to_vec()).expect("первое открытие проходит");
    let families = registered_families();
    assert!(
        families.iter().any(|family| family == FAMILY),
        "pending применён при первом открытии: {families:?}"
    );

    doc_converter_wasm::xlsx_api::xlsx_open(WORKBOOK.to_vec())
        .expect("повторное открытие проходит");
    let families = registered_families();
    assert!(
        !families.iter().any(|family| family == FAMILY),
        "pending drained и не применяется повторно: {families:?}"
    );

    doc_converter_wasm::xlsx_api::xlsx_close();
}
