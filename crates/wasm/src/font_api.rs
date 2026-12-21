//! WASM-экспорт сабсетов Carlito для предпросмотра.
//!
//! Painter рисует текст браузерным canvas'ом, и гарнитура в кадре — это имя
//! семейства, которое уезжает в `ctx.font` (`painter/state.rs::font_css`).
//! Пока в области видимости воркера нет `FontFace` с этим именем, браузер
//! подставляет своё семейство, и ширины строк предпросмотра расходятся с
//! метриками раскладки и с PDF (там встроены те же сабсеты, `font.rs`).
//! Отсюда экспорт: байты уходят копией в JS, который регистрирует их как
//! `FontFace` ровно под именем кадра — `Carlito`.

use std::cell::RefCell;

use wasm_bindgen::prelude::*;

use doc_converter_render::font;
use doc_converter_render::font::{is_valid_font, FontRegistry};

thread_local! {
    /// Семейства, зарегистрированные до открытия XLSX: `(имя, байты)`.
    /// Повторное имя без учёта регистра заменяет байты, порядок остаётся первым.
    static PENDING_FONTS: RefCell<Vec<(String, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

/// Байты сабсета Carlito для лица `face` — копией в JS.
///
/// Номера лиц повторяют порядок аксессоров [`font`]: 0 — regular, 1 — bold,
/// 2 — italic, 3 — bold-italic. Копия, а не вью в память wasm: `Uint8Array`
/// остаётся жить после возврата, а линейная память может вырасти и переехать.
///
/// # Errors
///
/// `face` вне `0..=3`: неизвестный номер молча означал бы не тот сабсет, а
/// расхождение шрифта — тихое, поэтому это ошибка с английским сообщением.
#[wasm_bindgen]
pub fn font_bytes(face: u32) -> Result<js_sys::Uint8Array, JsValue> {
    let bytes = match face {
        0 => font::default_font_bytes(),
        1 => font::bold_font_bytes(),
        2 => font::italic_font_bytes(),
        3 => font::bold_italic_font_bytes(),
        _ => {
            return Err(JsValue::from_str(&format!(
                "font face {face} is out of range: expected 0 (regular), 1 (bold), 2 (italic) \
                 or 3 (bold-italic)"
            )))
        }
    };
    Ok(js_sys::Uint8Array::from(bytes))
}

/// Зарегистрировать TTF/OTF под именем семейства XLSX.
///
/// При открытой книге лицо попадает в её реестр сразу, а кадр и layout-кэши
/// инвалидируются. До открытия запись копится и применяется к свежему реестру
/// первой следующей успешно разобранной книги. Перераскладка описания листов —
/// отдельным вызовом [`xlsx_relayout`], чтобы несколько лиц грузились пачкой.
///
/// # Errors
/// Если имя после `trim` пусто или байты не являются TTF/OTF.
#[wasm_bindgen]
pub fn register_font_family(family: String, bytes: Vec<u8>) -> Result<(), JsValue> {
    if !is_valid_font(&bytes) {
        return Err(JsValue::from_str("invalid font data: not a TTF/OTF font"));
    }
    let family = family.trim().to_owned();
    if family.is_empty() {
        return Err(JsValue::from_str("font family name is empty"));
    }

    let applied = crate::xlsx_api::with_open_fonts(|fonts| {
        fonts
            .register_family(&family, bytes.clone())
            .map(|_| ())
            .map_err(|err| JsValue::from_str(&err.to_string()))
    });
    if let Some(result) = applied {
        if result.is_ok() {
            crate::xlsx_api::invalidate_font_caches();
        }
        return result;
    }

    PENDING_FONTS.with(|pending| {
        let mut pending = pending.borrow_mut();
        match pending
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(&family))
        {
            Some(entry) => entry.1 = bytes,
            None => pending.push((family, bytes)),
        }
    });
    Ok(())
}

/// Семейства, названные открытой книгой, но отсутствующие в её реестре.
///
/// Встроенные Carlito и Calibri закрыты сразу; список стабилен по порядку
/// первого вхождения и не содержит повторов без учёта регистра.
///
/// # Errors
/// Если книга не открыта.
#[wasm_bindgen]
pub fn xlsx_missing_fonts() -> Result<JsValue, JsValue> {
    crate::xlsx_api::with_open(|open| {
        let missing =
            doc_converter_xlsx::missing_fonts(&open.book, |family| open.fonts.has_family(family));
        serde_wasm_bindgen::to_value(&missing).map_err(crate::xlsx_api::to_js)
    })
    .unwrap_or_else(|| Err(JsValue::from_str("no workbook is open")))
}

/// Все семейства в переданном XLSX без открытия, layout и глобального `DOC`.
///
/// Учитываются обычная таблица шрифтов и conditional DXF. Вызов не меняет
/// `xlsx_is_open` и не читает реестр уже открытой книги.
///
/// # Errors
/// Если байты не являются валидным OOXML/XLSX-пакетом.
#[wasm_bindgen]
pub fn xlsx_font_families(bytes: Vec<u8>) -> Result<JsValue, JsValue> {
    let book = doc_converter_xlsx::open(bytes).map_err(crate::xlsx_api::to_js)?;
    let families = doc_converter_xlsx::font_families(&book);
    serde_wasm_bindgen::to_value(&families).map_err(crate::xlsx_api::to_js)
}

/// Пересчитать описание листов после регистрации одного или нескольких лиц.
///
/// Ответ имеет ту же форму `sheets`, что и `xlsx_open`. Кэши уже очищены при
/// регистрации; повторная очистка здесь делает явную перераскладку безопасной
/// и после будущих изменений метрических входов.
///
/// # Errors
/// Если книга не открыта.
#[wasm_bindgen]
pub fn xlsx_relayout() -> Result<JsValue, JsValue> {
    crate::xlsx_api::with_open(|open| {
        crate::xlsx_api::invalidate_font_caches();
        serde_wasm_bindgen::to_value(&crate::xlsx_api::sheet_infos(&open.book))
            .map_err(crate::xlsx_api::to_js)
    })
    .unwrap_or_else(|| Err(JsValue::from_str("no workbook is open")))
}

/// Снимок дополнительных гарнитур открытой книги: `{ family, bytes }`.
///
/// `bytes` — независимый `Uint8Array`; Carlito по умолчанию в список не входит.
/// Без открытой книги возвращается пустой массив.
#[wasm_bindgen]
pub fn xlsx_fonts() -> js_sys::Array {
    let list = js_sys::Array::new();
    let Some(families) = crate::xlsx_api::with_open_fonts(|fonts| {
        fonts
            .extra_families()
            .into_iter()
            .map(|(family, bytes)| (family.to_owned(), bytes.to_vec()))
            .collect::<Vec<_>>()
    }) else {
        return list;
    };
    for (family, bytes) in families {
        let entry = js_sys::Object::new();
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("family"),
            &JsValue::from_str(&family),
        );
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("bytes"),
            &js_sys::Uint8Array::from(bytes.as_slice()),
        );
        list.push(&entry);
    }
    list
}

/// Перелить ожидающие лица в свежий реестр нового открытия и очистить список.
/// Байты уже проверены в [`register_font_family`].
pub(crate) fn apply_pending(fonts: &mut FontRegistry) {
    PENDING_FONTS.with(|pending| {
        for (family, bytes) in pending.borrow_mut().drain(..) {
            let _ = fonts.register_family(&family, bytes);
        }
    });
}
