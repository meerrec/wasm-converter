//! Таблицы DOCX в PDF: границы, заливка, выравнивание содержимого.
//!
//! Раскладка уже отдала эффективные границы каждой ячейки
//! ([`TableCellLayout::borders`]: собственные `w:tcBorders` поверх табличных
//! `w:tblBorders`, `nil`/`none` схлопнуты в `None`) и заливку (`w:shd`), так
//! что здесь они только переводятся в операции PDF.
//!
//! Таблица приходит фрагментами — по одному `LayoutItem::Table` на страницу,
//! а внутри ячейки тем же элементом лежит вложенная таблица, поэтому обход
//! рекурсивный: содержимое ячейки рисует тот же диспетчер (`super::draw_items`),
//! что и тело документа, со сдвигом по вертикали.

use std::collections::BTreeMap;

use doc_converter_docx::layout::{Rect, TableCellLayout};
use doc_converter_docx::{Border, BorderStyle, Color as ModelColor, Shading, ShadingPattern};
use doc_converter_render::display_list::Color;
use doc_converter_render::font::FontRegistry;

use crate::background::fill_rect;
use crate::fonts::EmbeddedFonts;
use crate::layout::{PageGeometry, RectPx};
use crate::pdf::ops::{Line, LineDashPattern, LinePoint, Op, Point, Pt};
use crate::styles::to_pdf_color;

use super::images::Images;

/// Толщина границы, у которой не записан `w:sz`: 0.5 pt — умолчание Word для
/// одиночной линии (`w:sz="4"`).
const DEFAULT_BORDER_PT: f32 = 0.5;

/// Во сколько раз координата ребра укрупняется в ключе склейки: шаг 1/100
/// пикселя раскладки — на порядок больше ошибки сложения `x + width`, но
/// заметно меньше любой реальной границы.
const EDGE_KEY_STEP: f32 = 100.0;

/// Длина штриха пунктира и промежуток между штрихами, pt.
const DOTTED: LineDashPattern = dash(&[1, 2, 0, 0, 0, 0]);
/// Штрих и промежуток штриховой линии, pt.
const DASHED: LineDashPattern = dash(&[4, 3, 0, 0, 0, 0]);
/// Штрих-пунктир: штрих, промежуток, точка, промежуток, pt.
const DASH_DOT: LineDashPattern = dash(&[3, 2, 1, 2, 0, 0]);
/// Штрих с двумя точками.
const DASH_DOT_DOT: LineDashPattern = dash(&[3, 2, 1, 2, 1, 2]);

/// Шаблон штриха по длинам из [`DOTTED`] и соседей; нули — «шага нет».
const fn dash(lengths: &[i64; 6]) -> LineDashPattern {
    const fn step(value: i64) -> Option<i64> {
        if value == 0 {
            None
        } else {
            Some(value)
        }
    }
    LineDashPattern {
        offset: 0,
        dash_1: step(lengths[0]),
        gap_1: step(lengths[1]),
        dash_2: step(lengths[2]),
        gap_2: step(lengths[3]),
        dash_3: step(lengths[4]),
        gap_3: step(lengths[5]),
    }
}

/// Нарисовать таблицу: заливки, границы и содержимое ячеек.
///
/// `offset_y` — сдвиг всей таблицы по вертикали в пикселях раскладки: он не
/// ноль, когда таблица лежит внутри уже сдвинутого содержимого другой таблицы.
/// Ячейки приходят в координатах страницы
/// (`TableCellLayout::rect`), поэтому больше сдвигать их не нужно.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    ops: &mut Vec<Op>,
    cells: &[TableCellLayout],
    page: &PageGeometry,
    embedded: &EmbeddedFonts,
    registry: &mut FontRegistry,
    images: &Images,
    offset_y: f32,
    paragraph_justify: &std::collections::BTreeMap<
        doc_converter_core::NodeId,
        super::ParagraphJustify,
    >,
    cell_right_margins: &std::collections::BTreeMap<doc_converter_core::NodeId, f32>,
) {
    // Заливка — под содержимым, границы — над ней, поэтому ячейки обходятся
    // трижды: так же устроен canvas-путь и ячейки XLSX (`painter::draw_page`).
    for cell in cells {
        draw_fill(ops, cell, page, offset_y);
    }
    // Общее ребро соседних ячеек отдают обе ячейки: линия на нём должна быть
    // одна, иначе одиночная граница утолщается вдвое.
    let mut edges: BTreeMap<EdgeKey, Edge> = BTreeMap::new();
    for cell in cells {
        collect_edges(&mut edges, cell, page, offset_y);
    }
    // Продолжения вертикального объединения раскладка нарезает по строкам и
    // даёт им границы `insideH`: в Word внутри объединённой ячейки линий нет,
    // поэтому ребро, проходящее через тело ячейки, не рисуется. Ребро на кромке
    // соседа (общая граница строк) остаётся — оно лежит ровно на границе.
    let bounds: Vec<Bounds> = cells
        .iter()
        .map(|cell| Bounds::of(cell, page, offset_y))
        .collect();
    edges.retain(|_, edge| !bounds.iter().any(|bounds| bounds.covers(edge.midpoint())));
    let mut merged = merge_edges(&edges);
    align_horizontal_edges(&mut merged, page);
    for edge in &merged {
        draw_edge(ops, edge);
    }
    for cell in cells {
        // Продолжение вертикального объединения без содержимого: текст уже
        // нарисован в начале объединения, дублировать его нельзя.
        if cell.v_merge_continue {
            continue;
        }
        // `w:vAlign` уже размещён раскладкой (`layout_cell_blocks` ставит
        // содержимое с учётом inset границ): повторный сдвиг здесь прижимал
        // `Bottom` к `cell.rect.bottom` и добавлял лишние 5 twips к baseline.
        let dy = offset_y;
        let cell_right = cell.rect.x + cell.rect.width
            - cell_right_margins
                .get(&cell.cell_id)
                .copied()
                .unwrap_or(7.2 * 96.0 / 72.0);
        super::draw_items(
            &cell.content,
            ops,
            page,
            embedded,
            registry,
            images,
            dy,
            cell_right,
            paragraph_justify,
            cell_right_margins,
        );
    }
    // Штрих — состояние кисти потока: последняя граница могла быть пунктирной,
    // а следующий за таблицей элемент обязан рисоваться сплошной линией.
    ops.push(Op::SetLineDashPattern { dash: solid_dash() });
}

/// Заливка ячейки (`w:shd`): прямоугольник её же площади.
///
/// `w:val="nil"` заливки не задаёт; `clear` (равно как `solid` и узоры)
/// Word рисует фоном `w:fill` — узор растром не переносится, но фон остаётся.
/// Без цвета `w:fill` заливать нечем: `auto` — это «как в приложении», а не
/// чёрный, и Word его фоном не красит.
fn draw_fill(ops: &mut Vec<Op>, cell: &TableCellLayout, page: &PageGeometry, offset_y: f32) {
    let Some(fill) = cell
        .shading
        .as_ref()
        .filter(|shading| !matches!(shading.val, ShadingPattern::Nil))
        .and_then(|shading: &Shading| border_color(shading.fill.as_ref()))
    else {
        return;
    };
    let rect = shifted(&cell.rect, offset_y);
    fill_rect(
        ops,
        page.rect_to_pt(RectPx::new(rect.x, rect.y, rect.width, rect.height)),
        page.height_pt(),
        fill,
    );
}

/// Собрать рёбра ячейки в общую карту: совпавшие по геометрии склеиваются.
///
/// Рёбра сразу переводятся в точки PDF: у раскладки начало координат в левом
/// верхнем углу страницы, у PDF — в левом нижнем.
fn collect_edges(
    edges: &mut BTreeMap<EdgeKey, Edge>,
    cell: &TableCellLayout,
    page: &PageGeometry,
    offset_y: f32,
) {
    let rect = shifted(&cell.rect, offset_y);
    let pdf = page.rect_to_pt(RectPx::new(rect.x, rect.y, rect.width, rect.height));
    let (x0, x1) = (pdf.x, pdf.x + pdf.w);
    let y_top = page.height_pt() - pdf.y;
    let y_bottom = page.height_pt() - (pdf.y + pdf.h);
    let sides = [
        (
            cell.borders.top.as_ref(),
            (x0, y_top),
            (x1, y_top),
            Some((cell.row, false)),
        ),
        (
            cell.borders.bottom.as_ref(),
            (x0, y_bottom),
            (x1, y_bottom),
            Some((cell.row, true)),
        ),
        (
            cell.borders.left.as_ref(),
            (x0, y_bottom),
            (x0, y_top),
            None,
        ),
        (
            cell.borders.right.as_ref(),
            (x1, y_bottom),
            (x1, y_top),
            None,
        ),
    ];
    for (border, from, to, horizontal) in sides {
        let Some(border) = border else { continue };
        let key = EdgeKey::new(from, to);
        match edges.get_mut(&key) {
            // Границы на общем ребре разошлись (`w:tcBorders` одной из ячеек):
            // берётся более толстая — тонкая потерялась бы под ней целиком.
            Some(edge) => {
                if width_pt(&edge.border) < width_pt(border) {
                    edge.border = border.clone();
                    edge.horizontal = horizontal;
                }
            }
            None => {
                edges.insert(
                    key,
                    Edge {
                        from,
                        to,
                        border: border.clone(),
                        horizontal,
                    },
                );
            }
        }
    }
}

/// Ребро ячейки: отрезок в точках PDF и выигравшая граница.
struct Edge {
    from: (f32, f32),
    to: (f32, f32),
    border: Border,
    /// Горизонтальное ребро: `(row, is_bottom)` для выравнивания по внутренней
    /// кромке; у вертикальных рёбер `None`.
    horizontal: Option<(u32, bool)>,
}

impl Edge {
    /// Середина ребра: по ней ребро проверяется на «проходит через ячейку».
    // `f32::midpoint` появился только в Rust 1.85, а MSRV workspace — 1.82.
    #[allow(clippy::manual_midpoint)]
    fn midpoint(&self) -> (f32, f32) {
        (
            (self.from.0 + self.to.0) / 2.0,
            (self.from.1 + self.to.1) / 2.0,
        )
    }
}

/// Прямоугольник ячейки в точках PDF: левый, верхний, правый, нижний края.
struct Bounds {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

/// Насколько точка должна отстоять от кромки, чтобы считаться внутри тела
/// ячейки: ребро соседа ложится ровно на кромку, и разница только в округлении
/// координат.
const INSIDE_EPS_PT: f32 = 0.05;

impl Bounds {
    fn of(cell: &TableCellLayout, page: &PageGeometry, offset_y: f32) -> Self {
        let rect = shifted(&cell.rect, offset_y);
        let pdf = page.rect_to_pt(RectPx::new(rect.x, rect.y, rect.width, rect.height));
        Self {
            left: pdf.x,
            top: page.height_pt() - pdf.y,
            right: pdf.x + pdf.w,
            bottom: page.height_pt() - (pdf.y + pdf.h),
        }
    }

    /// Точка строго внутри прямоугольника — не на кромке.
    fn covers(&self, (x, y): (f32, f32)) -> bool {
        x > self.left + INSIDE_EPS_PT
            && x < self.right - INSIDE_EPS_PT
            && y < self.top - INSIDE_EPS_PT
            && y > self.bottom + INSIDE_EPS_PT
    }
}

/// Ключ склейки рёбер: концы, округлённые до [`EDGE_KEY_STEP`].
///
/// Ребро — отрезок по оси, поэтому его ключ упорядочивается по концам: у
/// ячейки слева ребро идёт снизу вверх, у соседа справа — сверху вниз.
/// Геометрия самого ребра хранится отдельно и не округляется: по ключу
/// только ищутся совпадения.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct EdgeKey {
    from: (i64, i64),
    to: (i64, i64),
}

impl EdgeKey {
    fn new(from: (f32, f32), to: (f32, f32)) -> Self {
        // Координаты страницы далеки от пределов `i64` при этом шаге.
        #[allow(clippy::cast_possible_truncation)]
        let quantize = |v: f32| (v * EDGE_KEY_STEP).round() as i64;
        let a = (quantize(from.0), quantize(from.1));
        let b = (quantize(to.0), quantize(to.1));
        if a <= b {
            Self { from: a, to: b }
        } else {
            Self { from: b, to: a }
        }
    }
}

/// Склеивает коллинеарные перекрывающиеся и касающиеся горизонтальные рёбра
/// одного стиля (interval union).
///
/// При объединениях ячеек одна линия встречается поверх своих же частей
/// (`[a, c]` поверх двух половин `[a, b]` и `[b, c]`), а рёбра соседних ячеек
/// одного стиля идут стык в стык — `LibreOffice` пишет их одной непрерывной
/// линией. Разные стили (`w:val`, `w:sz`, `w:color`) на стыке остаются отдельными
/// линиями. Вертикальные рёбра `vMerge` не сливаются: они несут смысловые
/// сегменты строк.
fn merge_edges(edges: &BTreeMap<EdgeKey, Edge>) -> Vec<Edge> {
    let mut horizontal: Vec<&Edge> = Vec::new();
    let mut other: Vec<Edge> = Vec::new();
    for edge in edges.values() {
        let (dx, dy) = (edge.to.0 - edge.from.0, edge.to.1 - edge.from.1);
        if dy.abs() < 0.01 {
            horizontal.push(edge);
        } else if dx.abs() < 0.01 {
            // Вертикальные рёбра при `vMerge` несут смысловые сегменты строк —
            // их не объединяем, чтобы не стереть границы продолжений.
            other.push(Edge {
                from: edge.from,
                to: edge.to,
                border: edge.border.clone(),
                horizontal: edge.horizontal,
            });
        } else {
            other.push(Edge {
                from: edge.from,
                to: edge.to,
                border: edge.border.clone(),
                horizontal: edge.horizontal,
            });
        }
    }

    let mut out = other;
    merge_axis(&mut horizontal, true, &mut out);
    out
}

fn merge_axis(items: &mut [&Edge], horizontal: bool, out: &mut Vec<Edge>) {
    items.sort_by(|a, b| {
        let fixed_a = if horizontal { a.from.1 } else { a.from.0 };
        let fixed_b = if horizontal { b.from.1 } else { b.from.0 };
        fixed_a
            .partial_cmp(&fixed_b)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                let start_a = if horizontal { a.from.0 } else { a.from.1 };
                let start_b = if horizontal { b.from.0 } else { b.from.1 };
                start_a
                    .partial_cmp(&start_b)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });

    let mut i = 0;
    while i < items.len() {
        let fixed = if horizontal {
            items[i].from.1
        } else {
            items[i].from.0
        };
        let mut j = i + 1;
        while j < items.len() {
            let fixed_j = if horizontal {
                items[j].from.1
            } else {
                items[j].from.0
            };
            if (fixed_j - fixed).abs() > 0.05 {
                break;
            }
            j += 1;
        }

        let mut intervals: Vec<(f32, f32, &Edge)> = items[i..j]
            .iter()
            .map(|edge| {
                let (a, b) = if horizontal {
                    (edge.from.0.min(edge.to.0), edge.from.0.max(edge.to.0))
                } else {
                    (edge.from.1.min(edge.to.1), edge.from.1.max(edge.to.1))
                };
                (a, b, *edge)
            })
            .collect();
        intervals.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

        let mut merged: Vec<(f32, f32, &Edge)> = Vec::new();
        for (start, end, edge) in intervals {
            if let Some(last) = merged.last_mut() {
                if last.1 + 0.05 >= start && same_border(&last.2.border, &edge.border) {
                    last.1 = last.1.max(end);
                    continue;
                }
            }
            merged.push((start, end, edge));
        }
        for (start, end, edge) in merged {
            let (from, to) = if horizontal {
                ((start, fixed), (end, fixed))
            } else {
                ((fixed, start), (fixed, end))
            };
            out.push(Edge {
                from,
                to,
                border: edge.border.clone(),
                horizontal: edge.horizontal,
            });
        }
        i = j;
    }
}

fn same_border(a: &Border, b: &Border) -> bool {
    a.val == b.val && a.color == b.color && (width_pt(a) - width_pt(b)).abs() < 0.01
}

/// Нарисовать ребро: толщина — `w:sz`/8 pt, штрих — по `w:val`.
///
/// `double` рисуется двумя линиями по краям полосы шириной `w:sz` — так же
/// выглядит двойная граница в Word; остальные стили (`triple`, `wave`,
/// `thickThin*Gap`, рельеф) аппроксимируются одиночной линией.
fn draw_edge(ops: &mut Vec<Op>, edge: &Edge) {
    let (from, to, border) = (edge.from, edge.to, &edge.border);
    let width = width_pt(border);
    ops.push(Op::SetLineDashPattern {
        dash: border_dash(&border.val),
    });
    ops.push(Op::SetOutlineColor {
        col: to_pdf_color(border_color(border.color.as_ref()).unwrap_or(Color::BLACK)),
    });
    // Двойная линия — две тонкие по краям полосы: каждая в треть толщины,
    // разнесённые на треть от центра.
    let (line_w, offsets): (f32, &[f32]) =
        if matches!(border.val, BorderStyle::Double | BorderStyle::DoubleWave) {
            (width / 3.0, &[-width / 3.0, width / 3.0])
        } else {
            (width, &[0.0])
        };
    ops.push(Op::SetOutlineThickness { pt: Pt(line_w) });
    // Нормаль к ребру: смещения двойной линии — поперёк него.
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = dx.hypot(dy);
    let normal = if length > 0.0 {
        (-dy / length, dx / length)
    } else {
        (0.0, 0.0)
    };
    for offset in offsets {
        let shift = (normal.0 * offset, normal.1 * offset);
        ops.push(Op::DrawLine {
            line: segment(
                (from.0 + shift.0, from.1 + shift.1),
                (to.0 + shift.0, to.1 + shift.1),
            ),
        });
    }
}

/// Штрих границы по её стилю (`ST_Border`).
///
/// Волнистые линии и «тройные» штрихи узоров PDF не знает: у них берётся
/// сплошная линия той же толщины.
fn border_dash(style: &BorderStyle) -> LineDashPattern {
    match style {
        BorderStyle::Dotted => DOTTED,
        BorderStyle::Dashed | BorderStyle::DashSmallGap | BorderStyle::DashDotStroked => DASHED,
        BorderStyle::DotDash => DASH_DOT,
        BorderStyle::DotDotDash => DASH_DOT_DOT,
        _ => solid_dash(),
    }
}

/// Сплошная линия: пустой шаблон штриха сбрасывает состояние кисти потока.
const fn solid_dash() -> LineDashPattern {
    dash(&[0, 0, 0, 0, 0, 0])
}

/// Толщина границы в точках: `w:sz` хранится в восьмых долях пункта.
// `w:sz` — восьмые доли пункта, заведомо меньше 2^24: точность не теряется.
/// Горизонтальная граница LO `SwTabFramePainter` при `cell.rect = FrameArea`
/// рисуется от опорной кромки ряда `B` ВНИЗ: полоса `[B, B + W]`, центр
/// `B + W/2` (top-down). Применяется уже после `merge_edges`, чтобы выигравшая
/// толщина была окончательной и склейка соседних рёбер не разводилась сдвигом.
fn align_horizontal_edges(edges: &mut [Edge], page: &PageGeometry) {
    for edge in edges {
        if edge.horizontal.is_none() {
            continue;
        }
        // LO `LogicToPixel` на PDF reference device 720 dpi: один пиксель =
        // два twips, опорная кромка снапится half-up перед `+W/2`.
        let top_down_pt = page.height_pt() - edge.from.1;
        #[allow(clippy::cast_possible_truncation)]
        let border_twips = (top_down_pt * 20.0).round() as i64;
        let snapped_twips = 2 * ((border_twips + 1) / 2);
        #[allow(clippy::cast_possible_truncation)]
        let width_twips = (width_pt(&edge.border) * 20.0).round() as i64;
        #[allow(clippy::cast_precision_loss)]
        let line_top_twips = snapped_twips as f32 + width_twips as f32 / 2.0;
        let y = page.height_pt() - line_top_twips / 20.0;
        edge.from.1 = y;
        edge.to.1 = y;
    }
}

#[allow(clippy::cast_precision_loss)]
fn width_pt(border: &Border) -> f32 {
    match border.sz {
        Some(sz) => sz as f32 / 8.0,
        None => DEFAULT_BORDER_PT,
    }
}

/// Цвет границы или заливки: `RRGGBB` из модели → `RRGGBBAA` `DisplayList`.
///
/// `auto` и отсутствие цвета — чёрный: `auto` в OOXML и есть цвет по
/// умолчанию. Та же перестановка каналов, что у цвета текста
/// ([`super::text_color`]).
fn border_color(color: Option<&ModelColor>) -> Option<Color> {
    match color {
        Some(ModelColor::Rgb(rgb)) => Some(Color(((rgb & 0x00FF_FFFF) << 8) | 0xFF)),
        _ => None,
    }
}

/// Прямоугольник, сдвинутый по вертикали на `dy` пикселей раскладки.
fn shifted(rect: &Rect, dy: f32) -> Rect {
    Rect::new(rect.x, rect.y + dy, rect.width, rect.height)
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

#[cfg(test)]
mod tests {
    use super::*;
    use doc_converter_core::NodeId;
    use doc_converter_docx::layout::{LayoutItem, VAlign};
    use doc_converter_docx::CellBorders;

    /// Геометрия страницы, как её собрал бы экспорт: без полей и масштаба.
    fn page() -> PageGeometry {
        PageGeometry::new(&crate::options::PageConfig::default())
    }

    fn border(style: BorderStyle, sz: u32) -> Border {
        Border {
            val: style,
            sz: Some(sz),
            space: Some(0),
            color: Some(ModelColor::Rgb(0x0011_2233)),
        }
    }

    /// Ячейка с заданными границами и содержимым.
    fn cell(rect: Rect, borders: CellBorders, content: Vec<LayoutItem>) -> TableCellLayout {
        TableCellLayout {
            rect,
            content,
            v_align: VAlign::Top,
            shading: None,
            borders: Box::new(borders),
            v_merge_continue: false,
            table_id: NodeId::new(1),
            cell_id: NodeId::new(2),
            row: 0,
            col: 0,
            grid_span: 1,
            row_span: 1,
            is_header: false,
            header_repeat: false,
        }
    }

    /// Толщина берётся из `w:sz` (восьмые доли пункта), а без неё — 0.5 pt.
    #[test]
    fn width_is_eighths_of_a_point() {
        assert!((width_pt(&border(BorderStyle::Single, 8)) - 1.0).abs() < 1e-6);
        assert!((width_pt(&border(BorderStyle::Double, 6)) - 0.75).abs() < 1e-6);
        let no_sz = Border {
            sz: None,
            ..border(BorderStyle::Single, 0)
        };
        assert!((width_pt(&no_sz) - DEFAULT_BORDER_PT).abs() < 1e-6);
    }

    /// Цвет — `RRGGBB` из модели; `auto` и отсутствие цвета — чёрный.
    #[test]
    fn color_comes_from_the_border() {
        assert_eq!(
            border_color(Some(&ModelColor::Rgb(0x002F_5496))),
            Some(Color(0x2F54_96FF))
        );
        assert_eq!(border_color(Some(&ModelColor::Auto)), None);
        assert_eq!(border_color(Some(&ModelColor::None)), None);
        assert_eq!(border_color(None), None);
    }

    /// Штриховые стили становятся шаблоном штриха, остальные — сплошной.
    #[test]
    fn dashed_styles_become_dash_patterns() {
        assert_eq!(border_dash(&BorderStyle::Single), solid_dash());
        assert_eq!(border_dash(&BorderStyle::Dotted), DOTTED);
        assert_eq!(border_dash(&BorderStyle::Dashed), DASHED);
        assert_eq!(border_dash(&BorderStyle::DashSmallGap), DASHED);
        assert_eq!(border_dash(&BorderStyle::DotDash), DASH_DOT);
        assert_eq!(border_dash(&BorderStyle::DotDotDash), DASH_DOT_DOT);
        // Волна и «тройные» линии PDF не знает: они рисуются сплошной.
        assert_eq!(border_dash(&BorderStyle::Wave), solid_dash());
        assert!(DOTTED.as_array().len() >= 2 && solid_dash().as_array().is_empty());
    }

    /// Двойная граница — две линии по краям полосы, каждая в треть толщины.
    #[test]
    fn double_border_draws_two_parallel_lines() {
        let edge = Edge {
            from: (10.0, 20.0),
            to: (110.0, 20.0),
            border: border(BorderStyle::Double, 8),
            horizontal: None,
        };
        let mut ops = Vec::new();
        draw_edge(&mut ops, &edge);

        let mut widths = Vec::new();
        let mut ys = Vec::new();
        for op in &ops {
            match op {
                Op::SetOutlineThickness { pt } => widths.push(pt.0),
                Op::DrawLine { line } => ys.push(line.points[0].p.y.0),
                _ => {}
            }
        }
        assert_eq!(ys.len(), 2, "двойная граница — две линии");
        // 1 pt / 3 → 0.333 pt каждая, разнесены на треть от центра ребра.
        assert!((widths[0] - 1.0 / 3.0).abs() < 1e-6);
        ys.sort_by(f32::total_cmp);
        assert!((ys[1] - ys[0] - 2.0 / 3.0).abs() < 1e-5, "{ys:?}");
        assert!((ys[0] - (20.0 - 1.0 / 3.0)).abs() < 1e-5, "{ys:?}");
    }

    /// Общее ребро двух ячеек склеивается, а из разошедшихся границ остаётся
    /// более толстая.
    #[test]
    fn shared_edge_keeps_the_thicker_border() {
        let left = cell(
            Rect::new(0.0, 0.0, 50.0, 20.0),
            CellBorders {
                right: Some(border(BorderStyle::Single, 4)),
                ..CellBorders::default()
            },
            Vec::new(),
        );
        let right = cell(
            Rect::new(50.0, 0.0, 50.0, 20.0),
            CellBorders {
                left: Some(border(BorderStyle::Single, 16)),
                ..CellBorders::default()
            },
            Vec::new(),
        );
        let mut edges = BTreeMap::new();
        collect_edges(&mut edges, &left, &page(), 0.0);
        assert_eq!(edges.len(), 1, "у ячейки одна граница — одно ребро");
        collect_edges(&mut edges, &right, &page(), 0.0);
        assert_eq!(edges.len(), 1, "общее ребро соседей склеивается");
        let edge = edges.values().next().unwrap();
        assert_eq!(edge.border.sz, Some(16), "осталась более толстая граница");
    }

    /// `FrameArea` + PDF 720 dpi snap: нечётная кромка `B=2287` снапится в
    /// `2288`, центр `sz=4` (10 twips) = `2293`; вертикальная не двигается.
    #[test]
    fn horizontal_borders_start_at_frame_area_edge() {
        let page = page();
        let edge_y = page.height_pt() - 2287.0 / 20.0;
        let horizontal = Edge {
            from: (10.0, edge_y),
            to: (110.0, edge_y),
            border: border(BorderStyle::Single, 4),
            horizontal: Some((0, true)),
        };
        let vertical = Edge {
            from: (10.0, 20.0),
            to: (10.0, 100.0),
            border: border(BorderStyle::Single, 12),
            horizontal: None,
        };
        let mut edges = vec![horizontal, vertical];
        align_horizontal_edges(&mut edges, &page);
        let expected = page.height_pt() - 2293.0 / 20.0;
        assert!((edges[0].from.1 - expected).abs() < 1e-4);
        assert!((edges[0].to.1 - expected).abs() < 1e-4);
        assert!((edges[1].from.1 - 20.0).abs() < 1e-6);
    }

    #[test]
    fn merge_edges_unions_overlapping_and_touching_intervals() {
        let border = Border {
            val: BorderStyle::Single,
            sz: Some(4),
            space: None,
            color: None,
        };
        let mk = |a: f32, b: f32, border: &Border| Edge {
            from: (a, 100.0),
            to: (b, 100.0),
            border: border.clone(),
            horizontal: None,
        };
        let mut map = BTreeMap::new();
        for (i, (a, b)) in [(10.0, 50.0), (20.0, 70.0), (70.0, 90.0)]
            .into_iter()
            .enumerate()
        {
            let key = EdgeKey {
                from: ((i64::try_from(i).unwrap_or_default()) * 1000, 10000),
                to: ((i64::try_from(i).unwrap_or_default()) * 1000 + 1, 10000),
            };
            map.insert(key, mk(a, b, &border));
        }
        let merged = merge_edges(&map);
        assert_eq!(
            merged.len(),
            1,
            "перекрытие и касание объединяются в одну линию"
        );
        assert!((merged[0].from.0 - 10.0).abs() < 1e-6);
        assert!((merged[0].to.0 - 90.0).abs() < 1e-6);

        // Стык разных стилей/толщин/цветов не исчезает: каждая линия остаётся.
        let dashed = Border {
            val: BorderStyle::Dashed,
            sz: Some(4),
            space: None,
            color: None,
        };
        let thick = Border {
            val: BorderStyle::Single,
            sz: Some(12),
            space: None,
            color: None,
        };
        let colored = Border {
            val: BorderStyle::Single,
            sz: Some(4),
            space: None,
            color: Some(doc_converter_docx::Color::Rgb(0x0012_3456)),
        };
        let mut map = BTreeMap::new();
        for (i, edge) in [
            mk(10.0, 50.0, &border),
            mk(50.0, 70.0, &dashed),
            mk(70.0, 90.0, &thick),
            mk(90.0, 110.0, &colored),
        ]
        .into_iter()
        .enumerate()
        {
            let key = EdgeKey {
                from: ((i64::try_from(i).unwrap_or_default()) * 1000, 10000),
                to: ((i64::try_from(i).unwrap_or_default()) * 1000 + 1, 10000),
            };
            map.insert(key, edge);
        }
        let merged = merge_edges(&map);
        assert_eq!(merged.len(), 4, "стыки разных стилей остаются раздельными");
        let spans: Vec<(f32, f32)> = merged.iter().map(|e| (e.from.0, e.to.0)).collect();
        assert!(spans.contains(&(10.0, 50.0)));
        assert!(spans.contains(&(50.0, 70.0)));
        assert!(spans.contains(&(70.0, 90.0)));
        assert!(spans.contains(&(90.0, 110.0)));
    }
}
