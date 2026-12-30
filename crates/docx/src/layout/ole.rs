//! Геометрия инлайн-бокса для OLE-объектов `<w:object>` из VML-фигуры `<v:shape>`.
//!
//! Модель хранит `<w:object>` как `RunContent::Unknown` (lossless round-trip ADR-0014):
//! исходный XML сохранён verbatim, поэтому размеры превью берутся из него без новых
//! полей в `Run`/`Paragraph`/`Cell` и без изменения размеров структур модели.

use crate::model::{Inline, Paragraph, RunContent};

/// Размеры боксов превью `(ширина_px, высота_px)` в порядке следования объектов.
pub(crate) fn object_box_sizes(paragraph: &Paragraph) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    collect_from_inlines(&paragraph.runs, &mut out);
    out
}

fn collect_from_inlines(inlines: &[Inline], out: &mut Vec<(f32, f32)>) {
    for inline in inlines {
        match inline {
            Inline::Run(run) => {
                for content in &run.content {
                    if let RunContent::Unknown { xml, .. } = content {
                        if xml.contains("<w:object") || xml.contains(":object") {
                            out.extend(shape_style_boxes_px(xml));
                        }
                    }
                }
            }
            Inline::Hyperlink(link) => collect_from_inlines(&link.runs, out),
            Inline::Field(field) => collect_from_inlines(&field.result, out),
            _ => {}
        }
    }
}

/// Найти `<...:shape ...>` (не `shapetype`) и прочитать `width`/`height` из `style`.
fn shape_style_boxes_px(xml: &str) -> Vec<(f32, f32)> {
    let mut boxes = Vec::new();
    let bytes = xml.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = xml[pos..].find('<') {
        let lt = pos + rel;
        // Имя тега до первого пробела или `>`: локальная часть обязана быть `shape`.
        let name_end = xml[lt + 1..]
            .find(|c: char| c.is_whitespace() || c == '>')
            .map_or(xml.len(), |off| lt + 1 + off);
        let tag = &xml[lt + 1..name_end];
        let local = tag.rsplit(':').next().unwrap_or(tag);
        let after_name = xml[name_end..].chars().next().unwrap_or('>');
        if local == "shape" && after_name != '/' {
            let tag_end = xml[name_end..]
                .find('>')
                .map_or(xml.len(), |off| name_end + off);
            if let Some(style) = attr_value(&xml[name_end..tag_end], "style") {
                if let (Some(w_px), Some(h_px)) =
                    (css_style_px(style, "width"), css_style_px(style, "height"))
                {
                    if w_px > 0.0 && h_px > 0.0 && w_px.is_finite() && h_px.is_finite() {
                        boxes.push((w_px, h_px));
                    }
                }
            }
            pos = tag_end.saturating_add(1);
        } else {
            pos = name_end.max(lt + 1);
        }
        if pos >= bytes.len() {
            break;
        }
    }
    boxes
}

/// Значение атрибута с точным именем (`style`, не `joinstyle`) в фрагменте тега.
fn attr_value<'a>(tag_tail: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag_tail;
    while !rest.is_empty() {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace());
        if rest.is_empty() {
            return None;
        }
        let eq = rest.find('=')?;
        let key = rest[..eq].trim_end();
        let after_eq = rest[eq + 1..].trim_start_matches(|c: char| c.is_whitespace());
        let quote = after_eq.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let close = after_eq[1..].find(quote)?;
        if key == name || key.rsplit(':').next() == Some(name) {
            return Some(&after_eq[1..=close]);
        }
        rest = &after_eq[close + 2..];
    }
    None
}

fn css_style_px(style: &str, prop: &str) -> Option<f32> {
    for decl in style.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        if k.trim() == prop {
            return css_length_to_px(v.trim());
        }
    }
    None
}

/// CSS-длину (`pt`, `in`, `cm`, `mm`, `px` или число без единицы) перевести в px 96 dpi.
fn css_length_to_px(value: &str) -> Option<f32> {
    #[allow(clippy::cast_precision_loss)]
    const PX_PER_INCH: f32 = 96.0;
    let split = value
        .find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .unwrap_or(value.len());
    let num: f32 = value[..split].parse().ok()?;
    let unit = value[split..].trim().to_ascii_lowercase();
    let px = match unit.as_str() {
        "" | "px" => num,
        "pt" => num * PX_PER_INCH / 72.0,
        "pc" => num * 16.0,
        "in" => num * PX_PER_INCH,
        "cm" => num * PX_PER_INCH / 2.54,
        "mm" => num * PX_PER_INCH / 25.4,
        _ => return None,
    };
    Some(px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_style_extracts_exact_shape_box_not_shapetype_or_joinstyle() {
        let xml = r##"<w:object w:dxaOrig="1532"><v:shapetype id="t" style="width:999pt;height:999pt"><v:stroke joinstyle="miter"/></v:shapetype><v:shape id="s" type="#t" style="width:76.75pt;height:49.6pt" o:ole=""></v:shape></w:object>"##;
        let boxes = shape_style_boxes_px(xml);
        assert_eq!(boxes.len(), 1);
        assert!((boxes[0].0 - 76.75 * 96.0 / 72.0).abs() < 0.01);
        assert!((boxes[0].1 - 49.6 * 96.0 / 72.0).abs() < 0.01);
    }

    #[test]
    fn css_units_convert_to_px() {
        assert!((css_length_to_px("72pt").unwrap() - 96.0).abs() < 1e-4);
        assert!((css_length_to_px("1in").unwrap() - 96.0).abs() < 1e-4);
        assert!((css_length_to_px("25.4mm").unwrap() - 96.0).abs() < 1e-4);
        assert!((css_length_to_px("2.54cm").unwrap() - 96.0).abs() < 1e-4);
        assert_eq!(css_length_to_px("40px"), Some(40.0));
        assert_eq!(css_length_to_px("40"), Some(40.0));
        assert_eq!(css_length_to_px("bogus"), None);
    }
}
