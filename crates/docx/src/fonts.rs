//! Поиск семейств шрифтов, которых у вызывающего нет.
//!
//! Детектор — чистая функция над разобранной моделью: он не знает ни про wasm,
//! ни про реестр шрифтов, поэтому проверяется нативными тестами. Какие
//! семейства считать доступными, решает замыкание `known`; сам модуль ничего
//! не фильтрует.

use std::collections::BTreeMap;

use crate::model::inline::{Inline, Paragraph, Run};
use crate::model::raw::{RFonts, RawRPr};
use crate::model::style::StyleTable;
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
    collect_styles(&doc.styles, &mut names);
    collect_body(&doc.body, &mut names);
    for header in doc.headers.values() {
        collect_body(&header.body, &mut names);
    }
    for footer in doc.footers.values() {
        collect_body(&footer.body, &mut names);
    }
    for note in doc.footnotes.iter().chain(&doc.endnotes) {
        collect_rpr(&note.mark_rpr, &mut names);
        collect_blocks(&note.body, &mut names);
    }
    for comment in &doc.comments {
        collect_blocks(&comment.body, &mut names);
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

/// Семейства из `w:rFonts`: латиница, `ANSI`, восточноазиатские и сложные скрипты.
fn collect_rfonts(fonts: &RFonts, out: &mut BTreeMap<String, String>) {
    for name in [&fonts.ascii, &fonts.h_ansi, &fonts.east_asia, &fonts.cs]
        .into_iter()
        .flatten()
    {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        out.entry(name.to_lowercase())
            .or_insert_with(|| name.to_owned());
    }
}

/// Семейства из свойств знака.
fn collect_rpr(rpr: &RawRPr, out: &mut BTreeMap<String, String>) {
    if let Some(fonts) = &rpr.r_fonts {
        collect_rfonts(fonts, out);
    }
}

/// Семейства из таблицы стилей: умолчания, стили абзаца, знака, таблиц и нумерации.
fn collect_styles(styles: &StyleTable, out: &mut BTreeMap<String, String>) {
    collect_rpr(&styles.doc_defaults.r_pr, out);
    for style in styles.paragraph.values() {
        collect_rpr(&style.rpr, out);
    }
    for style in styles.character.values() {
        collect_rpr(&style.rpr, out);
    }
    for style in styles.table.values() {
        collect_rpr(&style.rpr, out);
        for conditional in &style.conditional {
            collect_rpr(&conditional.rpr, out);
        }
    }
    for style in styles.numbering.values() {
        collect_rpr(&style.rpr, out);
    }
}

/// Семейства из тела части: документа или колонтитула.
fn collect_body(body: &Body, out: &mut BTreeMap<String, String>) {
    collect_blocks(&body.items, out);
}

/// Семейства из блоков: абзацы и таблицы, включая вложенные.
fn collect_blocks(items: &[BlockItem], out: &mut BTreeMap<String, String>) {
    for item in items {
        match item {
            BlockItem::Paragraph(paragraph) => collect_paragraph(paragraph, out),
            BlockItem::Table(table) => collect_table(table, out),
            BlockItem::SectPr(_) | BlockItem::Unknown { .. } => {}
        }
    }
}

/// Семейства из ячеек таблицы: содержимое ячейки — те же блоки.
fn collect_table(table: &Table, out: &mut BTreeMap<String, String>) {
    for row in &table.rows {
        for cell in &row.cells {
            collect_blocks(&cell.items, out);
        }
    }
}

/// Семейства из абзаца: знак абзаца и его inline-содержимое.
fn collect_paragraph(paragraph: &Paragraph, out: &mut BTreeMap<String, String>) {
    collect_rpr(&paragraph.mark_rpr, out);
    collect_inlines(&paragraph.runs, out);
}

/// Семейства из inline-содержимого: runs, ссылки и результаты полей.
fn collect_inlines(inlines: &[Inline], out: &mut BTreeMap<String, String>) {
    for inline in inlines {
        match inline {
            Inline::Run(run) => collect_run(run, out),
            Inline::Hyperlink(link) => collect_inlines(&link.runs, out),
            Inline::Field(field) => collect_inlines(&field.result, out),
            Inline::Bookmark(_)
            | Inline::Break(_)
            | Inline::Tab
            | Inline::Symbol { .. }
            | Inline::Drawing(_)
            | Inline::Unknown { .. } => {}
        }
    }
}

/// Семейства из свойств знака run'а.
fn collect_run(run: &Run, out: &mut BTreeMap<String, String>) {
    collect_rpr(&run.rpr, out);
}
