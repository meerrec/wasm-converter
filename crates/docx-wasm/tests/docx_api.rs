#![cfg(target_arch = "wasm32")]

//! Проверки wasm-моста DOCX: открытие фикстуры, кадр в ring'е, закрытие.
//!
//! Фикстура вкомпилирована (`include_bytes!`): у теста под wasm нет файловой
//! системы, а путь от `CARGO_MANIFEST_DIR` тот же, что у нативных тестов.

use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

/// Одностраничная фикстура: `w:pgSz` 11906×16838 твипов, то есть A4.
const ONE_PARAGRAPH: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/docx/simple/one_paragraph.docx"
));

#[wasm_bindgen_test]
fn cancel_stops_open_and_worker_stays_healthy() {
    // Флаг, взведённый до открытия, обрывает раскладку на первом блоке (ADR-0032).
    doc_converter_docx_wasm::docx_api::set_cancel(true);
    let err = doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect_err("взведённый флаг отменяет открытие");
    assert!(
        err.as_string()
            .is_some_and(|m| m.starts_with("[cancelled]")),
        "ошибка: {err:?}"
    );

    // Отмена не портит состояние: снятый флаг возвращает обычное открытие.
    doc_converter_docx_wasm::docx_api::set_cancel(false);
    let pages = doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect("после снятия флага открытие проходит");
    assert!(pages.is_array(), "ответ — массив страниц");
}

/// Фикстура с рисунком: у неё в модели есть хотя бы одна медиачасть.
const INLINE_IMAGE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/docx/images/inline.docx"
));

/// Размер фикстуры в пикселях раскладки: 1 px = 15 твипов при 96 dpi.
const PAGE_W: f64 = 11906.0 / 15.0;
const PAGE_H: f64 = 16838.0 / 15.0;

/// Ёмкость слота ring'а: кадр страницы много меньше мебибайта.
const SLOT_CAPACITY: u32 = 1 << 20;

/// Зазор между страницами стопки в пикселях раскладки: кадр несёт страницы
/// вокруг окна, и зазор приходит из интерфейса.
const GAP: f32 = 16.0;

/// Окно в том же виде, в каком его шлёт воркер.
fn viewport() -> JsValue {
    let object = js_sys::Object::new();
    let fields = [
        ("scrollX", 0.0),
        ("scrollY", 0.0),
        ("width", 800.0),
        ("height", 600.0),
        ("scale", 2.0),
    ];
    for (name, value) in fields {
        js_sys::Reflect::set(&object, &JsValue::from_str(name), &JsValue::from_f64(value))
            .expect("поле окна записывается");
    }
    object.into()
}

/// Числовое поле ответа; отсутствие поля — ошибка теста, а не ноль.
fn number(value: &JsValue, key: &str) -> f64 {
    js_sys::Reflect::get(value, &JsValue::from_str(key))
        .expect("поле читается")
        .as_f64()
        .unwrap_or_else(|| panic!("{key} — не число"))
}

fn boolean(value: &JsValue, key: &str) -> bool {
    js_sys::Reflect::get(value, &JsValue::from_str(key))
        .expect("поле читается")
        .as_bool()
        .unwrap_or_else(|| panic!("{key} — не bool"))
}

/// Строковое поле ответа; отсутствие поля — ошибка теста, а не пустая строка.
fn string(value: &JsValue, key: &str) -> String {
    js_sys::Reflect::get(value, &JsValue::from_str(key))
        .expect("поле читается")
        .as_string()
        .unwrap_or_else(|| panic!("{key} — не строка"))
}

/// Размеры страниц приходят в пикселях раскладки: по ним интерфейс строит
/// прокрутку, как по размерам листа XLSX.
#[wasm_bindgen_test]
fn open_reports_page_sizes() {
    let pages = doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect("фикстура открывается");
    assert!(doc_converter_docx_wasm::docx_api::docx_is_open());

    let pages = js_sys::Array::from(&pages);
    assert_eq!(pages.length(), 1, "в фикстуре одна страница");

    let page = pages.get(0);
    let width = number(&page, "width");
    let height = number(&page, "height");
    assert!((width - PAGE_W).abs() < 0.01, "ширина страницы: {width}");
    assert!((height - PAGE_H).abs() < 0.01, "высота страницы: {height}");

    doc_converter_docx_wasm::docx_api::docx_close();
    assert!(!doc_converter_docx_wasm::docx_api::docx_is_open());
}

/// `docx_open_bytes` — тот же разбор, но байты приезжают `Uint8Array`.
#[wasm_bindgen_test]
fn open_bytes_accepts_a_uint8_array() {
    let pages =
        doc_converter_docx_wasm::docx_api::docx_open_bytes(js_sys::Uint8Array::from(ONE_PARAGRAPH))
            .expect("фикстура открывается");
    assert_eq!(js_sys::Array::from(&pages).length(), 1, "одна страница");
    doc_converter_docx_wasm::docx_api::docx_close();
}

/// Fallback без SAB: байты кадра уезжают в воркер копией.
#[wasm_bindgen_test]
fn build_without_sab_returns_the_frame_bytes() {
    doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect("фикстура открывается");

    let out = js_sys::Uint8Array::new(&vec![0u8; 1_048_576].into());
    let stats =
        doc_converter_docx_wasm::docx_api::docx_build_display_list_into(&out, viewport(), GAP)
            .expect("кадр собирается");
    assert!(boolean(&stats, "written"), "кадр уложился в буфер");
    let bytes = number(&stats, "bytes") as usize;
    assert!(bytes > doc_converter_render::display_list::HEADER_SIZE);
    let frame = &out.to_vec()[..bytes];
    assert_eq!(
        &frame[..4],
        doc_converter_render::display_list::DL_MAGIC.to_le_bytes(),
        "кадр начинается с магии DisplayList"
    );
    doc_converter_render::display_list::DisplayList::from_bytes(frame)
        .expect("кадр декодируется как DisplayList");

    doc_converter_docx_wasm::docx_api::docx_close();
}

/// Кадр ложится в слот ring'а целиком: статистика непустая, а в слоте именно
/// DisplayList, а не мусор.
#[wasm_bindgen_test]
fn builds_a_frame_into_the_sab_slot() {
    doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect("фикстура открывается");

    // SAB аллоцируется здесь, а не через `sab_api` основного модуля: у моста
    // в этом крейте нет доступа к аллокатору, да он и не нужен — ring работает
    // с любым буфером подходящего размера.
    let total = doc_converter_render::sab::HEADER_BYTES + (SLOT_CAPACITY as usize) * 2;
    let sab = js_sys::SharedArrayBuffer::new(total as u32);
    let stats = doc_converter_docx_wasm::docx_api::docx_build_display_list_sab(
        sab.clone(),
        SLOT_CAPACITY,
        viewport(),
        GAP,
    )
    .expect("кадр собирается");

    assert!(boolean(&stats, "written"), "кадр уложился в слот");
    assert!(number(&stats, "cmds") > 0.0, "в кадре есть команды");
    assert!(number(&stats, "buildMs") >= 0.0);

    let ring = doc_converter_render::sab::SabRing::from_sab(sab, SLOT_CAPACITY as usize)
        .expect("ring поверх того же SAB");
    let mut frame = Vec::new();
    assert!(
        ring.copy_current_into(&mut frame).expect("слот читается"),
        "в ring'е лежит кадр"
    );
    assert_eq!(
        &frame[..4],
        doc_converter_render::display_list::DL_MAGIC.to_le_bytes(),
        "в слоте — DisplayList"
    );

    doc_converter_docx_wasm::docx_api::docx_close();
}

/// После закрытия собирать кадр не из чего: мост отвечает ошибкой, а не
/// пустым кадром.
#[wasm_bindgen_test]
fn build_after_close_is_an_error() {
    doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect("фикстура открывается");
    doc_converter_docx_wasm::docx_api::docx_close();

    let out = js_sys::Uint8Array::new(&vec![0u8; 16].into());
    let error =
        doc_converter_docx_wasm::docx_api::docx_build_display_list_into(&out, viewport(), GAP)
            .expect_err("после закрытия кадр не собирается");
    let message = error.as_string().unwrap_or_default();
    assert!(message.contains("no document"), "сообщение: {message}");
}

/// Список картинок несёт id, MIME и длину, а `docx_image_bytes` отдаёт байты
/// ровно этой длины: по ним интерфейс собирает `Blob` и регистрирует битмап.
#[wasm_bindgen_test]
fn images_report_the_media_of_the_document() {
    doc_converter_docx_wasm::docx_api::docx_open(INLINE_IMAGE.to_vec())
        .expect("фикстура открывается");

    let images = js_sys::Array::from(
        &doc_converter_docx_wasm::docx_api::docx_images().expect("список картинок"),
    );
    assert!(images.length() >= 1, "в фикстуре есть рисунок");

    let image = images.get(0);
    let id = number(&image, "id") as u32;
    let mime = string(&image, "mime");
    assert!(mime.starts_with("image/"), "MIME: {mime}");
    let byte_length = number(&image, "byteLength") as u32;
    assert!(byte_length > 0, "длина байтов: {byte_length}");

    let bytes = doc_converter_docx_wasm::docx_api::docx_image_bytes(id).expect("байты картинки");
    assert_eq!(
        bytes.length(),
        byte_length,
        "длина байтов совпадает со списком"
    );

    doc_converter_docx_wasm::docx_api::docx_close();
}

/// После закрытия картинок нет: мост отвечает ошибкой, а не пустым списком, —
/// как и соседние функции.
#[wasm_bindgen_test]
fn images_after_close_are_an_error() {
    doc_converter_docx_wasm::docx_api::docx_open(ONE_PARAGRAPH.to_vec())
        .expect("фикстура открывается");
    doc_converter_docx_wasm::docx_api::docx_close();

    let errors = [
        doc_converter_docx_wasm::docx_api::docx_images().expect_err("после закрытия списка нет"),
        doc_converter_docx_wasm::docx_api::docx_image_bytes(0)
            .expect_err("после закрытия байтов нет"),
    ];
    for error in errors {
        let message = error.as_string().unwrap_or_default();
        assert!(message.contains("no document"), "сообщение: {message}");
    }
}

/// id, которого нет среди прочитанных частей, — ошибка, а не пустой массив:
/// интерфейс пропустит одну картинку и оставит остальные.
#[wasm_bindgen_test]
fn unknown_image_id_is_an_error() {
    doc_converter_docx_wasm::docx_api::docx_open(INLINE_IMAGE.to_vec())
        .expect("фикстура открывается");

    let error = doc_converter_docx_wasm::docx_api::docx_image_bytes(u32::MAX)
        .expect_err("картинки с таким id нет");
    let message = error.as_string().unwrap_or_default();
    assert!(message.contains("does not exist"), "сообщение: {message}");

    doc_converter_docx_wasm::docx_api::docx_close();
}

/// Документ, назвавший семейство, которого нет в движке: арабский прогон с
/// явным `w:rFonts w:cs="Noto Naskh Arabic"`.
const ARABIC_NOTO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/docx/rtl/arabic_noto.docx"
));

/// Байты настоящего TTF для регистрации: сабсет Carlito из `doc-converter-render`.
///
/// Тест проверяет проводку «регистрация → перераскладка → список», а не форму
/// глифов, поэтому годится любой валидный шрифт: под именем `Noto Naskh Arabic`
/// он закрывает семейство, и документ перестаёт его требовать.
const FONT_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../render/src/fonts/carlito-subset.ttf"
));

/// Список недостающих семейств из ответа `docx_missing_fonts`.
fn missing_fonts() -> Vec<String> {
    let value = doc_converter_docx_wasm::font_api::docx_missing_fonts()
        .expect("документ открыт — список есть");
    js_sys::Array::from(&value)
        .iter()
        .map(|item| item.as_string().unwrap_or_default())
        .collect()
}

/// Parse-only запрос находит w:eastAsia и не открывает документ в thread-local DOC.
#[wasm_bindgen_test]
fn font_families_parse_bytes_without_opening_a_document() {
    doc_converter_docx_wasm::docx_api::docx_close();
    let value = doc_converter_docx_wasm::font_api::docx_font_families(ARABIC_NOTO.to_vec())
        .expect("фикстура разбирается без раскладки");
    let families: Vec<String> = js_sys::Array::from(&value)
        .iter()
        .map(|item| item.as_string().unwrap_or_default())
        .collect();

    assert!(families.iter().any(|name| name == "SimSun"), "{families:?}");
    assert_eq!(
        families
            .iter()
            .filter(|name| name.eq_ignore_ascii_case("Noto Naskh Arabic"))
            .count(),
        1,
        "повторы с другим регистром слиты: {families:?}"
    );
    assert!(
        !doc_converter_docx_wasm::docx_api::docx_is_open(),
        "parse-only запрос не должен открывать документ"
    );
}

/// Ошибка разбора возвращается так же, как у остального публичного wasm API.
#[wasm_bindgen_test]
fn font_families_reject_invalid_docx_bytes() {
    let error = doc_converter_docx_wasm::font_api::docx_font_families(b"not a zip".to_vec())
        .expect_err("не OOXML-пакет — ошибка");
    let message = error.as_string().unwrap_or_default();
    assert!(
        message.to_lowercase().contains("zip"),
        "сообщение: {message}"
    );
}

/// Открытие называет семейство, которого нет в реестре, а регистрация шрифта и
/// перераскладка его закрывают.
#[wasm_bindgen_test]
fn registering_a_font_removes_it_from_the_missing_list() {
    doc_converter_docx_wasm::docx_api::docx_open(ARABIC_NOTO.to_vec())
        .expect("фикстура открывается");

    let before = missing_fonts();
    assert!(
        before.iter().any(|name| name == "Noto Naskh Arabic"),
        "семейство названо документом: {before:?}"
    );

    doc_converter_docx_wasm::font_api::register_font_family(
        "Noto Naskh Arabic".to_owned(),
        FONT_BYTES.to_vec(),
    )
    .expect("валидный TTF регистрируется");

    // Регистрация сама раскладку не трогает: список обновляет перераскладка.
    let pages = doc_converter_docx_wasm::font_api::docx_relayout().expect("перераскладка проходит");
    assert_eq!(js_sys::Array::from(&pages).length(), 1, "одна страница");

    let after = missing_fonts();
    assert!(
        !after.iter().any(|name| name == "Noto Naskh Arabic"),
        "семейство закрыто: {after:?}"
    );

    doc_converter_docx_wasm::docx_api::docx_close();
}

/// Повреждённые байты отвергаются до перераскладки: реестр не получает мусор,
/// а вызывающий узнаёт об ошибке.
#[wasm_bindgen_test]
fn invalid_font_bytes_are_rejected() {
    let error =
        doc_converter_docx_wasm::font_api::register_font_family("Broken".to_owned(), vec![0u8; 32])
            .expect_err("не TTF — ошибка");
    let message = error.as_string().unwrap_or_default();
    assert!(message.contains("invalid font"), "сообщение: {message}");
}

/// Список для экспорта PDF: зарегистрированные семейства с байтами, без
/// умолчания — у экспортёра Carlito свой.
#[wasm_bindgen_test]
fn docx_fonts_lists_registered_families_with_bytes() {
    doc_converter_docx_wasm::docx_api::docx_open(ARABIC_NOTO.to_vec())
        .expect("фикстура открывается");

    // Умолчание в списке не появляется: передавать его байты незачем.
    let empty = doc_converter_docx_wasm::font_api::docx_fonts();
    assert_eq!(empty.length(), 0, "без регистраций список пуст");

    doc_converter_docx_wasm::font_api::register_font_family(
        "Noto Naskh Arabic".to_owned(),
        FONT_BYTES.to_vec(),
    )
    .expect("валидный TTF регистрируется");

    let list = doc_converter_docx_wasm::font_api::docx_fonts();
    assert_eq!(list.length(), 1, "одно зарегистрированное семейство");
    let entry = list.get(0);
    let family = js_sys::Reflect::get(&entry, &JsValue::from_str("family"))
        .expect("поле family есть")
        .as_string()
        .expect("family — строка");
    assert_eq!(family, "Noto Naskh Arabic");
    let bytes = js_sys::Reflect::get(&entry, &JsValue::from_str("bytes"))
        .expect("поле bytes есть")
        .dyn_into::<js_sys::Uint8Array>()
        .expect("bytes — Uint8Array");
    assert_eq!(bytes.length() as usize, FONT_BYTES.len(), "байты целиком");

    doc_converter_docx_wasm::docx_api::docx_close();
}

/// Шрифт, зарегистрированный до открытия, участвует в первой же раскладке:
/// документ открывается уже без недостающего семейства.
#[wasm_bindgen_test]
fn font_registered_before_open_applies_to_the_first_layout() {
    doc_converter_docx_wasm::font_api::register_font_family(
        "Noto Naskh Arabic".to_owned(),
        FONT_BYTES.to_vec(),
    )
    .expect("валидный TTF регистрируется");

    doc_converter_docx_wasm::docx_api::docx_open(ARABIC_NOTO.to_vec())
        .expect("фикстура открывается");
    let missing = missing_fonts();
    assert!(
        !missing.iter().any(|name| name == "Noto Naskh Arabic"),
        "ожидающий шрифт применён при открытии: {missing:?}"
    );

    doc_converter_docx_wasm::docx_api::docx_close();
}
