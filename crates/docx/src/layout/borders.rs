//! Границы абзаца (`w:pBdr`): геометрия линий вокруг его текста.
//!
//! Каскад отдаёт границы уже резолвленными ([`ResolvedPPr::p_bdr`]), но линия
//! рисуется не по краю строки: `w:space` отодвигает её от текста, а `w:sz`
//! задаёт толщину в восьмых долях пункта. Поэтому геометрия считается здесь, в
//! пикселях раскладки, а кадр лишь переводит её в команды [`DrawCommand::Line`].
//!
//! [`DrawCommand::Line`]: doc_converter_render::display_list::DrawCommand::Line
//!
//! Горизонтальная граница идёт по полосе набора абзаца — от левого отступа до
//! правого (`w:ind`), а не по ширине строки: так её рисуют Word и `LibreOffice`,
//! и так горизонтальная черта под пустым абзацем всё равно видна. Верхняя
//! граница стоит над первой строкой абзаца, нижняя — под последней; `w:between`
//! — на стыке двух соседних абзацев с одинаковыми границами, `w:bar` —
//! вертикальная черта у левого отступа.
//!
//! [`ResolvedPPr::p_bdr`]: super::cascade::ResolvedPPr::p_bdr

use crate::layout::engine::PX_PER_POINT;
use crate::model::raw::{Border, BorderStyle, ParagraphBorders};

/// Толщина границы по умолчанию в восьмых долях пункта: `w:sz="4"` — те
/// полпункта, которые Word ставит одиночной границе без `w:sz`.
const DEFAULT_BORDER_SZ: u32 = 4;

/// Отступ границы от текста по умолчанию, в пунктах: `w:space` без значения.
const DEFAULT_BORDER_SPACE: u32 = 1;

/// Горизонтальная линия границы абзаца.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderLine {
    /// Координата Y линии в пикселях раскладки.
    pub y: f32,
    /// Начало линии по X.
    pub x1: f32,
    /// Конец линии по X.
    pub x2: f32,
    /// Толщина в пикселях раскладки.
    pub width: f32,
    /// Цвет `RRGGBB`; `None` — `auto`, то есть чёрный.
    pub color: Option<u32>,
}

/// Границы абзаца, готовые к отрисовке.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParagraphBorderLayout {
    /// Горизонтальные линии: верхняя, нижняя и `w:between`.
    pub lines: Vec<BorderLine>,
    /// Вертикальная черта `w:bar`: `(x, y1, y2, толщина, цвет)`.
    pub bar: Option<(f32, f32, f32, f32, Option<u32>)>,
}

impl ParagraphBorderLayout {
    /// Есть ли что рисовать.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.bar.is_none()
    }
}

/// Толщина границы в пикселях раскладки; `None` — граница не рисуется.
///
/// `nil` и `none` — отсутствие линии, а не линия нулевой толщины.
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn border_width(border: &Border) -> Option<f32> {
    match border.val {
        BorderStyle::Nil | BorderStyle::None => None,
        _ => Some(border.sz.unwrap_or(DEFAULT_BORDER_SZ) as f32 / 8.0 * PX_PER_POINT),
    }
}

/// Отступ линии от текста в пикселях раскладки (`w:space`, пункты).
#[must_use]
#[allow(clippy::cast_precision_loss)]
fn border_space(border: &Border) -> f32 {
    border.space.unwrap_or(DEFAULT_BORDER_SPACE) as f32 * PX_PER_POINT
}

/// Вертикальные отступы текста от верхней и нижней границ (`w:pBdr`).
///
/// `LibreOffice` включает `w:space` и толщину линии в высоту абзаца: внешний
/// край границы остаётся снаружи текстовой полосы, а её толщина и отступ
/// сдвигают базовую линию текста. `w:between` и
/// `w:bar` дополнительной высоты не создают.
#[must_use]
pub fn vertical_spacing(borders: Option<&ParagraphBorders>) -> (f32, f32) {
    let space = |border: Option<&Border>| {
        border.map_or(0.0, |border| {
            if let Some(width) = border_width(border) {
                border_space(border) + width
            } else {
                0.0
            }
        })
    };
    let (top, bottom) = borders.map_or((None, None), |borders| {
        (borders.top.as_ref(), borders.bottom.as_ref())
    });
    (space(top), space(bottom))
}

/// Цвет границы `RRGGBB`; `auto` и отсутствие цвета — `None` (чёрный).
fn border_color(border: &Border) -> Option<u32> {
    match border.color {
        Some(crate::model::raw::Color::Rgb(rgb)) => Some(rgb),
        _ => None,
    }
}

/// Геометрия границ абзаца.
///
/// `top` и `bottom` — верх и низ полосы текста абзаца на странице (без
/// интервалов `w:spacing`), `left` и `right` — левая и правая границы полосы
/// набора с учётом `w:ind`. `between` — рисовать ли `w:between`: он есть только
/// у абзаца, за которым идёт абзац с теми же границами.
#[must_use]
pub fn layout_paragraph_borders(
    borders: Option<&ParagraphBorders>,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
    between: bool,
) -> ParagraphBorderLayout {
    let Some(borders) = borders else {
        return ParagraphBorderLayout::default();
    };
    let mut layout = ParagraphBorderLayout::default();
    let mut push = |border: Option<&Border>, y: f32| {
        let Some(border) = border else {
            return;
        };
        let Some(width) = border_width(border) else {
            return;
        };
        layout.lines.push(BorderLine {
            y,
            x1: left,
            x2: right,
            width,
            color: border_color(border),
        });
    };
    // Линия стоит за отступом `w:space` от текста, и её толщина растёт от
    // текста наружу: середина линии — на `space + sz/2` от края полосы.
    if let Some(border) = borders.top.as_ref() {
        let offset = border_space(border) + border_width(border).unwrap_or(0.0) / 2.0;
        push(Some(border), top - offset);
    }
    if let Some(border) = borders.bottom.as_ref() {
        let offset = border_space(border) + border_width(border).unwrap_or(0.0) / 2.0;
        push(Some(border), bottom + offset);
    }
    if between {
        if let Some(border) = borders.between.as_ref() {
            let offset = border_space(border) + border_width(border).unwrap_or(0.0) / 2.0;
            push(Some(border), bottom + offset);
        }
    }
    if let Some(border) = borders.bar.as_ref() {
        if let Some(width) = border_width(border) {
            let x = left - border_space(border) - width / 2.0;
            layout.bar = Some((x, top, bottom, width, border_color(border)));
        }
    }
    layout
}

/// Совпадают ли границы двух соседних абзацев: только тогда между ними
/// рисуется `w:between` (ECMA-376 §17.3.1.24).
#[must_use]
pub fn same_borders(a: Option<&ParagraphBorders>, b: Option<&ParagraphBorders>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::raw::Color;

    fn single(sz: u32, space: u32) -> Border {
        Border {
            val: BorderStyle::Single,
            sz: Some(sz),
            space: Some(space),
            color: None,
        }
    }

    #[test]
    fn top_border_sits_space_and_half_thickness_above_the_text() {
        let borders = ParagraphBorders {
            top: Some(single(4, 1)),
            ..ParagraphBorders::default()
        };
        let layout = layout_paragraph_borders(Some(&borders), 100.0, 120.0, 10.0, 200.0, false);
        assert_eq!(layout.lines.len(), 1);
        let line = layout.lines[0];
        // 1 pt отступа + полпункта толщины = 1.5 pt.
        assert!(
            (line.y - (100.0 - 1.5 * PX_PER_POINT)).abs() < 0.5,
            "y = {}",
            line.y
        );
        assert!((line.width - 0.5 * PX_PER_POINT).abs() < 1e-4);
        assert!((line.width - 0.5 * PX_PER_POINT).abs() < 1e-4);
        assert!((line.x1 - 10.0).abs() < 1e-4);
        assert!((line.x2 - 200.0).abs() < 1e-4);
        assert_eq!(line.color, None);
    }

    #[test]
    fn bottom_border_sits_below_the_last_line() {
        let borders = ParagraphBorders {
            bottom: Some(single(8, 2)),
            ..ParagraphBorders::default()
        };
        let layout = layout_paragraph_borders(Some(&borders), 100.0, 120.0, 10.0, 200.0, false);
        // 2 pt отступа + 1 pt толщины = 3 pt.
        assert!((layout.lines[0].y - (120.0 + 3.0 * PX_PER_POINT)).abs() < 1.0);
        assert!((layout.lines[0].width - PX_PER_POINT).abs() < 1e-4);
    }

    #[test]
    fn nil_and_none_draw_nothing() {
        let borders = ParagraphBorders {
            top: Some(Border {
                val: BorderStyle::Nil,
                sz: Some(4),
                space: Some(1),
                color: None,
            }),
            bottom: Some(Border {
                val: BorderStyle::None,
                sz: Some(4),
                space: Some(1),
                color: None,
            }),
            ..ParagraphBorders::default()
        };
        let layout = layout_paragraph_borders(Some(&borders), 100.0, 120.0, 10.0, 200.0, false);
        assert!(layout.is_empty());
    }

    #[test]
    fn between_is_drawn_only_between_identical_borders() {
        let borders = ParagraphBorders {
            top: Some(single(4, 1)),
            between: Some(single(4, 1)),
            ..ParagraphBorders::default()
        };
        let with = layout_paragraph_borders(Some(&borders), 100.0, 120.0, 10.0, 200.0, true);
        assert_eq!(with.lines.len(), 2);
        let without = layout_paragraph_borders(Some(&borders), 100.0, 120.0, 10.0, 200.0, false);
        assert_eq!(without.lines.len(), 1);
        assert!(same_borders(Some(&borders), Some(&borders)));
        let other = ParagraphBorders {
            top: Some(single(8, 1)),
            ..ParagraphBorders::default()
        };
        assert!(!same_borders(Some(&borders), Some(&other)));
        assert!(!same_borders(Some(&borders), None));
    }

    #[test]
    fn bar_is_a_vertical_line_left_of_the_indent() {
        let borders = ParagraphBorders {
            bar: Some(Border {
                val: BorderStyle::Single,
                sz: Some(8),
                space: Some(4),
                color: Some(Color::Rgb(0x00_00_FF)),
            }),
            ..ParagraphBorders::default()
        };
        let layout = layout_paragraph_borders(Some(&borders), 100.0, 120.0, 10.0, 200.0, false);
        let (x, y1, y2, width, color) = layout.bar.expect("bar");
        // 4 pt отступа + полпункта толщины = 4.5 pt = 6 px левее отступа.
        assert!((x - 4.0).abs() < 1e-4, "x = {x}");
        assert!((y1 - 100.0).abs() < 1e-4);
        assert!((y2 - 120.0).abs() < 1e-4);
        assert!((width - PX_PER_POINT).abs() < 1e-4);
        assert_eq!(color, Some(0x00_00_FF));
    }
}
