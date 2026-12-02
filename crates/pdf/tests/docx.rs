//! Сквозные проверки: документ DOCX → PDF.
//!
//! Фикстуры — те же из `test-fixtures/docx`, что читает `crates/docx`. Проверки
//! структурные: файл разбирается `lopdf`, размер страницы берётся из
//! `/MediaBox`, текст — из потока содержимого по карте `ToUnicode` (те же
//! приёмы, что у XLSX-тестов, `tests/export.rs`).
//!
//! Эталонные числа берутся у самой раскладки (`layout_document`): PDF обязан
//! повторить её страницы один в один, а не совпасть с числами, вписанными в
//! тест. Исключение — проверки геометрии: там рядом стоят размеры,
//! посчитанные в тесте руками, иначе `layout_document` и экспорт могли бы
//! разойтись одинаково и тест этого не заметил бы.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use doc_converter_docx::layout::{layout_document, LayoutItem, LayoutOptions, PageLayout};
use doc_converter_docx::{BlockItem, Document, Inline, Margins, PageSize, Toggle, Twips};
use doc_converter_pdf::{PdfExporter, PdfOptions};
use doc_converter_render::font::{FontRegistry, DEFAULT_FONT_CACHE};
use lopdf::Document as Pdf;

/// Пикселей раскладки в точке PDF: 96 dpi против 72 dpi.
const PX_PER_POINT: f32 = 96.0 / 72.0;
/// Допуск сверки размера страницы, точки (приёмка спринта — 1 pt).
const SIZE_TOLERANCE_PT: f32 = 1.0;

/// Путь к фикстуре в `test-fixtures/docx`.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../test-fixtures/docx")
        .join(name)
}

/// Открыть фикстуру; её отсутствие роняет тест, а не пропускает его.
fn document(name: &str) -> Document {
    let path = fixture(name);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    doc_converter_docx::open(bytes).unwrap_or_else(|e| panic!("{name} не открылся: {e}"))
}

/// Разложить документ так же, как это сделает экспорт.
fn layout(doc: &Document) -> PageLayout {
    layout_document(
        doc,
        &LayoutOptions::default(),
        &mut FontRegistry::new(DEFAULT_FONT_CACHE),
    )
    .expect("раскладка собирается")
}

/// Экспортировать документ настройками по умолчанию.
fn export(doc: &Document) -> Vec<u8> {
    PdfExporter::new(PdfOptions::default())
        .export_docx(doc)
        .expect("документ экспортируется")
}

/// Размер страницы `id` в точках: ширина и высота `/MediaBox`.
fn page_size(pdf: &Pdf, id: lopdf::ObjectId) -> (f32, f32) {
    let page = pdf.get_dictionary(id).expect("словарь страницы");
    let media = page
        .get(b"MediaBox")
        .expect("/MediaBox")
        .as_array()
        .expect("/MediaBox — массив");
    let value = |i: usize| media[i].as_float().expect("число");
    (value(2) - value(0), value(3) - value(1))
}

/// Размеры страниц PDF по порядку номеров.
fn page_sizes(bytes: &[u8]) -> Vec<(f32, f32)> {
    let pdf = Pdf::load_mem(bytes).expect("PDF разбирается lopdf");
    pdf.get_pages()
        .values()
        .map(|&id| page_size(&pdf, id))
        .collect()
}

/// Сверка: страницы PDF повторяют страницы раскладки — число и размеры.
fn assert_pages_match_layout(name: &str, layout: &PageLayout, bytes: &[u8]) {
    let sizes = page_sizes(bytes);
    assert_eq!(
        sizes.len(),
        layout.pages.len(),
        "{name}: число страниц PDF против раскладки"
    );
    for (index, (size, page)) in sizes.iter().zip(&layout.pages).enumerate() {
        let expected = (page.width / PX_PER_POINT, page.height / PX_PER_POINT);
        assert!(
            (size.0 - expected.0).abs() <= SIZE_TOLERANCE_PT
                && (size.1 - expected.1).abs() <= SIZE_TOLERANCE_PT,
            "{name}: страница {index}: PDF {size:?} против раскладки {expected:?} pt"
        );
    }
}

/// Текст страницы `index` (с нуля), восстановленный картами `ToUnicode`.
fn page_text(bytes: &[u8], index: usize) -> String {
    let pdf = Pdf::load_mem(bytes).expect("PDF разбирается lopdf");
    let pages = pdf.get_pages();
    let id = *pages
        .values()
        .nth(index)
        .unwrap_or_else(|| panic!("страницы {index} нет"));
    text_runs(&pdf, id)
        .into_iter()
        .map(|(_, run)| run)
        .collect()
}

/// Карта `ToUnicode` каждого шрифта страницы: имя ресурса → «код → символ».
///
/// Скопировано из `tests/export.rs`: шрифтов у страницы может быть несколько
/// (regular и полужирный), поэтому карты берутся по именам ресурсов, а не
/// одна первая.
fn page_cmaps(pdf: &Pdf, page: lopdf::ObjectId) -> HashMap<String, HashMap<u16, char>> {
    let mut cmaps = HashMap::new();
    for (name, font) in pdf.get_page_fonts(page).expect("шрифты страницы") {
        let Ok(to_unicode) = font.get(b"ToUnicode") else {
            continue;
        };
        let Ok(id) = to_unicode.as_reference() else {
            continue;
        };
        let Ok(stream) = pdf.get_object(id).and_then(lopdf::Object::as_stream) else {
            continue;
        };
        let Ok(content) = stream.get_plain_content() else {
            continue;
        };
        cmaps.insert(
            String::from_utf8_lossy(&name).into_owned(),
            parse_bfchar(&String::from_utf8_lossy(&content)),
        );
    }
    cmaps
}

/// Пары «код в потоке → символ Unicode» из `beginbfchar`-секции CMap.
fn parse_bfchar(cmap: &str) -> HashMap<u16, char> {
    let mut map = HashMap::new();
    let mut inside = false;
    for line in cmap.lines() {
        let line = line.trim();
        if line.ends_with("beginbfchar") {
            inside = true;
        } else if line == "endbfchar" {
            inside = false;
        } else if inside {
            let Some((source, target)) = line.split_once(' ') else {
                continue;
            };
            let code = u16::from_str_radix(source.trim_matches(['<', '>']), 16);
            let value = u16::from_str_radix(target.trim_matches(['<', '>']), 16);
            if let (Ok(code), Ok(value)) = (code, value) {
                if let Some(ch) = char::from_u32(u32::from(value)) {
                    map.insert(code, ch);
                }
            }
        }
    }
    map
}

/// Прогон текста в потоке содержимого: имя ресурса шрифта и строка.
fn text_runs(pdf: &Pdf, page: lopdf::ObjectId) -> Vec<(String, String)> {
    let cmaps = page_cmaps(pdf, page);
    let content = pdf.get_page_content(page);
    let text = String::from_utf8_lossy(&content);

    // Операторы `Tf`/`Tj` идут в потоке по порядку; в hex-строке ни `T`, ни
    // `j` встретиться не могут (это не hex-цифры), поэтому слияние позиций
    // токенов даёт настоящую последовательность прогонов.
    let mut events: Vec<(usize, &str)> = Vec::new();
    events.extend(text.match_indices("Tf"));
    events.extend(text.match_indices("Tj"));
    events.sort_by_key(|(at, _)| *at);

    let mut runs = Vec::new();
    let mut font = String::new();
    for (at, token) in events {
        if token == "Tf" {
            if let Some(slash) = text[..at].rfind('/') {
                font = text[slash + 1..at]
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
            }
            continue;
        }
        let Some(open) = text[..at].rfind('<') else {
            continue;
        };
        let Some(close) = text[open..at].find('>') else {
            continue;
        };
        let hex = &text[open + 1..open + close];
        let mut decoded = String::new();
        for pair in hex.as_bytes().chunks(4) {
            let Ok(code) = u16::from_str_radix(&String::from_utf8_lossy(pair), 16) else {
                continue;
            };
            if let Some(ch) = cmaps.get(&font).and_then(|map| map.get(&code)) {
                decoded.push(*ch);
            }
        }
        runs.push((font.clone(), decoded));
    }
    runs
}

/// Есть ли на страницах элемент `Float` — проверка, что фикстура задевает шов.
fn has_float(layout: &PageLayout) -> bool {
    layout.pages.iter().any(|page| {
        page.items
            .iter()
            .any(|item| matches!(item, LayoutItem::Float(_)))
    })
}

/// Число страниц, размер страницы и текст на трёх фикстурах разной геометрии.
///
/// `sections.docx` — единственная фикстура с двумя секциями: книжная и
/// альбомная страницы в одном документе.
#[test]
fn pages_repeat_layout_geometry() {
    for name in [
        "simple/multiple_paragraphs_0.docx",
        "edge_cases/multilingual.docx",
        "basic/sections.docx",
    ] {
        let doc = document(name);
        let layout = layout(&doc);
        let bytes = export(&doc);
        assert_pages_match_layout(name, &layout, &bytes);
    }
}

/// Альбомная секция не разворачивается обратно: у страниц свои ширина и высота.
#[test]
fn landscape_page_keeps_its_orientation() {
    let doc = document("basic/sections.docx");
    let layout = layout(&doc);
    let sizes = page_sizes(&export(&doc));

    let portrait = [595.28, 841.89];
    let landscape = [841.89, 595.28];
    let close = |size: (f32, f32), expected: [f32; 2]| {
        (size.0 - expected[0]).abs() <= SIZE_TOLERANCE_PT
            && (size.1 - expected[1]).abs() <= SIZE_TOLERANCE_PT
    };
    let orient = |size: (f32, f32)| {
        if size.0 > size.1 {
            "landscape"
        } else {
            "portrait"
        }
    };
    let kinds: Vec<&str> = sizes.iter().map(|&size| orient(size)).collect();

    assert!(
        kinds.contains(&"portrait") && kinds.contains(&"landscape"),
        "в фикстуре обе ориентации: {kinds:?}"
    );
    for size in sizes {
        assert!(
            close(size, portrait) || close(size, landscape),
            "страница {size:?} не совпала ни с A4 книжной, ни с альбомной"
        );
    }
    assert_pages_match_layout("basic/sections.docx", &layout, &export(&doc));
}

/// Альбомная секция посреди документа: страницы берут геометрию своей секции.
///
/// У `sections.docx` альбомная секция последняя, и ошибки «геометрия секции
/// залипает на весь документ» на ней не видно: книжных страниц после альбомной
/// нет. Здесь тот же материал фикстуры укладывается в «книжная → альбомная →
/// книжная»: так выглядят реальные документы с альбомными вставками (например,
/// широкими таблицами), и книжные страницы после вставки обязаны остаться
/// книжными.
#[test]
fn a_landscape_section_does_not_capture_its_neighbours() {
    /// A4 в пикселях раскладки: twips / 15 (96 dpi против 1440 twips в дюйме).
    const A4_W_PX: f32 = 11_906.0 / 15.0;
    const A4_H_PX: f32 = 16_838.0 / 15.0;

    let mut doc = document("basic/sections.docx");
    let portrait = doc.body.sections[0].clone();
    let landscape = doc.body.sections[1].clone();
    let paragraphs: Vec<_> = doc
        .body
        .items
        .iter()
        .filter_map(|item| match item {
            BlockItem::Paragraph(paragraph) => Some(paragraph.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(paragraphs.len(), 2, "в фикстуре два абзаца с текстом");

    // Абзац, которым кончается секция, остаётся в ней же, а следующий абзац
    // открывает уже новую секцию (`collect_sections` в `document.rs`).
    let mut first_break = paragraphs[0].clone();
    first_break.section_break = Some(Box::new(portrait.properties.clone()));
    let mut second_break = paragraphs[1].clone();
    second_break.section_break = Some(Box::new(landscape.properties.clone()));

    doc.body.items = vec![
        BlockItem::Paragraph(first_break),
        BlockItem::Paragraph(paragraphs[1].clone()),
        BlockItem::Paragraph(second_break),
        BlockItem::Paragraph(paragraphs[0].clone()),
        BlockItem::SectPr(portrait.properties.clone()),
    ];
    let portrait_again = portrait.clone();
    doc.body.sections = vec![portrait, landscape, portrait_again];

    let layout = layout(&doc);
    let bytes = export(&doc);
    let sizes = page_sizes(&bytes);

    // Альбомная страница — те же стороны, что у книжной, но в обратном порядке:
    // так их и переставляет сам OOXML-производитель, `w:orient` раскладка не
    // читает (см. `page_for` в `crates/docx/src/layout/pagination.rs`).
    let expected = [(A4_W_PX, A4_H_PX), (A4_H_PX, A4_W_PX), (A4_W_PX, A4_H_PX)];
    assert_eq!(sizes.len(), expected.len(), "трём секциям — три страницы");
    for (index, want) in expected.into_iter().enumerate() {
        let page = &layout.pages[index];
        assert!(
            (page.width - want.0).abs() < 0.01 && (page.height - want.1).abs() < 0.01,
            "страница {index}: раскладка {}x{} вместо {want:?} px",
            page.width,
            page.height
        );
        let got = sizes[index];
        assert!(
            (got.0 - want.0 / PX_PER_POINT).abs() <= SIZE_TOLERANCE_PT
                && (got.1 - want.1 / PX_PER_POINT).abs() <= SIZE_TOLERANCE_PT,
            "страница {index}: PDF {got:?} вместо {want:?} px — геометрия не из своей секции"
        );
    }
    assert_pages_match_layout(
        "sections.docx (книжная → альбомная → книжная)",
        &layout,
        &bytes,
    );
}

/// Размер и поля секции из документа доезжают до страницы PDF.
///
/// Геометрия задаётся прямо в модели (Letter вместо A4 и поля в дюйм): третья
/// фикстура «разной геометрии» из набора — с другими полями, которых больше
/// нет ни у одной.
#[test]
fn custom_page_size_and_margins_reach_the_page() {
    const LETTER: (i32, i32) = (12_240, 15_840);
    const MARGIN_TWIPS: i32 = 1_440;

    let mut doc = document("edge_cases/multilingual.docx");
    let section = doc
        .body
        .sections
        .first_mut()
        .expect("у фикстуры есть секция");
    let size = PageSize {
        width: Twips::new(LETTER.0),
        height: Twips::new(LETTER.1),
    };
    let margins = Margins {
        top: Twips::new(MARGIN_TWIPS),
        right: Twips::new(MARGIN_TWIPS),
        bottom: Twips::new(MARGIN_TWIPS),
        left: Twips::new(MARGIN_TWIPS),
        header: Some(Twips::new(720)),
        footer: Some(Twips::new(720)),
        gutter: None,
    };
    section.page_size = size.clone();
    section.properties.page_size = size;
    // Полосу набора раскладка берёт из `Section::margins`, но и сырые свойства
    // держим в согласии: так их заполняет и сам парсер.
    section.margins = margins.clone();
    section.properties.margins = margins;

    let layout = layout(&doc);
    let bytes = export(&doc);
    let sizes = page_sizes(&bytes);

    // Letter: 12240 × 15840 twips = 816 × 1056 px = 612 × 792 pt.
    assert_eq!(sizes.len(), 1, "три абзаца — одна страница");
    assert!(
        (sizes[0].0 - 612.0).abs() <= SIZE_TOLERANCE_PT
            && (sizes[0].1 - 792.0).abs() <= SIZE_TOLERANCE_PT,
        "страница {:?} вместо Letter 612 × 792 pt",
        sizes[0]
    );
    // Поля доехали до раскладки: 1440 twips = 96 px.
    let margins = layout.pages[0].margins;
    assert!(
        (margins.left - 96.0).abs() < 0.5 && (margins.top - 96.0).abs() < 0.5,
        "поля раскладки {margins:?} вместо 96 px"
    );
    assert_pages_match_layout("multilingual (Letter)", &layout, &bytes);
}

/// Текст абзаца действительно попадает в PDF, включая кириллицу.
#[test]
fn paragraph_text_reaches_the_pdf() {
    let doc = document("edge_cases/multilingual.docx");
    let bytes = export(&doc);
    let text = page_text(&bytes, 0);

    for expected in ["English", "Русский"] {
        assert!(
            text.contains(expected),
            "в тексте страницы нет {expected:?}: {text:?}"
        );
    }
}

/// Полужирный абзац выводится своим встроенным шрифтом, обычный — обычным.
///
/// Начертание берётся у отрезка абзаца, поэтому в полужирный переводится целый
/// абзац: раскладка склеивает run'ы с общим кеглем и цветом, и начертание у
/// склеенного отрезка — от первого run'а (`docx::layout::paragraph::segments`).
#[test]
fn bold_paragraph_uses_its_own_font() {
    let mut doc = document("simple/multiple_paragraphs_0.docx");
    let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.first_mut() else {
        panic!("фикстура начинается с абзаца");
    };
    let Some(Inline::Run(run)) = paragraph.runs.first_mut() else {
        panic!("у абзаца есть run");
    };
    run.rpr.b = Some(Toggle::On);

    let bytes = export(&doc);
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let page = *pdf.get_pages().values().next().expect("страница есть");
    let runs = text_runs(&pdf, page);
    let text: String = runs.iter().map(|(_, run)| run.as_str()).collect();
    assert!(
        text.contains("Paragraph 1") && text.contains("Paragraph 2"),
        "в тексте страницы нет обоих абзацев: {text:?}"
    );
    assert!(
        pdf.get_page_fonts(page).expect("шрифты страницы").len() >= 2,
        "полужирный абзац встраивается своим шрифтом"
    );
    let resource = |needle: &str| {
        runs.iter()
            .find(|(_, run)| run.contains(needle))
            .map(|(font, _)| font.clone())
            .unwrap_or_else(|| panic!("строка {needle:?} не найдена"))
    };
    assert_ne!(
        resource("Paragraph 1"),
        resource("Paragraph 2"),
        "полужирный абзац выведен шрифтом обычного"
    );
}

/// Таблица не паникует и не роняет экспорт; текст вокруг неё на месте.
///
/// Содержимое ячеек пока пропускается осознанно (`docx::tables`), поэтому тест
/// и не требует его в PDF: слайс таблиц добавит своё, не правя этот тест.
#[test]
fn table_fixture_exports_without_panic() {
    let doc = document("complex/text_and_table.docx");
    let layout = layout(&doc);
    let bytes = export(&doc);

    assert_pages_match_layout("complex/text_and_table.docx", &layout, &bytes);
    let text = page_text(&bytes, 0);
    for expected in ["Text before", "Text after"] {
        assert!(
            text.contains(expected),
            "в тексте страницы нет {expected:?}: {text:?}"
        );
    }
}

/// Плавающий рисунок не паникует и не роняет экспорт.
#[test]
fn float_fixture_exports_without_panic() {
    let name = "images/anchor_wrap_square.docx";
    let doc = document(name);
    let layout = layout(&doc);

    assert!(
        has_float(&layout),
        "{name}: фикстура без `Float` ничего не проверяет"
    );
    let bytes = export(&doc);
    assert_pages_match_layout(name, &layout, &bytes);
}

/// Ни одна фикстура не роняет экспорт: он либо отдаёт PDF, повторяющий
/// раскладку, либо возвращает ошибку — но не паникует.
#[test]
fn every_fixture_exports_or_fails_without_panic() {
    let mut checked = 0;
    for entry in walk(&fixture("")) {
        let path = entry;
        let name = path
            .strip_prefix(fixture(""))
            .unwrap_or(&path)
            .display()
            .to_string();
        let bytes = std::fs::read(&path).expect("фикстура читается");
        let Ok(doc) = doc_converter_docx::open(bytes) else {
            continue; // битые фикстуры (`broken/`) — не предмет этого слайса
        };
        checked += 1;

        let mut registry = FontRegistry::new(DEFAULT_FONT_CACHE);
        let Ok(layout) = layout_document(&doc, &LayoutOptions::default(), &mut registry) else {
            assert!(
                PdfExporter::new(PdfOptions::default())
                    .export_docx(&doc)
                    .is_err(),
                "{name}: без раскладки экспорт обязан вернуть ошибку"
            );
            continue;
        };
        let bytes = PdfExporter::new(PdfOptions::default())
            .export_docx(&doc)
            .unwrap_or_else(|e| panic!("{name}: экспорт упал: {e}"));
        assert_pages_match_layout(&name, &layout, &bytes);
    }
    assert!(
        checked >= 50,
        "обошли всего {checked} фикстур — проверять нечего"
    );
}

/// Все `*.docx` в каталоге рекурсивно.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files.extend(walk(&path));
        } else if path.extension().is_some_and(|ext| ext == "docx") {
            files.push(path);
        }
    }
    files.sort();
    files
}

// --- Гарнитуры, загруженные вызывающим (`export_docx_with_fonts`) ---

/// Переименовать семейство TTF/OTF в записи `name`.
///
/// PDF называет встроенную программу PostScript-именем из файла, поэтому
/// регистрация под другим именем семейства сама по себе `/BaseFont` не меняет:
/// тесту нужна программа, чьё лицо отличается от Carlito. Меняются записи
/// `FAMILY_NAME` (1), `FULL_FONT_NAME` (4), `POSTSCRIPT_NAME` (6) и
/// `TYPOGRAPHIC_FAMILY` (16) во всех платформах; контрольные суммы таблицы и
/// `head` не трогаются — их пересчитывает `subsetter`, а разбору `skrifa` они
/// не мешают.
fn rename_family(font: &[u8], family: &str, postscript: &str) -> Vec<u8> {
    let mut bytes = font.to_vec();
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let mut name_table = None;
    for record in 0..count {
        let at = 12 + record * 16;
        let tag = &bytes[at..at + 4];
        let offset = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().expect("4 байта"));
        let length = u32::from_be_bytes(bytes[at + 12..at + 16].try_into().expect("4 байта"));
        if tag == b"name" {
            name_table = Some((offset as usize, length as usize));
        }
    }
    let (offset, length) = name_table.expect("у TTF есть таблица name");
    let table = bytes[offset..offset + length].to_vec();
    let string_count = usize::from(u16::from_be_bytes([table[2], table[3]]));
    let storage = usize::from(u16::from_be_bytes([table[4], table[5]]));
    // Подмена строк на месте невозможна (длина другая): собираем новое
    // хранилище и новый массив записей, не меняя порядок и идентификаторы.
    let mut strings = Vec::new();
    let mut rebuilt = Vec::with_capacity(string_count);
    for index in 0..string_count {
        let at = 6 + index * 12;
        let platform = u16::from_be_bytes([table[at], table[at + 1]]);
        let encoding = u16::from_be_bytes([table[at + 2], table[at + 3]]);
        let language = u16::from_be_bytes([table[at + 4], table[at + 5]]);
        let name_id = u16::from_be_bytes([table[at + 6], table[at + 7]]);
        let value_len = usize::from(u16::from_be_bytes([table[at + 8], table[at + 9]]));
        let value_at = storage + usize::from(u16::from_be_bytes([table[at + 10], table[at + 11]]));
        let original = table[value_at..value_at + value_len].to_vec();
        let value = match name_id {
            1 | 4 | 16 => encode_name(platform, family),
            6 => encode_name(platform, postscript),
            _ => original,
        };
        let at = strings.len();
        strings.extend_from_slice(&value);
        rebuilt.push((platform, encoding, language, name_id, value.len(), at));
    }
    let mut table_bytes = Vec::with_capacity(6 + rebuilt.len() * 12 + strings.len());
    table_bytes.extend_from_slice(&0_u16.to_be_bytes());
    table_bytes.extend_from_slice(
        &u16::try_from(rebuilt.len())
            .expect("записей немного")
            .to_be_bytes(),
    );
    table_bytes.extend_from_slice(
        &u16::try_from(6 + rebuilt.len() * 12)
            .expect("заголовок мал")
            .to_be_bytes(),
    );
    for (platform, encoding, language, name_id, len, at) in rebuilt {
        for value in [
            platform,
            encoding,
            language,
            name_id,
            u16::try_from(len).expect("строка короткая"),
            u16::try_from(at).expect("хранилище маленькое"),
        ] {
            table_bytes.extend_from_slice(&value.to_be_bytes());
        }
    }
    table_bytes.extend_from_slice(&strings);

    // Новые строки не обязаны помещаться на место старых, поэтому таблица
    // дописывается в конец файла, а её запись каталога получает новые сдвиг и
    // длину. Контрольные суммы пересчитывает `subsetter` при подрезке.
    let new_offset = bytes.len();
    let new_length = table_bytes.len();
    bytes.extend_from_slice(&table_bytes);
    for record in 0..count {
        let at = 12 + record * 16;
        if &bytes[at..at + 4] == b"name" {
            bytes[at + 8..at + 12].copy_from_slice(
                &u32::try_from(new_offset)
                    .expect("файл маленький")
                    .to_be_bytes(),
            );
            bytes[at + 12..at + 16].copy_from_slice(
                &u32::try_from(new_length)
                    .expect("таблица маленькая")
                    .to_be_bytes(),
            );
        }
    }
    bytes
}

/// Строка записи `name`: Unicode-платформы пишут UTF-16BE, остальные — байты.
fn encode_name(platform: u16, value: &str) -> Vec<u8> {
    if platform == 0 || platform == 3 {
        value.encode_utf16().flat_map(u16::to_be_bytes).collect()
    } else {
        value.as_bytes().to_vec()
    }
}

/// Все имена `/BaseFont` в документе (Type0 и его потомки дают одинаковое).
fn base_fonts(pdf: &Pdf) -> Vec<String> {
    let mut names = Vec::new();
    for object in pdf.objects.values() {
        let Ok(dict) = object.as_dict() else {
            continue;
        };
        let Ok(base) = dict.get(b"BaseFont") else {
            continue;
        };
        if let Ok(name) = base.as_name() {
            names.push(String::from_utf8_lossy(name).into_owned());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Программы `FontFile2` всех встроенных шрифтов — содержимое, не имена.
fn embedded_programs(pdf: &Pdf) -> Vec<Vec<u8>> {
    let mut programs = Vec::new();
    for object in pdf.objects.values() {
        let Ok(dict) = object.as_dict() else {
            continue;
        };
        let Ok(file) = dict.get(b"FontFile2") else {
            continue;
        };
        let id = file.as_reference().expect("FontFile2 — ссылка");
        let stream = pdf
            .get_object(id)
            .and_then(lopdf::Object::as_stream)
            .expect("FontFile2 — поток");
        programs.push(stream.content.clone());
    }
    programs
}

/// Экспорт с дополнительными гарнитурами.
fn export_with(doc: &Document, fonts: &[(String, Vec<u8>)]) -> Vec<u8> {
    PdfExporter::new(PdfOptions::default())
        .export_docx_with_fonts(doc, fonts)
        .expect("документ с гарнитурами экспортируется")
}

/// Назвать первый run первого абзаца гарнитурой `family`.
fn set_first_run_family(doc: &mut Document, family: &str) {
    let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.first_mut() else {
        panic!("фикстура начинается с абзаца");
    };
    let Some(Inline::Run(run)) = paragraph.runs.first_mut() else {
        panic!("у абзаца есть run");
    };
    run.rpr.r_fonts = Some(doc_converter_docx::RFonts {
        ascii: Some(family.to_owned()),
        h_ansi: Some(family.to_owned()),
        cs: Some(family.to_owned()),
        east_asia: None,
        hint: None,
    });
}

#[test]
fn extra_family_is_embedded_and_used_by_its_runs() {
    let mut doc = document("fonts/system_font_fallback.docx");
    set_first_run_family(&mut doc, "Test Family");

    let bold = doc_converter_render::font::bold_font_bytes();
    let custom = rename_family(bold, "Test Family", "TestFamily-Regular");
    let bytes = export_with(&doc, &[("Test Family".to_owned(), custom.clone())]);
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");

    let names = base_fonts(&pdf);
    assert!(
        names
            .iter()
            .any(|name| name.ends_with("+TestFamily-Regular")),
        "программа зарегистрированного семейства встроена: {names:?}"
    );
    assert!(
        names.iter().any(|name| name.ends_with("+Carlito-Regular")),
        "умолчание встроено рядом: {names:?}"
    );

    let page = *pdf.get_pages().values().next().expect("страница есть");
    let runs = text_runs(&pdf, page);
    let fonts = pdf.get_page_fonts(page).expect("шрифты страницы");
    let resource = |needle: &str| {
        let (resource, _) = runs
            .iter()
            .find(|(_, run)| run.contains(needle))
            .unwrap_or_else(|| panic!("строка {needle:?} не найдена"));
        let font = fonts
            .iter()
            .find(|(name, _)| name.as_slice() == resource.as_bytes())
            .map(|(_, font)| *font)
            .expect("ресурс шрифта есть");
        let base = font
            .get(b"BaseFont")
            .and_then(lopdf::Object::as_name)
            .expect("у шрифта есть BaseFont");
        String::from_utf8_lossy(base).into_owned()
    };
    assert!(
        resource("Times New Roman").ends_with("+TestFamily-Regular"),
        "run с зарегистрированной гарнитурой выведен её программой"
    );
    assert!(
        !resource("Wingdings").ends_with("+TestFamily-Regular"),
        "незарегистрированная гарнитура остаётся на умолчании"
    );
}

#[test]
fn two_extra_families_embed_distinct_programs() {
    // Фикстура называет Times New Roman и Wingdings, поэтому семейства
    // подставляются в её первые два абзаца: иначе ни одно из них не встретится
    // на странице и встраивать было бы нечего.
    let mut doc = document("fonts/system_font_fallback.docx");
    for (index, family) in ["Test Family", "Second Family"].into_iter().enumerate() {
        let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.get_mut(index) else {
            panic!("у фикстуры есть абзац {index}");
        };
        let Some(Inline::Run(run)) = paragraph.runs.first_mut() else {
            panic!("у абзаца {index} есть run");
        };
        run.rpr.r_fonts = Some(doc_converter_docx::RFonts {
            ascii: Some(family.to_owned()),
            h_ansi: Some(family.to_owned()),
            cs: Some(family.to_owned()),
            east_asia: None,
            hint: None,
        });
    }
    let regular = doc_converter_render::font::default_font_bytes();
    let bold = doc_converter_render::font::bold_font_bytes();
    let first = rename_family(regular, "Test Family", "TestFamily-Regular");
    let second = rename_family(bold, "Second Family", "SecondFamily-Regular");
    let bytes = export_with(
        &doc,
        &[
            ("Test Family".to_owned(), first),
            ("Second Family".to_owned(), second),
        ],
    );
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let names = base_fonts(&pdf);
    for expected in ["+TestFamily-Regular", "+SecondFamily-Regular"] {
        assert!(
            names.iter().any(|name| name.ends_with(expected)),
            "встроена программа {expected}: {names:?}"
        );
    }
    let programs = embedded_programs(&pdf);
    let unique: std::collections::BTreeSet<&[u8]> = programs.iter().map(Vec::as_slice).collect();
    assert_eq!(
        unique.len(),
        programs.len(),
        "каждая гарнитура встроена своей программой, а не копией Carlito"
    );
}

#[test]
fn unknown_family_still_exports_on_the_default_font() {
    let doc = document("fonts/system_font_fallback.docx");
    let bytes = export(&doc);
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let names = base_fonts(&pdf);
    assert!(
        names.iter().all(|name| name.contains("+Carlito-")),
        "без зарегистрированных шрифтов всё выводится умолчанием: {names:?}"
    );
}

#[test]
fn noto_fixture_embeds_the_registered_arabic_family() {
    // Настоящего Noto в пакете нет (файл лицензионно и размером тяжёлый),
    // поэтому роль гарнитуры играет переименованный Carlito Bold: для PDF
    // важно, что `/BaseFont` называет лицо зарегистрированного семейства, а
    // не умолчание.
    let doc = document("rtl/arabic_noto.docx");
    let bold = doc_converter_render::font::bold_font_bytes();
    let noto = rename_family(bold, "Noto Naskh Arabic", "NotoNaskhArabic-Regular");
    let bytes = export_with(&doc, &[("Noto Naskh Arabic".to_owned(), noto)]);
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let names = base_fonts(&pdf);
    assert!(
        names
            .iter()
            .any(|name| name.ends_with("+NotoNaskhArabic-Regular")),
        "арабская строка встроена своей гарнитурой: {names:?}"
    );
    assert!(
        names.iter().any(|name| name.ends_with("+Carlito-Regular")),
        "умолчание остаётся для остального документа: {names:?}"
    );

    // Та же фикстура без зарегистрированной гарнитуры — фолбэк, а не ошибка.
    let fallback = export(&doc);
    let pdf = Pdf::load_mem(&fallback).expect("PDF фолбэка разбирается lopdf");
    let names = base_fonts(&pdf);
    assert!(
        names.iter().all(|name| name.contains("+Carlito-")),
        "без регистрации Noto строка выводится умолчанием: {names:?}"
    );
}

#[test]
fn cjk_runtime_substitutes_embed_noto_subsets_and_preserve_text() {
    const YAHEI_TEXT: &str = "微软雅黑：简体中文运行时替换。";
    const NSIMSUN_TEXT: &str = "新宋体：另一个中文段落用于字体子集。";

    let doc = document("cjk/runtime_substitutes.docx");
    let font_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/fonts/fonts");
    // Полные CJK-программы остаются вне тестового бинарника: читаем их только
    // на время экспорта, как браузерный runtime, а не через include_bytes.
    let read_font = |name: &str| {
        let path = font_dir.join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let sans = read_font("notosanssc-regular.ttf");
    let serif = read_font("notoserifsc-regular.ttf");
    let smallest_full = sans.len().min(serif.len());

    let bytes = export_with(
        &doc,
        &[
            ("Microsoft YaHei".to_owned(), sans),
            ("NSimSun".to_owned(), serif),
        ],
    );
    let pdf = Pdf::load_mem(&bytes).expect("PDF с CJK-заменителями разбирается lopdf");
    let names = base_fonts(&pdf);
    for expected in ["+NotoSansSC-Regular", "+NotoSerifSC-Regular"] {
        assert!(
            names.iter().any(|name| name.ends_with(expected)),
            "встроена программа {expected}: {names:?}"
        );
    }

    // Текст восстанавливаем через те же ToUnicode-карты, что остальные PDF-
    // проверки: наличие BaseFont само по себе не доказывает верные глифы.
    let text = page_text(&bytes, 0);
    for expected in [YAHEI_TEXT, NSIMSUN_TEXT] {
        assert!(
            text.contains(expected),
            "исходный текст {expected:?} сохранился в PDF: {text:?}"
        );
    }

    let programs = embedded_programs(&pdf);
    assert!(
        programs.len() >= 2,
        "обе CJK-гарнитуры имеют встроенные программы"
    );
    for program in programs {
        assert!(
            program.len() < smallest_full,
            "сабсет {} байт меньше каждой полной CJK-программы ({smallest_full} байт)",
            program.len()
        );
    }
}

#[test]
fn invalid_extra_font_is_an_error() {
    let doc = document("fonts/system_font_fallback.docx");
    let error = PdfExporter::new(PdfOptions::default())
        .export_docx_with_fonts(&doc, &[("Broken".to_owned(), vec![0, 1, 2, 3])])
        .expect_err("битые байты шрифта не должны молча пропускаться");
    assert!(
        error.to_string().contains("invalid font data"),
        "ошибка называет шрифт: {error}"
    );
}
