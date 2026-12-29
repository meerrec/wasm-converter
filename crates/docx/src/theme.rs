//! Разбор схемы шрифтов `word/theme/theme1.xml` (`a:fontScheme`).
//!
//! Нужны только гарнитуры `a:majorFont`/`a:minorFont` (`a:latin`, `a:ea`, `a:cs`):
//! их подставляет каскад `w:rFonts` вместо `w:*Theme` (ECMA-376 §17.3.2.4).
//! Цвета, форматные схемы и остальные части темы для шрифта не нужны.

use doc_converter_core::xml::XmlReader;
use quick_xml::events::{BytesStart, Event};

use crate::context::ParseCtx;
use crate::error::{Error, Result};
use crate::model::style::ThemeFonts;
use crate::xml::{attributes, find, local_name};

/// Разобрать часть темы и вернуть гарнитуры схемы шрифтов.
///
/// Части схемы `majorFont`/`minorFont` вне `a:fontScheme` не встречаются внутри
/// других смысловых узлов, поэтому достаточно обхода потока с глубиной вложенности.
///
/// # Errors
/// [`Error::malformed`] — битый XML или обрыв потока до закрытия корня;
/// [`Error::TooManyWarnings`] — предупреждений стало больше порога.
#[inline(never)]
pub(crate) fn parse(bytes: &[u8], _ctx: &mut ParseCtx, part: &str) -> Result<ThemeFonts> {
    let mut reader = XmlReader::preserving(bytes, part);
    let mut fonts = ThemeFonts::default();
    let mut depth = 0usize;
    // `true` — внутри `a:majorFont`, `false` — внутри `a:minorFont`.
    let mut group: Option<bool> = None;
    let mut group_depth = 0usize;

    loop {
        let Some(event) = reader.next_significant()? else {
            return Err(Error::malformed(
                part,
                "unexpected end of input inside theme XML",
            ));
        };
        match event {
            Event::Start(element) => {
                let name_tag = element.name();
                let name = local_name(name_tag.as_ref());
                if name == b"majorFont" || name == b"minorFont" {
                    depth += 1;
                    group = Some(name == b"majorFont");
                    group_depth = depth;
                } else if let Some(is_major) = group {
                    // `read_slot` дочитывает элемент до своего `End`, поэтому
                    // глубина открытого `majorFont`/`minorFont` не меняется.
                    read_slot(&mut reader, &element, false, part, is_major, &mut fonts)?;
                } else {
                    depth += 1;
                }
            }
            Event::Empty(element) => {
                if let Some(is_major) = group {
                    read_slot(&mut reader, &element, true, part, is_major, &mut fonts)?;
                }
            }
            Event::End(_) => {
                if group.is_some() && depth == group_depth {
                    group = None;
                }
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Ok(fonts);
                }
            }
            _ => {}
        }
    }
}

/// Прочитать `a:latin`/`a:ea`/`a:cs` внутри `majorFont` или `minorFont`.
///
/// # Errors
/// Как у [`parse`].
fn read_slot(
    reader: &mut XmlReader<'_>,
    element: &BytesStart<'_>,
    empty: bool,
    part: &str,
    is_major: bool,
    fonts: &mut ThemeFonts,
) -> Result<()> {
    let name_tag = element.name();
    let name = local_name(name_tag.as_ref());
    if !matches!(name, b"latin" | b"ea" | b"cs") {
        skip_subtree(reader, empty, part)?;
        return Ok(());
    }
    let attrs = attributes(element, part)?;
    let typeface = find(&attrs, "typeface")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    skip_subtree(reader, empty, part)?;
    let slot: &mut Option<String> = match (is_major, name) {
        (true, b"latin") => &mut fonts.major_latin,
        (false, b"latin") => &mut fonts.minor_latin,
        (true, b"ea") => &mut fonts.major_east_asia,
        (false, b"ea") => &mut fonts.minor_east_asia,
        (true, b"cs") => &mut fonts.major_cs,
        (false, b"cs") => &mut fonts.minor_cs,
        _ => return Ok(()),
    };
    *slot = typeface;
    Ok(())
}

/// Дочитать элемент до его закрывающего тега с учётом вложенных одноимённых тегов.
///
/// # Errors
/// [`Error::malformed`] — поток кончился раньше закрывающего тега.
fn skip_subtree(reader: &mut XmlReader<'_>, empty: bool, part: &str) -> Result<()> {
    if empty {
        return Ok(());
    }
    let mut depth = 1usize;
    while depth > 0 {
        match reader.next_significant()? {
            Some(Event::Start(_)) => depth += 1,
            Some(Event::End(_)) => depth -= 1,
            Some(_) => {}
            None => return Err(Error::malformed(part, "unclosed element in theme XML")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(xml: &str) -> ThemeFonts {
        let mut ctx = ParseCtx::new();
        parse(xml.as_bytes(), &mut ctx, "word/theme/theme1.xml").expect("разбор темы")
    }

    #[test]
    fn reads_major_and_minor_font_slots() {
        let fonts = parse_str(
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements><a:fontScheme name="Custom"><a:majorFont><a:latin typeface="Cambria"/><a:ea typeface="Arial"/><a:cs typeface="Arial"/></a:majorFont><a:minorFont><a:latin typeface="Calibri"></a:latin><a:ea typeface=""/><a:cs typeface="Times New Roman"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>"#,
        );
        assert_eq!(fonts.major_latin.as_deref(), Some("Cambria"));
        assert_eq!(fonts.minor_latin.as_deref(), Some("Calibri"));
        assert_eq!(fonts.major_east_asia.as_deref(), Some("Arial"));
        assert_eq!(fonts.minor_east_asia, None);
        assert_eq!(fonts.minor_cs.as_deref(), Some("Times New Roman"));
        assert_eq!(fonts.resolve("majorHAnsi"), Some("Cambria"));
        assert_eq!(fonts.resolve("minorEastAsia"), Some("Calibri"));
        assert_eq!(fonts.resolve("minorBidi"), Some("Times New Roman"));
        assert_eq!(fonts.resolve("unknownTheme"), None);
    }

    #[test]
    fn empty_theme_has_no_fonts() {
        let fonts = parse_str(
            r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:themeElements/></a:theme>"#,
        );
        assert!(fonts.is_empty());
    }

    #[test]
    fn malformed_theme_is_an_error() {
        let mut ctx = ParseCtx::new();
        assert!(parse(
            b"<a:theme><a:fontScheme>",
            &mut ctx,
            "word/theme/theme1.xml"
        )
        .is_err());
    }
}
