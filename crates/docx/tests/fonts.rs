//! Тесты детектора недостающих семейств шрифтов.
//!
//! Детектор — чистая функция над моделью, поэтому проверяется нативно: wasm
//! здесь не нужен, а фикстуры те же, что у раскладки. Отсутствие фикстуры
//! роняет тест, а не пропускает его.
//!
//! Генератор фикстур кладёт в `docDefaults` `w:eastAsia="SimSun"` и
//! `w:cs="Arial"`, поэтому документ называет и их. Тесты не перечисляют этот
//! набор целиком: они знают всё, кроме проверяемого семейства, — так проверка
//! не ломается от смены умолчаний генератора.

use std::path::{Path, PathBuf};

use doc_converter_docx::{font_families, missing_fonts, open};

/// Каталог с фикстурами.
fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-fixtures/docx")
}

/// Путь к фикстуре; отсутствие фикстуры роняет тест, а не пропускает его.
fn fixture_path(name: &str) -> PathBuf {
    let path = fixtures_dir().join(name);
    assert!(path.exists(), "нет фикстуры {}", path.display());
    path
}

/// Разобрать фикстуру.
fn load(name: &str) -> doc_converter_docx::model::Document {
    let path = fixture_path(name);
    let bytes =
        std::fs::read(&path).unwrap_or_else(|_| panic!("Не удалось прочитать {}", path.display()));
    open(bytes).unwrap_or_else(|e| panic!("Не удалось разобрать {}: {e}", path.display()))
}

/// Всё известно, кроме `Noto Naskh Arabic`.
fn knows_everything_but_noto(name: &str) -> bool {
    !name.eq_ignore_ascii_case("Noto Naskh Arabic")
}

#[test]
fn names_the_family_the_document_asks_for() {
    let doc = load("rtl/arabic_noto.docx");
    assert_eq!(
        missing_fonts(&doc, knows_everything_but_noto),
        vec!["Noto Naskh Arabic"]
    );
}

#[test]
fn nothing_is_missing_when_every_family_is_known() {
    let doc = load("rtl/arabic_noto.docx");
    let missing = missing_fonts(&doc, |_| true);
    assert!(missing.is_empty(), "лишние семейства: {missing:?}");
}

#[test]
fn document_without_the_family_reports_nothing() {
    // `arabic_basic` не называет Noto: его прогон наследует умолчания.
    let doc = load("rtl/arabic_basic.docx");
    let missing = missing_fonts(&doc, knows_everything_but_noto);
    assert!(missing.is_empty(), "лишние семейства: {missing:?}");
}

#[test]
fn all_families_include_east_asia_and_deduplicate_case_insensitively() {
    let doc = load("rtl/arabic_noto.docx");
    let families = font_families(&doc);

    // SimSun приходит из w:eastAsia, Arial — из w:cs; отсутствие файла или
    // наличие семейства в движке полный список не фильтрует.
    assert!(families.iter().any(|name| name == "SimSun"), "{families:?}");
    assert!(families.iter().any(|name| name == "Arial"), "{families:?}");
    let noto = families
        .iter()
        .filter(|name| name.eq_ignore_ascii_case("Noto Naskh Arabic"))
        .count();
    assert_eq!(noto, 1, "семейства: {families:?}");
}

#[test]
fn deduplicates_case_insensitively() {
    // Семейство названо и в `w:ascii`, и в `w:hAnsi`, и в `w:cs`: в списке оно
    // одно, в первом встреченном написании.
    let doc = load("rtl/arabic_noto.docx");
    let missing = missing_fonts(&doc, |_| false);
    let noto = missing
        .iter()
        .filter(|name| name.eq_ignore_ascii_case("Noto Naskh Arabic"))
        .count();
    assert_eq!(noto, 1, "семейства: {missing:?}");
}
