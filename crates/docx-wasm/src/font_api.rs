//! Шрифты, которых нет в бинарнике: регистрация из JS и перераскладка.
//!
//! В реестр по умолчанию вшит только regular-сабсет Carlito (`include_bytes!`):
//! документ, назвавший другую гарнитуру, до регистрации меряется и рисуется им —
//! ширины и глифы расходятся молча. Вшивать все шрифты мира нельзя (бюджеты
//! `.size-limit.mjs`), поэтому шрифт приходит из сети: JS зовёт
//! [`register_font_family`], затем [`docx_relayout`], и раскладка считается
//! заново уже с настоящим лицом.
//!
//! Реестр шрифтов живёт в `crate::docx_api::OpenDoc` и принадлежит документу:
//! глобальный реестр был бы вторым источником истины и тёк бы между
//! документами. Зарегистрированное до открытия копится в `PENDING_FONTS` и
//! переливается в свежий реестр при открытии — иначе порядок «сначала шрифт,
//! потом документ» терял бы шрифт.

use std::cell::RefCell;

use doc_converter_docx::layout::layout_document_with_cancel_sdt;
use doc_converter_docx::{LayoutError, LayoutOptions};
use doc_converter_render::font::{is_valid_font, FontFaceKey, FontRegistry};
use wasm_bindgen::prelude::*;

thread_local! {
    /// Шрифты, зарегистрированные до открытия документа: `(семейство, лицо,
    /// байты)`.
    ///
    /// Копится, пока `DOC` пуст; [`crate::docx_api::install_document`] переливает
    /// записи в реестр нового документа. Повторная регистрация того же имени
    /// заменяет байты, а не добавляет вторую запись.
    static PENDING_FONTS: RefCell<Vec<(String, FontFaceKey, Vec<u8>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Зарегистрировать шрифт под именем семейства.
///
/// Имя — ровно то, что документ пишет в `w:rFonts` (`ascii`/`hAnsi`/`cs`):
/// по нему [`FontRegistry::resolve_family`] находит лицо, а
/// [`FontRegistry::drawable_family`] отдаёт это же имя кадру, поэтому измерение
/// и картинка не разъезжаются. Регистрация не пересчитывает раскладку сама —
/// за этим [`docx_relayout`]: вызывающий может загрузить несколько шрифтов
/// подряд и перераскладывать один раз.
///
/// Если документ уже открыт, шрифт попадает и в его реестр сразу; если нет —
/// копится до открытия.
///
/// # Errors
/// Если байты — не TTF/OTF: в реестр повреждённый файл не попадает, а
/// вызывающий узнаёт об этом до перераскладки.
#[wasm_bindgen]
pub fn register_font_family(family: String, bytes: Vec<u8>) -> Result<(), JsValue> {
    register_face(family, 400, "normal".to_owned(), bytes)
}

/// Зарегистрировать лицо семейства: regular, полужирное, курсив или оба.
///
/// `weight` — 400 или 700 (иное значение прижимается к ближайшему), `style` —
/// `normal` или `italic`. Семейство одно: все лица делят один `FontId`, поэтому
/// раскладка и картинка выбирают лицо по начертанию прогона, а не по имени.
/// Лицо без своего файла меряется и рисуется regular'ом семейства.
///
/// # Errors
/// Как у [`register_font_family`], плюс неизвестный `style`.
#[wasm_bindgen]
pub fn register_font_face(
    family: String,
    weight: u16,
    style: String,
    bytes: Vec<u8>,
) -> Result<(), JsValue> {
    register_face(family, weight, style, bytes)
}

fn register_face(
    family: String,
    weight: u16,
    style: String,
    bytes: Vec<u8>,
) -> Result<(), JsValue> {
    if !is_valid_font(&bytes) {
        return Err(JsValue::from_str("invalid font data: not a TTF/OTF font"));
    }
    let family = family.trim().to_owned();
    if family.is_empty() {
        return Err(JsValue::from_str("font family name is empty"));
    }
    let style = doc_converter_render::font::FontStyle::parse(&style)
        .ok_or_else(|| JsValue::from_str("font style must be normal or italic"))?;
    let key = FontFaceKey::new(weight, style);
    // Открытый документ получает шрифт сразу: перераскладка читает его реестр,
    // а не ожидающий список.
    let applied = crate::docx_api::with_open_fonts(|fonts| {
        fonts
            .register_face(&family, key, bytes.clone())
            .map(|_| ())
            .map_err(|err| JsValue::from_str(&err.to_string()))
    });
    if let Some(result) = applied {
        return result;
    }
    PENDING_FONTS.with(|pending| {
        let mut pending = pending.borrow_mut();
        // Имя и лицо сравниваются без учёта регистра — так же, как в реестре.
        match pending
            .iter_mut()
            .find(|(name, face, _)| name.eq_ignore_ascii_case(&family) && *face == key)
        {
            Some(entry) => entry.2 = bytes,
            None => pending.push((family, key, bytes)),
        }
    });
    Ok(())
}

/// Зарегистрировать шрифт под путём-именем.
///
/// Тонкая обёртка над [`register_font_family`] для вызывающих, у которых есть
/// только путь к файлу (`/fonts/NotoNaskhArabic-Regular.ttf`), а не имя
/// семейства из документа: путь становится ключом реестра как есть. Документ
/// найдёт шрифт, только если `w:rFonts` называет тот же путь, — поэтому
/// предпочтителен [`register_font_family`].
///
/// # Errors
/// Как у [`register_font_family`].
#[wasm_bindgen]
pub fn register_virtual_font(path: String, bytes: Vec<u8>) -> Result<(), JsValue> {
    register_font_family(path, bytes)
}

/// Семейства, которые документ называет, а реестр не знает.
///
/// Обход модели — `doc_converter_docx::missing_fonts`: тело, колонтитулы,
/// сноски, концевые сноски, комментарии и таблица стилей. Имена возвращаются
/// без повторов, в порядке без учёта регистра; `Carlito` и его синоним
/// `Calibri` в списке не появятся — они в реестре всегда.
///
/// # Errors
/// Если документ не открыт.
#[wasm_bindgen]
pub fn docx_missing_fonts() -> Result<JsValue, JsValue> {
    crate::docx_api::with_open(|open| {
        let missing =
            doc_converter_docx::missing_fonts(&open.document, |name| open.fonts.has_family(name));
        serde_wasm_bindgen::to_value(&missing).map_err(crate::docx_api::to_js)
    })
    .unwrap_or_else(|| Err(JsValue::from_str("no docx document is open")))
}

/// Все семейства, названные в переданном DOCX, без раскладки и реестра шрифтов.
///
/// В отличие от [`docx_missing_fonts`], функция не читает и не меняет открытый
/// документ: она только разбирает `bytes` и обходит модель через
/// [`doc_converter_docx::font_families`]. В список попадают также встроенные и
/// неизвестные семейства — вызывающий сам решает, какие файлы загружать.
///
/// # Errors
/// Если байты не OOXML-пакет, в нём нет `word/document.xml` или разбор упёрся
/// в фатальное нарушение; ошибка разбора форматируется как у публичного API.
#[wasm_bindgen]
pub fn docx_font_families(bytes: Vec<u8>) -> Result<JsValue, JsValue> {
    let document = doc_converter_docx::open(bytes).map_err(crate::docx_api::to_js)?;
    let families = doc_converter_docx::font_families(&document);
    serde_wasm_bindgen::to_value(&families).map_err(crate::docx_api::to_js)
}

/// Перераскладывать открытый документ текущим реестром шрифтов.
///
/// Тот же хвост, что у [`crate::docx_api::docx_set_run_text`]: раскладка
/// считается заново тем же реестром (в нём уже лежат шрифты, пришедшие из
/// [`register_font_family`]) и заменяет готовую. Ответ — размеры страниц: после
/// смены шрифта переносы и число страниц меняются, и стопка на main строится
/// заново.
///
/// # Errors
/// Если документ не открыт; если перераскладка отменена или не собралась.
#[wasm_bindgen]
pub fn docx_relayout() -> Result<JsValue, JsValue> {
    crate::docx_api::with_open(|open| {
        let laid_out = crate::docx_api::cancel_flag(|cancelled| {
            layout_document_with_cancel_sdt(
                &open.document,
                &LayoutOptions::default(),
                &mut open.fonts,
                cancelled,
            )
        });
        // Флаг одноразовый (ADR-0032): попытка раскладки его гасит.
        crate::docx_api::reset_cancel();
        let layout = laid_out.map_err(|e| {
            if matches!(e, LayoutError::Cancelled) {
                JsValue::from_str("[cancelled] operation cancelled")
            } else {
                crate::docx_api::to_js(e)
            }
        })?;
        open.layout = layout;
        serde_wasm_bindgen::to_value(&crate::docx_api::page_infos_of(&open.layout))
            .map_err(crate::docx_api::to_js)
    })
    .unwrap_or_else(|| Err(JsValue::from_str("no docx document is open")))
}

/// Зарегистрированные вызывающим гарнитуры — для экспорта PDF.
///
/// Экспортёр PDF разбирает документ заново в своём модуле и реестра
/// просмотрщика не видит: без этого списка он встроил бы один Carlito, и PDF
/// разошёлся бы с кадром. Нетронутого умолчания в списке нет — у экспортёра
/// оно своё; явно заменённое умолчание (системная подстановка) входит одной
/// записью под каноническим именем.
///
/// Ответ — массив `{ family, weight, style, bytes }`, `bytes` — `Uint8Array`;
/// пустой массив,
/// если документ не открыт или дополнительных шрифтов нет.
#[wasm_bindgen]
pub fn docx_fonts() -> js_sys::Array {
    let list = js_sys::Array::new();
    let Some(families) = crate::docx_api::with_open_fonts(|fonts| {
        fonts
            .extra_faces()
            .into_iter()
            .map(|(family, key, bytes)| (family.to_owned(), key, bytes.to_vec()))
            .collect::<Vec<_>>()
    }) else {
        return list;
    };
    for (family, key, bytes) in families {
        let entry = js_sys::Object::new();
        // `Reflect::set` не падает на обычном объекте; ошибку глотаем — запись
        // без шрифта всё равно не состоится, а паника в wasm хуже пустого поля.
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("family"),
            &JsValue::from_str(&family),
        );
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("weight"),
            &JsValue::from_f64(f64::from(key.weight)),
        );
        let _ = js_sys::Reflect::set(
            &entry,
            &JsValue::from_str("style"),
            &JsValue::from_str(key.style.as_str()),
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

/// Перелить ожидающие шрифты в реестр нового документа и очистить список.
///
/// Зовётся из [`crate::docx_api::install_document`] до раскладки: шрифт,
/// зарегистрированный до открытия, обязан участвовать в первом же расчёте
/// переносов. Список очищается: реестр принадлежит документу, и следующий
/// документ получит шрифты только те, что зарегистрируют для него, — иначе
/// ожидающие байты жили бы в памяти воркера до его смерти.
///
/// Байты проверены при регистрации, поэтому ошибка здесь — невозможное
/// состояние, и глотать её молча безопасно: документ просто останется на
/// Carlito, а [`docx_missing_fonts`] назовёт семейство снова.
pub(crate) fn apply_pending(fonts: &mut FontRegistry) {
    PENDING_FONTS.with(|pending| {
        for (family, key, bytes) in pending.borrow_mut().drain(..) {
            let _ = fonts.register_face(&family, key, bytes);
        }
    });
}
