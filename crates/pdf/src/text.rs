//! Текст ячейки в операциях PDF.
//!
//! Перенос — [`break_lines`] из `doc-converter-render`, тот же вызов, что и в
//! canvas-пути (`xlsx::paint::wrap_layout`), с тем же шрифтом и кеглем в
//! пикселях. Точки разрыва совпадают по построению, а не по договорённости
//! (ADR-0007).
//!
//! Начертание (`pdf_font`) выбирает и файл замера: полужирный и курсив
//! меряются своим лицом семейства, как в canvas-пути, — иначе точки разрыва
//! разъехались бы между экраном и PDF. Лицо без собственного файла меряется
//! regular'ом семейства.

use std::ops::Range;

use doc_converter_render::display_list::TextAlign;
use doc_converter_render::font::{FontFaceKey, FontRegistry};
use doc_converter_render::text_measure::{
    break_lines_xlsx_face, measure_text_face, paragraph_ranges,
};
use doc_converter_xlsx::layout::{INDENT_UNIT_PX, PX_PER_POINT};
use doc_converter_xlsx::model::VerticalAlign;

use crate::layout::{PageGeometry, RectPx};
use crate::pdf::ops::{FontId, Op, PaintMode, Point, Pt, TextItem};
use crate::styles::{to_pdf_color, CellStyle};

/// Поля текста внутри ячейки, пиксели раскладки.
///
/// То же число, что `TEXT_PADDING` canvas-пути (`xlsx::paint`): текст в ячейке
/// на экране и в PDF должен стоять одинаково.
const TEXT_PADDING_PX: f32 = 4.0 / 3.0;
const PX_PER_MM100: f32 = 96.0 / 2540.0;

/// Кегль XLSX в пункте PDF, как его пишет `LibreOffice`.
///
/// Probe с regular/bold 10, 11, 12 и 12.75 pt дал `Tf` 10.006, 10.998,
/// 11.991 и 12.813: LO сначала округляет кегль до 0.1 pt, затем до
/// целого 1/100 мм. Print scale применяется уже после этого преобразования.
fn quantize_font_size_pt(size_pt: f32) -> f32 {
    const PT_PER_MM100: f32 = 72.0 / 2540.0;
    let tenth_pt = (size_pt * 10.0).round() / 10.0;
    (tenth_pt / PT_PER_MM100).round() * PT_PER_MM100
}

/// Excel показывает и печатает в ячейке не больше 1024 символов; остаток
/// доступен в строке формул, но не продолжает overflow на соседние столбцы.
const MAX_DISPLAYED_CELL_CHARS: usize = 1024;

/// Видимая часть значения ячейки, общая для измерения overflow и PDF-painter.
/// Возврат среза не копирует длинную строку и не разрывает UTF-8 внутри символа.
#[must_use]
pub fn displayed_text(text: &str) -> &str {
    text.char_indices()
        .nth(MAX_DISPLAYED_CELL_CHARS)
        .map_or(text, |(index, _)| &text[..index])
}

/// Ширина, в которую должен уместиться текст ячейки: без полей по краям.
///
/// В пикселях раскладки — тех же, в которых задан [`RectPx`]: масштаб печати
/// сюда не входит. Вёрстка считает переносы при 100 %, как canvas, а масштаб
/// применяется при записи операций ([`PageGeometry::px_to_pt`] и кегль
/// [`Op::SetFontSize`]). Иначе при масштабе ≠ 100 % перенос решался бы по
/// ширине в одних единицах, а рисовался в других: строки вылезали за ячейку.
#[must_use]
pub fn inner_width_px(rect: RectPx) -> f32 {
    rect.w - TEXT_PADDING_PX * 2.0
}

/// Заменить число, не помещающееся в ячейку, решётками — как Excel.
///
/// Canvas показывает то же самое (`xlsx::paint::HASHES`), иначе на экране
/// было бы видно число, а в PDF — нет.
#[must_use]
pub fn clip_number(
    text: String,
    size_px: f32,
    inner_w_px: f32,
    family: Option<&str>,
    key: FontFaceKey,
    fonts: &mut FontRegistry,
) -> String {
    let font = fonts.resolve_family(family);
    let size_px = quantize_font_size_pt(size_px / PX_PER_POINT) * PX_PER_POINT;
    if fonts.measure_face(font, key, size_px, &text).width > inner_w_px {
        return String::from("#####");
    }
    text
}

/// Нарисовать текст в прямоугольнике ячейки.
///
/// `rect` — прямоугольник ячейки в пикселях раскладки. Кегль и перенос берутся
/// из стиля при 100 %: перенос не зависит от масштаба, как и в Excel, — а
/// масштаб печати применяется к готовым координатам и к кеглю при записи
/// операций. Пустой текст, нулевая ячейка и текст без единой строки после
/// переноса не рисуют ничего. Строки целиком вне `clip` не эмитятся (поток
/// остаётся целым для `pdftotext`/`ToUnicode`); если видимая строка всё же
/// пересекает горизонтальную границу `clip` (длинный баннер `mergeCell` или
/// `text_overflow` шире полосы) либо перенесённая строка целиком уходит за
/// вертикальные границы `rect` (строка выходит за бордюр строки, как у холста
/// с `PushClip`), вокруг вывода ставится один PDF clip path `q`/`W n`/`Q` на
/// ячейку, а внутри полосы клип-операторы не добавляются.
#[allow(clippy::too_many_arguments)]
pub fn draw_cell_text(
    ops: &mut Vec<Op>,
    fonts: &mut FontRegistry,
    pdf_font: &FontId,
    page: &PageGeometry,
    text: &str,
    style: &CellStyle,
    rect: RectPx,
    clip: Option<RectPx>,
) {
    let padding_px = TEXT_PADDING_PX;
    let indent_px = f32::from(style.indent) * INDENT_UNIT_PX;
    let inner_w_px = rect.w - padding_px * 2.0 - indent_px;
    if text.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 || inner_w_px <= 0.0 {
        return;
    }

    // Кегль для замера — при 100 %: перенос обязан совпадать с canvas-путём и
    // не зависеть от масштаба печати. Print scale умножает уже квантованный кегль.
    let font_size_pt = quantize_font_size_pt(style.font_size_pt);
    let size_px = font_size_pt * PX_PER_POINT;
    let font_id = fonts.resolve_family(style.family.as_deref());
    let key = FontFaceKey::of(style.bold, style.italic);
    let lines: Vec<Range<usize>> = if style.wrap {
        break_lines_xlsx_face(fonts, font_id, key, size_px, text, inner_w_px)
    } else {
        paragraph_ranges(text)
    };
    if lines.is_empty() {
        return;
    }

    let metrics = fonts.measure_face(font_id, key, size_px, "");
    // `LibreOffice` EditEngine ведёт шаг строки в целых 1/100 mm: переводит
    // em-бокс (`ascent - descent`) в mm100 вверх до целого и накапливает базовые
    // линии в целых mm100. Измерено на PDF LibreOffice: 10 pt (Arial) → 395
    // mm100 (11,19685 pt), 12 pt → 473 mm100 (13,40551 pt) — вместо дробных
    // 394,1 / 472,9 mm100 сырого hhea.
    let em_mm100 = ((metrics.ascent - metrics.descent) / PX_PER_POINT * (2540.0 / 72.0)).ceil();
    let em_height_px = em_mm100 * PX_PER_MM100;
    let first_baseline_px = first_baseline_y_px(
        style.vertical,
        rect,
        padding_px,
        metrics.ascent,
        metrics.descent,
        em_height_px,
        lines.len(),
    );

    // Собираем только строки, пересекающие прямоугольник `clip` (как на main).
    let mut visible: Vec<(&str, f32, f32)> = Vec::with_capacity(lines.len());
    let mut crosses_x = false;
    let mut outside_cell_y = false;
    for (index, range) in lines.iter().enumerate() {
        let line = &text[range.clone()];
        let width_px = measure_text_face(fonts, font_id, key, size_px, line);
        let line_x_px = match style.align {
            TextAlign::Center => rect.x + (rect.w - width_px) / 2.0,
            TextAlign::Right => rect.x + rect.w - padding_px - width_px,
            TextAlign::Left | TextAlign::Justify => rect.x + padding_px + indent_px,
        };
        #[allow(clippy::cast_precision_loss)]
        let baseline_px = first_baseline_px + em_height_px * index as f32;
        let line_top = baseline_px - metrics.ascent;
        let line_bottom = baseline_px - metrics.descent;
        if let Some(clip) = clip {
            // По вертикали строки целиком вне `clip` не эмитятся; по горизонтали
            // полосы текст обрезает PDF clip path (`W n`), а целая строка
            // остаётся в потоке (ToUnicode/`pdftotext` и печать merge-частей на
            // соседних полосах не ломаются).
            if line_top >= clip.y + clip.h || line_bottom <= clip.y {
                continue;
            }
            let line_right = line_x_px + width_px;
            if line_x_px < clip.x - 0.05 || line_right > clip.x + clip.w + 0.05 {
                crosses_x = true;
            }
        }
        if line.trim().is_empty() {
            continue;
        }
        // Холст уже ограничивает перенесённый текст прямоугольником ячейки
        // (`PushClip` в `xlsx::paint::draw_text`), а в PDF раньше обрезалась
        // только полоса страницы: хвостовая строка выходила ниже бордюра ячейки
        // и наезжала на следующую строку листа. Здесь добавляем визуальный
        // PDF clip path по ячейке, но все строки оставляем в потоке для
        // `pdftotext`/`ToUnicode` и совпадения с `DisplayList` холста.
        if style.wrap && (line_top >= rect.y + rect.h || line_bottom <= rect.y) {
            outside_cell_y = true;
        }
        visible.push((line, line_x_px, baseline_px));
    }

    let active_clip = active_clip_rect(rect, clip, crosses_x, outside_cell_y);
    if let Some(c) = active_clip {
        ops.push(Op::SaveGraphicsState);
        ops.push(Op::DrawPolygon {
            polygon: crate::chart::rect_polygon(page, c, PaintMode::Clip),
        });
    }
    let text_color = if style.text_color_auto && lines.len() > 1 {
        doc_converter_xlsx::paint::auto_contrast_text_color(style.fill)
    } else {
        style.text_color
    };
    ops.push(Op::SetFillColor {
        col: to_pdf_color(text_color),
    });

    for (line, line_x_px, baseline_px) in visible {
        let cursor_x_pt = page.px_to_pt(line_x_px) + page.origin_x_pt();
        let baseline_y_pt = page.y_px_to_pt(baseline_px) + page.origin_y_pt();

        // Каждый фрагмент — своё `BT`/`ET`: `Td` внутри текстовой секции
        // смещает начало относительно предыдущего, а координаты у нас
        // абсолютные.
        ops.push(Op::StartTextSection);
        ops.push(Op::SetTextCursor {
            pos: Point {
                x: Pt(cursor_x_pt),
                y: Pt(page.height_pt() - baseline_y_pt),
            },
        });
        ops.push(Op::SetFontSize {
            size: Pt(font_size_pt * page.scale()),
            font: pdf_font.clone(),
        });
        ops.push(Op::WriteText {
            items: vec![TextItem::Text(line.to_owned())],
            font: pdf_font.clone(),
        });
        ops.push(Op::EndTextSection);
    }
    if active_clip.is_some() {
        ops.push(Op::RestoreGraphicsState);
    }
}

/// Первая базовая линия текста в пикселях раскладки по вертикальному
/// выравниванию стиля (`Center` и `Bottom` опираются на блок из `em_height_px`).
#[allow(clippy::too_many_arguments)]
fn first_baseline_y_px(
    vertical: VerticalAlign,
    rect: RectPx,
    padding_px: f32,
    ascent_px: f32,
    descent_px: f32,
    em_height_px: f32,
    line_count: usize,
) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let block_h_px = em_height_px * line_count as f32;
    #[allow(clippy::cast_precision_loss)]
    let preceding_h_px = em_height_px * (line_count - 1) as f32;
    match vertical {
        VerticalAlign::Top => rect.y + padding_px + ascent_px,
        VerticalAlign::Center => rect.y + (rect.h - block_h_px) / 2.0 + ascent_px,
        VerticalAlign::Bottom | VerticalAlign::Justify | VerticalAlign::Distributed => {
            rect.y + rect.h - padding_px + descent_px - preceding_h_px
        }
    }
}

/// Область одного PDF clip path вокруг вывода ячейки: вертикальные границы
/// ячейки (в общем случае с учётом полосы `clip`), а при горизонтальном
/// переполнении — и границы полосы либо ячейки.
#[must_use]
fn active_clip_rect(
    rect: RectPx,
    clip: Option<RectPx>,
    crosses_x: bool,
    outside_cell_y: bool,
) -> Option<RectPx> {
    if outside_cell_y {
        return Some(match clip {
            Some(c) => {
                let x0 = if crosses_x { rect.x.max(c.x) } else { c.x };
                let x1 = if crosses_x {
                    (rect.x + rect.w).min(c.x + c.w)
                } else {
                    c.x + c.w
                };
                let y0 = rect.y.max(c.y);
                let y1 = (rect.y + rect.h).min(c.y + c.h);
                RectPx::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
            }
            None => rect,
        });
    }
    if crosses_x {
        clip
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::PageConfig;

    fn test_fonts() -> FontRegistry {
        let mut fonts = FontRegistry::new(16);
        for (family, file) in [
            ("Liberation Sans", "liberationsans-regular.ttf"),
            ("Liberation Serif", "liberationserif-regular.ttf"),
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packages/fonts/fonts")
                .join(file);
            let bytes =
                std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            fonts
                .register_family(family, bytes)
                .unwrap_or_else(|error| panic!("{family}: {error}"));
        }
        fonts
    }

    fn style() -> CellStyle {
        CellStyle {
            family: Some("Liberation Sans".to_owned()),
            font_size_pt: 10.0,
            text_color: crate::styles::Color(0x0000_00ff),
            text_color_auto: false,
            fill: None,
            align: TextAlign::Left,
            vertical: VerticalAlign::Top,
            wrap: true,
            bold: false,
            italic: false,
            underline: false,
            indent: 0,
            border: doc_converter_xlsx::Border::default(),
            number_format: 0,
        }
    }

    /// Сколько строк текста попало в операции — по одному `BT` на строку.
    fn lines_at(scale: f32) -> usize {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig {
            scale,
            ..PageConfig::default()
        });
        let mut ops = Vec::new();
        draw_cell_text(
            &mut ops,
            &mut fonts,
            &FontId("F1".to_owned()),
            &page,
            "Текст ячейки, который обязан переноситься по словам при любом масштабе печати",
            &style(),
            RectPx {
                x: 10.0,
                y: 10.0,
                w: 90.0,
                h: 40.0,
            },
            None,
        );
        ops.iter()
            .filter(|op| matches!(op, Op::StartTextSection))
            .count()
    }

    #[test]
    fn displayed_text_stops_at_the_excel_character_limit() {
        let ascii = "x".repeat(1025);
        assert_eq!(displayed_text(&ascii).len(), 1024);
        let unicode = "я".repeat(1025);
        assert_eq!(displayed_text(&unicode).chars().count(), 1024);
        assert_eq!(displayed_text("короткий"), "короткий");
    }

    /// Регрессия: перенос не зависит от масштаба печати.
    ///
    /// До правки кегль для замера умножался на масштаб, а ширина ячейки
    /// оставалась в пикселях раскладки: при fit-режиме (и листовом `scale`)
    /// перенос решался по ширине в 3–10 раз больше реальной, и строка
    /// вылезала за ячейку — в уменьшенном экспорте текст наезжал на соседей.
    #[test]
    fn line_breaks_do_not_depend_on_print_scale() {
        let full = lines_at(1.0);
        assert!(full > 1, "строка должна переноситься, а строк {full}");
        assert_eq!(lines_at(0.3), full, "масштаб 30 % изменил перенос");
        assert_eq!(lines_at(0.1), full, "масштаб 10 % изменил перенос");
    }

    /// Нарисовать текст и вернуть базовые линии в пикселях раскладки.
    fn baselines(
        style: &CellStyle,
        text: &str,
        rect: RectPx,
    ) -> (Vec<f32>, doc_converter_render::font::TextMetrics) {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig::default());
        let mut ops = Vec::new();
        draw_cell_text(
            &mut ops,
            &mut fonts,
            &FontId("F1".to_owned()),
            &page,
            text,
            style,
            rect,
            None,
        );
        let font_id = fonts.resolve_family(style.family.as_deref());
        let metrics = fonts.measure_face(
            font_id,
            FontFaceKey::REGULAR,
            quantize_font_size_pt(style.font_size_pt) * PX_PER_POINT,
            "",
        );
        let baselines = ops
            .iter()
            .filter_map(|op| match op {
                Op::SetTextCursor { pos } => {
                    let from_top_pt = page.height_pt() - pos.y.0 - page.origin_y_pt();
                    Some(from_top_pt / page.scale() * PX_PER_POINT)
                }
                _ => None,
            })
            .collect();
        (baselines, metrics)
    }

    fn assert_px(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-4,
            "baseline {actual}, ожидалось {expected}"
        );
    }

    #[test]
    fn font_size_quantization_matches_lo_tf_operators() {
        for (input, expected) in [
            (10.0, 10.006_299),
            (11.0, 10.998_425),
            (12.0, 11.990_551),
            (12.75, 12.812_598),
        ] {
            assert_px(quantize_font_size_pt(input), expected);
        }
    }

    #[test]
    fn print_scale_multiplies_the_quantized_font_size() {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig {
            scale: 0.8,
            ..PageConfig::default()
        });
        let mut style = style();
        style.font_size_pt = 12.0;
        style.wrap = false;
        let mut ops = Vec::new();
        draw_cell_text(
            &mut ops,
            &mut fonts,
            &FontId("F1".to_owned()),
            &page,
            "Scale",
            &style,
            RectPx {
                x: 10.0,
                y: 20.0,
                w: 140.0,
                h: 30.0,
            },
            None,
        );
        let actual = ops
            .iter()
            .find_map(|op| match op {
                Op::SetFontSize { size, .. } => Some(size.0),
                _ => None,
            })
            .expect("размер шрифта записан");
        assert_px(actual, quantize_font_size_pt(12.0) * 0.8);
    }

    #[test]
    fn top_baselines_use_padding_ascent_and_lo_mm100_pitch() {
        let rect = RectPx {
            x: 10.0,
            y: 20.0,
            w: 140.0,
            h: 83.0,
        };
        let (baselines, metrics) = baselines(&style(), "Top1\nTop2", rect);

        assert_eq!(baselines.len(), 2);
        // Liberation Sans 10 pt: LO EditEngine line step = 395 mm100.
        let em_height = 395.0 * (96.0 / 2540.0);
        assert!(metrics.line_height > metrics.ascent - metrics.descent);
        for (index, baseline) in baselines.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let expected = rect.y + TEXT_PADDING_PX + metrics.ascent + em_height * index as f32;
            assert_px(*baseline, expected);
        }
    }

    #[test]
    fn center_baselines_center_em_boxes_without_line_gap_mm100_pitch() {
        let mut style = style();
        style.vertical = VerticalAlign::Center;
        let rect = RectPx {
            x: 10.0,
            y: 20.0,
            w: 140.0,
            h: 83.0,
        };
        let (baselines, metrics) = baselines(&style, "Center1\nCenter2\nCenter3", rect);

        assert_eq!(baselines.len(), 3);
        // Liberation Sans 10 pt: LO EditEngine line step = 395 mm100.
        let em_height = 395.0 * (96.0 / 2540.0);
        let first = rect.y + (rect.h - 3.0 * em_height) / 2.0 + metrics.ascent;
        for (index, baseline) in baselines.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let expected = first + em_height * index as f32;
            assert_px(*baseline, expected);
        }
    }

    #[test]
    fn nonwrapped_serif_bottom_ignores_line_gap() {
        let mut style = style();
        style.family = Some("Liberation Serif".to_owned());
        style.font_size_pt = 12.0;
        style.vertical = VerticalAlign::Bottom;
        style.wrap = false;
        let rect = RectPx {
            x: 10.0,
            y: 20.0,
            w: 140.0,
            h: 20.0,
        };
        let (baselines, metrics) = baselines(&style, "1", rect);

        assert_eq!(baselines.len(), 1);
        assert!(metrics.descent < 0.0, "descent шрифта отрицателен");
        // Liberation Sans 10 pt: LO EditEngine line step = 395 mm100.
        let em_height = metrics.ascent - metrics.descent;
        assert!(
            metrics.line_height - em_height > 0.5,
            "lineGap Serif 12 ненулевой"
        );
        assert_px(
            baselines[0],
            rect.y + rect.h - TEXT_PADDING_PX + metrics.descent,
        );
    }

    #[test]
    fn wrapped_bottom_text_anchors_last_em_box_and_steps_by_mm100_pitch() {
        let mut style = style();
        style.vertical = VerticalAlign::Bottom;
        let rect = RectPx {
            x: 10.0,
            y: 20.0,
            w: 140.0,
            h: 83.0,
        };
        let (baselines, metrics) = baselines(&style, "Bottom1\nBottom2\nBottom3", rect);

        assert_eq!(baselines.len(), 3);
        // Liberation Sans 10 pt: LO EditEngine line step = 395 mm100.
        let em_height = 395.0 * (96.0 / 2540.0);
        let last = rect.y + rect.h - TEXT_PADDING_PX + metrics.descent;
        for (index, baseline) in baselines.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let expected = last - em_height * (baselines.len() - 1 - index) as f32;
            assert_px(*baseline, expected);
        }
    }

    #[test]
    fn blank_paragraph_lines_reserve_slots_without_emitting_empty_strings() {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig::default());
        let style = style();
        let mut ops = Vec::new();
        let rect = RectPx {
            x: 10.0,
            y: 20.0,
            w: 200.0,
            h: 120.0,
        };
        draw_cell_text(
            &mut ops,
            &mut fonts,
            &FontId("F1".to_owned()),
            &page,
            "one\n\nthree",
            &style,
            rect,
            None,
        );
        let font_id = fonts.resolve_family(style.family.as_deref());
        let metrics = fonts.measure_face(
            font_id,
            FontFaceKey::REGULAR,
            quantize_font_size_pt(style.font_size_pt) * PX_PER_POINT,
            "",
        );
        let em_height = 395.0 * (96.0 / 2540.0);
        let first_baseline_px = rect.y + TEXT_PADDING_PX + metrics.ascent;
        let mut cursors = Vec::new();
        let mut strings = Vec::new();
        for op in &ops {
            match op {
                Op::SetTextCursor { pos } => {
                    cursors.push((pos.x.0, pos.y.0));
                }
                Op::WriteText { items, .. } => {
                    if let Some(crate::pdf::ops::TextItem::Text(s)) = items.first() {
                        strings.push(s.clone());
                    }
                }
                _ => {}
            }
        }
        assert_eq!(strings, vec!["one".to_owned(), "three".to_owned()]);
        assert_eq!(cursors.len(), 2);
        let y1_top = page.height_pt() - cursors[0].1;
        let y3_top = page.height_pt() - cursors[1].1;
        assert!(
            (y1_top - (page.y_px_to_pt(first_baseline_px) + page.origin_y_pt())).abs() < 1e-3,
            "y1_top={y1_top} expected={} baseline_px={first_baseline_px}",
            page.y_px_to_pt(first_baseline_px) + page.origin_y_pt()
        );
        assert!(((y3_top - y1_top) - 2.0 * page.px_to_pt(em_height)).abs() < 1e-3);
    }

    #[test]
    fn band_clip_wraps_only_partially_overflowing_banner_text() {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig::default());
        let narrow_no_wrap = CellStyle {
            wrap: false,
            ..style()
        };
        let clip = RectPx::new(0.0, 0.0, 80.0, 400.0);
        let text_rect = RectPx::new(10.0, 20.0, 400.0, 40.0);

        let mut ops_fit = Vec::new();
        draw_cell_text(
            &mut ops_fit,
            &mut fonts,
            &FontId("F1".to_owned()),
            &page,
            "ok",
            &narrow_no_wrap,
            text_rect,
            Some(clip),
        );
        assert!(
            !ops_fit.iter().any(|op| matches!(op, Op::SaveGraphicsState)),
            "строка внутри полосы не должна получать PDF clip-операторы"
        );

        let long = "Длинный баннер объединённой ячейки шире полосы набора";
        let mut ops_bleed = Vec::new();
        draw_cell_text(
            &mut ops_bleed,
            &mut fonts,
            &FontId("F1".to_owned()),
            &page,
            long,
            &narrow_no_wrap,
            text_rect,
            Some(clip),
        );
        assert!(ops_bleed
            .iter()
            .any(|op| matches!(op, Op::SaveGraphicsState)));
        assert!(ops_bleed
            .iter()
            .any(|op| matches!(op, Op::DrawPolygon { .. })));
        assert!(ops_bleed
            .iter()
            .any(|op| matches!(op, Op::RestoreGraphicsState)));
        let emitted: Vec<&str> = ops_bleed
            .iter()
            .filter_map(|op| match op {
                Op::WriteText { items, .. } => match items.first() {
                    Some(crate::pdf::ops::TextItem::Text(s)) => Some(s.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert_eq!(
            emitted,
            vec![long],
            "полный текст строки остаётся в PDF-потоке для извлечения"
        );
    }

    #[test]
    fn indent_shifts_left_x_and_narrows_wrap_width() {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig::default());
        let rect = RectPx::new(10.0, 10.0, 160.0, 200.0);
        let indented = CellStyle {
            indent: 1,
            ..style()
        };
        let text = "один два три четыре пять шесть семь восемь";
        let cursors_of = |fonts: &mut FontRegistry, st: &CellStyle| -> Vec<(f32, f32)> {
            let mut ops = Vec::new();
            draw_cell_text(
                &mut ops,
                fonts,
                &FontId("F1".to_owned()),
                &page,
                text,
                st,
                rect,
                None,
            );
            ops.iter()
                .filter_map(|op| match op {
                    Op::SetTextCursor { pos } => Some((pos.x.0, pos.y.0)),
                    _ => None,
                })
                .collect()
        };
        let plain_c = cursors_of(&mut fonts, &style());
        let ind_c = cursors_of(&mut fonts, &indented);
        assert!(!plain_c.is_empty() && !ind_c.is_empty());
        let expected_shift_pt = page.px_to_pt(INDENT_UNIT_PX);
        assert!(
            (ind_c[0].0 - plain_c[0].0 - expected_shift_pt).abs() < 1e-3,
            "левый край строки сдвигается на шаг indent: plain={} ind={}",
            plain_c[0].0,
            ind_c[0].0
        );
        assert!(
            ind_c.len() >= plain_c.len(),
            "уменьшенное окно переноса не уменьшает число строк"
        );
    }

    #[test]
    fn wrapped_overflow_is_visually_clipped_but_kept_in_stream() {
        let mut fonts = test_fonts();
        let page = PageGeometry::new(&PageConfig::default());
        let text =
            "один два три четыре пять шесть семь восемь девять десять одиннадцать двенадцать";
        let run = |fonts: &mut FontRegistry, st: &CellStyle| {
            let mut ops = Vec::new();
            draw_cell_text(
                &mut ops,
                fonts,
                &FontId("F1".to_owned()),
                &page,
                text,
                st,
                RectPx::new(10.0, 10.0, 140.0, 30.0),
                None,
            );
            ops
        };
        let wrapped = run(&mut fonts, &style());
        let writes = wrapped
            .iter()
            .filter(|op| matches!(op, Op::WriteText { .. }))
            .count();
        assert!(
            writes > 2,
            "строки за нижней границей остаются в потоке PDF: writes={writes}"
        );
        assert!(
            wrapped.iter().any(|op| matches!(op, Op::SaveGraphicsState))
                && wrapped
                    .iter()
                    .any(|op| matches!(op, Op::DrawPolygon { .. }))
                && matches!(wrapped.last(), Some(Op::RestoreGraphicsState)),
            "вокруг вывода ставится визуальный clip path по прямоугольнику ячейки"
        );

        let nowrap = run(
            &mut fonts,
            &CellStyle {
                wrap: false,
                ..style()
            },
        );
        assert!(
            !nowrap.iter().any(|op| matches!(op, Op::SaveGraphicsState)),
            "непереносимый текст по вертикали ячейкой не клиппуется"
        );
    }
}
