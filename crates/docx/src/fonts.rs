//! Поиск семейств шрифтов, которых у вызывающего нет.
//!
//! Детектор — чистая функция над разобранной моделью: он не знает ни про wasm,
//! ни про реестр шрифтов, поэтому проверяется нативными тестами. Какие
//! семейства считать доступными, решает замыкание `known`; сам модуль ничего
//! не фильтрует.

use std::collections::BTreeMap;

use crate::model::inline::{Inline, Paragraph, Run};
use crate::model::raw::{RFonts, RawRPr};
use crate::model::style::{StyleTable, ThemeFonts};
use crate::model::table::Table;
use crate::model::{BlockItem, Body, Document};

/// Все семейства шрифтов, которые называет документ.
///
/// Обходятся все места модели, где может быть названо семейство: умолчания и
/// стили, тело документа, колонтитулы, сноски и комментарии. Имена сравниваются
/// без учёта регистра и возвращаются по одному разу в первом встреченном
/// написании, в порядке ключа в нижнем регистре — результат детерминирован.
/// Встроенные и неизвестные вызывающему семейства не фильтруются.
#[must_use]
pub fn font_families(doc: &Document) -> Vec<String> {
    let mut names = BTreeMap::new();
    let theme = &doc.styles.theme_fonts;
    collect_styles(&doc.styles, theme, &mut names);
    for name in [
        &theme.major_latin,
        &theme.minor_latin,
        &theme.major_east_asia,
        &theme.minor_east_asia,
        &theme.major_cs,
        &theme.minor_cs,
    ]
    .into_iter()
    .flatten()
    {
        insert_name(name, &mut names);
    }
    collect_numbering(doc, &mut names);
    collect_body(&doc.body, theme, &mut names);
    for header in doc.headers.values() {
        collect_body(&header.body, theme, &mut names);
    }
    for footer in doc.footers.values() {
        collect_body(&footer.body, theme, &mut names);
    }
    for note in doc.footnotes.iter().chain(&doc.endnotes) {
        collect_rpr(&note.mark_rpr, theme, &mut names);
        collect_blocks(&note.body, theme, &mut names);
    }
    for comment in &doc.comments {
        collect_blocks(&comment.body, theme, &mut names);
    }
    names.into_values().collect()
}

/// Семейства шрифтов, которые документ просит, а `known` их не знает.
///
/// Использует тот же обход, что [`font_families`]. Доступность решает только
/// `known`: функция не считает Carlito или Calibri известными сама — это дело
/// вызывающего реестра.
#[must_use]
pub fn missing_fonts(doc: &Document, known: impl Fn(&str) -> bool) -> Vec<String> {
    font_families(doc)
        .into_iter()
        .filter(|name| !known(name))
        .collect()
}

/// Семейства из `w:rFonts`: явные имена и имена, разрешённые через тему.
fn collect_rfonts(fonts: &RFonts, theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    for name in [&fonts.ascii, &fonts.h_ansi, &fonts.east_asia, &fonts.cs]
        .into_iter()
        .flatten()
    {
        insert_name(name, out);
    }
    for slot in [
        &fonts.ascii_theme,
        &fonts.h_ansi_theme,
        &fonts.east_asia_theme,
        &fonts.cs_theme,
    ] {
        if let Some(resolved) = slot.as_deref().and_then(|key| theme.resolve(key)) {
            insert_name(resolved, out);
        }
    }
}

/// Добавить имя гарнитуры с дедупликацией без учёта регистра.
fn insert_name(name: &str, out: &mut BTreeMap<String, String>) {
    let name = name.trim();
    if !name.is_empty() {
        out.entry(name.to_lowercase())
            .or_insert_with(|| name.to_owned());
    }
}

/// Семейства из свойств знака.
fn collect_rpr(rpr: &RawRPr, theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    if let Some(fonts) = &rpr.r_fonts {
        collect_rfonts(fonts, theme, out);
    }
}

/// Семейства шрифтов маркеров списков из `word/numbering.xml` (`w:lvl/w:rPr`).
fn collect_numbering(doc: &Document, out: &mut BTreeMap<String, String>) {
    let theme = &doc.styles.theme_fonts;
    for scheme in doc.numbering.abstract_nums.values() {
        for level in scheme.levels.values() {
            collect_rpr(&level.rpr, theme, out);
        }
    }
    for num in doc.numbering.nums.values() {
        for over in num.overrides.values() {
            if let Some(level) = &over.lvl {
                collect_rpr(&level.rpr, theme, out);
            }
        }
    }
}

/// Семейства из таблицы стилей: умолчания, стили абзаца, знака, таблиц и нумерации.
fn collect_styles(styles: &StyleTable, theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    collect_rpr(&styles.doc_defaults.r_pr, theme, out);
    for style in styles.paragraph.values() {
        collect_rpr(&style.rpr, theme, out);
    }
    for style in styles.character.values() {
        collect_rpr(&style.rpr, theme, out);
    }
    for style in styles.table.values() {
        collect_rpr(&style.rpr, theme, out);
        for conditional in &style.conditional {
            collect_rpr(&conditional.rpr, theme, out);
        }
    }
    for style in styles.numbering.values() {
        collect_rpr(&style.rpr, theme, out);
    }
}

/// Семейства из тела части: документа или колонтитула.
fn collect_body(body: &Body, theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    collect_blocks(&body.items, theme, out);
}

/// Семейства из блоков: абзацы и таблицы, включая вложенные.
fn collect_blocks(items: &[BlockItem], theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    for item in items {
        match item {
            BlockItem::Paragraph(paragraph) => collect_paragraph(paragraph, theme, out),
            BlockItem::Table(table) => collect_table(table, theme, out),
            BlockItem::SectPr(_) | BlockItem::Unknown { .. } => {}
        }
    }
}

/// Семейства из ячеек таблицы: содержимое ячейки — те же блоки.
fn collect_table(table: &Table, theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    for row in &table.rows {
        for cell in &row.cells {
            collect_blocks(&cell.items, theme, out);
        }
    }
}

/// Семейства из абзаца: знак абзаца и его inline-содержимое.
fn collect_paragraph(
    paragraph: &Paragraph,
    theme: &ThemeFonts,
    out: &mut BTreeMap<String, String>,
) {
    collect_rpr(&paragraph.mark_rpr, theme, out);
    collect_inlines(&paragraph.runs, theme, out);
}

/// Семейства из inline-содержимого: runs, ссылки и результаты полей.
fn collect_inlines(inlines: &[Inline], theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    for inline in inlines {
        match inline {
            Inline::Run(run) => collect_run(run, theme, out),
            Inline::Hyperlink(link) => collect_inlines(&link.runs, theme, out),
            Inline::Field(field) => collect_inlines(&field.result, theme, out),
            Inline::Symbol { font, .. } => insert_name(font, out),
            Inline::Bookmark(_)
            | Inline::Break(_)
            | Inline::Tab
            | Inline::Drawing(_)
            | Inline::Unknown { .. } => {}
        }
    }
}

/// Семейства из свойств знака и символов run'а.
fn collect_run(run: &Run, theme: &ThemeFonts, out: &mut BTreeMap<String, String>) {
    collect_rpr(&run.rpr, theme, out);
    for content in &run.content {
        if let crate::model::RunContent::Symbol { font, .. } = content {
            insert_name(font, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::numbering::{Lvl, LvlOverride, Num};
    use crate::model::raw::{NumPr, Toggle};
    use crate::model::{Document, NumFmt, NumId, RawPPr, RunContent, ThemeFonts};

    // Полная сборка `Document` без сокращений модели — тест длиннее лимита строк.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn discovers_symbol_inline_symbols_override_fonts_and_theme_slots() {
        let theme = ThemeFonts {
            major_latin: Some("ThemeMajor".into()),
            minor_latin: Some("ThemeMinor".into()),
            major_east_asia: None,
            minor_east_asia: None,
            major_cs: None,
            minor_cs: None,
        };
        let lvl = Lvl {
            ilvl: 0,
            start: 1,
            num_fmt: NumFmt::Decimal,
            lvl_text: "%1.".into(),
            lvl_jc: None,
            suff: crate::model::LevelSuffix::Tab,
            ppr: RawPPr::default(),
            rpr: RawRPr {
                r_fonts: Some(RFonts {
                    ascii: Some("OverrideLvlFont".into()),
                    ..RFonts::default()
                }),
                b: Some(Toggle::On),
                ..RawRPr::default()
            },
            restart: None,
            pstyle: None,
            is_lgl: false,
            pic_bullet_id: None,
            tentative: false,
        };
        let mut numbering = crate::model::NumberingTable::default();
        numbering.nums.insert(
            NumId::new(9),
            Num {
                id: NumId::new(9),
                abstract_id: crate::model::AbstractNumId::new(99),
                overrides: [(
                    0,
                    LvlOverride {
                        start_override: None,
                        lvl: Some(lvl),
                    },
                )]
                .into_iter()
                .collect(),
                picture_bullet_id: None,
            },
        );

        let run = Run {
            id: doc_converter_core::NodeId::new(2),
            rpr: Box::new(RawRPr {
                r_fonts: Some(RFonts {
                    ascii: None,
                    h_ansi: None,
                    east_asia: None,
                    cs: None,
                    hint: None,
                    ascii_theme: Some("majorHAnsi".into()),
                    h_ansi_theme: Some("minorHAnsi".into()),
                    east_asia_theme: Some("minorEastAsia".into()),
                    cs_theme: Some("majorBidi".into()),
                }),
                ..RawRPr::default()
            }),
            style_ref: None,
            content: vec![RunContent::Symbol {
                font: "RunSymFont".into(),
                char: '•',
            }],
        };
        let paragraph = Paragraph {
            id: doc_converter_core::NodeId::new(1),
            ppr: Box::new(RawPPr {
                num_pr: Some(NumPr::default()),
                ..RawPPr::default()
            }),
            mark_rpr: Box::default(),
            runs: vec![
                Inline::Run(run),
                Inline::Symbol {
                    font: "InlineSymFont".into(),
                    char: '§',
                },
            ],
            style_ref: None,
            numbering_ref: Some(NumId::new(9)),
            section_break: None,
        };
        let doc = Document {
            id: doc_converter_core::NodeId::new(0),
            body: Body {
                id: doc_converter_core::NodeId::new(10),
                items: vec![BlockItem::Paragraph(paragraph)],
                sections: Vec::new(),
            },
            styles: StyleTable {
                theme_fonts: theme,
                ..StyleTable::default()
            },
            numbering,
            settings: crate::model::Settings::default(),
            metadata: crate::model::Metadata::default(),
            rels: crate::model::Relationships::default(),
            footnotes: Vec::new(),
            endnotes: Vec::new(),
            comments: Vec::new(),
            headers: BTreeMap::new(),
            footers: BTreeMap::new(),
            warnings: Vec::new(),
            media: Vec::new(),
            edits: crate::model::RunEdits::default(),
        };
        let families = font_families(&doc);
        for expected in [
            "ThemeMajor",
            "ThemeMinor",
            "OverrideLvlFont",
            "RunSymFont",
            "InlineSymFont",
        ] {
            assert!(
                families.iter().any(|f| f == expected),
                "нет {expected}: {families:?}"
            );
        }
    }
}
