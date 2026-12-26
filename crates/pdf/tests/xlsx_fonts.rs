//! Дополнительные гарнитуры XLSX: метрики, ресурсы и независимые подмножества.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use doc_converter_pdf::{PdfExporter, PdfOptions};
use doc_converter_render::font::FontFaceKey;
use doc_converter_xlsx::{
    Cell, CellFormat, CellValue, Font, SharedStrings, Sheet, SheetContent, SheetState, StyleTable,
    Theme, Workbook, WorksheetBuilder, WorksheetMeta,
};
use lopdf::{Document, Object, ObjectId};

/// Книга с одним листом: каждая строка получает названную гарнитуру.
fn workbook(rows: &[(&str, &str)]) -> Workbook {
    const PART: &str = "xl/worksheets/sheet1.xml";
    let mut builder = WorksheetBuilder::new(PART);
    let mut fonts = vec![Font::default()];
    let mut formats = vec![CellFormat::default()];
    for (row, (family, text)) in rows.iter().enumerate() {
        fonts.push(Font {
            name: (*family).to_owned(),
            ..Font::default()
        });
        let style = u32::try_from(fonts.len() - 1).expect("стилей немного");
        formats.push(CellFormat {
            font: style,
            ..CellFormat::default()
        });
        builder
            .push(
                u32::try_from(row).expect("строк немного"),
                Cell::new(0, style, CellValue::InlineString((*text).into())),
            )
            .expect("ячейка записывается");
    }
    let content = SheetContent {
        cells: builder.finish(),
        ..SheetContent::default()
    };
    let meta = WorksheetMeta {
        name: "Шрифты".to_owned(),
        part: PART.to_owned(),
        state: SheetState::Visible,
    };
    Workbook::new(
        vec![Sheet::new(meta, content)],
        SharedStrings::default(),
        StyleTable::new(formats, fonts, Vec::new(), Vec::new(), BTreeMap::new()),
        Theme::default(),
        false,
    )
}

fn export_sheet(book: &Workbook, fonts: &[(String, FontFaceKey, Vec<u8>)]) -> Vec<u8> {
    PdfExporter::new(PdfOptions::default())
        .export_xlsx_sheet_with_fonts(book, 0, fonts)
        .expect("лист с гарнитурами экспортируется")
}

fn font_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/fonts/fonts")
        .join(name)
}

/// Полные программы читаются только на время теста, как в браузерном runtime.
fn runtime_font(name: &str) -> Vec<u8> {
    let path = font_path(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Пары `beginbfchar`: CID подмножества → Unicode (все тестовые знаки в BMP).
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

/// Карты ToUnicode каждого ресурса страницы.
fn page_cmaps(doc: &Document, page: ObjectId) -> HashMap<String, HashMap<u16, char>> {
    let mut cmaps = HashMap::new();
    for (name, font) in doc.get_page_fonts(page).expect("шрифты страницы") {
        let id = font
            .get(b"ToUnicode")
            .and_then(Object::as_reference)
            .expect("у шрифта есть ToUnicode");
        let stream = doc
            .get_object(id)
            .and_then(Object::as_stream)
            .expect("ToUnicode — поток");
        let content = stream.get_plain_content().expect("CMap распаковывается");
        cmaps.insert(
            String::from_utf8_lossy(&name).into_owned(),
            parse_bfchar(&String::from_utf8_lossy(&content)),
        );
    }
    cmaps
}

/// Прогоны текста с именем ресурса, декодированные картой именно этого ресурса.
fn text_runs(doc: &Document, page: ObjectId) -> Vec<(String, String)> {
    let cmaps = page_cmaps(doc, page);
    let content = doc.get_page_content(page);
    let text = String::from_utf8_lossy(&content);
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

/// Подмножество `FontFile2`, связанное с Type0-ресурсом.
fn font_program(doc: &Document, font: &lopdf::Dictionary) -> Vec<u8> {
    let descendants = font
        .get(b"DescendantFonts")
        .and_then(Object::as_array)
        .expect("у Type0 есть потомки");
    let descendant = descendants
        .first()
        .and_then(|object| object.as_reference().ok())
        .expect("Type0 ссылается на CIDFont");
    let descriptor = doc
        .get_dictionary(descendant)
        .and_then(|font| font.get(b"FontDescriptor"))
        .and_then(Object::as_reference)
        .expect("CIDFont ссылается на descriptor");
    let file = doc
        .get_dictionary(descriptor)
        .and_then(|descriptor| descriptor.get(b"FontFile2"))
        .and_then(Object::as_reference)
        .expect("descriptor ссылается на FontFile2");
    doc.get_object(file)
        .and_then(Object::as_stream)
        .expect("FontFile2 — поток")
        .content
        .clone()
}

struct FontUse {
    resource: String,
    base_font: String,
    cmap: HashMap<u16, char>,
    program: Vec<u8>,
}

/// Точная цепочка run → ресурс → BaseFont/ToUnicode/FontFile2.
fn font_use(doc: &Document, page: ObjectId, text: &str) -> FontUse {
    let runs = text_runs(doc, page);
    let (resource, decoded) = runs
        .iter()
        .find(|(_, run)| run == text)
        .unwrap_or_else(|| panic!("прогон {text:?} не найден: {runs:?}"));
    assert_eq!(decoded, text, "ToUnicode потерял исходный текст");
    let fonts = doc.get_page_fonts(page).expect("шрифты страницы");
    let font = fonts
        .iter()
        .find(|(name, _)| name.as_slice() == resource.as_bytes())
        .map(|(_, font)| *font)
        .expect("ресурс прогона зарегистрирован");
    let base_font = font
        .get(b"BaseFont")
        .and_then(Object::as_name)
        .expect("у Type0 есть BaseFont");
    FontUse {
        resource: resource.clone(),
        base_font: String::from_utf8_lossy(base_font).into_owned(),
        cmap: page_cmaps(doc, page)
            .remove(resource)
            .expect("карта ресурса"),
        program: font_program(doc, font),
    }
}

#[test]
fn same_face_families_have_separate_subsets_and_exact_run_mapping() {
    let book = workbook(&[("First Family", "aaa"), ("Second Family", "bbb")]);
    let fonts = vec![
        (
            "First Family".to_owned(),
            FontFaceKey::REGULAR,
            runtime_font("liberationsans-regular.ttf"),
        ),
        (
            "Second Family".to_owned(),
            FontFaceKey::REGULAR,
            runtime_font("liberationserif-regular.ttf"),
        ),
    ];
    let bytes = export_sheet(&book, &fonts);
    let doc = Document::load_mem(&bytes).expect("PDF разбирается");
    let page = *doc.get_pages().values().next().expect("страница есть");
    let first = font_use(&doc, page, "aaa");
    let second = font_use(&doc, page, "bbb");

    assert_ne!(first.resource, second.resource, "Face не является ключом");
    assert_ne!(first.program, second.program, "подмножества не смешаны");
    assert!(
        first.base_font.ends_with("+LiberationSans"),
        "первый run: {}",
        first.base_font
    );
    assert!(
        second.base_font.ends_with("+LiberationSerif"),
        "второй run: {}",
        second.base_font
    );
    assert!(first.cmap.values().any(|ch| *ch == 'a'));
    assert!(!first.cmap.values().any(|ch| *ch == 'b'));
    assert!(second.cmap.values().any(|ch| *ch == 'b'));
    assert!(!second.cmap.values().any(|ch| *ch == 'a'));

    let mut streamed = Vec::new();
    PdfExporter::new(PdfOptions::default())
        .export_xlsx_sheet_to_with_fonts(&book, 0, &fonts, &mut streamed)
        .expect("writer с гарнитурами экспортируется");
    assert_eq!(streamed, bytes, "writer и Vec раздали разные ресурсы");
}

#[test]
fn real_noto_cjk_files_embed_and_preserve_their_own_text() {
    const SANS: &str = "微软雅黑：简体中文运行时替换。";
    const SERIF: &str = "新宋体：另一个中文段落用于字体子集。";
    let book = workbook(&[("Microsoft YaHei", SANS), ("NSimSun", SERIF)]);
    let sans = runtime_font("notosanssc-regular.ttf");
    let serif = runtime_font("notoserifsc-regular.ttf");
    let smallest_full = sans.len().min(serif.len());
    let bytes = PdfExporter::new(PdfOptions::default())
        .export_xlsx_book_with_fonts(
            &book,
            &[
                ("Microsoft YaHei".to_owned(), FontFaceKey::REGULAR, sans),
                ("NSimSun".to_owned(), FontFaceKey::REGULAR, serif),
            ],
        )
        .expect("CJK-книга экспортируется");
    let doc = Document::load_mem(&bytes).expect("PDF разбирается");
    let page = *doc.get_pages().values().next().expect("страница есть");
    let sans_use = font_use(&doc, page, SANS);
    let serif_use = font_use(&doc, page, SERIF);

    assert!(sans_use.base_font.ends_with("+NotoSansSC-Regular"));
    assert!(serif_use.base_font.ends_with("+NotoSerifSC-Regular"));
    for program in [sans_use.program, serif_use.program] {
        assert!(
            program.len() < smallest_full,
            "подмножество {} не меньше полного CJK {smallest_full}",
            program.len()
        );
    }
}

#[test]
fn unknown_family_uses_default_even_when_custom_sorts_before_carlito() {
    let book = workbook(&[("Aaaa Registered", "custom"), ("Unknown", "fallback")]);
    let bytes = export_sheet(
        &book,
        &[(
            "Aaaa Registered".to_owned(),
            FontFaceKey::REGULAR,
            runtime_font("liberationmono-regular.ttf"),
        )],
    );
    let doc = Document::load_mem(&bytes).expect("PDF разбирается");
    let page = *doc.get_pages().values().next().expect("страница есть");
    let custom = font_use(&doc, page, "custom");
    let fallback = font_use(&doc, page, "fallback");
    assert!(custom.base_font.ends_with("+LiberationMono"));
    assert!(
        fallback.base_font.ends_with("+Carlito-Regular"),
        "неизвестное семейство получило {} вместо Carlito",
        fallback.base_font
    );
}

#[test]
fn empty_font_list_is_byte_identical_to_every_legacy_xlsx_path() {
    let book = workbook(&[("Unknown", "текст"), ("", "123")]);
    let mut exporter = PdfExporter::new(PdfOptions::default());
    let legacy_sheet = exporter.export_xlsx_sheet(&book, 0).expect("старый лист");
    let empty_sheet = exporter
        .export_xlsx_sheet_with_fonts(&book, 0, &[])
        .expect("лист без дополнительных шрифтов");
    assert_eq!(legacy_sheet, empty_sheet);

    let legacy_book = exporter.export_xlsx_book(&book).expect("старая книга");
    let empty_book = exporter
        .export_xlsx_book_with_fonts(&book, &[])
        .expect("книга без дополнительных шрифтов");
    assert_eq!(legacy_book, empty_book);

    let mut legacy_writer = Vec::new();
    exporter
        .export_xlsx_sheet_to(&book, 0, &mut legacy_writer)
        .expect("старый writer листа");
    let mut empty_writer = Vec::new();
    exporter
        .export_xlsx_sheet_to_with_fonts(&book, 0, &[], &mut empty_writer)
        .expect("writer листа без шрифтов");
    assert_eq!(legacy_writer, empty_writer);

    let mut legacy_book_writer = Vec::new();
    exporter
        .export_xlsx_book_to(&book, &mut legacy_book_writer)
        .expect("старый writer книги");
    let mut empty_book_writer = Vec::new();
    exporter
        .export_xlsx_book_to_with_fonts(&book, &[], &mut empty_book_writer)
        .expect("writer книги без шрифтов");
    assert_eq!(legacy_book_writer, empty_book_writer);
}

#[test]
fn invalid_extra_font_is_an_error() {
    let book = workbook(&[("Broken", "текст")]);
    let error = PdfExporter::new(PdfOptions::default())
        .export_xlsx_sheet_with_fonts(
            &book,
            0,
            &[("Broken".to_owned(), FontFaceKey::REGULAR, vec![0, 1, 2, 3])],
        )
        .expect_err("битые байты не пропускаются");
    assert!(
        error.to_string().contains("invalid font data"),
        "ошибка называет шрифт: {error}"
    );
}
