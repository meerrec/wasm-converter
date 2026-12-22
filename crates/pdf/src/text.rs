//! Текст ячейки в операциях PDF.
//!
//! Перенос — [`break_lines`] из `doc-converter-render`, тот же вызов, что и в
//! canvas-пути (`xlsx::paint::wrap_layout`), с тем же шрифтом и кеглем в
//! пикселях. Точки разрыва совпадают по построению, а не по договорённости
//! (ADR-0007).
//!
//! Начертание (`pdf_font`) влияет только на то, каким встроенным шрифтом
//! записан текст: измеряет и переносит его regular выбранного семейства, как
//! canvas, — иначе точки разрыва разъехались бы между экраном и PDF.

use std::ops::Range;

use doc_converter_render::display_list::TextAlign;
use doc_converter_render::font::FontRegistry;
use doc_converter_render::text_measure::{break_lines, measure_text};
use doc_converter_xlsx::layout::PX_PER_POINT;
use doc_converter_xlsx::model::VerticalAlign;

use crate::layout::{PageGeometry, RectPx};
use crate::pdf::ops::{FontId, Op, PaintMode, Point, Pt, TextItem};
use crate::styles::{to_pdf_color, CellStyle};

/// Поля текста внутри ячейки, пиксели раскладки.
///
/// То же число, что `TEXT_PADDING` canvas-пути (`xlsx::paint`): текст в ячейке
/// на экране и в PDF должен стоять одинаково.
const TEXT_PADDING_PX: f32 = 4.0 / 3.0;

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
    fonts: &mut FontRegistry,
) -> String {
    let font = fonts.resolve_family(family);
    if measure_text(fonts, font, size_px, &text) > inner_w_px {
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
/// переноса не рисуют ничего. `clip` ограничивает overflow видимой частью
/// текущей полосы и всегда закрывается восстановлением graphics state.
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
    let inner_w_px = rect.w - padding_px * 2.0;
    if text.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 || inner_w_px <= 0.0 {
        return;
    }

    // Кегль для замера — при 100 %: перенос обязан совпадать с canvas-путём и
    // не зависеть от масштаба печати. Уменьшает текст только `SetFontSize`.
    let size_px = style.font_size_pt * PX_PER_POINT;
    let font_id = fonts.resolve_family(style.family.as_deref());
    let lines: Vec<Range<usize>> = if style.wrap {
        break_lines(fonts, font_id, size_px, text, inner_w_px)
    } else {
        std::iter::once(0..text.len()).collect()
    };
    if lines.is_empty() {
        return;
    }

    let metrics = fonts.measure(font_id, size_px, "");
    let line_height_px = metrics.line_height;
    // Число строк много меньше 2^24 — точность f32 достаточна (как в canvas-пути).
    #[allow(clippy::cast_precision_loss)]
    let block_h_px = line_height_px * lines.len() as f32;
    let first_top_px = match style.vertical {
        VerticalAlign::Top => rect.y + padding_px,
        VerticalAlign::Center => rect.y + (rect.h - block_h_px) / 2.0,
        VerticalAlign::Bottom | VerticalAlign::Justify | VerticalAlign::Distributed => {
            rect.y + rect.h - padding_px - block_h_px
        }
    };

    if let Some(clip) = clip {
        ops.push(Op::SaveGraphicsState);
        ops.push(Op::DrawPolygon {
            polygon: crate::chart::rect_polygon(page, clip, PaintMode::Clip),
        });
    }
    ops.push(Op::SetFillColor {
        col: to_pdf_color(style.text_color),
    });

    for (index, range) in lines.iter().enumerate() {
        let line = &text[range.clone()];
        let width_px = measure_text(fonts, font_id, size_px, line);
        let line_x_px = match style.align {
            TextAlign::Center => rect.x + (rect.w - width_px) / 2.0,
            TextAlign::Right => rect.x + rect.w - padding_px - width_px,
            TextAlign::Left | TextAlign::Justify => rect.x + padding_px,
        };
        #[allow(clippy::cast_precision_loss)]
        let line_top_px = first_top_px + line_height_px * index as f32;
        // PDF ставит текст по базовой линии, а раскладка знает верх строки:
        // подъём берётся из метрик того же шрифта.
        let baseline_px = line_top_px + metrics.ascent;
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
            size: Pt(style.font_size_pt * page.scale()),
            font: pdf_font.clone(),
        });
        ops.push(Op::WriteText {
            items: vec![TextItem::Text(line.to_owned())],
            font: pdf_font.clone(),
        });
        ops.push(Op::EndTextSection);
    }
    if clip.is_some() {
        ops.push(Op::RestoreGraphicsState);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::PageConfig;

    fn style() -> CellStyle {
        CellStyle {
            family: None,
            font_size_pt: 11.0,
            text_color: crate::styles::Color(0x0000_00ff),
            fill: None,
            align: TextAlign::Left,
            vertical: VerticalAlign::Top,
            wrap: true,
            bold: false,
            italic: false,
            underline: false,
            border: doc_converter_xlsx::Border::default(),
            number_format: 0,
        }
    }

    /// Сколько строк текста попало в операции — по одному `BT` на строку.
    fn lines_at(scale: f32) -> usize {
        let mut fonts = FontRegistry::new(16);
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
}
