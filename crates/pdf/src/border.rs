//! Границы ячеек.
//!
//! Рисуется только собственная рамка ячейки: приоритет соседних сторон
//! (canvas-путь разрешает конфликт `xlsx::paint::resolve_side`), пунктиры и
//! двойные линии — следующие срезы.

use doc_converter_render::display_list::Color;
use doc_converter_xlsx::paint::resolve_color;
use doc_converter_xlsx::{Border, BorderSide, Theme};

use crate::layout::RectPt;
use crate::pdf::ops::{Line, LinePoint, Op, Point, Pt};
use crate::styles::{border_style, to_pdf_color};

/// Есть ли у рамки хотя бы одна видимая сторона.
///
/// Диагонали (`Border::diagonal`) пока не рисуются — их нет ни в одном
/// сценарии спринта.
#[must_use]
pub fn is_visible(border: &Border) -> bool {
    [&border.left, &border.right, &border.top, &border.bottom]
        .iter()
        .any(|side| border_style(side.style).is_visible())
}

/// Нарисовать рамку ячейки: стороны с ненулевой толщиной.
/// Рамка ячейки с отсечением исходных сторон прямоугольником `clip` (в тех же
/// координатах сверху вниз, что `rect`).
///
/// В отличие от рисования рамки уже обрезанного прямоугольника, на границе
/// `clip` не появляются фиктивные вертикальные/горизонтальные стороны: режутся
/// только сами исходные отрезки сторон. Так `LibreOffice` обрезает рамки
/// объединений границей полосы без PDF clip path.
pub fn draw_border_clipped(
    ops: &mut Vec<Op>,
    rect: RectPt,
    clip: Option<RectPt>,
    page_height_pt: f32,
    border: &Border,
    theme: &Theme,
) {
    let pdf = rect.to_pdf(page_height_pt);
    let (x0, y0) = (pdf.x.0, pdf.y.0);
    let (x1, y1) = (x0 + pdf.width.0, y0 + pdf.height.0);
    let bounds = clip.map(|c| {
        let pc = c.to_pdf(page_height_pt);
        (pc.x.0, pc.y.0, pc.x.0 + pc.width.0, pc.y.0 + pc.height.0)
    });

    for (side, from, to) in [
        (border.top, (x0, y1), (x1, y1)),
        (border.bottom, (x0, y0), (x1, y0)),
        (border.left, (x0, y0), (x0, y1)),
        (border.right, (x1, y0), (x1, y1)),
    ] {
        let width = border_style(side.style);
        if !width.is_visible() {
            continue;
        }
        let seg = match bounds {
            None => Some((from, to)),
            Some((cx0, cy0, cx1, cy1)) => {
                if (from.1 - to.1).abs() < 1e-4 {
                    let left = from.0.min(to.0).max(cx0);
                    let right = from.0.max(to.0).min(cx1);
                    let y = from.1;
                    (right > left && y >= cy0 && y <= cy1).then_some(((left, y), (right, y)))
                } else {
                    let bottom = from.1.min(to.1).max(cy0);
                    let top = from.1.max(to.1).min(cy1);
                    let x = from.0;
                    (top > bottom && x >= cx0 && x <= cx1).then_some(((x, bottom), (x, top)))
                }
            }
        };
        if let Some((a, b)) = seg {
            ops.push(Op::SetOutlineThickness {
                pt: Pt(width.width_pt),
            });
            ops.push(Op::SetOutlineColor {
                col: to_pdf_color(side_color(&side, theme)),
            });
            ops.push(Op::DrawLine {
                line: segment(a, b),
            });
        }
    }
}

/// Цвет стороны: разрешённый из палитры, иначе чёрный — как у canvas.
fn side_color(side: &BorderSide, theme: &Theme) -> Color {
    resolve_color(theme, side.color).unwrap_or(Color::BLACK)
}

/// Отрезок по двум точкам.
fn segment(from: (f32, f32), to: (f32, f32)) -> Line {
    Line {
        points: vec![
            LinePoint {
                p: Point {
                    x: Pt(from.0),
                    y: Pt(from.1),
                },
                bezier: false,
            },
            LinePoint {
                p: Point {
                    x: Pt(to.0),
                    y: Pt(to.1),
                },
                bezier: false,
            },
        ],
        is_closed: false,
    }
}
