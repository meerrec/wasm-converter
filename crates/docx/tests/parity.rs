//! Интеграционные тесты паритетных исправлений DOCX: `w:sdt`, кэш полей,
//! пагинация таблиц, наследование колонтитулов, нумерация списков и каскад темы.
//!
//! Все `.docx` собираются детерминированным ZIP-писателем прямо в памяти из XML:
//! пользовательские файлы в фикстуры репозитория не копируются.

use std::io::{Cursor, Write};

use doc_converter_docx::layout::{
    layout_document, layout_document_sdt, LayoutItem, LayoutOptions, PageLayout,
};
use doc_converter_docx::{font_families, open, BlockItem, Inline};
use doc_converter_render::font::{FontFaceKey, FontRegistry};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CONTENT_TYPES: &str = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
const ROOT_RELS: &str = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

/// Собрать минимальный пакет `.docx` из тела `w:body` и дополнительных частей.
///
/// `rels` — `(Id, хвост типа связи или полный URI, Target)`.
fn package(
    body: &str,
    extra_parts: Vec<(String, String)>,
    rels: Vec<(&str, &str, &str)>,
) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W_NS}" xmlns:r="{REL_NS}"><w:body>{body}</w:body></w:document>"#
    );
    let mut rel_xml = String::from(
        r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, kind, target) in &rels {
        let ty = if kind.starts_with("http") {
            (*kind).to_owned()
        } else {
            format!("{REL_NS}/{kind}")
        };
        rel_xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{ty}" Target="{target}"/>"#
        ));
    }
    rel_xml.push_str("</Relationships>");

    let mut entries: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".into(),
            CONTENT_TYPES.as_bytes().to_vec(),
        ),
        ("_rels/.rels".into(), ROOT_RELS.as_bytes().to_vec()),
        ("word/document.xml".into(), document.into_bytes()),
        ("word/_rels/document.xml.rels".into(), rel_xml.into_bytes()),
    ];
    for (name, xml) in extra_parts {
        entries.push((name, xml.into_bytes()));
    }

    let mut buf = Vec::new();
    {
        let mut writer = zip::ZipWriter::new(Cursor::new(&mut buf));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            writer.start_file(name, options).expect("start zip entry");
            writer.write_all(&bytes).expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }
    buf
}

fn default_sect() -> &'static str {
    r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360"/></w:sectPr>"#
}

fn small_sect() -> &'static str {
    r#"<w:sectPr><w:pgSz w:w="7000" w:h="6500"/><w:pgMar w:top="600" w:right="600" w:bottom="600" w:left="600" w:header="300" w:footer="300"/></w:sectPr>"#
}

fn layout_with_fonts(
    bytes: Vec<u8>,
    extra_fonts: &[(&str, bool)],
) -> (doc_converter_docx::Document, PageLayout) {
    let doc = open(bytes).expect("parse docx");
    let mut fonts = FontRegistry::new(64);
    for (family, bold) in extra_fonts {
        let bytes = if *bold {
            doc_converter_render::font::bold_font_bytes()
        } else {
            doc_converter_render::font::default_font_bytes()
        };
        let key = if *bold {
            FontFaceKey::of(true, false)
        } else {
            FontFaceKey::of(false, false)
        };
        fonts
            .register_face(family, key, bytes.to_vec())
            .expect("register test font face");
    }
    let layout = layout_document(&doc, &LayoutOptions::default(), &mut fonts).expect("layout docx");
    (doc, layout)
}

fn layout_plain(bytes: Vec<u8>) -> (doc_converter_docx::Document, PageLayout) {
    layout_with_fonts(bytes, &[])
}

fn layout_sdt_plain(bytes: Vec<u8>) -> (doc_converter_docx::Document, PageLayout) {
    let doc = open(bytes).expect("parse docx");
    let mut fonts = FontRegistry::new(64);
    let layout =
        layout_document_sdt(&doc, &LayoutOptions::default(), &mut fonts).expect("layout sdt docx");
    (doc, layout)
}

fn collect_item_texts(items: &[LayoutItem], out: &mut Vec<String>) {
    for item in items {
        match item {
            LayoutItem::Paragraph { text, .. } => out.push(text.clone()),
            LayoutItem::Table { cells, .. } => {
                for cell in cells {
                    collect_item_texts(&cell.content, out);
                }
            }
            _ => {}
        }
    }
}

fn page_text(layout: &PageLayout, page: usize) -> String {
    let mut texts = Vec::new();
    collect_item_texts(&layout.pages[page].items, &mut texts);
    texts.join(" ")
}

fn all_body_text(layout: &PageLayout) -> String {
    (0..layout.pages.len())
        .map(|index| page_text(layout, index))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------
// 1. w:sdt и кэшированные поля
// ---------------------------------------------------------------------------

#[test]
fn block_sdt_toc_projects_to_layout_with_cached_pageref() {
    let field_runs = |instr: &str, cache: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {instr} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{cache}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let body = format!(
        r#"<w:p><w:r><w:t>Содержание</w:t></w:r></w:p>
        <w:sdt>
          <w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj></w:sdtPr>
          <w:sdtContent>
            <w:p>
              <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>
              <w:hyperlink w:anchor="_Toc1"><w:r><w:t>Введение</w:t></w:r><w:r><w:tab/></w:r>{}</w:hyperlink>
            </w:p>
            <w:p>
              <w:hyperlink w:anchor="_Toc2"><w:r><w:t>Требования</w:t></w:r><w:r><w:tab/></w:r>{}</w:hyperlink>
              <w:fldSimple w:instr=" PAGEREF _Toc3 \h "><w:r><w:t>12</w:t></w:r></w:fldSimple>
            </w:p>
            <w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
          </w:sdtContent>
        </w:sdt>"#,
        field_runs("PAGEREF _Toc1 \\h", "3.2"),
        field_runs("PAGEREF _Toc2 \\h", "4"),
    );
    let bytes = package(&format!("{body}{}", default_sect()), vec![], vec![]);
    let (doc, layout) = layout_sdt_plain(bytes);

    // Модель сохраняет w:sdt как Unknown (ADR-0014, ADR-0069); оглавление видно в раскладке.
    let unknown_count = doc
        .body
        .items
        .iter()
        .filter(|item| matches!(item, BlockItem::Unknown { .. }))
        .count();
    let heading_count = doc
        .body
        .items
        .iter()
        .filter(|item| matches!(item, BlockItem::Paragraph(_)))
        .count();
    assert_eq!(unknown_count, 1, "w:sdt остаётся Unknown в сырой модели");
    assert_eq!(
        heading_count, 1,
        "в модели только исходный заголовок вне sdt"
    );

    let text = all_body_text(&layout);
    assert!(text.contains("Введение"), "{text}");
    assert!(
        text.contains("3.2"),
        "кэш PAGEREF внутри hyperlink должен печататься: {text}"
    );
    assert!(text.contains("4"), "{text}");
    assert!(text.contains("Требования"), "{text}");
    assert!(
        text.contains("12"),
        "кэш fldSimple должен печататься: {text}"
    );
    assert!(
        !text.contains("PAGEREF"),
        "инструкция поля не печатается: {text}"
    );
    assert!(
        !text.contains("TOC \\o"),
        "инструкция TOC не печатается: {text}"
    );
}

#[test]
fn nested_and_projected_block_sdt_render_without_model_section_mutation() {
    let nested_sdt = r#"<w:sdt><w:sdtContent><w:sdt><w:sdtContent><w:p><w:r><w:t>DEEP</w:t></w:r></w:p></w:sdtContent></w:sdt></w:sdtContent></w:sdt>"#;
    // Проецируемый sectPr не занимает модельный section_index (ADR-0069): секции модели не растут.
    let section_sdt = r#"<w:sdt><w:sdtContent><w:p><w:pPr><w:sectPr><w:pgSz w:w="14000" w:h="9000" w:orient="landscape"/><w:pgMar w:top="600" w:right="600" w:bottom="600" w:left="600"/></w:sectPr></w:pPr><w:r><w:t>SEC_END</w:t></w:r></w:p></w:sdtContent></w:sdt>"#;
    let body = format!(
        "{nested_sdt}{section_sdt}<w:p><w:r><w:t>TAIL_TEXT</w:t></w:r></w:p>{}",
        default_sect()
    );
    let bytes = package(&body, vec![], vec![]);
    let (doc, layout) = layout_sdt_plain(bytes);

    assert_eq!(
        doc.body.sections.len(),
        1,
        "проецируемый sectPr не переключает section_index и не добавляет секцию в модель"
    );
    let unknown_count = doc
        .body
        .items
        .iter()
        .filter(|item| matches!(item, BlockItem::Unknown { .. }))
        .count();
    assert_eq!(unknown_count, 2, "оба w:sdt остаются Unknown в модели");
    assert!(
        layout.pages.iter().all(|page| page.width < page.height),
        "геометрия секций модели не подменяется sectPr из проекции"
    );

    let text = all_body_text(&layout);
    assert!(
        text.contains("DEEP"),
        "вложенный w:sdt спроецирован: {text}"
    );
    assert!(text.contains("SEC_END"), "{text}");
    assert!(text.contains("TAIL_TEXT"), "{text}");
}

#[test]
fn complex_field_nested_end_does_not_close_outer_field_early() {
    let body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> IF </w:instrText></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:instrText> &gt; 0 </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>yes</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t> TAIL</w:t></w:r></w:p>"#;
    let bytes = package(&format!("{body}{}", default_sect()), vec![], vec![]);
    let (doc, layout) = layout_plain(bytes);
    let BlockItem::Paragraph(p) = &doc.body.items[0] else {
        panic!("ожидался абзац");
    };
    let fields: Vec<&doc_converter_docx::Field> = p
        .runs
        .iter()
        .filter_map(|inline| match inline {
            Inline::Field(field) => Some(field),
            _ => None,
        })
        .collect();
    assert_eq!(
        fields.len(),
        1,
        "внешнее поле не закрыто чужим внутренним end: {fields:?}"
    );
    assert!(
        fields[0].instruction.contains("IF"),
        "{}",
        fields[0].instruction
    );
    let text = all_body_text(&layout);
    assert!(text.contains("yes"), "{text}");
    assert!(text.contains("TAIL"), "текст после end не потерян: {text}");
    assert!(!text.contains("> 0"), "instrText не печатается: {text}");
}

// ---------------------------------------------------------------------------
// 2. Пагинация таблиц
// ---------------------------------------------------------------------------

#[test]
fn all_tbl_header_rows_do_not_loop_or_drop_body_rows() {
    // Модель таблицы из D06: `w:tblHeader` выставлен на ВСЕ 14 строк, из-за чего
    // повтор «шапки» занимал почти всю страницу и тело повторялось десятки раз.
    let mut rows = String::new();
    for index in 0..14u32 {
        let marker = if index == 0 {
            "HEADER_COL".to_owned()
        } else {
            format!("UNIQUE_ROW_{index}_END")
        };
        let extra = if index == 8 {
            "<w:p><w:r><w:t>Code EKB99-P7O-SD01T</w:t></w:r></w:p><w:p><w:r><w:t>ЕСИС: 222245</w:t></w:r></w:p>"
        } else {
            ""
        };
        rows.push_str(&format!(
            r#"<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr/><w:p><w:r><w:t>{marker}</w:t></w:r></w:p><w:p><w:r><w:t>Дополнительное описание строки {index} с достаточной длиной для переноса текста в узкой колонке.</w:t></w:r></w:p><w:p><w:r><w:t>Ещё одна строка содержимого {index}</w:t></w:r></w:p>{extra}</w:tc></w:tr>"#
        ));
    }
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="5800" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="5800"/></w:tblGrid>{rows}</w:tbl>{}"#,
        small_sect()
    );
    let (_, layout) = layout_plain(package(&body, vec![], vec![]));
    assert!(
        layout.pages.len() < 12,
        "страниц слишком много — признак зацикливания: {}",
        layout.pages.len()
    );

    let mut non_header_texts = Vec::new();
    let mut page_table_texts = Vec::new();
    for page in &layout.pages {
        let mut page_table = Vec::new();
        for item in &page.items {
            if let LayoutItem::Table { rows, .. } = item {
                for row in rows {
                    let mut texts = Vec::new();
                    for cell in &row.cells {
                        collect_item_texts(&cell.content, &mut texts);
                    }
                    let joined = texts.join(" ");
                    page_table.push(joined.clone());
                    if !row.header_repeat {
                        non_header_texts.push(joined);
                    }
                }
            }
        }
        page_table_texts.push(page_table.join("\n"));
    }

    let all_non_header = non_header_texts.join("\n");
    for index in 1..14u32 {
        let needle = format!("UNIQUE_ROW_{index}_END");
        assert_eq!(
            all_non_header.matches(&needle).count(),
            1,
            "{needle} обязана встречаться ровно один раз\n{page_table_texts:#?}"
        );
    }
    assert!(all_non_header.contains("EKB99-P7O-SD01T"));
    assert!(all_non_header.contains("ЕСИС: 222245"));
    assert!(all_non_header.contains("HEADER_COL"));
    for pair in page_table_texts.windows(2) {
        assert_ne!(
            pair[0], pair[1],
            "соседние страницы не повторяют один и тот же экран таблицы"
        );
    }
}

#[test]
fn oversized_cant_split_row_splits_and_repeats_single_header() {
    let mut paras = String::new();
    for i in 0..35u32 {
        paras.push_str(&format!(
            "<w:p><w:r><w:t>LINE_ITEM_{i:02}</w:t></w:r></w:p>"
        ));
    }
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="5800"/></w:tblGrid>
          <w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr/><w:p><w:r><w:t>THE_ONLY_HEADER</w:t></w:r></w:p></w:tc></w:tr>
          <w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr/>{paras}</w:tc></w:tr>
        </w:tbl>{}"#,
        small_sect()
    );
    let (_, layout) = layout_plain(package(&body, vec![], vec![]));
    assert!(
        layout.pages.len() >= 2 && layout.pages.len() < 20,
        "страниц {}",
        layout.pages.len()
    );

    let mut texts = Vec::new();
    let mut repeat_count = 0usize;
    for page in &layout.pages {
        for item in &page.items {
            if let LayoutItem::Table { rows, .. } = item {
                for row in rows {
                    if row.header_repeat {
                        repeat_count += 1;
                    }
                    for cell in &row.cells {
                        collect_item_texts(&cell.content, &mut texts);
                    }
                }
            }
        }
    }
    let joined = texts.join(" ");
    for i in 0..35u32 {
        let needle = format!("LINE_ITEM_{i:02}");
        assert_eq!(
            joined.matches(&needle).count(),
            1,
            "{needle} ровно один раз"
        );
    }
    assert_eq!(
        repeat_count,
        layout.pages.len() - 1,
        "шапка повторяется на каждом продолжении"
    );
}

// ---------------------------------------------------------------------------
// 3. Колонтитулы: наследование и нижняя граница тела
// ---------------------------------------------------------------------------

fn frame_part(tag: &str, text: &str) -> String {
    format!(r#"<w:{tag} xmlns:w="{W_NS}"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:{tag}>"#)
}

#[test]
fn header_footer_refs_inherit_by_type_across_sections_with_title_pg() {
    // Секция 1: все 6 видов ссылок + titlePg + evenAndOddHeaders.
    let sec1 = r#"<w:sectPr>
      <w:headerReference w:type="default" r:id="rIdH1"/><w:headerReference w:type="first" r:id="rIdHF1"/><w:headerReference w:type="even" r:id="rIdHE1"/>
      <w:footerReference w:type="default" r:id="rIdF1"/><w:footerReference w:type="first" r:id="rIdFF1"/><w:footerReference w:type="even" r:id="rIdFE1"/>
      <w:titlePg/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1000" w:bottom="1000" w:left="1000" w:header="400" w:footer="400"/>
    </w:sectPr>"#;
    // Секция 2: ни одной ссылки — наследует всё. Секция 3: только новый default footer, titlePg.
    let sec2 = r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1000" w:bottom="1000" w:left="1000" w:header="400" w:footer="400"/></w:sectPr>"#;
    let sec3 = r#"<w:sectPr><w:footerReference w:type="default" r:id="rIdF3"/><w:titlePg/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1000" w:right="1000" w:bottom="1000" w:left="1000" w:header="400" w:footer="400"/></w:sectPr>"#;

    let strip_outer = |xml: &str| {
        let start = xml.find('>').unwrap_or(0) + 1;
        let end = xml.rfind('<').unwrap_or(xml.len());
        xml[start..end].to_owned()
    };
    let body = format!(
        r#"<w:p><w:r><w:t>S1_FIRST</w:t></w:r></w:p>
        <w:p><w:pPr><w:sectPr>{s1}</w:sectPr></w:pPr><w:r><w:t>S1_END</w:t></w:r></w:p>
        <w:p><w:r><w:t>S2_FIRST</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/><w:t>S2_NEXT</w:t></w:r></w:p>
        <w:p><w:pPr><w:sectPr>{s2}</w:sectPr></w:pPr></w:p>
        <w:p><w:r><w:t>S3_FIRST</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/><w:t>S3_NEXT</w:t></w:r></w:p>{s3}"#,
        s1 = strip_outer(sec1),
        s2 = strip_outer(sec2),
        s3 = sec3,
    );

    let parts = vec![
        ("word/header1.xml".into(), frame_part("hdr", "H1_DEFAULT")),
        (
            "word/header_first1.xml".into(),
            frame_part("hdr", "H1_FIRST"),
        ),
        ("word/header_even1.xml".into(), frame_part("hdr", "H1_EVEN")),
        ("word/footer1.xml".into(), frame_part("ftr", "F1_DEFAULT")),
        (
            "word/footer_first1.xml".into(),
            frame_part("ftr", "F1_FIRST"),
        ),
        ("word/footer_even1.xml".into(), frame_part("ftr", "F1_EVEN")),
        ("word/footer3.xml".into(), frame_part("ftr", "F3_DEFAULT")),
        (
            "word/settings.xml".into(),
            format!(r#"<w:settings xmlns:w="{W_NS}"><w:evenAndOddHeaders/></w:settings>"#),
        ),
    ];
    let rels = vec![
        ("rIdH1", "header", "header1.xml"),
        ("rIdHF1", "header", "header_first1.xml"),
        ("rIdHE1", "header", "header_even1.xml"),
        ("rIdF1", "footer", "footer1.xml"),
        ("rIdFF1", "footer", "footer_first1.xml"),
        ("rIdFE1", "footer", "footer_even1.xml"),
        ("rIdF3", "footer", "footer3.xml"),
        ("rIdS", "settings", "settings.xml"),
    ];
    let bytes = package(&body, parts, rels);
    let (doc, layout) = layout_plain(bytes);

    assert_eq!(doc.body.sections.len(), 3);
    assert!(
        doc.body.sections[1].properties.footer_default.is_none(),
        "сырой sectPr остаётся сырым"
    );
    assert_eq!(
        doc.body.sections[1]
            .header_default
            .as_ref()
            .map(|r| r.target.as_str()),
        Some("word/header1.xml")
    );
    assert_eq!(
        doc.body.sections[2]
            .footer_default
            .as_ref()
            .map(|r| r.target.as_str()),
        Some("word/footer3.xml")
    );
    assert_eq!(
        doc.body.sections[2]
            .header_default
            .as_ref()
            .map(|r| r.target.as_str()),
        Some("word/header1.xml")
    );
    assert_eq!(
        doc.body.sections[2]
            .header_first
            .as_ref()
            .map(|r| r.target.as_str()),
        Some("word/header_first1.xml")
    );

    let chrome_texts: Vec<(String, String)> = layout
        .chrome
        .iter()
        .map(|c| {
            let mut h = Vec::new();
            let mut f = Vec::new();
            collect_item_texts(&c.header, &mut h);
            collect_item_texts(&c.footer, &mut f);
            (h.join(" "), f.join(" "))
        })
        .collect();

    // Первая страница секции 1 и первая страница секции 3 имеют унаследованный first header/footer.
    assert!(
        chrome_texts[0].0.contains("H1_FIRST") && chrome_texts[0].1.contains("F1_FIRST"),
        "{chrome_texts:?}"
    );
    let first_in_sec3 = chrome_texts
        .iter()
        .enumerate()
        .filter(|(i, pair)| pair.0.contains("H1_FIRST") && *i > 0)
        .count();
    assert_eq!(
        first_in_sec3, 1,
        "первая страница секции 3 унаследовала first header: {chrome_texts:?}"
    );

    // На страницах секции 3 (кроме её первой) подвал F3_DEFAULT, шапка унаследована.
    let has_f3 = chrome_texts
        .iter()
        .any(|pair| pair.1.contains("F3_DEFAULT"));
    assert!(
        has_f3,
        "переопределённый footer третьей секции печатается: {chrome_texts:?}"
    );
    // Все страницы с содержимым несут хотя бы один вид колонтитула из наследуемого набора.
    for (i, pair) in chrome_texts.iter().enumerate() {
        assert!(
            !pair.0.is_empty(),
            "страница {i} без верхнего колонтитула: {pair:?}"
        );
        assert!(
            !pair.1.is_empty(),
            "страница {i} без нижнего колонтитула: {pair:?}"
        );
    }
    let has_even = chrome_texts.iter().any(|pair| pair.0.contains("H1_EVEN"));
    assert!(
        has_even,
        "чётный колонтитул тоже наследуется: {chrome_texts:?}"
    );
}

#[test]
fn body_and_table_bottom_stay_above_footer_when_bottom_margin_zero() {
    let mut rows = String::new();
    for i in 0..40u32 {
        rows.push_str(&format!(
            r#"<w:tr><w:tc><w:tcPr/><w:p><w:r><w:t>Row {i} длинный текст для проверки нижней границы таблицы</w:t></w:r></w:p></w:tc></w:tr>"#
        ));
    }
    let footer_xml = format!(
        r#"<w:ftr xmlns:w="{W_NS}"><w:p><w:r><w:t>Строка подвала 1</w:t></w:r></w:p><w:p><w:r><w:t>Строка подвала 2</w:t></w:r></w:p></w:ftr>"#
    );
    let sect = r#"<w:sectPr><w:footerReference w:type="default" r:id="rIdF"/><w:pgSz w:w="11906" w:h="10000"/><w:pgMar w:top="720" w:right="720" w:bottom="0" w:left="720" w:header="360" w:footer="480"/></w:sectPr>"#;
    let body =
        format!(r#"<w:tbl><w:tblGrid><w:gridCol w:w="10000"/></w:tblGrid>{rows}</w:tbl>{sect}"#);
    let parts = vec![("word/footer1.xml".into(), footer_xml)];
    let (_, layout) = layout_plain(package(
        &body,
        parts,
        vec![("rIdF", "footer", "footer1.xml")],
    ));

    assert!(layout.pages.len() > 1);
    for (index, (page, chrome)) in layout.pages.iter().zip(&layout.chrome).enumerate() {
        assert!(!chrome.footer.is_empty(), "страница {index} без подвала");
        let footer_top = chrome
            .footer
            .iter()
            .map(|item| match item {
                LayoutItem::Paragraph { rect, .. } => rect.y,
                _ => f32::INFINITY,
            })
            .fold(f32::INFINITY, f32::min);
        assert!(footer_top.is_finite(), "верх подвала известен");
        assert!(
            page.margins.bottom > 0.0,
            "нижнее поле поднято над полосой подвала"
        );
        for item in &page.items {
            match item {
                LayoutItem::Paragraph { rect, .. } => {
                    assert!(
                        rect.y + rect.height <= footer_top + 2.0,
                        "абзац наезжает на подвал на стр. {index}"
                    );
                }
                LayoutItem::Table { rect, cells, .. } => {
                    assert!(rect.y + rect.height <= footer_top + 2.0, "таблица наезжает на подвал на стр. {index}: bottom={} footer_top={footer_top}", rect.y + rect.height);
                    for cell in cells {
                        assert!(
                            cell.rect.y + cell.rect.height <= footer_top + 4.0,
                            "ячейка наезжает на подвал"
                        );
                    }
                }
                _ => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Нумерация списков
// ---------------------------------------------------------------------------

#[test]
fn numbering_labels_and_indents_reach_body_and_table_cells() {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="1">
      <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="tab"/><w:pPr><w:ind w:left="0" w:firstLine="0"/></w:pPr></w:lvl>
      <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/><w:pPr><w:ind w:left="480" w:hanging="240"/></w:pPr></w:lvl>
    </w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num>
    <w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/><w:suff w:val="space"/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
    <w:num w:numId="2"><w:abstractNumId w:val="2"/></w:num>
    <w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1)"/><w:suff w:val="nothing"/></w:lvl></w:abstractNum>
    <w:num w:numId="3"><w:abstractNumId w:val="3"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="3"/></w:lvlOverride></w:num>
    <w:num w:numId="4"><w:abstractNumId w:val="1"/></w:num>
    </w:numbering>"#
    );

    let styles = format!(
        r#"<w:styles xmlns:w="{W_NS}">
          <w:style w:type="paragraph" w:styleId="NumStyle"><w:name w:val="List A"/><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr></w:style>
          <w:style w:type="paragraph" w:styleId="OffStyle"><w:basedOn w:val="NumStyle"/><w:pPr><w:numPr><w:numId w:val="0"/></w:numPr></w:pPr></w:style>
        </w:styles>"#
    );

    let long_words = "Слово которое делает пункт достаточно длинным чтобы перенестись на вторую строку абзаца и проверить висячий отступ ";
    let body = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="NumStyle"/></w:pPr><w:r><w:t>{long_words}{long_words}</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Подпункт</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:r><w:t>{long_words}{long_words}</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="3"/></w:numPr></w:pPr><w:r><w:t>Буква</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="OffStyle"/></w:pPr><w:r><w:t>PLAIN_NO_NUMBER</w:t></w:r></w:p>
        <w:tbl><w:tblGrid><w:gridCol w:w="800"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr/><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="4"/></w:numPr></w:pPr><w:r><w:t/></w:r></w:p></w:tc><w:tc><w:tcPr/><w:p><w:r><w:t>CellText</w:t></w:r></w:p></w:tc></w:tr></w:tbl>{}"#,
        default_sect()
    );
    let parts = vec![
        ("word/numbering.xml".into(), numbering),
        ("word/styles.xml".into(), styles),
    ];
    let rels = vec![
        ("rIdN", "numbering", "numbering.xml"),
        ("rIdSt", "styles", "styles.xml"),
    ];
    let (doc, layout) = layout_plain(package(&body, parts, rels));

    let mut paras = Vec::new();
    for item in &layout.pages[0].items {
        if let LayoutItem::Paragraph {
            node_id,
            text,
            rect,
            ..
        } = item
        {
            paras.push((*node_id, text.clone(), rect.x));
        }
    }
    // Маркированный пункт (`items[2]`) имеет left=720/hanging=360: проверяем выступ.
    let BlockItem::Paragraph(first_model_p) = &doc.body.items[2] else {
        panic!("третий блок — маркированный абзац");
    };
    let first_lines: Vec<(String, f32)> = paras
        .iter()
        .filter(|(id, _, _)| *id == first_model_p.id)
        .map(|(_, t, x)| (t.clone(), *x))
        .collect();
    assert!(
        first_lines.len() >= 2,
        "пункт обязан перенестись: {first_lines:?}"
    );
    assert!(
        first_lines[0].0.starts_with('•'),
        "маркер в начале первой строки: {first_lines:?}"
    );
    assert!(
        first_lines[1].1 > first_lines[0].1 + 1.0,
        "вторая строка выровнена по тексту за маркером: {first_lines:?}"
    );

    let all_text = all_body_text(&layout);
    assert!(
        all_text.contains("1.1 Подпункт")
            || all_text.contains("1.1") && all_text.contains("Подпункт"),
        "{all_text}"
    );
    assert!(
        all_text.contains("c)Буква") || all_text.contains("c) Буква") || all_text.contains("c)"),
        "{all_text}"
    );
    assert!(all_text.contains("PLAIN_NO_NUMBER"), "{all_text}");
    assert!(
        !all_text.contains("1. PLAIN_NO_NUMBER"),
        "numId=0 отменил нумерацию стиля: {all_text}"
    );
    assert!(
        all_text.contains('•'),
        "маркер списка присутствует: {all_text}"
    );

    // Столбец № в таблице получил собственную нумерацию `1.` (numId=4).
    let mut table_texts = Vec::new();
    for item in &layout.pages[0].items {
        if let LayoutItem::Table { cells, .. } = item {
            for cell in cells {
                collect_item_texts(&cell.content, &mut table_texts);
            }
        }
    }
    assert!(
        table_texts.iter().any(|t| t.starts_with("1.")),
        "метка в ячейке №: {table_texts:?}"
    );
}

// ---------------------------------------------------------------------------
// 5. Каскад темы, умолчательный стиль и font_families
// ---------------------------------------------------------------------------

#[test]
fn theme_fonts_default_style_cascade_and_font_discovery_work() {
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Test"><a:majorFont><a:latin typeface="Cambria"/><a:ea typeface="Arial"/><a:cs typeface="Arial"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"/><a:ea typeface="Arial"/><a:cs typeface="Arial"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#;
    let styles = format!(
        r#"<w:styles xmlns:w="{W_NS}">
          <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="20"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:spacing w:after="120"/></w:pPr><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi"/><w:sz w:val="28"/></w:rPr></w:style>
          <w:style w:type="paragraph" w:styleId="Head"><w:pPr/><w:rPr><w:rFonts w:asciiTheme="majorHAnsi" w:hAnsiTheme="majorHAnsi"/><w:b/><w:sz w:val="24"/></w:rPr></w:style>
          <w:style w:type="character" w:styleId="CharBase"><w:rPr><w:i/></w:rPr></w:style>
          <w:style w:type="character" w:styleId="CharChild"><w:basedOn w:val="CharBase"/><w:rPr><w:color w:val="FF0000"/></w:rPr></w:style>
        </w:styles>"#
    );
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val=""/><w:rPr><w:rFonts w:ascii="Symbol" w:hAnsi="Symbol"/></w:rPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let body = format!(
        r#"<w:p><w:r><w:t>PlainDefaultStyle</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Head"/></w:pPr><w:r><w:t>BoldTheme</w:t></w:r><w:r><w:rPr><w:b w:val="0"/><w:rFonts w:ascii="Arial" w:asciiTheme="majorHAnsi"/></w:rPr><w:t>NotBoldTheme</w:t></w:r></w:p>
        <w:p><w:r><w:rPr><w:rStyle w:val="CharChild"/></w:rPr><w:t>ItalicChar</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>BulletFontItem</w:t></w:r></w:p>
        <w:p><w:r><w:sym w:font="Wingdings" w:char="F0B7"/><w:t>SymRun</w:t></w:r></w:p>{}"#,
        default_sect()
    );
    let parts = vec![
        ("word/theme/theme1.xml".into(), theme.to_owned()),
        ("word/styles.xml".into(), styles),
        ("word/numbering.xml".into(), numbering),
    ];
    let rels = vec![
        ("rIdTh", "theme", "theme1.xml"),
        ("rIdSt", "styles", "styles.xml"),
        ("rIdN", "numbering", "numbering.xml"),
    ];
    let bytes = package(&body, parts, rels);
    let doc = open(bytes.clone()).expect("open");
    let families = font_families(&doc);
    assert!(families.iter().any(|f| f == "Cambria"), "{families:?}");
    assert!(families.iter().any(|f| f == "Calibri"), "{families:?}");
    assert!(families.iter().any(|f| f == "Symbol"), "{families:?}");
    assert!(families.iter().any(|f| f == "Wingdings"), "{families:?}");

    let (_, layout) = layout_with_fonts(
        bytes,
        &[
            ("Cambria", false),
            ("Cambria", true),
            ("Calibri", false),
            ("Calibri", true),
            ("Arial", false),
        ],
    );

    let mut found_default = false;
    let mut found_bold_theme = false;
    let mut found_not_bold_theme = false;
    let mut found_italic_char = false;
    for item in &layout.pages[0].items {
        let LayoutItem::Paragraph {
            text,
            size,
            italic,
            font_family,
            fragments,
            ..
        } = item
        else {
            continue;
        };
        if text == "PlainDefaultStyle" {
            found_default = true;
            assert_eq!(
                size.value(),
                28,
                "абзац без pStyle получил sz от Normal default=1"
            );
            assert_eq!(
                font_family.as_deref(),
                Some("Calibri"),
                "theme minorHAnsi разрешён"
            );
        }
        if text.contains("BoldTheme") {
            let has_bold_cambria = fragments
                .iter()
                .any(|f| f.bold && f.font_family.as_deref() == Some("Cambria"));
            if text.starts_with("BoldTheme") {
                found_bold_theme |= has_bold_cambria;
            }
            let has_regular_cambria = fragments.iter().any(|f| {
                f.range.start > 0 && !f.bold && f.font_family.as_deref() == Some("Cambria")
            });
            if text.ends_with("NotBoldTheme") {
                found_not_bold_theme |= has_regular_cambria;
            }
        }
        if text.contains("ItalicChar") {
            found_italic_char = *italic || fragments.iter().any(|f| f.italic);
        }
    }
    assert!(found_default, "абзац Normal с темой найден");
    assert!(
        found_bold_theme,
        "стиль Head даёт bold из pStyle и Cambria из majorHAnsi"
    );
    assert!(
        found_not_bold_theme,
        "прямой b=0 снимает bold стиля, asciiTheme старше ascii"
    );
    assert!(found_italic_char, "rStyle basedOn включает italic");
    assert!(
        all_body_text(&layout).contains('•'),
        "маркер списка из lvlText U+F0B7 переведён в Unicode-буллит •"
    );
}

#[test]
fn sdt_unknown_model_keeps_ids_and_projects_both_paragraphs() {
    let body = r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>A</w:t></w:r></w:p><w:sdt><w:sdtContent><w:p><w:r><w:t>B</w:t></w:r></w:p></w:sdtContent></w:sdt></w:sdtContent></w:sdt>"#;
    let bytes = package(&format!("{body}{}", default_sect()), vec![], vec![]);
    let (doc, layout) = layout_sdt_plain(bytes);

    let mut unknown_count = 0usize;
    for item in &doc.body.items {
        if let BlockItem::Unknown { .. } = item {
            unknown_count += 1;
        }
    }
    assert_eq!(
        unknown_count, 1,
        "в сырой модели ровно один внешний Unknown w:sdt"
    );
    let text = all_body_text(&layout);
    assert!(
        text.contains('A') && text.contains('B'),
        "оба абзаца sdt видны: {text}"
    );
}

fn pageref_test_package(settings_xml: Option<&str>) -> Vec<u8> {
    let pageref = |bm: &str, cache: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF {bm} \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{cache}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    // Кэш `55` внутри run с ведущим `<w:tab/>` — как в оглавлении Word.
    let toc_field = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF _TocB \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:tab/><w:t>55</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let numpages = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> NUMPAGES </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>99</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    let body = format!(
        r#"<w:p><w:r><w:t xml:space="preserve">target: </w:t></w:r>{}<w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>
        <w:p><w:r><w:t xml:space="preserve">missing: </w:t></w:r>{}<w:r><w:t xml:space="preserve"> end</w:t></w:r></w:p>
        <w:p><w:hyperlink w:anchor="_TocB"><w:r><w:t>second:</w:t></w:r><w:r><w:tab/></w:r>{toc_field}</w:hyperlink></w:p>
        <w:p><w:r><w:t>refkeep:</w:t></w:r><w:fldSimple w:instr=" REF _TocA \h "><w:r><w:t>KEEP42</w:t></w:r></w:fldSimple></w:p>
        <w:p><w:r><w:t xml:space="preserve">numpages: </w:t></w:r>{numpages}</w:p>
        <w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>page2</w:t></w:r></w:p>
        <w:p><w:bookmarkStart w:id="10" w:name="_TocA"/><w:r><w:t>Alpha bookmark</w:t></w:r><w:bookmarkEnd w:id="10"/></w:p>
        <w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>page3</w:t></w:r></w:p>
        <w:p><w:bookmarkStart w:id="11" w:name="_TocB"/><w:r><w:t>Beta bookmark</w:t></w:r><w:bookmarkEnd w:id="11"/></w:p>{}"#,
        pageref("_TocA", "7"),
        pageref("_TocMissing", "9"),
        default_sect(),
    );
    let parts = settings_xml
        .map(|xml| vec![("word/settings.xml".to_owned(), xml.to_owned())])
        .unwrap_or_default();
    let rels = if settings_xml.is_some() {
        vec![("rIdSettings", "settings", "settings.xml")]
    } else {
        vec![]
    };
    package(&body, parts, rels)
}

fn page0_paragraph_texts(layout: &PageLayout) -> Vec<&str> {
    layout.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            LayoutItem::Paragraph { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn find_prefixed<'a>(lines: &[&'a str], prefix: &str) -> &'a str {
    lines
        .iter()
        .copied()
        .find(|t| t.contains(prefix))
        .unwrap_or_else(|| panic!("строка {prefix:?} не найдена в {lines:?}"))
}

#[test]
fn pageref_defaults_to_cached_result_without_update_fields() {
    for settings in [
        None,
        Some(
            r#"<?xml version="1.0"?><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:updateFields w:val="false"/></w:settings>"#,
        ),
        Some(
            r#"<?xml version="1.0"?><w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:updateFields w:val="0"/></w:settings>"#,
        ),
    ] {
        let (_doc, layout) = layout_plain(pageref_test_package(settings));
        assert_eq!(layout.pages.len(), 3);
        let page0 = page0_paragraph_texts(&layout);
        assert!(
            find_prefixed(&page0, "target:").contains('7'),
            "без updateFields PAGEREF печатает кэш 7, а не страницу закладки 2: {page0:?}"
        );
        let second = find_prefixed(&page0, "second:");
        assert!(
            second.contains("55") && second.len() > "second:55".len(),
            "кэш 55 с сохранённым перед ним табом внутри hyperlink: {second:?}"
        );
        assert!(find_prefixed(&page0, "refkeep:").contains("KEEP42"));
        assert!(
            find_prefixed(&page0, "numpages:").contains('3')
                && !find_prefixed(&page0, "numpages:").contains("99"),
            "NUMPAGES по-прежнему вычисляется: {page0:?}"
        );
    }
}

#[test]
fn pageref_recomputes_bookmark_pages_only_when_update_fields_true() {
    for update_el in ["<w:updateFields/>", r#"<w:updateFields w:val="true"/>"#] {
        let settings = format!(
            r#"<?xml version="1.0"?><w:settings xmlns:w="{W_NS}">{update_el}</w:settings>"#
        );
        let (_doc, layout) = layout_plain(pageref_test_package(Some(&settings)));
        assert_eq!(layout.pages.len(), 3);
        let page0 = page0_paragraph_texts(&layout);
        let target = find_prefixed(&page0, "target:");
        assert!(
            target.contains('2') && !target.contains('7'),
            "при updateFields закладка _TocA на стр. 2, а не кэш 7: {target:?}"
        );
        let missing = find_prefixed(&page0, "missing:");
        assert!(
            missing.contains('9') && missing.trim_end().ends_with("end"),
            "отсутствующая закладка оставляет кэш 9: {missing:?}"
        );
        let second = find_prefixed(&page0, "second:");
        assert!(
            second.contains('3') && !second.contains("55"),
            "PAGEREF внутри hyperlink даёт страницу 3 и сохраняет структуру: {second:?}"
        );
        assert!(find_prefixed(&page0, "refkeep:").contains("KEEP42"));
        assert!(find_prefixed(&page0, "numpages:").contains('3'));
        assert!(page_text(&layout, 1).contains("Alpha bookmark"));
        assert!(page_text(&layout, 2).contains("Beta bookmark"));
    }
}

#[test]
fn contextual_spacing_cascades_overrides_and_applies_in_table_cells() {
    let styles = format!(
        r#"<w:styles xmlns:w="{W_NS}">
          <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="CsBody">
            <w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>
          </w:style>
          <w:style w:type="paragraph" w:styleId="CsOther">
            <w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>
          </w:style>
        </w:styles>"#
    );
    let body = r#"
      <w:p><w:pPr><w:pStyle w:val="CsBody"/></w:pPr><w:r><w:t>p0 alpha</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CsBody"/></w:pPr><w:r><w:t>p1 beta</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CsOther"/></w:pPr><w:r><w:t>p2 gamma</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CsOther"/></w:pPr><w:r><w:t>p3 delta</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CsOther"/><w:contextualSpacing w:val="0"/></w:pPr><w:r><w:t>p4 epsilon</w:t></w:r></w:p>
      <w:tbl><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr/>
        <w:p><w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr><w:r><w:t>cell first</w:t></w:r></w:p>
        <w:p><w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr><w:r><w:t>cell second</w:t></w:r></w:p>
      </w:tc></w:tr></w:tbl>"#;
    let mut styles_entry = styles;
    let package_bytes = package(
        &format!("{body}{}", default_sect()),
        vec![("word/styles.xml".into(), std::mem::take(&mut styles_entry))],
        vec![("rIdS", "styles", "styles.xml")],
    );
    let (_doc, layout) = layout_plain(package_bytes);

    let mut ys = Vec::new();
    for item in &layout.pages[0].items {
        if let LayoutItem::Paragraph { text, rect, .. } = item {
            ys.push((text.clone(), rect.y));
        }
    }
    assert!(ys.len() >= 5, "пять абзацев на первой странице: {ys:?}");
    let step = |a: usize, b: usize| ys[b].1 - ys[a].1;
    let suppressed_same = step(0, 1);
    let unsuppressed_other_style = step(1, 2);
    let suppressed_other_pair = step(2, 3);
    let unsuppressed_val_zero = step(3, 4);

    assert!(
        suppressed_same < unsuppressed_other_style - 10.0,
        "одинаковый стиль с contextualSpacing без межабзацного интервала: same={suppressed_same}, other={unsuppressed_other_style}"
    );
    assert!(
        (suppressed_other_pair - suppressed_same).abs() < 1.0,
        "пара другого стиля с тем же правилом тоже подавляет интервал"
    );
    assert!(
        (unsuppressed_val_zero - unsuppressed_other_style).abs() < 1.0,
        "w:contextualSpacing w:val=\"0\" в прямом pPr отменяет стиль и возвращает интервал: val0={unsuppressed_val_zero}, plain={unsuppressed_other_style}"
    );

    let mut cell_gap = None;
    for item in &layout.pages[0].items {
        if let LayoutItem::Table { cells, .. } = item {
            for cell in cells {
                let cell_lines: Vec<f32> = cell
                    .content
                    .iter()
                    .filter_map(|c| match c {
                        LayoutItem::Paragraph { rect, .. } => Some(rect.y),
                        _ => None,
                    })
                    .collect();
                if cell_lines.len() == 2 {
                    cell_gap = Some(cell_lines[1] - cell_lines[0]);
                }
            }
        }
    }
    let cell_gap = cell_gap.expect("две строки в ячейке");
    assert!(
        (cell_gap - suppressed_same).abs() < 2.0 && unsuppressed_other_style - cell_gap > 10.0,
        "contextualSpacing действует и между абзацами ячейки: cell={cell_gap}, body_cs={suppressed_same}"
    );
}

#[test]
fn contextual_spacing_skips_list_neighbors_but_applies_to_plain_same_style() {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="9">
      <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="tab"/></w:lvl>
    </w:abstractNum><w:num w:numId="9"><w:abstractNumId w:val="9"/></w:num></w:numbering>"#
    );
    let styles = format!(
        r#"<w:styles xmlns:w="{W_NS}">
          <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="PlainCs">
            <w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>
          </w:style>
          <w:style w:type="paragraph" w:styleId="OtherCs">
            <w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>
          </w:style>
        </w:styles>"#
    );
    let body = r#"
      <w:p><w:pPr><w:pStyle w:val="PlainCs"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="9"/></w:numPr></w:pPr><w:r><w:t>n0</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="PlainCs"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="9"/></w:numPr></w:pPr><w:r><w:t>n1</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="PlainCs"/></w:pPr><w:r><w:t>p0 plain</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="PlainCs"/></w:pPr><w:r><w:t>p1 plain</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="OtherCs"/></w:pPr><w:r><w:t>o0 other</w:t></w:r></w:p>"#;
    let bytes = package(
        &format!("{body}{}", default_sect()),
        vec![
            ("word/styles.xml".to_owned(), styles),
            ("word/numbering.xml".to_owned(), numbering),
        ],
        vec![
            ("rIdS", "styles", "styles.xml"),
            ("rIdN", "numbering", "numbering.xml"),
        ],
    );
    let (_doc, layout) = layout_plain(bytes);
    let ys: Vec<f32> = layout.pages[0]
        .items
        .iter()
        .filter_map(|item| match item {
            LayoutItem::Paragraph { rect, .. } => Some(rect.y),
            _ => None,
        })
        .take(5)
        .collect();
    assert_eq!(ys.len(), 5);
    let list_step = ys[1] - ys[0];
    let mixed_step = ys[2] - ys[1];
    let plain_step = ys[3] - ys[2];
    let other_step = ys[4] - ys[3];
    assert!(
        plain_step < list_step - 5.0 && plain_step < mixed_step - 5.0,
        "contextualSpacing снимает after только между не-list соседями одного стиля: list={list_step}, mixed={mixed_step}, plain={plain_step}"
    );
    assert!(
        (list_step - mixed_step).abs() < 2.0,
        "пара list→list и list→plain не подавляются: list={list_step}, mixed={mixed_step}"
    );
    assert!(
        other_step > plain_step + 5.0,
        "для другого pStyle (OtherCs) после PlainCs интервал не подавляется: other={other_step}, plain={plain_step}"
    );
}

#[test]
fn contextual_spacing_in_table_cells_skips_list_item_pairs() {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="9">
      <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="tab"/></w:lvl>
    </w:abstractNum><w:num w:numId="9"><w:abstractNumId w:val="9"/></w:num></w:numbering>"#
    );
    let styles = format!(
        r#"<w:styles xmlns:w="{W_NS}">
          <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
          <w:style w:type="paragraph" w:styleId="CellCs">
            <w:pPr><w:spacing w:before="120" w:after="200" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr>
          </w:style>
        </w:styles>"#
    );
    let body = r#"<w:tbl><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc>
      <w:p><w:pPr><w:pStyle w:val="CellCs"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="9"/></w:numPr></w:pPr><w:r><w:t>c0 list</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CellCs"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="9"/></w:numPr></w:pPr><w:r><w:t>c1 list</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CellCs"/></w:pPr><w:r><w:t>c2 plain</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="CellCs"/></w:pPr><w:r><w:t>c3 plain</w:t></w:r></w:p>
      </w:tc></w:tr></w:tbl>"#;
    let bytes = package(
        &format!("{body}{}", default_sect()),
        vec![
            ("word/styles.xml".to_owned(), styles),
            ("word/numbering.xml".to_owned(), numbering),
        ],
        vec![
            ("rIdS", "styles", "styles.xml"),
            ("rIdN", "numbering", "numbering.xml"),
        ],
    );
    let (_doc, layout) = layout_plain(bytes);
    let ys: Vec<f32> = layout.pages[0]
        .items
        .iter()
        .find_map(|item| match item {
            LayoutItem::Table { cells, .. } => Some(
                cells[0]
                    .content
                    .iter()
                    .filter_map(|c| match c {
                        LayoutItem::Paragraph { rect, .. } => Some(rect.y),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        })
        .expect("ячейка таблицы с четырьмя абзацами");
    assert_eq!(ys.len(), 4);
    let list_step = ys[1] - ys[0];
    let mixed_step = ys[2] - ys[1];
    let plain_step = ys[3] - ys[2];
    assert!(
        plain_step < list_step - 5.0 && plain_step < mixed_step - 5.0,
        "в ячейке contextualSpacing снимает интервал только у не-list пары: list={list_step}, mixed={mixed_step}, plain={plain_step}"
    );
}

#[test]
fn ref_number_switch_uses_target_list_label_and_keeps_other_caches() {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="7">
      <w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/><w:suff w:val="space"/></w:lvl>
    </w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="7"/></w:num></w:numbering>"#
    );
    let fld = |instr: &str, cache: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{cache}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    // Метки списка: у первого пункта `1`, у второго `2`. Кэши REF ниже намеренно устарели.
    let body = format!(
        r#"<w:p><w:r><w:t>A=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
        <w:p><w:r><w:t>B=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
        <w:p><w:r><w:t>C=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
        <w:p><w:r><w:t>D=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
        <w:p><w:r><w:t>E=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr><w:bookmarkStart w:id="50" w:name="PAGEREF_like_bm"/><w:r><w:t>FirstListItem</w:t></w:r><w:bookmarkEnd w:id="50"/></w:p>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr><w:bookmarkStart w:id="51" w:name="_RefTarget"/><w:r><w:t>SecondListItem</w:t></w:r><w:bookmarkEnd w:id="51"/></w:p>{}"#,
        fld(" REF _RefTarget \\n \\n \\h ", "1"),
        fld(" REF _RefTarget \\h ", "CACHED_PLAIN_REF"),
        fld(" PAGEREF _RefTarget \\h ", "55"),
        fld(" REF PAGEREF_like_bm \\n \\h ", "99"),
        fld(" REF _MissingBookmark \\n \\h ", "77"),
        default_sect(),
    );
    // Оба режима updateFields: и false, и true — REF \n идёт по метке, а PAGEREF при false кэш 55.
    let settings_true =
        format!(r#"<w:settings xmlns:w="{W_NS}"><w:updateFields w:val="true"/></w:settings>"#);
    for update_fields in [false, true] {
        let mut parts = vec![("word/numbering.xml".to_owned(), numbering.clone())];
        let mut rels = vec![("rIdNum", "numbering", "numbering.xml")];
        if update_fields {
            parts.push(("word/settings.xml".to_owned(), settings_true.clone()));
            rels.push(("rIdS", "settings", "settings.xml"));
        }
        let bytes = package(&body, parts, rels);
        let (_doc, layout) = layout_plain(bytes);
        let texts = page0_paragraph_texts(&layout);
        let joined = texts.join("\n");
        assert!(
            texts.iter().any(|t| t.contains("A=[2]")),
            "updateFields={update_fields}: REF \\n печатает актуальную метку 2 вместо кэша 1: {joined}"
        );
        assert!(
            texts.iter().any(|t| t.contains("B=[CACHED_PLAIN_REF]")),
            "текстовый REF без переключателя номера печатает кэш: {joined}"
        );
        assert!(
            texts.iter().any(|t| t.contains("E=[77]")),
            "REF на несуществующую закладку оставляет кэш: {joined}"
        );
        if !update_fields {
            assert!(
                texts.iter().any(|t| t.contains("C=[55]")),
                "PAGEREF при updateFields=false печатает кэш 55: {joined}"
            );
        }
        assert!(
            texts.iter().any(|t| t.contains("D=[1]")),
            "REF с bookmark-именем, содержащим PAGEREF, не путается с PAGEREF: {joined}"
        );
    }
}

#[test]
fn ref_number_switch_resolves_inside_table_cells_and_keeps_text_ref_cache() {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}"><w:abstractNum w:abstractNumId="8">
      <w:lvl w:ilvl="0"><w:start w:val="4"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1"/><w:suff w:val="space"/></w:lvl>
      <w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2"/><w:suff w:val="space"/></w:lvl>
      <w:lvl w:ilvl="2"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.%2.%3"/><w:suff w:val="space"/></w:lvl>
    </w:abstractNum><w:num w:numId="8"><w:abstractNumId w:val="8"/></w:num></w:numbering>"#
    );
    let fld = |instr: &str, cache: &str| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">{instr}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{cache}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    // Закладка цели (`4.1.1`) стоит ПОСЛЕ таблицы: карта BookmarkLabels предвычислена
    // до пагинации, поэтому ссылка из ячейки находит метку независимо от порядка.
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="5000"/></w:tblGrid><w:tr><w:tc>
            <w:p><w:r><w:t>NUM_CELL=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
            <w:p><w:r><w:t>TXT_CELL=[</w:t></w:r>{}<w:r><w:t>]</w:t></w:r></w:p>
          </w:tc></w:tr></w:tbl>
          <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="8"/></w:numPr></w:pPr><w:r><w:t>L0</w:t></w:r></w:p>
          <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="8"/></w:numPr></w:pPr><w:r><w:t>L1</w:t></w:r></w:p>
          <w:p><w:pPr><w:numPr><w:ilvl w:val="2"/><w:numId w:val="8"/></w:numPr></w:pPr><w:bookmarkStart w:id="70" w:name="_RefCellTarget"/><w:r><w:t>L2Target</w:t></w:r><w:bookmarkEnd w:id="70"/></w:p>{}"#,
        fld(" REF _RefCellTarget \\n \\h ", "4.2.5"),
        fld(" REF _RefCellTarget \\h ", "TEXT_CACHE_REF"),
        default_sect(),
    );
    let bytes = package(
        &body,
        vec![("word/numbering.xml".to_owned(), numbering)],
        vec![("rIdNum", "numbering", "numbering.xml")],
    );
    let (_doc, layout) = layout_plain(bytes);
    assert_eq!(layout.pages.len(), 1);
    let all_text = all_body_text(&layout);
    assert!(
        all_text.contains("NUM_CELL=[4.1.1]"),
        "REF \\n в ячейке таблицы печатает метку цели 4.1.1 вместо кэша 4.2.5: {all_text}"
    );
    assert!(
        !all_text.contains("4.2.5"),
        "устаревший кэш 4.2.5 не должен остаться в ячейке: {all_text}"
    );
    assert!(
        all_text.contains("TXT_CELL=[TEXT_CACHE_REF]"),
        "текстовый REF в ячейке без переключателя номера сохраняет кэш: {all_text}"
    );
}

#[derive(Debug)]
struct ParaView {
    x: f32,
    y: f32,
    text: String,
    fragments: Vec<(String, f32, f32)>,
}

fn collect_paras(items: &[LayoutItem], out: &mut Vec<ParaView>) {
    for item in items {
        if let LayoutItem::Paragraph {
            rect,
            text,
            fragments,
            ..
        } = item
        {
            out.push(ParaView {
                x: rect.x,
                y: rect.y,
                text: text.clone(),
                fragments: fragments
                    .iter()
                    .map(|f| (text[f.range.clone()].to_owned(), rect.x + f.x, f.width))
                    .collect(),
            });
        }
    }
}

fn assert_no_same_baseline_overlap(paras: &[ParaView]) {
    for p in paras {
        for i in 0..p.fragments.len() {
            let (_, x0, w0) = p.fragments[i];
            for (t1, x1, w1) in p.fragments.iter().map(|(t, x, w)| (t, *x, *w)).skip(i + 1) {
                // Фрагменты на одной строке идут по x; пропускаем соседние без пересечения.
                if x1 >= x0 + w0 - 0.5 || x1 + w1 <= x0 + 0.5 {
                    continue;
                }
                panic!(
                    "фрагменты наложились: {:?} и {:?} в строке {:?}",
                    p.fragments[i].0, t1, p.text
                );
            }
        }
    }
}

#[test]
fn list_label_direct_ind_beats_level_and_style_in_narrow_cell() {
    let numbering = format!(
        r#"<w:numbering xmlns:w="{W_NS}">
          <w:abstractNum w:abstractNumId="10"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="tab"/><w:pPr><w:ind w:left="360" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
          <w:num w:numId="10"><w:abstractNumId w:val="10"/></w:num>
          <w:abstractNum w:abstractNumId="11"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="tab"/><w:pPr><w:ind w:left="792" w:hanging="432"/></w:pPr></w:lvl></w:abstractNum>
          <w:num w:numId="11"><w:abstractNumId w:val="11"/></w:num>
          <w:abstractNum w:abstractNumId="12"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1.234567890."/><w:suff w:val="tab"/><w:pPr><w:ind w:left="360" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
          <w:num w:numId="12"><w:abstractNumId w:val="12"/></w:num>
        </w:numbering>"#
    );
    let styles = format!(
        r#"<w:styles xmlns:w="{W_NS}">
          <w:style w:type="paragraph" w:styleId="NumSt"><w:name w:val="NumSt"/><w:pPr><w:ind w:left="720"/></w:pPr><w:rPr><w:sz w:val="20"/></w:rPr></w:style>
        </w:styles>"#
    );
    let body = format!(
        r#"<w:tbl><w:tblPr><w:tblW w:w="8000" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="560"/><w:gridCol w:w="7440"/></w:tblGrid>
        <w:tr><w:tc><w:tcPr><w:tcW w:w="560" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:pStyle w:val="NumSt"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="10"/></w:numPr></w:pPr><w:r><w:t>Текст</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Правая колонка</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:tcW w:w="560" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:pStyle w:val="NumSt"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="11"/></w:numPr><w:ind w:left="0" w:firstLine="0"/></w:pPr><w:r><w:t>Строка</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Правая колонка 2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="12"/></w:numPr></w:pPr><w:r><w:t>ПослеШирокогоМаркера</w:t></w:r></w:p>{}"#,
        default_sect()
    );
    let parts = vec![
        ("word/numbering.xml".into(), numbering),
        ("word/styles.xml".into(), styles),
    ];
    let rels = vec![
        ("rIdN", "numbering", "numbering.xml"),
        ("rIdS", "styles", "styles.xml"),
    ];
    let (_, layout) = layout_plain(package(&body, parts, rels));
    let mut col0_paras: Vec<ParaView> = Vec::new();
    let mut wide_paras: Vec<ParaView> = Vec::new();
    for item in &layout.pages[0].items {
        match item {
            LayoutItem::Table { cells, .. } => {
                for cell in cells.iter().filter(|c| c.col == 0 && c.row < 2) {
                    collect_paras(&cell.content, &mut col0_paras);
                }
            }
            _ => collect_paras(std::slice::from_ref(item), &mut wide_paras),
        }
    }
    col0_paras.sort_by(|a, b| a.y.total_cmp(&b.y));
    let row0 = &col0_paras[0];
    let row1 = &col0_paras[1];
    let label0 = row0
        .fragments
        .iter()
        .find(|(t, ..)| t.contains("1."))
        .expect("маркер 1. строки 0");
    let label1 = row1
        .fragments
        .iter()
        .find(|(t, ..)| t.contains("1."))
        .expect("маркер 1. строки 1");
    assert_no_same_baseline_overlap(std::slice::from_ref(row0));
    assert_no_same_baseline_overlap(std::slice::from_ref(row1));
    // Строка 0: уровень 360/360 -> left−hanging = 0 от начала набора ячейки (не left=720 стиля!).
    // Строка 1: явный left=0 firstLine=0 -> тоже у начала набора ячейки, а не уровень 792/432.
    assert!(
        (label0.1 - label1.1).abs() < 1.5,
        "стиль left=720 и уровень 792/432 не должны сдвигать маркер при уровне 360/360 и прямом left=0: {row0:?} vs {row1:?}"
    );

    // Широкий маркер шире позиции табулятора: текст после него не уходит назад на маркер.
    let wide = wide_paras
        .iter()
        .find(|p| p.text.contains("ПослеШирокогоМаркера"))
        .expect("строка с широким маркером");
    assert_no_same_baseline_overlap(std::slice::from_ref(wide));
}

#[test]
fn run_line_break_produces_separate_lines_without_newline_char() {
    let body = format!(
        r#"<w:p><w:r><w:t>Конец:</w:t><w:br/></w:r><w:r><w:t>Начало</w:t></w:r></w:p>
        <w:p><w:r><w:t>А1</w:t><w:cr/></w:r><w:r><w:t>Б2</w:t></w:r></w:p>{}"#,
        default_sect()
    );
    let (_, layout) = layout_plain(package(&body, vec![], vec![]));
    let mut paras = Vec::new();
    collect_paras(&layout.pages[0].items, &mut paras);
    paras.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert!(
        paras.iter().all(|p| !p.text.contains('\n')),
        "нет \\n в Line.text: {paras:?}"
    );
    let texts: Vec<&str> = paras.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, vec!["Конец:", "Начало", "А1", "Б2"], "{texts:?}");
    for w in paras.windows(2) {
        assert!(
            w[1].y - w[0].y > 8.0,
            "строки разделены по вертикали: {paras:?}"
        );
    }
}

#[test]
fn run_line_break_consecutive_leading_trailing_and_indent() {
    let body = format!(
        r#"<w:p><w:pPr><w:ind w:left="720" w:firstLine="480"/></w:pPr><w:r><w:t>Первая</w:t><w:br/><w:br/><w:t>После</w:t><w:br/></w:r></w:p>
        <w:p><w:r><w:t>ВтораяСтрока</w:t><w:br/><w:t>ТретьяСтрока</w:t></w:r></w:p>{}"#,
        default_sect()
    );
    let (_, layout) = layout_plain(package(&body, vec![], vec![]));
    let mut paras = Vec::new();
    collect_paras(&layout.pages[0].items, &mut paras);
    paras.sort_by(|a, b| a.y.total_cmp(&b.y));
    assert_eq!(
        paras.len(),
        6,
        "4 строки первого абзаца + 2 строки второго: {paras:?}"
    );
    assert_eq!(
        paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        vec!["Первая", "", "После", "", "ВтораяСтрока", "ТретьяСтрока"],
    );
    assert!(
        paras[0].x > paras[1].x + 10.0,
        "отступ первой строки только на первой строке: {paras:?}"
    );
    assert!(
        (paras[1].x - paras[2].x).abs() < 0.5 && (paras[2].x - paras[3].x).abs() < 0.5,
        "строки после жёсткого разрыва идут с левого отступа: {paras:?}"
    );
    let step = paras[1].y - paras[0].y;
    assert!(
        (paras[2].y - paras[1].y - step).abs() < 2.0,
        "пустая строка держит полную высоту строки: {paras:?}"
    );
}

#[test]
fn line_break_in_narrow_table_cell_increases_row_height() {
    let tbl = |inner: &str| {
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="1400" w:type="dxa"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="1400"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="1400" w:type="dxa"/></w:tcPr><w:p><w:r>{inner}</w:r></w:p></w:tc></w:tr></w:tbl>"#
        )
    };
    let clean_body = format!(
        r#"{t1}<w:p><w:r><w:t>раздел</w:t></w:r></w:p>{t2}<w:p><w:r><w:t>раздел2</w:t></w:r></w:p>{t3}{sect}"#,
        t1 = tbl("<w:t>alpha</w:t>"),
        t2 = tbl("<w:t>alpha</w:t><w:br/><w:t>beta</w:t>"),
        t3 = tbl("<w:t>НеобрывноеОченьДлинноеСловоБезПробелов123456</w:t><w:br/><w:t>Хвост</w:t>"),
        sect = default_sect(),
    );
    let (_, layout) = layout_plain(package(&clean_body, vec![], vec![]));
    let mut table_heights = Vec::new();
    let mut all_cell_texts = Vec::new();
    for page in &layout.pages {
        for item in &page.items {
            if let LayoutItem::Table { rect, cells, .. } = item {
                table_heights.push(rect.height);
                for cell in cells {
                    for child in &cell.content {
                        if let LayoutItem::Paragraph { text, .. } = child {
                            all_cell_texts.push(text.clone());
                        }
                    }
                }
            }
        }
    }
    assert_eq!(table_heights.len(), 3, "{table_heights:?}");
    assert!(
        table_heights[1] > table_heights[0] + 10.0,
        "ячейка с <w:br/> выше на строку: {table_heights:?}"
    );
    assert!(all_cell_texts.iter().all(|t| !t.contains('\n')));
    assert!(all_cell_texts.iter().any(|t| t.contains("Хвост")));
}

#[test]
fn section_next_page_reuses_only_already_empty_current_page() {
    let footer1 = frame_part("ftr", "SEC1_FOOTER");
    let footer2 = frame_part("ftr", "SEC2_FOOTER");
    let header2 = frame_part("hdr", "SEC2_HEADER");
    let sec1 = r#"<w:sectPr><w:footerReference w:type="default" r:id="rIdF1"/><w:type w:val="nextPage"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360"/></w:sectPr>"#;
    let sec2_land = r#"<w:sectPr><w:headerReference w:type="default" r:id="rIdH2"/><w:footerReference w:type="default" r:id="rIdF2"/><w:type w:val="nextPage"/><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360"/></w:sectPr>"#;
    let parts = vec![
        ("word/footer1.xml".into(), footer1),
        ("word/footer2.xml".into(), footer2),
        ("word/header2.xml".into(), header2),
    ];
    let rels = vec![
        ("rIdF1", "footer", "footer1.xml"),
        ("rIdF2", "footer", "footer2.xml"),
        ("rIdH2", "header", "header2.xml"),
    ];

    // (a) Явный page break уже открыл пустую портретную страницу 2, за ним пустой знак sectPr.
    let body_a = format!(
        r#"<w:p><w:r><w:t>S1_BODY</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/></w:r></w:p>
        <w:p><w:pPr>{sec1}</w:pPr></w:p>
        <w:p><w:r><w:t>LAND_BODY</w:t></w:r></w:p>
        {sec2_land}"#
    );
    let (_, layout_a) = layout_plain(package(&body_a, parts.clone(), rels.clone()));
    assert_eq!(
        layout_a.pages.len(),
        2,
        "пустая портретная страница перед альбомной не создаётся: {:?}",
        layout_a
            .pages
            .iter()
            .map(|p| (p.number, p.width, p.height))
            .collect::<Vec<_>>()
    );
    assert!(layout_a.pages[0].width < layout_a.pages[0].height);
    assert!(
        layout_a.pages[1].width > layout_a.pages[1].height,
        "страница 2 перешла в альбомную геометрию"
    );
    let mut p0_texts = Vec::new();
    let mut p1_texts = Vec::new();
    collect_item_texts(&layout_a.pages[0].items, &mut p0_texts);
    collect_item_texts(&layout_a.pages[1].items, &mut p1_texts);
    assert!(p0_texts.join(" ").contains("S1_BODY"));
    assert!(p1_texts.join(" ").contains("LAND_BODY"), "{p1_texts:?}");
    assert_eq!(layout_a.chrome.len(), 2);
    let mut f1 = Vec::new();
    let mut h1 = Vec::new();
    collect_item_texts(&layout_a.chrome[1].footer, &mut f1);
    collect_item_texts(&layout_a.chrome[1].header, &mut h1);
    assert!(
        f1.join(" ").contains("SEC2_FOOTER"),
        "подвал новой секции на переиспользованной странице: {f1:?}"
    );
    assert!(
        h1.join(" ").contains("SEC2_HEADER"),
        "шапка новой секции: {h1:?}"
    );

    // (b) На текущей странице уже есть видимый текст -> страница НЕ переиспользуется.
    let body_b = format!(
        r#"<w:p><w:r><w:t>S1_BODY</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/><w:t>S1_SECOND_PAGE</w:t></w:r></w:p>
        <w:p><w:pPr>{sec1}</w:pPr></w:p>
        <w:p><w:r><w:t>LAND_BODY</w:t></w:r></w:p>
        {sec2_land}"#
    );
    let (_, layout_b) = layout_plain(package(&body_b, parts, rels));
    assert_eq!(
        layout_b.pages.len(),
        3,
        "непустая страница 2 не переиспользуется под nextPage"
    );
    assert!(
        layout_b.pages[1].width < layout_b.pages[1].height,
        "страница 2 остаётся портретной"
    );
    assert!(
        layout_b.pages[2].width > layout_b.pages[2].height,
        "альбомная секция открывается со страницы 3"
    );
}

#[test]
fn section_continuous_and_odd_page_on_empty_current_page() {
    // Continuous на пустой текущей странице после page break: без повторного разрыва.
    let cont = r#"<w:sectPr><w:type w:val="continuous"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360"/></w:sectPr>"#;
    let body_cont = format!(
        r#"<w:p><w:r><w:t>S1_BODY</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/></w:r></w:p>
        <w:p><w:pPr>{cont}</w:pPr></w:p>
        <w:p><w:r><w:t>CONT_BODY</w:t></w:r></w:p>
        {cont}"#
    );
    let (_, layout_c) = layout_plain(package(&body_cont, vec![], vec![]));
    assert_eq!(
        layout_c.pages.len(),
        2,
        "continuous не создаёт дополнительную пустую страницу"
    );

    // OddPage, когда пустая текущая страница уже нечётная (№3 после двух page break): переиспользуем №3.
    let odd = r#"<w:sectPr><w:type w:val="oddPage"/><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360"/></w:sectPr>"#;
    let body_odd = format!(
        r#"<w:p><w:r><w:t>S1_BODY</w:t></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/></w:r></w:p>
        <w:p><w:r><w:br w:type="page"/></w:r></w:p>
        <w:p><w:pPr>{odd}</w:pPr></w:p>
        <w:p><w:r><w:t>ODD_LAND_BODY</w:t></w:r></w:p>
        {odd}"#
    );
    let (_, layout_o) = layout_plain(package(&body_odd, vec![], vec![]));
    let odd_page = layout_o
        .pages
        .iter()
        .find(|p| {
            let mut ts = Vec::new();
            collect_item_texts(&p.items, &mut ts);
            ts.join(" ").contains("ODD_LAND_BODY")
        })
        .expect("страница с ODD_LAND_BODY");
    assert_eq!(
        odd_page.number, 3,
        "один из двух page break плюс oddPage не должен дать страницу 5: {odd_page:?}"
    );
    assert!(
        odd_page.width > odd_page.height,
        "страница 3 сразу альбомная"
    );
}
