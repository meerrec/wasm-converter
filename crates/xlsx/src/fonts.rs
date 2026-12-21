//! Сбор гарнитур, которые книга требует от системы или внешней библиотеки.

use std::collections::HashSet;

use crate::model::Workbook;

/// Имена гарнитур из обычных и дифференциальных форматов книги.
///
/// Сначала идут шрифты таблицы стилей, затем шрифты условного форматирования.
/// Пробелы по краям удаляются, пустые имена пропускаются, а повторы без учёта
/// регистра оставляются только один раз — с написанием первого вхождения.
#[must_use]
pub fn font_families(workbook: &Workbook) -> Vec<String> {
    let styles = workbook.styles();
    let names = styles.fonts().map(|font| font.name.as_str()).chain(
        styles
            .dxfs()
            .filter_map(|dxf| dxf.font.as_ref().map(|font| font.name.as_str())),
    );

    let mut seen = HashSet::new();
    let mut families = Vec::new();
    for name in names {
        let name = name.trim();
        if !name.is_empty() && seen.insert(normalize(name)) {
            families.push(name.to_owned());
        }
    }
    families
}

/// Гарнитуры книги, которые предикат `known` не считает доступными.
///
/// Порядок и написание результата совпадают с [`font_families`]. Доступность
/// решает только вызывающий (обычно `FontRegistry::has_family`, уже нечувствительный
/// к регистру): функция не считает Carlito или Calibri известными сама.
#[must_use]
pub fn missing_fonts(workbook: &Workbook, known: impl Fn(&str) -> bool) -> Vec<String> {
    font_families(workbook)
        .into_iter()
        .filter(|name| !known(name))
        .collect()
}

fn normalize(name: &str) -> String {
    name.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{Dxf, Font, SharedStrings, StyleTable, Theme};

    fn font(name: &str) -> Font {
        Font {
            name: name.to_owned(),
            ..Font::default()
        }
    }

    fn dxf(name: &str) -> Dxf {
        Dxf {
            font: Some(font(name)),
            ..Dxf::default()
        }
    }

    fn workbook(fonts: Vec<Font>, dxfs: Vec<Dxf>) -> Workbook {
        let styles = StyleTable::new(Vec::new(), fonts, Vec::new(), Vec::new(), BTreeMap::new())
            .with_dxfs(dxfs);
        Workbook::new(
            Vec::new(),
            SharedStrings::default(),
            styles,
            Theme::default(),
            false,
        )
    }

    #[test]
    fn collects_style_and_dxf_fonts_in_deterministic_order() {
        let book = workbook(
            vec![font("Calibri"), font("Arial")],
            vec![dxf("Aptos"), Dxf::default(), dxf("calibri")],
        );

        let expected = vec!["Calibri", "Arial", "Aptos"];
        assert_eq!(font_families(&book), expected);
        assert_eq!(font_families(&book), expected);
    }

    #[test]
    fn trims_and_dedups_names_case_insensitively() {
        let book = workbook(
            vec![
                font("  Calibri \n"),
                font("calibri"),
                font("CALIBRI"),
                font(" \t "),
                font("Arial"),
            ],
            vec![dxf(" ARIAL "), dxf(" Aptos ")],
        );

        assert_eq!(font_families(&book), ["Calibri", "Arial", "Aptos"]);
    }

    #[test]
    fn missing_fonts_uses_the_known_predicate() {
        let book = workbook(
            vec![font("Calibri"), font("Arial"), font("Times New Roman")],
            Vec::new(),
        );
        let known = [" calibri ".to_owned(), "ARIAL".to_owned()];

        assert_eq!(
            missing_fonts(&book, |name| known
                .iter()
                .any(|known| normalize(known) == normalize(name))),
            ["Times New Roman"]
        );
    }

    #[test]
    fn missing_fonts_keeps_dxf_order_and_dedup() {
        let book = workbook(vec![font("Calibri"), font("Aptos")], vec![dxf("Arial")]);
        let known = ["calibri", " ARIAL "];

        assert_eq!(
            missing_fonts(&book, |name| known
                .iter()
                .any(|known| normalize(known) == normalize(name))),
            ["Aptos"]
        );
        assert!(missing_fonts(&book, |_| true).is_empty());
    }
}
