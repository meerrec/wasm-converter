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
use doc_converter_docx::{
    BlockItem, Color, Document, HalfPoint, Inline, Margins, PageSize, Toggle, Twips, Underline,
};
use doc_converter_pdf::{PdfExporter, PdfOptions};
use doc_converter_render::font::{FontFaceKey, FontRegistry, DEFAULT_FONT_CACHE};
use lopdf::Document as Pdf;
use skrifa::raw::TableProvider;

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

    // Операторы `Tf`/`Tj`/`TJ` идут в потоке по порядку; в hex-строке ни `T`,
    // ни `j`/`J` встретиться не могут (это не hex-цифры), поэтому слияние
    // позиций токенов даёт настоящую последовательность прогонов. `TJ` — то же
    // показ текста, но с числовыми поправками между сегментами: их hex-строки
    // склеиваются в один прогон, числа пропускаются.
    let mut events: Vec<(usize, &str)> = Vec::new();
    events.extend(text.match_indices("Tf"));
    events.extend(text.match_indices("Tj"));
    events.extend(text.match_indices("TJ"));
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
        // До `Tj` — одна hex-строка, до `TJ` — массив `[<…>число<…>…]`.
        let start = if token == "TJ" {
            text[..at].rfind('[').map_or(0, |open| open + 1)
        } else {
            text[..at].rfind('<').unwrap_or(0)
        };
        let segment = &text[start..at];
        let mut decoded = String::new();
        for (open, _) in segment.match_indices('<') {
            let Some(close) = segment[open..].find('>') else {
                continue;
            };
            let hex = &segment[open + 1..open + close];
            for pair in hex.as_bytes().chunks(4) {
                let Ok(code) = u16::from_str_radix(&String::from_utf8_lossy(pair), 16) else {
                    continue;
                };
                if let Some(ch) = cmaps.get(&font).and_then(|map| map.get(&code)) {
                    decoded.push(*ch);
                }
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
fn export_with(doc: &Document, fonts: &[(String, FontFaceKey, Vec<u8>)]) -> Vec<u8> {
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
        ascii_theme: None,
        h_ansi_theme: None,
        east_asia_theme: None,
        cs_theme: None,
    });
}

#[test]
fn underline_emits_one_rule_with_layout_geometry_and_run_color() {
    let mut doc = document("fonts/system_font_fallback.docx");
    let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.first_mut() else {
        panic!("фикстура начинается с абзаца");
    };
    let Some(Inline::Run(run)) = paragraph.runs.first_mut() else {
        panic!("у абзаца есть run");
    };
    run.rpr.u = Some(Underline::Single);
    run.rpr.color = Some(Color::Rgb(0x12_34_56));
    run.rpr.sz = Some(HalfPoint::new(24));

    let laid_out = layout(&doc);
    let first_line = laid_out.pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            LayoutItem::Paragraph {
                rect,
                underline,
                fragments,
                ..
            } => Some((rect, underline, fragments)),
            _ => None,
        })
        .expect("первая строка разложена");
    let (expected_x_px, expected_width_px) = if first_line.2.is_empty() {
        assert!(*first_line.1, "w:u дошёл до строки");
        (first_line.0.x, first_line.0.width)
    } else {
        let underlined: Vec<_> = first_line
            .2
            .iter()
            .filter(|fragment| fragment.underline)
            .collect();
        assert_eq!(
            underlined.len(),
            1,
            "только первый прогон подчёркнут, без линии всей строки"
        );
        (first_line.0.x + underlined[0].x, underlined[0].width)
    };

    let bytes = export(&doc);
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let page = *pdf.get_pages().values().next().expect("страница есть");
    let content = lopdf::content::Content::decode(&pdf.get_page_content(page))
        .expect("операции страницы разбираются");
    fn number(object: &lopdf::Object) -> f32 {
        match object {
            lopdf::Object::Real(value) => *value,
            lopdf::Object::Integer(value) => *value as f32,
            other => panic!("координата не число: {other:?}"),
        }
    }
    #[derive(Debug)]
    struct Stroke {
        from: (f32, f32),
        to: (f32, f32),
        width: f32,
        rgb: Option<(f32, f32, f32)>,
        text_baseline_y: Option<f32>,
    }
    let mut strokes = Vec::new();
    let mut path = Vec::new();
    let mut width = 1.0;
    let mut rgb = None;
    let mut text_baseline_y = None;
    for op in &content.operations {
        match op.operator.as_str() {
            "Td" => text_baseline_y = Some(number(&op.operands[1])),
            "RG" => {
                rgb = Some((
                    number(&op.operands[0]),
                    number(&op.operands[1]),
                    number(&op.operands[2]),
                ));
            }
            "w" => width = number(&op.operands[0]),
            "m" => {
                path.clear();
                path.push((number(&op.operands[0]), number(&op.operands[1])));
            }
            "l" => path.push((number(&op.operands[0]), number(&op.operands[1]))),
            "S" if path.len() == 2 => strokes.push(Stroke {
                from: path[0],
                to: path[1],
                width,
                rgb,
                text_baseline_y,
            }),
            _ => {}
        }
    }

    assert_eq!(
        strokes.len(),
        1,
        "один w:u — одна линия, без дубля line + fragment: {strokes:?}"
    );
    let stroke = &strokes[0];
    let close = |actual: f32, expected: f32| {
        assert!(
            (actual - expected).abs() < 1e-3,
            "{actual} != {expected}: {stroke:?}"
        );
    };
    close(stroke.from.0, expected_x_px / PX_PER_POINT);
    close(stroke.from.1, stroke.to.1);
    close(
        stroke.to.0 - stroke.from.0,
        expected_width_px / PX_PER_POINT,
    );
    close(stroke.width, 0.6);
    close(
        stroke.text_baseline_y.expect("текст перед линией") - stroke.from.1,
        1.2,
    );
    let (red, green, blue) = stroke.rgb.expect("цвет подчёркивания");
    close(red, 0x12 as f32 / 255.0);
    close(green, 0x34 as f32 / 255.0);
    close(blue, 0x56 as f32 / 255.0);
}

#[test]
fn extra_family_is_embedded_and_used_by_its_runs() {
    let mut doc = document("fonts/system_font_fallback.docx");
    set_first_run_family(&mut doc, "Test Family");

    let bold = doc_converter_render::font::bold_font_bytes();
    let custom = rename_family(bold, "Test Family", "TestFamily-Regular");
    let bytes = export_with(
        &doc,
        &[(
            "Test Family".to_owned(),
            FontFaceKey::REGULAR,
            custom.clone(),
        )],
    );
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
            ascii_theme: None,
            h_ansi_theme: None,
            east_asia_theme: None,
            cs_theme: None,
        });
    }
    let regular = doc_converter_render::font::default_font_bytes();
    let bold = doc_converter_render::font::bold_font_bytes();
    let first = rename_family(regular, "Test Family", "TestFamily-Regular");
    let second = rename_family(bold, "Second Family", "SecondFamily-Regular");
    let bytes = export_with(
        &doc,
        &[
            ("Test Family".to_owned(), FontFaceKey::REGULAR, first),
            ("Second Family".to_owned(), FontFaceKey::REGULAR, second),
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

/// Назвать первый run первого абзаца гарнитурой `family` и начертанием.
fn set_first_run_face(doc: &mut Document, family: &str, bold: bool, italic: bool) {
    set_first_run_family(doc, family);
    let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.first_mut() else {
        panic!("фикстура начинается с абзаца");
    };
    let Some(Inline::Run(run)) = paragraph.runs.first_mut() else {
        panic!("у абзаца есть run");
    };
    run.rpr.b = Some(Toggle::On);
    run.rpr.i = Some(Toggle::On);
    if !bold {
        run.rpr.b = Some(Toggle::Off);
    }
    if !italic {
        run.rpr.i = Some(Toggle::Off);
    }
}

#[test]
fn four_faces_of_a_family_embed_their_own_programs() {
    // Лицо выбирается по начертанию прогона: полужирный и курсив — отдельные
    // файлы, а не синтез из regular. Программы переименованы, чтобы
    // `/BaseFont` называл именно то лицо, которое просили.
    let mut doc = document("fonts/system_font_fallback.docx");
    set_first_run_face(&mut doc, "Test Family", true, true);

    let faces = [
        (
            FontFaceKey::REGULAR,
            "TestFamily-Regular",
            doc_converter_render::font::default_font_bytes(),
        ),
        (
            FontFaceKey::new(700, doc_converter_render::font::FontStyle::Normal),
            "TestFamily-Bold",
            doc_converter_render::font::bold_font_bytes(),
        ),
        (
            FontFaceKey::new(400, doc_converter_render::font::FontStyle::Italic),
            "TestFamily-Italic",
            doc_converter_render::font::italic_font_bytes(),
        ),
        (
            FontFaceKey::new(700, doc_converter_render::font::FontStyle::Italic),
            "TestFamily-BoldItalic",
            doc_converter_render::font::bold_italic_font_bytes(),
        ),
    ];
    let fonts: Vec<(String, FontFaceKey, Vec<u8>)> = faces
        .iter()
        .map(|(key, postscript, bytes)| {
            (
                "Test Family".to_owned(),
                *key,
                rename_family(bytes, "Test Family", postscript),
            )
        })
        .collect();
    let bytes = export_with(&doc, &fonts);
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let names = base_fonts(&pdf);
    assert!(
        names
            .iter()
            .any(|name| name.ends_with("+TestFamily-BoldItalic")),
        "полужирный курсив встроен своим файлом: {names:?}"
    );

    // Прогон с `w:b`/`w:i` ссылается на ресурс именно этого лица.
    let page = *pdf.get_pages().values().next().expect("страница есть");
    let runs = text_runs(&pdf, page);
    let page_fonts = pdf.get_page_fonts(page).expect("шрифты страницы");
    let (resource, _) = runs
        .iter()
        .find(|(_, run)| run.contains("Times New Roman"))
        .expect("строка первого абзаца есть");
    let font = page_fonts
        .iter()
        .find(|(name, _)| name.as_slice() == resource.as_bytes())
        .map(|(_, font)| *font)
        .expect("ресурс шрифта есть");
    let base = font
        .get(b"BaseFont")
        .and_then(lopdf::Object::as_name)
        .expect("у шрифта есть BaseFont");
    assert!(
        String::from_utf8_lossy(base).ends_with("+TestFamily-BoldItalic"),
        "полужирный курсив выведен своим лицом"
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
    let bytes = export_with(
        &doc,
        &[("Noto Naskh Arabic".to_owned(), FontFaceKey::REGULAR, noto)],
    );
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
            ("Microsoft YaHei".to_owned(), FontFaceKey::REGULAR, sans),
            ("NSimSun".to_owned(), FontFaceKey::REGULAR, serif),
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
        .export_docx_with_fonts(
            &doc,
            &[("Broken".to_owned(), FontFaceKey::REGULAR, vec![0, 1, 2, 3])],
        )
        .expect_err("битые байты шрифта не должны молча пропускаться");
    assert!(
        error.to_string().contains("invalid font data"),
        "ошибка называет шрифт: {error}"
    );
}

/// `kern`-таблица лица превращается в числовые поправки `TJ`, как у LibreOffice.
///
/// Тестовый шрифт — Carlito с дописанной `kern`-таблицей формата 0, где одна
/// пара: первые два глифа строки. Поправка в потоке обязана быть ровно
/// `-value * 1000 / upem`; GPOS у такого шрифта не читается (есть `kern`),
/// поэтому число не смешано с другими поправками.
#[test]
fn kern_pairs_become_tj_offsets_without_changing_text() {
    let mut doc = document("fonts/system_font_fallback.docx");
    set_first_run_family(&mut doc, "Kerned Family");
    // Кернинг пар в OOXML включается `w:kern`: без него LibreOffice ставит знаки
    // без поправок. Здесь порог 1 полупункт (0,5 pt), кегль абзаца больше.
    let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.first_mut() else {
        panic!("фикстура начинается с абзаца");
    };
    let Some(Inline::Run(run)) = paragraph.runs.first_mut() else {
        panic!("у абзаца есть run");
    };
    run.rpr
        .unknown
        .push(("kern".to_owned(), "<w:kern w:val=\"1\"/>".to_owned()));
    let base = doc_converter_render::font::default_font_bytes();
    let font = skrifa::FontRef::new(base).expect("Carlito разбирается");
    let upem = f32::from(font.head().expect("head есть").units_per_em());
    let text = first_paragraph_text(&doc);
    let charmap = skrifa::MetadataProvider::charmap(&font);
    let glyphs: Vec<u16> = text
        .chars()
        .take(2)
        .map(|ch| u16::try_from(charmap.map(ch).expect("глиф есть").to_u32()).expect("gid в u16"))
        .collect();
    assert_eq!(glyphs.len(), 2, "в первом абзаце есть хотя бы два знака");
    let kern_value: i16 = -82;
    let renamed = rename_family(base, "Kerned Family", "KernedFamily-Regular");
    let kerned_bytes = with_kern_table(&renamed, &[(glyphs[0], glyphs[1], kern_value)]);

    let bytes = export_with(
        &doc,
        &[(
            "Kerned Family".to_owned(),
            FontFaceKey::REGULAR,
            kerned_bytes.clone(),
        )],
    );
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let page = *pdf.get_pages().values().next().expect("страница есть");
    let content = lopdf::content::Content::decode(&pdf.get_page_content(page))
        .expect("операции страницы разбираются");

    let expected = -(f32::from(kern_value)) * 1000.0 / upem;
    let mut offsets = Vec::new();
    for op in &content.operations {
        if op.operator != "TJ" {
            continue;
        }
        let lopdf::Object::Array(items) = &op.operands[0] else {
            continue;
        };
        for item in items {
            match item {
                lopdf::Object::Real(value) => offsets.push(*value),
                lopdf::Object::Integer(value) => offsets.push(*value as f32),
                _ => {}
            }
        }
    }
    assert!(
        offsets.iter().any(|value| (value - expected).abs() < 1e-3),
        "ожидалась поправка {expected}, в потоке {offsets:?}"
    );
    // Поправка `TJ` и ширина раскладки — одна шкала: `measure_face` того же
    // лица сужает пару на столько же, сколько сдвигает курсор PDF. Иначе
    // перенос строки разошёлся бы с картинкой.
    let mut registry = doc_converter_render::font::FontRegistry::new(64);
    registry.set_pair_kerning(true);
    let family = registry
        .register_family("Kerned Family", kerned_bytes)
        .expect("шрифт с kern регистрируется");
    let size_px = 11.0 * 96.0 / 72.0;
    let pair: String = text.chars().take(2).collect();
    let kerned = registry
        .measure_face(family, FontFaceKey::REGULAR, size_px, &pair)
        .width;
    let separate = registry
        .measure_face(family, FontFaceKey::REGULAR, size_px, &pair[..1])
        .width
        + registry
            .measure_face(family, FontFaceKey::REGULAR, size_px, &pair[1..])
            .width;
    // Ширина сужается (керн отрицателен), а `TJ` сдвигает курсор в обратную
    // сторону — знак у них противоположный, модуль один.
    let measured_delta_pt = (separate - kerned) * 72.0 / 96.0;
    let tj_delta_pt = expected * size_px * 72.0 / 96.0 / 1000.0;
    assert!(
        (measured_delta_pt - tj_delta_pt).abs() < 1e-3,
        "ширина раскладки {measured_delta_pt} pt против TJ {tj_delta_pt} pt"
    );
    // Склейка сегментов — тот же текст, что до кернинга: ни знак, ни порядок
    // не меняются, меняются только позиции.
    let runs = text_runs(&pdf, page);
    assert!(
        runs.iter().any(|(_, run)| run.contains(text.trim_end())),
        "текст строки сохранился: {runs:?}"
    );
}

/// Текст первого абзаца тела: все его run'ы подряд.
fn first_paragraph_text(doc: &Document) -> String {
    let Some(BlockItem::Paragraph(paragraph)) = doc.body.items.first() else {
        panic!("фикстура начинается с абзаца");
    };
    paragraph
        .runs
        .iter()
        .filter_map(|inline| match inline {
            Inline::Run(run) => Some(run),
            _ => None,
        })
        .flat_map(|run| run.content.iter())
        .filter_map(|content| match content {
            doc_converter_docx::RunContent::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Добавить к TTF `kern`-таблицу формата 0 с заданными парами.
///
/// Таблица дописывается в конец файла, а её запись каталога — сразу за
/// существующим каталогом: тогда содержимое остальных таблиц не сдвигается и
/// их смещения остаются верными. Порядок записей каталога не по алфавиту —
/// `skrifa` и `subsetter` читают таблицы по тегу, а не бинарным поиском.
fn with_kern_table(base: &[u8], pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let mut bytes = base.to_vec();
    let count = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let directory_end = 12 + count * 16;
    // Каталог растёт на одну запись: место под неё вставляется до содержимого
    // таблиц, поэтому все смещения увеличиваются на 16.
    let body_len = 14 + pairs.len() * 6;
    let mut table = Vec::with_capacity(4 + body_len);
    table.extend_from_slice(&0_u16.to_be_bytes()); // version
    table.extend_from_slice(&1_u16.to_be_bytes()); // nTables
    table.extend_from_slice(&0_u16.to_be_bytes()); // subtable version
    table.extend_from_slice(&(body_len as u16).to_be_bytes());
    table.extend_from_slice(&0x0001_u16.to_be_bytes()); // horizontal, format 0
    table.extend_from_slice(&(pairs.len() as u16).to_be_bytes());
    table.extend_from_slice(&0_u16.to_be_bytes()); // searchRange (не читается)
    table.extend_from_slice(&0_u16.to_be_bytes()); // entrySelector
    table.extend_from_slice(&0_u16.to_be_bytes()); // rangeShift
    for &(left, right, value) in pairs {
        table.extend_from_slice(&left.to_be_bytes());
        table.extend_from_slice(&right.to_be_bytes());
        table.extend_from_slice(&value.to_be_bytes());
    }
    let offset = u32::try_from(bytes.len() + 16).expect("шрифт меньше 4 ГиБ");
    let length = u32::try_from(table.len()).expect("таблица меньше 4 ГиБ");
    let mut entry = Vec::with_capacity(16);
    entry.extend_from_slice(b"kern");
    entry.extend_from_slice(&0_u32.to_be_bytes()); // checksum не проверяется
    entry.extend_from_slice(&offset.to_be_bytes());
    entry.extend_from_slice(&length.to_be_bytes());
    bytes.splice(directory_end..directory_end, entry);
    bytes.extend_from_slice(&table);
    bytes[4..6].copy_from_slice(&((count + 1) as u16).to_be_bytes());
    for record in 0..count {
        let at = 12 + record * 16;
        let old = u32::from_be_bytes(bytes[at + 8..at + 12].try_into().expect("4 байта"));
        bytes[at + 8..at + 12].copy_from_slice(&(old + 16).to_be_bytes());
    }
    bytes
}

/// Без `w:kern` LibreOffice не кернит, поэтому у шрифта с `kern` строка идёт
/// одним `Tj` — иначе ширина в PDF разошлась бы с раскладкой, которая тоже
/// считается без поправок.
#[test]
fn without_w_kern_no_tj_offsets_are_emitted() {
    let doc = document("fonts/system_font_fallback.docx");
    let mut kerned_doc = doc.clone();
    set_first_run_family(&mut kerned_doc, "Kerned Family");
    let base = doc_converter_render::font::default_font_bytes();
    let font = skrifa::FontRef::new(base).expect("Carlito разбирается");
    let charmap = skrifa::MetadataProvider::charmap(&font);
    let text = first_paragraph_text(&doc);
    let glyphs: Vec<u16> = text
        .chars()
        .take(2)
        .map(|ch| u16::try_from(charmap.map(ch).expect("глиф есть").to_u32()).expect("gid в u16"))
        .collect();
    assert_eq!(glyphs.len(), 2);
    let renamed = rename_family(base, "Kerned Family", "KernedFamily-Regular");
    let kerned_bytes = with_kern_table(&renamed, &[(glyphs[0], glyphs[1], -82)]);
    let bytes = export_with(
        &kerned_doc,
        &[(
            "Kerned Family".to_owned(),
            FontFaceKey::REGULAR,
            kerned_bytes,
        )],
    );
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let page = *pdf.get_pages().values().next().expect("страница есть");
    let content = lopdf::content::Content::decode(&pdf.get_page_content(page))
        .expect("операции страницы разбираются");
    let tj_count = content
        .operations
        .iter()
        .filter(|op| op.operator == "TJ")
        .count();
    assert_eq!(tj_count, 0, "без w:kern массивов TJ быть не должно");
    let runs = text_runs(&pdf, page);
    assert!(
        runs.iter().any(|(_, run)| run.contains(text.trim_end())),
        "текст строки сохранился: {runs:?}"
    );
}

#[test]
fn bold_second_fragment_embeds_bold_program_when_line_is_regular() {
    // Строка начинается обычным прогоном (`Line.bold == false`), а полужирность
    // есть только у второго `LineFragment`. Без учёта фрагментов в наборе лиц
    // подмножества PDF не встраивал Bold, и фрагмент рисовался regular'ом.
    let mut doc = document("basic/multiple_runs.docx");
    let BlockItem::Paragraph(paragraph) = &mut doc.body.items[0] else {
        panic!("первый блок — абзац");
    };
    let base_run = paragraph
        .runs
        .iter()
        .find_map(|inline| match inline {
            Inline::Run(run) => Some(run.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let fonts = Some(doc_converter_docx::RFonts {
        ascii: Some("Test Family".to_owned()),
        ..doc_converter_docx::RFonts::default()
    });
    let mut r1 = base_run;
    r1.id = doc_converter_core::NodeId::new(900_001);
    r1.rpr = Box::default();
    r1.rpr.r_fonts = fonts;
    r1.content = vec![doc_converter_docx::RunContent::Text("First ".to_owned())];
    let mut r2 = r1.clone();
    r2.id = doc_converter_core::NodeId::new(900_002);
    r2.rpr.b = Some(Toggle::On);
    r2.content = vec![doc_converter_docx::RunContent::Text("Second".to_owned())];
    paragraph.runs = vec![Inline::Run(r1), Inline::Run(r2)];

    let regular = rename_family(
        doc_converter_render::font::default_font_bytes(),
        "Test Family",
        "TestFamily-Regular",
    );
    let bold = rename_family(
        doc_converter_render::font::bold_font_bytes(),
        "Test Family",
        "TestFamily-Bold",
    );
    let bytes = export_with(
        &doc,
        &[
            ("Test Family".to_owned(), FontFaceKey::REGULAR, regular),
            ("Test Family".to_owned(), FontFaceKey::of(true, false), bold),
        ],
    );
    let pdf = Pdf::load_mem(&bytes).expect("PDF разбирается lopdf");
    let names = base_fonts(&pdf);
    assert!(
        names.iter().any(|name| name.ends_with("+TestFamily-Bold")),
        "полужирный фрагмент не обязан начинать строку, чтобы Bold встроился: {names:?}"
    );
}
