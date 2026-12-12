//! Раскладка таблиц DOCX.
//!
//! Ширины колонок берутся из `w:tblGrid`, а если сетки нет — из `w:tcW` первой
//! строки, затем поровну на число колонок. Готовые ширины масштабируются под
//! `w:tblW` и **сжимаются пропорционально**, если сумма шире полосы набора:
//! таблица обязана помещаться на странице. Отклонение от Word (он допускает
//! выход за правое поле) сделано по требованию заказчика. `w:jc` выравнивает
//! таблицу в полосе, `w:tblInd` отступает слева, упираясь в правую границу.
//!
//! Высота строки, не заданной `w:trHeight`, считается по содержимому: текст
//! ячеек переносится тем же [`LineBreaker`]-ом, что и абзацы тела (ADR-0005),
//! иначе высоты таблицы и страницы разъезжались бы.
//!
//! Таблица переносится между страницами построчно — как в Word с включённым
//! «разрешить перенос строки на следующую страницу». Строка, которой не хватило
//! полосы, режется по границам блоков содержимого (строка текста не рвётся
//! пополам, вложенная таблица уходит целиком) и продолжается на следующей
//! странице; `w:cantSplit` переносит строку целиком, а строка выше полосы
//! набора режется принудительно — иначе раскладка зациклилась бы. Строки
//! `w:tblHeader` повторяются сверху каждой страницы-продолжения. Часть
//! разрезанной строки занимает полосу до её низа (так же в Word нижняя линия
//! строки на разрыве ложится на нижнее поле), поэтому ни один прямоугольник
//! ячейки не выходит за полосу; исключение — строка выше полосы набора, где
//! ячейке деваться некуда.
//!
//! Вложенные таблицы в ячейках раскладываются рекурсивно до [`MAX_TABLE_DEPTH`]
//! уровней; между страницами вложенная таблица не переносится — её строка
//! уезжает на следующую страницу целиком.
//!
//! Границы схлопываются здесь же: собственная граница ячейки (`w:tcBorders`)
//! перекрывает табличную (`w:tblBorders`), внешние рёбра таблицы берут
//! top/left/bottom/right, внутренние — insideH/insideV. Общее ребро соседних
//! ячеек отдают обе ячейки, каждая со своей границей. Когда прямых
//! `w:tblBorders` нет, границы и заливка берутся из табличного стиля
//! (`w:tblStyle` → `w:tblPr` и `w:tblStylePr` по флагам `w:tblLook`) — см.
//! `resolve_table_style`. Заливка (`w:shd`) и выравнивание по вертикали
//! (`w:vAlign`) уезжают в раскладку как есть, чтобы рендеру не пришлось
//! возвращаться к модели. Поля ячейки по умолчанию — 108 twips по бокам, как в
//! Word, когда ни `w:tcMar`, ни `w:tblCellMar` не заданы.

use std::ops::Range;

use doc_converter_core::NodeId;
use doc_converter_render::font::{FontId, FontRegistry};

use crate::layout::line_break::LineBreaker;
use crate::model::raw::{Border, BorderStyle, HalfPoint, Justification};
use crate::model::{
    BlockItem, CellBorders, ConditionalFormat, Shading, StyleTable, TableBorders, TableLook,
    TableStyle, TableStyleCondition,
};
use crate::{Cell, CellVAlign, CellWidth, HeightRule, Row, Table, TableWidth, Twips, VMerge};

use super::cascade::StyleCache;
use super::engine::{
    LayoutItem, LayoutOptions, LayoutState, Rect, TableCellLayout, VAlign, PX_PER_POINT,
};
use super::paragraph::{layout_paragraph_styled, LineAlign, LineFragment};

/// Преобразовать twips в пиксели: 1 twip = 1/1440 дюйма, 1 пиксель = 1/96 дюйма.
/// Отношение: (1/1440) / (1/96) = 96/1440 = 1/15.
#[must_use]
#[allow(clippy::cast_precision_loss)]
#[allow(clippy::cast_possible_truncation)]
fn twips_to_px(twips: Twips) -> f32 {
    twips.value() as f32 / 15.0
}

/// Округлить высоту вниз до целого twip (1 twip = 1/15 px).
///
/// `Word` и `LibreOffice` кладут высоты строк таблицы по сетке twips, а наши
/// высоты — `f32` из шрифтовых метрик, и дробная часть твипа накапливается от
/// строки к строке: по 40 строкам фикстуры `tables/long_table_header_repeat.docx`
/// остаток (~0,05 pt на строку) сдвигал нижние строки на ~1,5 pt против эталона
/// и валил постраничный SSIM. Эталон отбрасывает дробную часть, поэтому пол, а
/// не округление; запас `1e-3` твипа защищает от шума `f32` на целой границе.
fn quantize_twips(px: f32) -> f32 {
    (px * 15.0 + 1e-3).floor() / 15.0
}

fn quantize_row_height(px: f32) -> f32 {
    const UNITS_PER_POINT: f32 = 2.0;
    (px * PX_PER_POINT.recip() * UNITS_PER_POINT - 1e-3).ceil()
        / (UNITS_PER_POINT * PX_PER_POINT.recip())
}

/// Минимальная высота строки таблицы в пикселях.
///
/// Применяется к готовой высоте строки, а не к `w:trHeight`: там `0.0` означает
/// «считать по содержимому», и пол, наложенный раньше, стёр бы это отличие.
const MIN_ROW_HEIGHT: f32 = 20.0;

/// Поля ячейки по умолчанию по бокам: 108 twips (0.075″) — умолчание Word.
///
/// Берётся, когда ни `w:tcMar`, ни `w:tblCellMar` поле не задают; сверху и
/// снизу умолчание нулевое.
const DEFAULT_SIDE_MARGIN_TWIPS: i32 = 108;

/// Предел вложенности таблиц: глубже вложенная таблица пропускается.
///
/// Уровень 0 — таблица тела, 1 — таблица в её ячейке и так далее. Предел нужен,
/// чтобы битый документ не увёл раскладку в бесконечную рекурсию.
pub const MAX_TABLE_DEPTH: usize = 3;

/// Допуск сравнения высот: `f32` из twips на равенство не проверяем.
const EPS: f32 = 0.01;

/// Полоса страницы, в которую кладётся фрагмент таблицы.
#[derive(Debug, Clone, Copy)]
pub struct PageBand {
    /// Верхняя граница полосы (координата страницы).
    pub top: f32,
    /// Доступная высота: ниже `top + height` ячейки фрагмента не заходят.
    pub height: f32,
}

/// Геометрия таблицы в полосе набора: левый край и ширины колонок.
#[derive(Debug, Clone)]
pub struct TableFrame {
    /// Левый край таблицы в координатах страницы.
    pub x: f32,
    /// Ширины колонок в пикселях.
    pub col_widths: Vec<f32>,
    /// `w:bidiVisual`: логическая колонка 0 стоит справа.
    pub bidi_visual: bool,
}

impl TableFrame {
    /// Ширина таблицы — сумма ширин колонок.
    #[must_use]
    pub fn width(&self) -> f32 {
        self.col_widths.iter().sum()
    }

    /// Левый край колонки `col` (логический индекс).
    ///
    /// При `w:bidiVisual` колонки зеркалятся: логическая 0 — самая правая.
    /// `col` в `TextLayer` и ARIA остаётся логическим.
    #[must_use]
    pub fn column_x(&self, col: usize) -> f32 {
        if self.bidi_visual {
            self.x + self.col_widths.iter().skip(col + 1).sum::<f32>()
        } else {
            self.x + self.col_widths.iter().take(col).sum::<f32>()
        }
    }

    /// Ширина ячейки, начинающейся в колонке `col` и занимающей `span` колонок.
    #[must_use]
    pub fn cell_width(&self, col: usize, span: usize) -> f32 {
        self.col_widths.iter().skip(col).take(span.max(1)).sum()
    }
}

/// Раскладка таблицы на одной странице.
#[derive(Debug, Clone)]
pub struct TableLayoutResult {
    /// Общая высота таблицы.
    pub height: f32,
    /// Ширина таблицы: сумма ширин колонок.
    pub width: f32,
    /// Раскладка строк.
    pub rows: Vec<TableRowLayout>,
}

/// Раскладка одной строки таблицы (или её части на этой странице).
#[derive(Debug, Clone)]
pub struct TableRowLayout {
    /// Высота строки — у разрезанной строки высота её части.
    pub height: f32,
    /// Раскладка ячеек.
    pub cells: Vec<TableCellLayout>,
    /// Строка разрезана: продолжение — на следующей странице.
    pub continues_below: bool,
    /// Строка — продолжение разрезанной: начало осталось на прошлой странице.
    pub continued_above: bool,
    /// Строка повторена как заголовок (`w:tblHeader`) на странице-продолжении.
    pub header_repeat: bool,
}

/// Фрагмент таблицы на одной странице.
#[derive(Debug, Clone)]
pub struct TableFragment {
    /// Верх фрагмента в координатах страницы.
    pub y: f32,
    /// Высота фрагмента — сумма высот его строк.
    pub height: f32,
    /// Фрагмент начинает новую страницу: на текущей полосе он не поместился.
    pub starts_new_page: bool,
    /// Строки фрагмента в порядке отрисовки.
    pub rows: Vec<TableRowLayout>,
}

/// Элемент раскладки для фрагмента: ячейки — в координатах его страницы.
///
/// `cells` — плоский список тех же ячеек, что и в `rows`, в порядке отрисовки:
/// потребителям, которым нужны только рамки и содержимое, не приходится
/// разворачивать строки.
#[must_use]
pub fn table_item(table: &Table, frame: &TableFrame, fragment: TableFragment) -> LayoutItem {
    let cells = fragment
        .rows
        .iter()
        .flat_map(|row| row.cells.iter().cloned())
        .collect();
    LayoutItem::Table {
        node_id: table.id,
        rect: Rect::new(frame.x, fragment.y, frame.width(), fragment.height),
        rows: fragment.rows,
        cells,
    }
}

/// Ширины колонок таблицы в пикселях.
///
/// Порядок источников — как у Word: `w:tblGrid`; если сетки нет или она пустая —
/// `w:tcW` ячеек первой строки (ширина ячейки с `w:gridSpan` делится поровну
/// между её колонками); если и их нет — поровну на число колонок, которое
/// задаёт самая широкая строка. Колонок в сетке может не хватить строке с
/// широкими объединениями — недостающие добираются остатком полосы, чтобы
/// ячейка не оказалась нулевой ширины.
///
/// Готовые ширины масштабируются под `w:tblW` и сжимаются пропорционально, если
/// сумма шире `available_width`: таблица обязана помещаться на странице, хотя
/// Word допускает выход за правое поле.
#[must_use]
pub fn compute_column_widths(table: &Table, available_width: f32) -> Vec<f32> {
    let available = available_width.max(0.0);
    let mut widths = base_column_widths(table, available);

    if widths.is_empty() {
        // Ни сетки, ни `w:tcW`: одна колонка во всю полосу — ширина таблицы
        // без строк ничем не определена.
        return vec![available];
    }

    let needed = column_count(table);
    if widths.len() < needed {
        let extra = needed - widths.len();
        let total: f32 = widths.iter().sum();
        // Число недостающих колонок заведомо много меньше мантиссы f32 (2^24),
        // так что приведение счётчика к f32 идёт без потери точности.
        #[allow(clippy::cast_precision_loss)]
        let share = (available - total).max(0.0) / extra as f32;
        widths.resize(needed, share);
    }

    let mut total: f32 = widths.iter().sum();
    if let Some(target) = table_width_px(table, available) {
        if total > 0.0 && target > 0.0 {
            scale_to(&mut widths, target / total);
            total = target;
        }
    }
    if total > available && total > 0.0 {
        scale_to(&mut widths, available / total);
    }

    widths
}

/// Ширины колонок без подгонки под `w:tblW` и полосу.
fn base_column_widths(table: &Table, available: f32) -> Vec<f32> {
    let grid: Vec<f32> = table
        .grid
        .iter()
        .map(|col| twips_to_px(col.width))
        .collect();
    if grid.iter().any(|width| *width > 0.0) {
        return grid;
    }

    let count = column_count(table);
    if count == 0 {
        return Vec::new();
    }

    let mut widths = vec![0.0_f32; count];
    let mut defined = false;
    if let Some(row) = table.rows.first() {
        let mut col = 0usize;
        for cell in &row.cells {
            let span = grid_span(cell);
            if let Some(width) = cell_width_px(cell, available) {
                // `span` — счётчик колонок `w:gridSpan`, много меньше 2^24:
                // приведение к f32 идёт без потери точности.
                #[allow(clippy::cast_precision_loss)]
                let share = width / span as f32;
                for width in widths.iter_mut().skip(col).take(span) {
                    *width = share;
                }
                defined = true;
            }
            col += span;
        }
    }

    if defined {
        widths
    } else {
        // Строка есть, а ширин в ней нет: колонки поровну.
        // `count` — число колонок, много меньше 2^24: приведение к f32 точно.
        #[allow(clippy::cast_precision_loss)]
        let even = available / count as f32;
        vec![even; count]
    }
}

/// Ширина ячейки из `w:tcW`; `nil` и отсутствие — `None`.
fn cell_width_px(cell: &Cell, available: f32) -> Option<f32> {
    match cell.width.as_ref()? {
        CellWidth::Dxa(twips) => Some(twips_to_px(*twips)),
        CellWidth::Pct(pct) => Some(available * pct / 100.0),
        CellWidth::Nil => None,
    }
}

/// Ширина таблицы из `w:tblW`; `auto` и отсутствие — `None`.
fn table_width_px(table: &Table, available: f32) -> Option<f32> {
    match table.width.as_ref()? {
        TableWidth::Dxa(twips) => Some(twips_to_px(*twips)),
        TableWidth::Pct(pct) => Some(available * pct / 100.0),
        TableWidth::Auto => None,
    }
}

/// Число колонок сетки, которое требует самая широкая строка таблицы.
fn column_count(table: &Table) -> usize {
    table
        .rows
        .iter()
        .map(|row| row.cells.iter().map(grid_span).sum::<usize>())
        .max()
        .unwrap_or(0)
}

/// Число колонок, которое занимает ячейка: `w:gridSpan`, но не меньше одной.
fn grid_span(cell: &Cell) -> usize {
    cell.grid_span.max(1) as usize
}

/// Умножить ширины колонок на коэффициент.
fn scale_to(widths: &mut [f32], factor: f32) {
    for width in widths.iter_mut() {
        *width *= factor;
    }
}

/// Геометрия таблицы в полосе набора: ширины колонок и левый край с учётом
/// `w:jc` и `w:tblInd`.
#[must_use]
pub fn compute_table_frame(table: &Table, x: f32, available_width: f32) -> TableFrame {
    let col_widths = compute_column_widths(table, available_width);
    let width: f32 = col_widths.iter().sum();
    let offset = table_offset(table, available_width.max(0.0), width);
    let default_text_inset = if table.jc.is_none() && table.indent.is_none() {
        twips_to_px(
            table
                .cell_margins
                .left
                .unwrap_or(Twips::new(DEFAULT_SIDE_MARGIN_TWIPS)),
        )
    } else {
        0.0
    };
    TableFrame {
        x: x + offset - default_text_inset,
        col_widths,
        bidi_visual: table.bidi_visual,
    }
}

/// Сдвиг таблицы в полосе: `w:jc` выравнивает, `w:tblInd` отступает слева.
///
/// Итог не выводит таблицу за правую границу полосы: `w:tblInd` сверх
/// свободного места упирается в границу, а не выносит таблицу за поле.
fn table_offset(table: &Table, available: f32, table_width: f32) -> f32 {
    let free = (available - table_width).max(0.0);
    let aligned = match table.jc {
        Some(Justification::Center) => free / 2.0,
        Some(Justification::Right | Justification::End) => free,
        _ => 0.0,
    };
    let indent = table.indent.map_or(0.0, twips_to_px).max(0.0);
    (aligned + indent).min(free)
}

/// Вычислить заданные высоты строк таблицы.
///
/// # Arguments
/// * `rows` - строки таблицы
///
/// # Returns
/// Вектор высот строк в пикселях. `0.0` означает «высота по содержимому» —
/// `w:trHeight` у строки нет: содержимого эта функция не видит, высоту считает
/// [`measure_row_heights`], там же применяется и минимум высоты строки
/// (`MIN_ROW_HEIGHT`; приватен, поэтому без ссылки).
///
/// Заданная высота возвращается и при умолчании `w:hRule` (`auto`): и Word, и
/// `LibreOffice` читают её как «не ниже» (см. `measure_rows`).
#[must_use]
pub fn compute_row_heights(rows: &[Row]) -> Vec<f32> {
    rows.iter()
        .map(|row| match row.height.as_ref() {
            Some(row_height) => twips_to_px(row_height.value),
            None => 0.0,
        })
        .collect()
}

/// Высоты строк таблицы: `w:trHeight` либо по содержимому, не ниже `MIN_ROW_HEIGHT`.
///
/// `w:hRule="exact"` держит высоту ровно заданной (содержимое может её
/// перерасти — так же в Word), `atLeast` и умолчание `auto` — не ниже её,
/// отсутствие `w:trHeight` — по самой высокой ячейке.
#[must_use]
pub fn measure_row_heights(
    table: &Table,
    col_widths: &[f32],
    fonts: &mut FontRegistry,
) -> Vec<f32> {
    let frame = TableFrame {
        x: 0.0,
        col_widths: col_widths.to_vec(),
        bidi_visual: table.bidi_visual,
    };
    // Стилей у вызывающего нет: содержимое меряется умолчаниями движка, а не
    // каскадом документа (абзац со стилем может оказаться другого кегля).
    measure_rows(
        table,
        &frame,
        fonts,
        MAX_TABLE_DEPTH,
        &StyleTable::default(),
    )
    .iter()
    .map(|row| row.height)
    .collect()
}

/// Разложить таблицу целиком от `y`, без переноса на другие страницы.
///
/// Так ложатся вложенные таблицы и так же — таблица, поместившаяся на текущей
/// полосе. Переносом занимается [`layout_table_fragments`].
///
/// # Arguments
/// * `table` - таблица для раскладки
/// * `x` - позиция X (сдвиг `w:jc`/`w:tblInd` считается внутри `available_width`)
/// * `y` - позиция Y
/// * `available_width` - доступная ширина
/// * `fonts` - реестр шрифтов для измерения текста ячеек
/// * `styles` - стили документа: `w:tblStyle` таблицы разрешается по ним
///
/// # Returns
/// Результат раскладки таблицы. `height` — сумма высот строк.
#[must_use]
pub fn layout_table(
    table: &Table,
    x: f32,
    y: f32,
    available_width: f32,
    fonts: &mut FontRegistry,
    styles: &StyleTable,
) -> TableLayoutResult {
    let frame = compute_table_frame(table, x, available_width);
    let measured = measure_rows(table, &frame, fonts, MAX_TABLE_DEPTH, styles);
    let ctx = StyleContext::new(styles, table);
    layout_whole(table, &frame, &measured, y, fonts, MAX_TABLE_DEPTH, &ctx)
}

/// Разложить таблицу по страницам: строки режутся полосой набора.
///
/// Первая полоса — остаток текущей страницы (`first`), каждая следующая —
/// полоса продолжения (`next`): геометрия продолжений одна и та же, потому что
/// перенос таблицы не меняет секцию. Фрагменты возвращаются в порядке страниц;
/// пустой первый фрагмент (таблица не влезла в остаток страницы) не отдаётся
/// вовсе, а следующий за ним начинается с новой страницы.
///
/// # Arguments
/// * `table` - таблица для раскладки
/// * `frame` - геометрия таблицы в полосе (см. [`compute_table_frame`])
/// * `first` - полоса на текущей странице
/// * `next` - полоса на странице-продолжении
/// * `fonts` - реестр шрифтов для измерения текста ячеек
/// * `styles` - стили документа: `w:tblStyle` таблицы разрешается по ним
///
/// # Returns
/// Фрагменты таблицы в порядке страниц. У разрезанной строки
/// [`TableRowLayout::continues_below`] отмечает разрез, а `w:tblHeader`
/// повторяется сверху каждой страницы-продолжения.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn layout_table_fragments(
    table: &Table,
    frame: &TableFrame,
    first: PageBand,
    next: PageBand,
    fonts: &mut FontRegistry,
    styles: &StyleTable,
) -> Vec<TableFragment> {
    let ctx = StyleContext::new(styles, table);
    let measured = measure_rows(table, frame, fonts, MAX_TABLE_DEPTH, styles);
    let header_rows = header_row_count(table);
    let mut fragments = Vec::new();

    let mut row = 0usize;
    // С какого блока продолжается разрезанная строка — по одной записи на ячейку.
    let mut start: Vec<usize> = Vec::new();
    let mut partial = false;
    let mut band = first;
    let mut starts_new_page = false;

    loop {
        let mut pieces: Vec<RowPiece> = Vec::new();
        let mut cursor = band.top;
        let mut avail = band.height.max(0.0);
        let mut body = 0usize;

        // Шапка повторяется сверху страницы-продолжения: строки `w:tblHeader`
        // идут первыми в таблице, поэтому `header < row` — тело уже началось.
        if starts_new_page && header_rows > 0 && row > 0 {
            for header in 0..header_rows.min(row) {
                if let Some(measure) = measured.get(header) {
                    let height = measure.height;
                    pieces.push(whole_piece(&measured, header, cursor, height, true));
                    cursor += height;
                    avail = (avail - height).max(0.0);
                }
            }
        }

        while let Some(measure) = measured.get(row) {
            let remainder = if partial {
                row_rest_height(measure, &start)
            } else {
                measure.height
            };

            if remainder <= avail + EPS {
                pieces.push(RowPiece {
                    row,
                    y: cursor,
                    height: remainder,
                    parts: ranges_from(measure, &start),
                    continued_above: partial,
                    continues_below: false,
                    header_repeat: false,
                });
                cursor += remainder;
                avail = (avail - remainder).max(0.0);
                body += 1;
                row += 1;
                start.clear();
                partial = false;
                continue;
            }

            let cant_split = table.rows.get(row).is_some_and(|row| row.cant_split);
            if !cant_split {
                if let Some((parts, dropped, used)) = fit_blocks(measure, &start, partial, avail) {
                    let done = exhausted(measure, &parts);
                    // Высота части: обычно — весь остаток полосы; у строки с
                    // отброшенным хвостовым интервалом — по её содержимому
                    // (плюс верхняя граница ряда у неразрезанной части), иначе
                    // низ строки повис бы на краю полосы без опоры. Высота по
                    // содержимому — целым twip, как и высоты целых строк
                    // ([`quantize_twips`]): иначе низ страницы разъезжался бы с
                    // эталоном на дробную часть.
                    let height = if dropped {
                        quantize_twips(used + if partial { 0.0 } else { measure.border_top })
                    } else {
                        avail
                    };
                    // На продолжении шапка занимает часть полосы. Сравнение с
                    // полной `next.height` могло бесконечно откладывать строку,
                    // оставляя на каждой странице только повторённую шапку.
                    let next_avail = if header_rows > 0 && row > 0 {
                        next.height
                            - measured
                                .iter()
                                .take(header_rows.min(row))
                                .map(|header| header.height)
                                .sum::<f32>()
                    } else {
                        next.height
                    }
                    .max(0.0);
                    if done && dropped && (body > 0 || remainder <= next_avail + EPS) {
                        // Пустой continuation с одной шапкой прогресса не даёт:
                        // сжатая строка обязана остаться на текущей полосе.
                        if body > 0 || !starts_new_page {
                            break;
                        }
                    }
                    pieces.push(RowPiece {
                        row,
                        y: cursor,
                        height,
                        parts,
                        continued_above: partial,
                        continues_below: !done,
                        header_repeat: false,
                    });
                    if done {
                        row += 1;
                        start.clear();
                        partial = false;
                    } else {
                        start = ends(&pieces[pieces.len() - 1].parts);
                        partial = true;
                    }
                    break;
                }
            }

            // Строка выше полосы набора: режем принудительно, иначе раскладка
            // не сдвинулась бы с места. Первой полосе этот случай не отдаётся —
            // её остаток может быть крошечным, и строка уходит на следующую.
            if body == 0 && starts_new_page {
                if let Some((parts, height)) = force_blocks(measure, &start, partial) {
                    let done = exhausted(measure, &parts);
                    pieces.push(RowPiece {
                        row,
                        y: cursor,
                        height,
                        parts,
                        continued_above: partial,
                        continues_below: !done,
                        header_repeat: false,
                    });
                    if done {
                        row += 1;
                        start.clear();
                        partial = false;
                    } else {
                        start = ends(&pieces[pieces.len() - 1].parts);
                        partial = true;
                    }
                    break;
                }
                // Блоков не осталось, а высота есть: отдаём остаток целиком —
                // иначе строка из пустых ячеек зацикливалась бы.
                pieces.push(RowPiece {
                    row,
                    y: cursor,
                    height: remainder,
                    parts: ranges_from(measure, &start),
                    continued_above: partial,
                    continues_below: false,
                    header_repeat: false,
                });
                row += 1;
                start.clear();
                partial = false;
                break;
            }

            // Не помещается и резать нечего: строка уходит на следующую страницу.
            break;
        }

        if !pieces.is_empty() {
            fragments.push(TableFragment {
                y: band.top,
                height: pieces.iter().map(|piece| piece.height).sum(),
                starts_new_page,
                rows: layout_pieces(
                    table,
                    frame,
                    &pieces,
                    &measured,
                    fonts,
                    MAX_TABLE_DEPTH,
                    &ctx,
                ),
            });
        }
        if row >= table.rows.len() {
            break;
        }
        band = next;
        starts_new_page = true;
    }

    fragments
}

/// Разложить таблицу целиком от `y` — путь целой и вложенной таблицы.
fn layout_whole(
    table: &Table,
    frame: &TableFrame,
    measured: &[MeasuredRow<'_>],
    y: f32,
    fonts: &mut FontRegistry,
    depth: usize,
    ctx: &StyleContext<'_>,
) -> TableLayoutResult {
    let mut pieces = Vec::with_capacity(measured.len());
    let mut cursor = y;
    for (row, measure) in measured.iter().enumerate() {
        let height = measure.height;
        pieces.push(RowPiece {
            row,
            y: cursor,
            height,
            parts: ranges_from(measure, &vec![0; measure.cells.len()]),
            continued_above: false,
            continues_below: false,
            header_repeat: false,
        });
        cursor += height;
    }

    let height = cursor - y;
    TableLayoutResult {
        height,
        width: frame.width(),
        rows: layout_pieces(table, frame, &pieces, measured, fonts, depth, ctx),
    }
}

/// Разложить вложенную таблицу и вернуть её элемент раскладки вместе с высотой.
fn layout_nested(
    table: &Table,
    x: f32,
    y: f32,
    width: f32,
    fonts: &mut FontRegistry,
    depth: usize,
    styles: &StyleTable,
) -> (LayoutItem, f32) {
    let frame = compute_table_frame(table, x, width);
    let measured = measure_rows(table, &frame, fonts, depth, styles);
    // У вложенной таблицы свой `w:tblStyle` — разрешается тем же набором стилей.
    let ctx = StyleContext::new(styles, table);
    let result = layout_whole(table, &frame, &measured, y, fonts, depth, &ctx);
    let fragment = TableFragment {
        y,
        height: result.height,
        starts_new_page: false,
        rows: result.rows,
    };
    (table_item(table, &frame, fragment), result.height)
}

/// Число строк заголовка — ведущие строки с `w:tblHeader`.
///
/// Word повторяет только непрерывный блок шапки сверху таблицы, поэтому
/// `w:tblHeader` в середине ни на что не влияет.
fn header_row_count(table: &Table) -> usize {
    table.rows.iter().take_while(|row| row.header).count()
}

/// Сколько строк занимает ячейка по `w:vMerge`.
///
/// Продолжение объединения — `0`: своего содержимого и своей роли в ARIA у него
/// нет. Начало считает себя и все подряд идущие `continue` в том же слоте.
/// `gridSpan` на вертикальное объединение не влияет.
fn vertical_span(table: &Table, row: usize, cell_index: usize) -> u32 {
    let Some(cell) = table
        .rows
        .get(row)
        .and_then(|row| row.cells.get(cell_index))
    else {
        return 1;
    };
    match cell.v_merge {
        Some(VMerge::Continue) => 0,
        Some(VMerge::Restart) => {
            let mut span = 1u32;
            for next in table.rows.iter().skip(row + 1) {
                match next.cells.get(cell_index).and_then(|cell| cell.v_merge) {
                    Some(VMerge::Continue) => span = span.saturating_add(1),
                    _ => break,
                }
            }
            span
        }
        None => 1,
    }
}

/// Часть строки, занимающая её целиком.
fn whole_piece(
    measured: &[MeasuredRow<'_>],
    row: usize,
    y: f32,
    height: f32,
    header_repeat: bool,
) -> RowPiece {
    let parts = measured.get(row).map_or_else(Vec::new, |measure| {
        measure
            .cells
            .iter()
            .map(|cell| 0..cell.blocks.len())
            .collect()
    });
    RowPiece {
        row,
        y,
        height,
        parts,
        continued_above: false,
        continues_below: false,
        header_repeat,
    }
}

/// Часть строки на одной полосе.
#[derive(Debug, Clone)]
struct RowPiece {
    /// Индекс строки в `table.rows`.
    row: usize,
    /// Верх части в координатах страницы.
    y: f32,
    /// Высота части.
    height: f32,
    /// Диапазоны блоков, попавшие в часть — по одной записи на ячейку.
    parts: Vec<Range<usize>>,
    /// Строка — продолжение разрезанной.
    continued_above: bool,
    /// Строка разрезана: продолжение на следующей полосе.
    continues_below: bool,
    /// Строка повторена как заголовок.
    header_repeat: bool,
}

/// Диапазоны блоков от `start` до конца содержимого каждой ячейки.
fn ranges_from(measure: &MeasuredRow<'_>, start: &[usize]) -> Vec<Range<usize>> {
    measure
        .cells
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            let from = start
                .get(index)
                .copied()
                .unwrap_or(0)
                .min(cell.blocks.len());
            from..cell.blocks.len()
        })
        .collect()
}

/// Где начинать блоки после части — конец каждого её диапазона.
fn ends(parts: &[Range<usize>]) -> Vec<usize> {
    parts.iter().map(|part| part.end).collect()
}

/// Все блоки строки разложены.
fn exhausted(measure: &MeasuredRow<'_>, parts: &[Range<usize>]) -> bool {
    measure.cells.iter().enumerate().all(|(index, cell)| {
        parts
            .get(index)
            .is_none_or(|part| part.end >= cell.blocks.len())
    })
}

/// Высота остатка строки, начиная с блоков `start`.
///
/// Продолжение строки мерится как отдельная строка: верхнее поле ячейки уже
/// осталось на прошлой странице, а нижнее — её. Итог — целым twip, как высоты
/// целых строк ([`quantize_twips`]).
fn row_rest_height(measure: &MeasuredRow<'_>, start: &[usize]) -> f32 {
    quantize_twips(
        measure
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| {
                let from = start.get(index).copied().unwrap_or(0);
                cell.blocks
                    .iter()
                    .skip(from)
                    .map(MeasuredBlock::height)
                    .sum::<f32>()
            })
            .fold(MIN_ROW_HEIGHT, f32::max)
            + measure.margin_bottom,
    )
}

/// Блоки, помещающиеся в `avail`: по одной границе на ячейку.
///
/// Хвостовой интервал последнего блока (`w:spacing w:after`) на разрыве
/// страницы отбрасывается, как у абзацев тела ([`super::engine`]): если без
/// него блок помещается, строка остаётся на странице целиком, а интервал не
/// переносится. Так эталон держит на первой странице фикстуры
/// `tables/long_table.docx` 32 строки, а не 31.
///
/// Возврат — границы блоков, флаг отброшенного интервала и наибольшая
/// использованная высота (с полями ряда, без верхней границы).
///
/// `None` — ни одна ячейка не отдала ни одного блока: резать нечего, и Word в
/// этом случае переносит строку целиком.
fn fit_blocks(
    measure: &MeasuredRow<'_>,
    start: &[usize],
    partial: bool,
    avail: f32,
) -> Option<(Vec<Range<usize>>, bool, f32)> {
    let mut parts = Vec::with_capacity(measure.cells.len());
    let mut any = false;
    let mut dropped = false;
    let mut used_max = 0.0_f32;
    for (index, cell) in measure.cells.iter().enumerate() {
        let from = start
            .get(index)
            .copied()
            .unwrap_or(0)
            .min(cell.blocks.len());
        // Верхнее поле ряда остаётся на первой странице: у продолжения его нет.
        let mut used = if partial { 0.0 } else { measure.margin_top };
        let mut end = from;
        for block in cell.blocks.iter().skip(from) {
            if used + block.height() <= avail + EPS {
                used += block.height();
                end += 1;
            } else {
                // Последний блок может поместиться сжатым: на разрыве страницы
                // хвостовой `w:after` и надбавка `w:line` над базовым
                // интерлиньяжем отбрасываются, а не переносят строку. Эталон
                // держит разрезанный ряд высотой база + граница (278 twip =
                // база 268 + граница 10 в `tables/long_table_header_repeat.docx`,
                // а не 300), и так же сжимает ряд всегда, а не «если влезет».
                if end + 1 == cell.blocks.len() {
                    let compressed = used + block.height()
                        - block.trailing_space_after()
                        - block.line_rule_excess();
                    if compressed <= avail + EPS {
                        used = compressed;
                        end += 1;
                        dropped = true;
                    }
                }
                break;
            }
        }
        any |= end > from;
        used_max = used_max.max(used);
        parts.push(from..end);
    }
    any.then_some((parts, dropped, used_max))
}

/// По одному блоку с каждой ячейки — принудительный разрез строки выше полосы.
///
/// Отдаёт границы блоков и высоту, которая им нужна: она больше полосы, иначе
/// сюда бы не попали.
fn force_blocks(
    measure: &MeasuredRow<'_>,
    start: &[usize],
    partial: bool,
) -> Option<(Vec<Range<usize>>, f32)> {
    let mut parts = Vec::with_capacity(measure.cells.len());
    let mut height = 0.0_f32;
    let mut any = false;
    for (index, cell) in measure.cells.iter().enumerate() {
        let from = start
            .get(index)
            .copied()
            .unwrap_or(0)
            .min(cell.blocks.len());
        let end = if cell.blocks.len() > from {
            from + 1
        } else {
            from
        };
        if end > from {
            any = true;
            let top = if partial { 0.0 } else { measure.margin_top };
            height = height.max(top + cell.blocks[from].height());
        }
        parts.push(from..end);
    }
    // Высота принудительной части — целым twip, как у остальных частей
    // ([`quantize_twips`]).
    any.then_some((parts, quantize_twips(height)))
}

/// Измеренная строка таблицы: высота и содержимое ячеек без координат.
///
/// Вертикальные поля ячеек ряд берёт по максимуму от своих ячеек: полоса
/// содержимого — `[верх ряда + margin_top, низ ряда − margin_bottom]`, и в её
/// границах выравнивается `w:vAlign`. Так это делает `LibreOffice` (пробники
/// через `soffice`: ячейка с `w:tcMar w:top="480"` поднимает текст соседки без
/// полей на 24 pt, а строка растёт на максимум полей сверху и снизу, а не на
/// поля самой высокой ячейки), и на этом стоит фикстура
/// `tables/cell_margins_valign.docx`.
struct MeasuredRow<'a> {
    /// Высота строки: `w:trHeight` либо по содержимому, не ниже [`MIN_ROW_HEIGHT`],
    /// плюс толщина верхней горизонтальной границы (см. `measure_rows`).
    height: f32,
    /// Верхнее поле ряда — максимум `padding_top` его ячеек.
    margin_top: f32,
    /// Нижнее поле ряда — максимум `padding_bottom` его ячеек.
    margin_bottom: f32,
    /// Толщина верхней границы ряда: она вдавлена в высоту строки и в полосу
    /// содержимого, как у `LibreOffice`.
    border_top: f32,
    /// Содержимое ячеек — по одной записи на ячейку.
    cells: Vec<MeasuredCell<'a>>,
}

/// Измеренное содержимое ячейки: блоки и поля.
struct MeasuredCell<'a> {
    padding_top: f32,
    padding_bottom: f32,
    padding_left: f32,
    /// Блоки содержимого в порядке следования.
    blocks: Vec<MeasuredBlock<'a>>,
}

impl MeasuredCell<'_> {
    /// Высота содержимого без полей: их ряд берёт по максимуму от ячеек
    /// (см. [`MeasuredRow::margin_top`]).
    fn content_height(&self) -> f32 {
        self.blocks.iter().map(MeasuredBlock::height).sum()
    }
}

/// Блок содержимого ячейки — единица разрезания строки при переносе.
///
/// Строку текста нельзя порвать пополам, а вложенная таблица в этом слайсе не
/// переносится вовсе, поэтому разрез проходит только по границам блоков.
enum MeasuredBlock<'a> {
    /// Строка текста абзаца.
    Line(CellLine),
    /// Вложенная таблица — уходит на следующую страницу целиком.
    Nested {
        table: &'a Table,
        width: f32,
        height: f32,
    },
}

impl MeasuredBlock<'_> {
    /// Высота блока — вместе с интервалами абзаца: в ячейке они отнимают место
    /// у полосы набора так же, как в теле ([`super::engine`]).
    fn height(&self) -> f32 {
        match self {
            Self::Line(line) => line.space_before + line.height + line.space_after,
            Self::Nested { height, .. } => *height,
        }
    }

    /// Хвостовой интервал блока: `w:after` строки текста; у вложенной таблицы
    /// его нет — отбрасывать на разрыве страницы нечего.
    fn trailing_space_after(&self) -> f32 {
        match self {
            Self::Line(line) => line.space_after,
            Self::Nested { .. } => 0.0,
        }
    }

    /// Надбавка `w:line` (множитель) над базовым интерлиньяжем последней строки.
    ///
    /// На разрыве страницы отбрасывается вместе с хвостовым интервалом: эталон
    /// держит разрезанный ряд фикстуры `tables/long_table_header_repeat.docx`
    /// высотой 278 twip (база 268 + граница 10), а не 300 (база с множителем
    /// 289 + граница). У вложенной таблицы отбрасывать нечего.
    fn line_rule_excess(&self) -> f32 {
        match self {
            Self::Line(line) => line.line_rule_excess,
            Self::Nested { .. } => 0.0,
        }
    }
}

/// Строка текста абзаца ячейки: всё, что нужно, чтобы положить её без каскада.
///
/// Стиль строки — как у строки тела ([`super::paragraph::Line`]): кегль, цвет и
/// начертание берёт отрезок, открывший строку, а координата `x` уже включает
/// сдвиг по `w:jc` и отступы `w:ind`.
struct CellLine {
    node_id: NodeId,
    text: String,
    /// Позиция X от левого края содержимого ячейки.
    x: f32,
    /// Ширина строки — той же меркой, что и `x`.
    width: f32,
    /// Высота строки.
    height: f32,
    /// Надбавка `w:line` (множитель) над базовым интерлиньяжем: на разрыве
    /// страницы отбрасывается (см. [`MeasuredBlock::line_rule_excess`]).
    line_rule_excess: f32,
    /// Интервал перед абзацем (`w:spacing w:before`) — только у первой строки.
    space_before: f32,
    /// Интервал после абзаца (`w:spacing w:after`) — только у последней строки.
    space_after: f32,
    color: Option<u32>,
    font_family: Option<String>,
    size: HalfPoint,
    bold: bool,
    italic: bool,
    underline: bool,
    /// Фрагменты строки по стилям знака — источник `TextLayer`.
    fragments: Vec<LineFragment>,
    /// Физическое выравнивание строки.
    align: LineAlign,
    /// База строки по UAX #9.
    rtl: bool,
}

/// Измерить строки таблицы: высоты и блоки содержимого.
fn measure_rows<'a>(
    table: &'a Table,
    frame: &TableFrame,
    fonts: &mut FontRegistry,
    depth: usize,
    styles: &StyleTable,
) -> Vec<MeasuredRow<'a>> {
    let declared = compute_row_heights(&table.rows);
    // Кэш каскада — на вызов, как и требует [`StyleCache`]; своей таблицы стилей
    // у ячейки нет, она резолвится той же [`StyleTable`], что и `w:tblStyle`.
    let mut cache = StyleCache::new();
    // Стиль таблицы нужен и измерению: верхняя граница строки входит в её
    // высоту, а границы резолвятся с условными форматами стиля.
    let ctx = StyleContext::new(styles, table);
    let style = ctx.table_style();
    let last_col = frame.col_widths.len().saturating_sub(1);
    let mut measured = Vec::with_capacity(table.rows.len());

    for (index, row) in table.rows.iter().enumerate() {
        let value = declared.get(index).copied().unwrap_or(0.0);
        let mut cells = Vec::with_capacity(row.cells.len());
        let mut content_height = 0.0_f32;
        let mut margin_top = 0.0_f32;
        let mut margin_bottom = 0.0_f32;
        let mut col = 0usize;
        for cell in &row.cells {
            let span = grid_span(cell);
            let width = frame.cell_width(col, span);
            col += span;
            let measured_cell = measure_cell(cell, table, width, fonts, depth, styles, &mut cache);
            content_height = content_height.max(measured_cell.content_height());
            margin_top = margin_top.max(measured_cell.padding_top);
            margin_bottom = margin_bottom.max(measured_cell.padding_bottom);
            cells.push(measured_cell);
        }

        // Верхняя горизонтальная граница ряда входит в его высоту: эталон
        // (LibreOffice) держит строку из строки текста 11 pt, `w:after` 8 pt и
        // границы `single sz=4` высотой ровно 22.95 pt = 14.45 + 8 + 0.5, и
        // первая строка фикстуры `tables/long_table.docx` расходилась с нами
        // ровно на эти 0.5 pt на строку. Толщина — максимум верхних границ
        // ячеек ряда, резолвленных тем же путём, что и при отрисовке
        // ([`cell_borders`]).
        let last_row = index + 1 == table.rows.len();
        let mut border_top = 0.0_f32;
        let mut col = 0usize;
        for cell in &row.cells {
            let span = grid_span(cell);
            let borders = cell_borders(
                table,
                style,
                index,
                col,
                span,
                last_col,
                last_row,
                CellCut::default(),
            );
            if let Some(border) = borders.top {
                border_top = border_top.max(border_thickness(&border));
            }
            col += span;
        }

        // Ряд резервирует максимум полей своих ячеек, а не поля самой высокой:
        // ячейка с большими `w:tcMar` поднимает текст соседей (см. [`MeasuredRow`]).
        let content_height = margin_top + content_height + margin_bottom + border_top;
        let height = match row.height.as_ref().map(|height| height.rule) {
            Some(HeightRule::Exact) => value,
            // `w:hRule` по умолчанию — `auto`, и его `w:val`, если он есть,
            // резервируется под содержимое: Word и LibreOffice держат строку не
            // ниже заданной (так эталон отводит строке `w:trHeight w:val="970"`
            // без `w:hRule` ровно 970 twips). Буква ECMA-376 «auto — высота по
            // содержимому» — не то, по чему строят обе программы.
            Some(HeightRule::AtLeast | HeightRule::Auto) => value.max(content_height),
            None => content_height,
        };
        measured.push(MeasuredRow {
            height: quantize_row_height(height.max(MIN_ROW_HEIGHT)),
            margin_top,
            margin_bottom,
            border_top,
            cells,
        });
    }

    measured
}

/// Измерить содержимое ячейки: блоки строк текста и вложенных таблиц.
fn measure_cell<'a>(
    cell: &'a Cell,
    table: &Table,
    width: f32,
    fonts: &mut FontRegistry,
    depth: usize,
    styles: &StyleTable,
    cache: &mut StyleCache,
) -> MeasuredCell<'a> {
    let padding = cell_padding(cell, table);
    // Узкая колонка с широкими полями даёт нулевую (и отрицательную) ширину:
    // разбивка на такой ширине возвращает пустой список, высота остаётся
    // конечной — одной строкой на абзац.
    let inner_width = (width - padding.left - padding.right).max(0.0);

    let mut blocks = Vec::new();
    // Хвостовой интервал последнего абзаца ячейку растягивает: LibreOffice
    // сдвигает следующую строку ровно на `after` (проверено на пробниках
    // через `soffice`: `after=2400` — следующая строка ниже на 120 pt), и там,
    // где свободного места от `after` не остаётся, `w:vAlign` сдвига нет — так
    // нарисована первая строка `tables/cell_margins_valign.docx`. Word считает
    // так же: интервал — часть высоты строки, а не то, что остаётся за ней.
    for item in &cell.items {
        match item {
            BlockItem::Paragraph(paragraph) => {
                // Абзац ячейки раскладывается тем же `layout_paragraph`, что и
                // абзац тела: кегль, цвет, начертание, `w:jc` и `w:ind` приходят
                // из каскада стилей, а не из умолчаний движка. Полосу набора
                // задаёт ширина ячейки, вертикаль строк ведёт таблица — от
                // состояния абзацу нужна только ширина.
                //
                // Разбиватель держит `fonts` заимствованными: его заимствование
                // живёт ровно на время раскладки одного абзаца, чтобы не
                // пересечься с измерением вложенной таблицы ниже.
                let layout = {
                    let mut breaker = LineBreaker::new(fonts, FontId::default());
                    layout_paragraph_styled(
                        styles,
                        paragraph,
                        &LayoutState::for_cell(inner_width),
                        &LayoutOptions::default(),
                        cache,
                        &mut breaker,
                        true,
                        None,
                        None,
                    )
                };
                // Интервалы достаются крайним строкам абзаца: `before` — первой,
                // `after` — последней. Строку между ними они не сдвигают, а
                // высота блока и позиция текста считаются по ним одной арифметикой
                // (см. [`MeasuredBlock::height`] и `layout_cell_blocks`).
                let space_after = layout.space_after;
                let last_line = layout.lines.len().saturating_sub(1);
                // Пустой абзац — одна строка нулевой ширины, как и в абзацах тела.
                for (number, line) in layout.lines.into_iter().enumerate() {
                    blocks.push(MeasuredBlock::Line(CellLine {
                        node_id: paragraph.id,
                        text: line.text,
                        x: line.x,
                        width: line.width,
                        height: line.height,
                        line_rule_excess: line.line_rule_excess,
                        space_before: if number == 0 {
                            layout.space_before
                        } else {
                            0.0
                        },
                        space_after: if number == last_line {
                            space_after
                        } else {
                            0.0
                        },
                        color: line.color,
                        font_family: line.font_family,
                        size: line.size,
                        bold: line.bold,
                        italic: line.italic,
                        underline: line.underline,
                        fragments: line.fragments,
                        align: line.align,
                        rtl: line.rtl,
                    }));
                }
            }
            BlockItem::Table(nested) if depth > 0 => {
                let height = nested_table_height(nested, inner_width, fonts, depth - 1, styles);
                blocks.push(MeasuredBlock::Nested {
                    table: nested,
                    width: inner_width,
                    height,
                });
            }
            _ => {}
        }
    }

    MeasuredCell {
        padding_top: padding.top,
        padding_bottom: padding.bottom,
        padding_left: padding.left,
        blocks,
    }
}

/// Высота вложенной таблицы: сумма высот её строк.
fn nested_table_height(
    table: &Table,
    width: f32,
    fonts: &mut FontRegistry,
    depth: usize,
    styles: &StyleTable,
) -> f32 {
    let frame = compute_table_frame(table, 0.0, width);
    measure_rows(table, &frame, fonts, depth, styles)
        .iter()
        .map(|row| row.height)
        .sum()
}

/// Поля ячейки в пикселях.
#[derive(Debug, Clone, Copy)]
struct Padding {
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
}

/// Поля ячейки: `w:tcMar`, затем `w:tblCellMar`, затем умолчание Word.
fn cell_padding(cell: &Cell, table: &Table) -> Padding {
    let side = twips_to_px(Twips::new(DEFAULT_SIDE_MARGIN_TWIPS));
    let resolve = |own: Option<Twips>, shared: Option<Twips>, default: f32| {
        own.or(shared).map_or(default, twips_to_px)
    };
    Padding {
        top: resolve(cell.margins.top, table.cell_margins.top, 0.0),
        bottom: resolve(cell.margins.bottom, table.cell_margins.bottom, 0.0),
        left: resolve(cell.margins.left, table.cell_margins.left, side),
        right: resolve(cell.margins.right, table.cell_margins.right, side),
    }
}

/// Что даёт ячейке вертикальное объединение.
#[derive(Debug, Clone, Copy)]
enum MergeSlot {
    /// Ячейка не участвует в объединении.
    None,
    /// Начало объединения (`w:vMerge w:val="restart"`): тянется вниз до `bottom`.
    Start {
        /// Низ объединения в пределах этого фрагмента.
        bottom: f32,
    },
    /// Продолжение: содержимое не рисуется (в Word текст живёт в начале
    /// объединения), ячейка тянется вниз до `bottom`.
    Continue {
        /// Низ объединения в пределах этого фрагмента.
        bottom: f32,
    },
}

/// Границы объединения по вертикали: `w:Continue` в той же колонке.
fn v_merge_bounds(table: &Table, row: usize, cell: usize) -> (usize, usize) {
    let mut start = row;
    while start > 0 && is_merge_continue(table, start - 1, cell) {
        start -= 1;
    }
    let mut end = row;
    while is_merge_continue(table, end + 1, cell) {
        end += 1;
    }
    (start, end)
}

/// Ячейка `cell` строки `row` — продолжение объединения.
fn is_merge_continue(table: &Table, row: usize, cell: usize) -> bool {
    table
        .rows
        .get(row)
        .and_then(|row| row.cells.get(cell))
        .is_some_and(|cell| cell.v_merge == Some(VMerge::Continue))
}

/// Что даёт объединение каждой ячейке каждой части: по одной записи на ячейку.
fn merge_slots(table: &Table, pieces: &[RowPiece]) -> Vec<Vec<MergeSlot>> {
    let mut slots: Vec<Vec<MergeSlot>> = pieces
        .iter()
        .map(|piece| {
            vec![MergeSlot::None; table.rows.get(piece.row).map_or(0, |row| row.cells.len())]
        })
        .collect();

    for (index, piece) in pieces.iter().enumerate() {
        let Some(row) = table.rows.get(piece.row) else {
            continue;
        };
        for (cell_index, cell) in row.cells.iter().enumerate() {
            let Some(merge) = cell.v_merge else {
                continue;
            };
            let start = match merge {
                VMerge::Restart => piece.row,
                VMerge::Continue => v_merge_bounds(table, piece.row, cell_index).0,
            };
            let end = v_merge_bounds(table, start, cell_index).1;
            // Объединение обрывается краем страницы: на следующей оно
            // продолжается пустой ячейкой той же ширины.
            let bottom = pieces
                .iter()
                .filter(|other| other.row >= start && other.row <= end)
                .map(|other| other.y + other.height)
                .fold(piece.y + piece.height, f32::max);
            slots[index][cell_index] = match merge {
                VMerge::Restart => MergeSlot::Start { bottom },
                VMerge::Continue => MergeSlot::Continue { bottom },
            };
        }
    }

    slots
}

/// Табличный стиль, разрешённый для раскладки: цепочка `basedOn` от корня к листу.
///
/// Цепочка, а не слитые значения: условные форматы зависят от позиции ячейки,
/// поэтому применяются только на обходе строк.
struct TableStyleResolution<'a> {
    /// Стили цепочки `basedOn` от корня к листу: лист перекрывает корень.
    chain: Vec<&'a TableStyle>,
    /// Флаги `w:tblLook`: какие условные форматы включены.
    look: TableLook,
}

/// Контекст раскладки таблиц: таблица стилей документа и стиль текущей таблицы.
///
/// Вложенная таблица разрешает собственный стиль из того же [`StyleTable`].
struct StyleContext<'a> {
    styles: &'a StyleTable,
    resolved: Option<TableStyleResolution<'a>>,
}

impl<'a> StyleContext<'a> {
    /// Разрешить стиль таблицы `table` в таблице стилей `styles`.
    fn new(styles: &'a StyleTable, table: &Table) -> Self {
        Self {
            styles,
            resolved: resolve_table_style(styles, table),
        }
    }

    /// Стиль текущей таблицы; `None` — ссылки нет, стиль неизвестен или не табличный.
    fn table_style(&self) -> Option<&TableStyleResolution<'a>> {
        self.resolved.as_ref()
    }
}

/// Разрешить табличный стиль: цепочка `basedOn` и флаги `w:tblLook`.
///
/// `None` — у таблицы нет `w:tblStyle`, стиль неизвестен или он не табличного
/// вида: ссылки на стили только валидируются (ADR-0013), и раскладка остаётся на
/// прямом форматировании, а не выдумывает границы.
fn resolve_table_style<'a>(
    styles: &'a StyleTable,
    table: &Table,
) -> Option<TableStyleResolution<'a>> {
    let id = table.style_ref.as_ref()?;
    let mut chain: Vec<&'a TableStyle> = Vec::new();
    let mut cursor = styles.table.get(id);
    while let Some(style) = cursor {
        // Цикл ловит валидация (`StyleTable::validate`); страховка нужна, чтобы
        // раскладка не зависла на документе, собранном не парсером.
        if chain.iter().any(|seen| seen.id == style.id) {
            break;
        }
        chain.push(style);
        cursor = style
            .based_on
            .as_ref()
            .and_then(|base| styles.table.get(base));
    }
    chain.reverse();

    Some(TableStyleResolution {
        look: effective_look(table, &chain),
        chain,
    })
}

/// Флаги `w:tblLook`: свои у таблицы, иначе — из ближайшего к листу стиля, их задавшего.
///
/// «Задала ли таблица `w:tblLook`» модель не хранит: отсутствие элемента и
/// `w:val="0000"` неразличимы. Поэтому свои флаги берутся, когда включён хоть
/// один, — иначе таблица без `w:tblLook` осталась бы без условных форматов,
/// которые включает стиль своим `w:tblPr`.
fn effective_look(table: &Table, chain: &[&TableStyle]) -> TableLook {
    if any_flag(&table.look) {
        return table.look.clone();
    }
    chain
        .iter()
        .rev()
        .filter_map(|style| style.tbl_pr.look.as_ref())
        .find(|look| any_flag(look))
        .cloned()
        .unwrap_or_default()
}

/// Включён ли хоть один признак оформления.
fn any_flag(look: &TableLook) -> bool {
    look.first_row
        || look.last_row
        || look.first_column
        || look.last_column
        || look.no_h_band
        || look.no_v_band
}

/// Порядок применения условных форматов (ECMA-376 §17.7.6, ADR-0013 §5):
/// позже применённый побеждает.
const CONDITIONAL_ORDER: [TableStyleCondition; 13] = [
    TableStyleCondition::WholeTable,
    TableStyleCondition::Band1Horz,
    TableStyleCondition::Band2Horz,
    TableStyleCondition::Band1Vert,
    TableStyleCondition::Band2Vert,
    TableStyleCondition::FirstCol,
    TableStyleCondition::LastCol,
    TableStyleCondition::FirstRow,
    TableStyleCondition::LastRow,
    TableStyleCondition::NwCell,
    TableStyleCondition::NeCell,
    TableStyleCondition::SwCell,
    TableStyleCondition::SeCell,
];

impl TableStyleResolution<'_> {
    /// Границы таблицы из `w:tblPr` цепочки стиля: лист перекрывает корень.
    fn table_borders(&self) -> TableBorders {
        let mut merged = TableBorders::default();
        for style in &self.chain {
            let borders = &style.tbl_pr.borders;
            merged.top = borders.top.clone().or(merged.top);
            merged.left = borders.left.clone().or(merged.left);
            merged.bottom = borders.bottom.clone().or(merged.bottom);
            merged.right = borders.right.clone().or(merged.right);
            merged.inside_h = borders.inside_h.clone().or(merged.inside_h);
            merged.inside_v = borders.inside_v.clone().or(merged.inside_v);
        }
        merged
    }

    /// Границы ячейки из условных форматов стиля, применимых к её области.
    fn conditional_borders(
        &self,
        row: usize,
        col: usize,
        span: usize,
        last_col: usize,
        last_row: bool,
    ) -> CellBorders {
        let mut merged = CellBorders::default();
        for format in self.matching(row, col, span, last_col, last_row) {
            let edges = region_edges(&format.tbl_pr.borders, row, col, span, last_col, last_row);
            merged.top = edges.top.or(merged.top);
            merged.left = edges.left.or(merged.left);
            merged.bottom = edges.bottom.or(merged.bottom);
            merged.right = edges.right.or(merged.right);
        }
        merged
    }

    /// Заливка ячейки из условных форматов (`w:pPr/w:shd`): позже применённый
    /// формат побеждает.
    fn conditional_shading(
        &self,
        row: usize,
        col: usize,
        span: usize,
        last_col: usize,
        last_row: bool,
    ) -> Option<&Shading> {
        self.matching(row, col, span, last_col, last_row)
            .into_iter()
            .filter_map(|format| format.ppr.shd.as_ref())
            .next_back()
    }

    /// Условные форматы, применимые к ячейке, в порядке применения:
    /// по стилям цепочки от корня к листу, внутри стиля — по [`CONDITIONAL_ORDER`].
    fn matching(
        &self,
        row: usize,
        col: usize,
        span: usize,
        last_col: usize,
        last_row: bool,
    ) -> Vec<&ConditionalFormat> {
        let mut formats = Vec::new();
        for style in &self.chain {
            for kind in &CONDITIONAL_ORDER {
                if !applies(kind, &self.look, row, col, span, last_col, last_row) {
                    continue;
                }
                if let Some(format) = style.conditional.iter().find(|format| format.kind == *kind) {
                    formats.push(format);
                }
            }
        }
        formats
    }
}

/// Применим ли условный формат `kind` к ячейке в позиции `row`/`col`.
///
/// Полоса — группа строк (или столбцов) через одну. Шапка и первый столбец в
/// полосы не входят, если включены `firstRow`/`firstColumn`: так же считает Word,
/// первая полоса идёт сразу под шапкой.
fn applies(
    kind: &TableStyleCondition,
    look: &TableLook,
    row: usize,
    col: usize,
    span: usize,
    last_col: usize,
    last_row: bool,
) -> bool {
    let first_row = row == 0;
    let first_col = col == 0;
    let last_col_edge = col + span > last_col;
    match kind {
        TableStyleCondition::WholeTable => true,
        TableStyleCondition::FirstRow => look.first_row && first_row,
        TableStyleCondition::LastRow => look.last_row && last_row,
        TableStyleCondition::FirstCol => look.first_column && first_col,
        TableStyleCondition::LastCol => look.last_column && last_col_edge,
        TableStyleCondition::Band1Horz => {
            !look.no_h_band && band(row, look.first_row).is_some_and(|band| band % 2 == 0)
        }
        TableStyleCondition::Band2Horz => {
            !look.no_h_band && band(row, look.first_row).is_some_and(|band| band % 2 == 1)
        }
        TableStyleCondition::Band1Vert => {
            !look.no_v_band && band(col, look.first_column).is_some_and(|band| band % 2 == 0)
        }
        TableStyleCondition::Band2Vert => {
            !look.no_v_band && band(col, look.first_column).is_some_and(|band| band % 2 == 1)
        }
        TableStyleCondition::NwCell => {
            look.first_row && look.first_column && first_row && first_col
        }
        TableStyleCondition::NeCell => {
            look.first_row && look.last_column && first_row && last_col_edge
        }
        TableStyleCondition::SwCell => look.last_row && look.first_column && last_row && first_col,
        TableStyleCondition::SeCell => {
            look.last_row && look.last_column && last_row && last_col_edge
        }
        // Условие, неизвестное парсеру, раскладка не применяет.
        TableStyleCondition::Other(_) => false,
    }
}

/// Номер полосы: `None` — позиция исключена из полос первой строкой
/// (или первым столбцом) при включённом `firstRow`/`firstColumn`.
fn band(index: usize, excluded: bool) -> Option<usize> {
    index.checked_sub(usize::from(excluded))
}

/// Границы условного формата на рёбрах одной ячейки.
///
/// Собственные рёбра (`top`/`left`/`bottom`/`right`) в `w:tblStylePr` адресуют
/// каждую ячейку области, как `w:tcBorders`; `insideH`/`insideV` кладутся по
/// позиции ячейки и на внешних рёбрах таблицы не рисуются.
fn region_edges(
    borders: &TableBorders,
    row: usize,
    col: usize,
    span: usize,
    last_col: usize,
    last_row: bool,
) -> CellBorders {
    CellBorders {
        top: interior_edge(borders.top.as_ref(), borders.inside_h.as_ref(), row > 0),
        bottom: interior_edge(
            borders.bottom.as_ref(),
            borders.inside_h.as_ref(),
            !last_row,
        ),
        left: interior_edge(borders.left.as_ref(), borders.inside_v.as_ref(), col > 0),
        right: interior_edge(
            borders.right.as_ref(),
            borders.inside_v.as_ref(),
            col + span <= last_col,
        ),
    }
}

/// Ребро ячейки из условного формата: собственное ребро области, а при его
/// отсутствии — `insideH`/`insideV`, но только у внутреннего ребра.
fn interior_edge(edge: Option<&Border>, inside: Option<&Border>, interior: bool) -> Option<Border> {
    edge.or(if interior { inside } else { None }).cloned()
}

/// Разложить части строк в готовые строки: ячейки, объединения, границы.
#[allow(clippy::too_many_lines)]
fn layout_pieces(
    table: &Table,
    frame: &TableFrame,
    pieces: &[RowPiece],
    measured: &[MeasuredRow<'_>],
    fonts: &mut FontRegistry,
    depth: usize,
    ctx: &StyleContext<'_>,
) -> Vec<TableRowLayout> {
    let style = ctx.table_style();
    let slots = merge_slots(table, pieces);
    let last_col = frame.col_widths.len().saturating_sub(1);
    let mut rows = Vec::with_capacity(pieces.len());

    for (index, piece) in pieces.iter().enumerate() {
        let Some(row) = table.rows.get(piece.row) else {
            continue;
        };
        let Some(measure) = measured.get(piece.row) else {
            continue;
        };
        let slots_row = slots.get(index).map_or(&[][..], Vec::as_slice);
        let last_row = piece.row + 1 == table.rows.len();

        let mut cells = Vec::with_capacity(row.cells.len());
        let mut col = 0usize;
        for (cell_index, cell) in row.cells.iter().enumerate() {
            let span = grid_span(cell);
            let slot = slots_row
                .get(cell_index)
                .copied()
                .unwrap_or(MergeSlot::None);
            let (height, cut) = match slot {
                MergeSlot::Start { bottom } => (
                    (bottom - piece.y).max(piece.height),
                    CellCut {
                        top: piece.continued_above,
                        bottom: false,
                    },
                ),
                MergeSlot::Continue { bottom } => {
                    ((bottom - piece.y).max(piece.height), CellCut::default())
                }
                MergeSlot::None => (
                    piece.height,
                    CellCut {
                        top: piece.continued_above,
                        bottom: piece.continues_below,
                    },
                ),
            };

            let Some(cell_measure) = measure.cells.get(cell_index) else {
                continue;
            };
            let part = piece
                .parts
                .get(cell_index)
                .cloned()
                .unwrap_or(0..cell_measure.blocks.len());
            let rect = Rect::new(
                frame.column_x(col),
                piece.y,
                frame.cell_width(col, span),
                height,
            );
            // Содержимое продолжения объединения не рисуется: в Word текст
            // объединённой ячейки живёт только в её начале.
            let content = if matches!(slot, MergeSlot::Continue { .. }) {
                Vec::new()
            } else {
                layout_cell_blocks(
                    cell,
                    cell_measure,
                    measure,
                    &part,
                    &rect,
                    fonts,
                    depth,
                    ctx.styles,
                )
            };

            // Прямая заливка ячейки старше стиля таблицы; условный формат
            // (шапка, полосы) даёт заливку, когда своей у ячейки нет.
            let shading = cell.shading.clone().or_else(|| {
                style.and_then(|style| {
                    style
                        .conditional_shading(piece.row, col, span, last_col, last_row)
                        .cloned()
                })
            });

            cells.push(TableCellLayout {
                rect,
                content,
                v_align: vertical_align(cell),
                shading,
                borders: Box::new(cell_borders(
                    table, style, piece.row, col, span, last_col, last_row, cut,
                )),
                v_merge_continue: cell.v_merge == Some(VMerge::Continue),
                table_id: table.id,
                cell_id: cell.id,
                row: u32::try_from(piece.row).unwrap_or(u32::MAX),
                col: u32::try_from(col).unwrap_or(u32::MAX),
                grid_span: u32::try_from(span).unwrap_or(u32::MAX),
                row_span: vertical_span(table, piece.row, cell_index),
                is_header: row.header,
                header_repeat: piece.header_repeat,
            });
            col += span;
        }

        rows.push(TableRowLayout {
            height: piece.height,
            cells,
            continues_below: piece.continues_below,
            continued_above: piece.continued_above,
            header_repeat: piece.header_repeat,
        });
    }

    rows
}

/// Разложить блоки ячейки, попавшие в часть строки.
///
/// `row` — измеренная строка: её поля задают полосу содержимого, в которой
/// выравнивается `w:vAlign` (см. [`MeasuredRow`]).
#[allow(clippy::too_many_arguments)]
fn layout_cell_blocks(
    cell: &Cell,
    measure: &MeasuredCell<'_>,
    row: &MeasuredRow<'_>,
    part: &Range<usize>,
    rect: &Rect,
    fonts: &mut FontRegistry,
    depth: usize,
    styles: &StyleTable,
) -> Vec<LayoutItem> {
    let blocks: Vec<&MeasuredBlock<'_>> = measure
        .blocks
        .iter()
        .skip(part.start)
        .take(part.end.saturating_sub(part.start))
        .collect();
    let content_height: f32 = blocks.iter().map(|block| block.height()).sum();

    // Верхнее поле и верхняя граница остались на прошлой странице вместе с
    // началом строки: у продолжения (разрезанной строки) их нет.
    let top = if part.start == 0 {
        row.margin_top + row.border_top
    } else {
        0.0
    };
    let room = (rect.height - top - row.margin_bottom).max(0.0);
    let shift = match cell.v_align {
        CellVAlign::Center => ((room - content_height) / 2.0).max(0.0),
        CellVAlign::Bottom => (room - content_height).max(0.0),
        CellVAlign::Top => 0.0,
    };

    let left = rect.x + measure.padding_left;
    let mut cursor = rect.y + top + shift;
    let mut items = Vec::with_capacity(blocks.len());

    for block in blocks {
        match block {
            MeasuredBlock::Line(line) => {
                // Строка приходит из раскладки абзаца уже измеренной и в своём
                // стиле: мерить её здесь ещё раз незачем — другая мерка
                // разошлась бы с той, по которой разбит текст.
                //
                // Интервалы абзаца — те же, что в [`MeasuredBlock::height`]:
                // `before` поднимает строку, `after` остаётся под ней.
                cursor += line.space_before;
                items.push(LayoutItem::Paragraph {
                    node_id: line.node_id,
                    rect: Rect::new(left + line.x, cursor, line.width, line.height),
                    text: line.text.clone(),
                    line_height: line.height,
                    color: line.color,
                    font_family: line.font_family.clone(),
                    size: line.size,
                    bold: line.bold,
                    italic: line.italic,
                    underline: line.underline,
                    fragments: line.fragments.clone(),
                    align: line.align,
                    rtl: line.rtl,
                    // Заголовки внутри ячеек таблиц в TextLayer — обычный
                    // TableCell: ARIA-роль определяется табличным контекстом.
                    heading_level: None,
                });
                cursor += line.height + line.space_after;
            }
            MeasuredBlock::Nested {
                table,
                width: nested_width,
                ..
            } => {
                let (item, height) = layout_nested(
                    table,
                    left,
                    cursor,
                    *nested_width,
                    fonts,
                    depth.saturating_sub(1),
                    styles,
                );
                items.push(item);
                cursor += height;
            }
        }
    }

    items
}

/// Как разрез страницы проходит по ячейке: рёбра разреза линию не рисуют.
#[derive(Debug, Clone, Copy, Default)]
struct CellCut {
    /// Верхнее ребро — разрез: строка продолжается с прошлой страницы.
    top: bool,
    /// Нижнее ребро — разрез: строка продолжается на следующей странице.
    bottom: bool,
}

/// Эффективные границы ячейки: собственные поверх табличных, прямые поверх стилевых.
///
/// Порядок старшинства — ECMA-376 §17.7.2 и §17.7.6.5: прямое форматирование
/// ячейки (`w:tcBorders`), прямое форматирование таблицы (`w:tblBorders`),
/// условный формат области из стиля (`w:tblStylePr`), базовый `w:tblPr` стиля.
/// Условный формат — часть стиля, поэтому прямое форматирование старше него.
///
/// Внешние рёбра таблицы берут у неё `top`/`left`/`bottom`/`right`, внутренние —
/// `insideH`/`insideV`. Общее ребро соседних ячеек отдают обе ячейки, каждая со
/// своей границей.
#[allow(clippy::too_many_arguments)]
fn cell_borders(
    table: &Table,
    style: Option<&TableStyleResolution<'_>>,
    row: usize,
    col: usize,
    span: usize,
    last_col: usize,
    last_row: bool,
    cut: CellCut,
) -> CellBorders {
    let borders = &table.borders;
    let own = table
        .rows
        .get(row)
        .and_then(|row| {
            row.cells.iter().find(|cell| {
                let mut start = 0usize;
                for other in &row.cells {
                    if std::ptr::eq(other, *cell) {
                        break;
                    }
                    start += grid_span(other);
                }
                (start..start + grid_span(cell)).contains(&col)
            })
        })
        .map(|cell| cell.borders.as_ref());

    let region = style.map_or_else(CellBorders::default, |style| {
        style.conditional_borders(row, col, span, last_col, last_row)
    });
    let styled = style.map_or_else(TableBorders::default, TableStyleResolution::table_borders);

    let top = if cut.top {
        None
    } else {
        pick(&[
            own.and_then(|cell| cell.top.as_ref()),
            table_edge(borders.top.as_ref(), borders.inside_h.as_ref(), row == 0),
            region.top.as_ref(),
            table_edge(styled.top.as_ref(), styled.inside_h.as_ref(), row == 0),
        ])
    };
    let bottom = if cut.bottom {
        None
    } else {
        pick(&[
            own.and_then(|cell| cell.bottom.as_ref()),
            table_edge(borders.bottom.as_ref(), borders.inside_h.as_ref(), last_row),
            region.bottom.as_ref(),
            table_edge(styled.bottom.as_ref(), styled.inside_h.as_ref(), last_row),
        ])
    };
    let left = pick(&[
        own.and_then(|cell| cell.left.as_ref()),
        table_edge(borders.left.as_ref(), borders.inside_v.as_ref(), col == 0),
        region.left.as_ref(),
        table_edge(styled.left.as_ref(), styled.inside_v.as_ref(), col == 0),
    ]);
    let right = pick(&[
        own.and_then(|cell| cell.right.as_ref()),
        table_edge(
            borders.right.as_ref(),
            borders.inside_v.as_ref(),
            col + span > last_col,
        ),
        region.right.as_ref(),
        table_edge(
            styled.right.as_ref(),
            styled.inside_v.as_ref(),
            col + span > last_col,
        ),
    ]);

    CellBorders {
        top,
        left,
        bottom,
        right,
    }
}

/// Ребро ячейки из границ таблицы: `outer` у внешней стороны таблицы,
/// `inner` — у внутреннего ребра.
fn table_edge<'a>(
    outer: Option<&'a Border>,
    inner: Option<&'a Border>,
    outer_side: bool,
) -> Option<&'a Border> {
    if outer_side {
        outer
    } else {
        inner
    }
}

/// Первая заданная граница по старшинству; `nil` и `none` линии не рисуют.
fn pick(chain: &[Option<&Border>]) -> Option<Border> {
    let border = chain.iter().copied().flatten().next()?;
    match border.val {
        BorderStyle::Nil | BorderStyle::None => None,
        _ => Some(border.clone()),
    }
}

/// Толщина границы в пикселях раскладки: `w:sz` — восьмые доли пункта,
/// без `w:sz` — 4 (0.5 pt, умолчание Word). Нижнего порога, которым линию
/// утолщает отрисовка, здесь нет: в высоту строки входит геометрическая
/// толщина, как у `LibreOffice`.
fn border_thickness(border: &Border) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let eighth = border.sz.unwrap_or(4) as f32;
    eighth / 8.0 * PX_PER_POINT
}

/// Выравнивание содержимого ячейки по вертикали (`w:vAlign`).
fn vertical_align(cell: &Cell) -> VAlign {
    match cell.v_align {
        CellVAlign::Center => VAlign::Center,
        CellVAlign::Bottom => VAlign::Bottom,
        CellVAlign::Top => VAlign::Top,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::engine::{layout_document, LayoutOptions};
    use crate::model::raw::{
        Color, LineSpacing, LineSpacingRule, ParagraphSpacing, RawPPr, RawRPr, RawTblPr,
        ShadingPattern, StyleId,
    };
    use crate::model::{
        CellMargins, GridCol, Inline, Paragraph, ParagraphStyle, Run, RunContent, TableLayout,
    };

    /// Граница-одиночная линия заданной толщины (восьмые доли пункта).
    fn single(sz: u32) -> Border {
        Border {
            val: BorderStyle::Single,
            sz: Some(sz),
            space: Some(0),
            color: Some(Color::Auto),
        }
    }

    /// Все шесть границ таблицы одной линией.
    fn all_single(sz: u32) -> TableBorders {
        TableBorders {
            top: Some(single(sz)),
            left: Some(single(sz)),
            bottom: Some(single(sz)),
            right: Some(single(sz)),
            inside_h: Some(single(sz)),
            inside_v: Some(single(sz)),
        }
    }

    /// Табличный стиль с заданными `w:tblPr` и условными форматами.
    fn table_style(
        id: &str,
        based_on: Option<&str>,
        borders: TableBorders,
        conditional: Vec<ConditionalFormat>,
    ) -> TableStyle {
        TableStyle {
            id: StyleId::new(id),
            name: None,
            based_on: based_on.map(StyleId::new),
            is_default: false,
            hidden: false,
            custom: true,
            aliases: Vec::new(),
            ppr: RawPPr::default(),
            rpr: RawRPr::default(),
            tbl_pr: RawTblPr {
                borders,
                ..RawTblPr::default()
            },
            conditional,
        }
    }

    /// Условный формат с заливкой `fill` и без прочих свойств.
    fn shaded(kind: TableStyleCondition, fill: u32) -> ConditionalFormat {
        ConditionalFormat {
            kind,
            ppr: RawPPr {
                shd: Some(Shading {
                    val: ShadingPattern::Clear,
                    color: Some(Color::Auto),
                    fill: Some(Color::Rgb(fill)),
                }),
                ..RawPPr::default()
            },
            rpr: RawRPr::default(),
            tbl_pr: RawTblPr::default(),
        }
    }

    /// Таблица стилей с табличными стилями `table_styles`.
    fn styles(table_styles: Vec<TableStyle>) -> StyleTable {
        let mut styles = StyleTable::default();
        for style in table_styles {
            styles.table.insert(style.id.clone(), style);
        }
        styles
    }

    /// Абзацный стиль; не заданное здесь — пусто.
    fn paragraph_style(id: &str, ppr: RawPPr, rpr: RawRPr) -> ParagraphStyle {
        ParagraphStyle {
            id: StyleId::new(id),
            name: None,
            based_on: None,
            next: None,
            link: None,
            is_default: false,
            hidden: false,
            custom: true,
            aliases: Vec::new(),
            ppr,
            rpr,
        }
    }

    /// Ячейка с одним абзацем и без прямого форматирования.
    fn plain_cell(id: u64, text: &str) -> Cell {
        Cell {
            id: NodeId::new(id),
            grid_span: 1,
            v_merge: None,
            width: None,
            margins: CellMargins::default(),
            v_align: CellVAlign::Top,
            borders: Box::new(CellBorders::default()),
            shading: None,
            items: vec![BlockItem::Paragraph(Paragraph {
                id: NodeId::new(id + 1),
                runs: vec![Inline::Run(Run {
                    id: NodeId::new(id + 2),
                    content: vec![RunContent::Text(text.to_owned())],
                    ..Run::default()
                })],
                ..Paragraph::default()
            })],
        }
    }

    /// Таблица `rows`×`cols` без прямых границ: стиль `style`, флаги `look`.
    fn table(rows: usize, cols: usize, style: Option<&str>, look: TableLook) -> Table {
        let mut id = 100u64;
        let rows = (0..rows)
            .map(|_| {
                let cells = (0..cols)
                    .map(|col| {
                        id += 3;
                        plain_cell(id, &format!("c{col}"))
                    })
                    .collect();
                id += 1;
                Row {
                    id: NodeId::new(id),
                    cells,
                    height: None,
                    cant_split: false,
                    header: false,
                }
            })
            .collect();
        Table {
            id: NodeId::new(1),
            style_ref: style.map(StyleId::new),
            grid: (0..cols)
                .map(|_| GridCol {
                    width: Twips::new(3000),
                })
                .collect(),
            rows,
            layout: TableLayout::Autofit,
            width: None,
            borders: TableBorders::default(),
            look,
            jc: None,
            indent: None,
            cell_margins: CellMargins::default(),
            bidi_visual: false,
        }
    }

    /// Разложить таблицу целиком на широкой полосе.
    fn layout(table: &Table, styles: &StyleTable) -> TableLayoutResult {
        let mut fonts = FontRegistry::new(64);
        layout_table(table, 0.0, 0.0, 600.0, &mut fonts, styles)
    }

    /// Границы ячеек разложенной таблицы построчно.
    fn borders(table: &Table, styles: &StyleTable) -> Vec<Vec<CellBorders>> {
        layout(table, styles)
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| cell.borders.as_ref().clone())
                    .collect()
            })
            .collect()
    }

    /// Заливки ячеек разложенной таблицы построчно.
    fn shading(table: &Table, styles: &StyleTable) -> Vec<Vec<Option<Shading>>> {
        layout(table, styles)
            .rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.shading.clone()).collect())
            .collect()
    }

    /// Цвет заливки, если ячейка залита.
    fn fill(shading: Option<&Shading>) -> Option<u32> {
        match shading?.fill? {
            Color::Rgb(value) => Some(value),
            Color::Auto | Color::None => None,
        }
    }

    /// Таблица без прямых границ берёт их из `w:tblPr` стиля — случай «Table Grid».
    #[test]
    fn a_table_style_brings_borders_to_cells_without_direct_formatting() {
        let styles = styles(vec![table_style(
            "TableGrid",
            None,
            all_single(4),
            Vec::new(),
        )]);
        let table = table(2, 2, Some("TableGrid"), TableLook::default());
        let rows = borders(&table, &styles);

        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows.iter().flatten().count(),
            4,
            "в таблице 2×2 четыре ячейки"
        );
        for cell in rows.iter().flatten() {
            for edge in [&cell.top, &cell.left, &cell.bottom, &cell.right] {
                let border = edge.as_ref().expect("граница пришла из стиля");
                assert_eq!(border.val, BorderStyle::Single);
                assert_eq!(border.sz, Some(4));
            }
        }
    }

    /// Прямая граница ячейки (`w:tcBorders`) перекрывает границу стиля.
    #[test]
    fn a_cell_border_beats_the_table_style() {
        let styles = styles(vec![table_style(
            "TableGrid",
            None,
            all_single(4),
            Vec::new(),
        )]);
        let mut table = table(2, 2, Some("TableGrid"), TableLook::default());
        table.rows[0].cells[0].borders.top = Some(single(12));

        let rows = borders(&table, &styles);
        assert_eq!(rows[0][0].top.as_ref().and_then(|b| b.sz), Some(12));
        assert_eq!(
            rows[0][1].top.as_ref().and_then(|b| b.sz),
            Some(4),
            "у соседней ячейки граница остаётся стилевой"
        );
        assert_eq!(
            rows[0][0].left.as_ref().and_then(|b| b.sz),
            Some(4),
            "остальные рёбра ячейки стилевые"
        );
    }

    /// Прямые `w:tblBorders` перекрывают границы стиля.
    #[test]
    fn direct_table_borders_beat_the_table_style() {
        let styles = styles(vec![table_style(
            "TableGrid",
            None,
            all_single(4),
            Vec::new(),
        )]);
        let mut table = table(2, 1, Some("TableGrid"), TableLook::default());
        table.borders.inside_h = Some(single(18));

        let rows = borders(&table, &styles);
        assert_eq!(rows[0][0].bottom.as_ref().and_then(|b| b.sz), Some(18));
        assert_eq!(
            rows[0][0].top.as_ref().and_then(|b| b.sz),
            Some(4),
            "неперекрытые рёбра остаются из стиля"
        );
        assert_eq!(
            rows[1][0].bottom.as_ref().and_then(|b| b.sz),
            Some(4),
            "нижнее ребро таблицы — из стиля: прямого `w:bottom` нет"
        );
    }

    /// Границы наследуются по цепочке `basedOn`: лист перекрывает корень по рёбрам.
    #[test]
    fn a_table_style_inherits_borders_through_based_on() {
        let base = table_style("TableNormal", None, all_single(4), Vec::new());
        let derived = table_style(
            "Grid",
            Some("TableNormal"),
            TableBorders {
                inside_h: Some(single(12)),
                ..TableBorders::default()
            },
            Vec::new(),
        );
        let styles = styles(vec![base, derived]);
        let table = table(2, 1, Some("Grid"), TableLook::default());
        let rows = borders(&table, &styles);

        assert_eq!(rows[0][0].top.as_ref().and_then(|b| b.sz), Some(4));
        assert_eq!(rows[0][0].bottom.as_ref().and_then(|b| b.sz), Some(12));
        assert_eq!(rows[1][0].bottom.as_ref().and_then(|b| b.sz), Some(4));
    }

    /// Неизвестный `w:tblStyle` тихо игнорируется: границ не появляется.
    ///
    /// Ссылка на абзацный стиль — тот же случай: в таблице стилей табличного
    /// стиля с таким `styleId` нет (карты видов раздельные).
    #[test]
    fn an_unknown_table_style_is_ignored() {
        let styles = styles(vec![table_style(
            "TableGrid",
            None,
            all_single(4),
            Vec::new(),
        )]);
        let table = table(2, 2, Some("Missing"), TableLook::default());

        for cell in borders(&table, &styles).iter().flatten() {
            assert!(cell.top.is_none() && cell.left.is_none());
            assert!(cell.bottom.is_none() && cell.right.is_none());
        }
    }

    /// Таблица без `w:tblStyle` прямых границ не получает вовсе.
    #[test]
    fn a_table_without_a_style_keeps_its_direct_formatting_only() {
        let styles = styles(vec![table_style(
            "TableGrid",
            None,
            all_single(4),
            Vec::new(),
        )]);
        let table = table(2, 2, None, TableLook::default());

        for cell in borders(&table, &styles).iter().flatten() {
            assert!(cell.top.is_none() && cell.bottom.is_none());
        }
    }

    /// `w:tblLook firstRow` включает условный формат шапки: заливка из `w:tblStylePr`.
    #[test]
    fn the_first_row_look_paints_the_header_from_the_conditional_format() {
        let styles = styles(vec![table_style(
            "Banded",
            None,
            all_single(4),
            vec![shaded(TableStyleCondition::FirstRow, 0x00FF_FF00)],
        )]);

        let looked = TableLook {
            first_row: true,
            ..TableLook::default()
        };
        let rows = shading(&table(2, 2, Some("Banded"), looked), &styles);
        assert_eq!(fill(rows[0][0].as_ref()), Some(0x00FF_FF00), "шапка залита");
        assert_eq!(fill(rows[0][1].as_ref()), Some(0x00FF_FF00));
        assert_eq!(fill(rows[1][0].as_ref()), None, "тело не залито");

        // Без флага условный формат не применяется: им управляет `w:tblLook`.
        let plain = shading(&table(2, 2, Some("Banded"), TableLook::default()), &styles);
        assert!(plain.iter().flatten().all(Option::is_none));
    }

    /// Прямая заливка ячейки старше условного формата.
    #[test]
    fn a_direct_cell_shading_beats_the_conditional_format() {
        let styles = styles(vec![table_style(
            "Banded",
            None,
            TableBorders::default(),
            vec![shaded(TableStyleCondition::FirstRow, 0x00FF_FF00)],
        )]);
        let mut table = table(
            2,
            2,
            Some("Banded"),
            TableLook {
                first_row: true,
                ..TableLook::default()
            },
        );
        table.rows[0].cells[0].shading = Some(Shading {
            val: ShadingPattern::Solid,
            color: Some(Color::Auto),
            fill: Some(Color::Rgb(0x00_12_34_56)),
        });

        let rows = shading(&table, &styles);
        assert_eq!(fill(rows[0][0].as_ref()), Some(0x0012_3456));
        assert_eq!(fill(rows[0][1].as_ref()), Some(0x00FF_FF00));
    }

    /// Полосы строк: первая полоса идёт сразу под шапкой, `noHBand` их выключает.
    #[test]
    fn horizontal_bands_shade_alternate_rows_after_the_header() {
        let styles = styles(vec![table_style(
            "Banded",
            None,
            TableBorders::default(),
            vec![
                shaded(TableStyleCondition::Band1Horz, 0x0000_FF00),
                shaded(TableStyleCondition::Band2Horz, 0x0000_00FF),
            ],
        )]);
        let looked = TableLook {
            first_row: true,
            ..TableLook::default()
        };
        let rows = shading(&table(4, 1, Some("Banded"), looked), &styles);

        assert_eq!(fill(rows[0][0].as_ref()), None, "шапка в полосы не входит");
        assert_eq!(
            fill(rows[1][0].as_ref()),
            Some(0x0000_FF00),
            "первая полоса"
        );
        assert_eq!(
            fill(rows[2][0].as_ref()),
            Some(0x0000_00FF),
            "вторая полоса"
        );
        assert_eq!(
            fill(rows[3][0].as_ref()),
            Some(0x0000_FF00),
            "полосы чередуются"
        );

        let banded_off = TableLook {
            first_row: true,
            no_h_band: true,
            ..TableLook::default()
        };
        let rows = shading(&table(4, 1, Some("Banded"), banded_off), &styles);
        assert!(
            rows.iter()
                .flatten()
                .find_map(|shd| fill(shd.as_ref()))
                .is_none(),
            "`noHBand` выключает полосы"
        );
    }

    /// Условный формат с `w:tblBorders` кладёт рёбра области на её ячейки.
    #[test]
    fn a_conditional_format_brings_region_borders() {
        let conditional = ConditionalFormat {
            kind: TableStyleCondition::FirstRow,
            ppr: RawPPr::default(),
            rpr: RawRPr::default(),
            tbl_pr: RawTblPr {
                borders: TableBorders {
                    bottom: Some(single(12)),
                    ..TableBorders::default()
                },
                ..RawTblPr::default()
            },
        };
        let styles = styles(vec![table_style(
            "Grid",
            None,
            all_single(4),
            vec![conditional],
        )]);
        let looked = TableLook {
            first_row: true,
            ..TableLook::default()
        };
        let rows = borders(&table(2, 1, Some("Grid"), looked), &styles);

        assert_eq!(
            rows[0][0].bottom.as_ref().and_then(|b| b.sz),
            Some(12),
            "нижнее ребро шапки — из условного формата"
        );
        assert_eq!(
            rows[1][0].bottom.as_ref().and_then(|b| b.sz),
            Some(4),
            "последняя строка берёт ребро из базового `w:tblPr` стиля"
        );
        assert_eq!(rows[0][0].top.as_ref().and_then(|b| b.sz), Some(4));
    }

    /// Разложить фикстуру и вернуть ячейки её таблиц.
    fn fixture_cells(name: &str) -> Vec<TableCellLayout> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../test-fixtures/docx")
            .join(name);
        let document = crate::open(std::fs::read(&path).expect("фикстура читается"))
            .expect("фикстура разбирается");
        let mut fonts = FontRegistry::new(64);
        let layout = layout_document(&document, &LayoutOptions::default(), &mut fonts)
            .expect("раскладка не должна падать");
        layout
            .pages
            .iter()
            .flat_map(|page| page.items.iter())
            .filter_map(|item| match item {
                LayoutItem::Table { cells, .. } => Some(cells.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Фикстура `styles/table_style.docx`: серые границы приходят из `BandedGrid`.
    #[test]
    fn the_table_style_fixture_brings_grey_borders_to_every_cell() {
        let cells = fixture_cells("styles/table_style.docx");

        assert_eq!(cells.len(), 4, "в фикстуре таблица 2×2");
        for cell in &cells {
            for edge in [
                &cell.borders.top,
                &cell.borders.left,
                &cell.borders.bottom,
                &cell.borders.right,
            ] {
                let border = edge.as_ref().expect("граница пришла из стиля BandedGrid");
                assert_eq!(border.val, BorderStyle::Single);
                assert_eq!(border.sz, Some(4));
                assert_eq!(border.color, Some(Color::Rgb(0x007F_7F7F)));
            }
        }
    }

    /// Абзац ячейки резолвится каскадом так же, как абзац тела: кегль и цвет
    /// приходят из `w:pStyle`, а `w:jc` сдвигает строку в полосе ячейки.
    ///
    /// Так набран баннер первой страницы реального документа
    /// (стиль `phtitlepagedocument`): без каскада текст рисовался бы базовым
    /// кеглем и чёрным.
    #[test]
    fn a_cell_paragraph_takes_its_size_and_color_from_the_paragraph_style() {
        let mut styles = styles(Vec::new());
        styles.paragraph.insert(
            StyleId::new("phtitlepagedocument"),
            paragraph_style(
                "phtitlepagedocument",
                RawPPr {
                    jc: Some(Justification::Center),
                    ..RawPPr::default()
                },
                RawRPr {
                    color: Some(Color::Rgb(0x00FF_FFFF)),
                    sz: Some(HalfPoint::new(36)),
                    ..RawRPr::default()
                },
            ),
        );

        let mut table = table(1, 1, None, TableLook::default());
        table.rows[0].cells[0].items = vec![BlockItem::Paragraph(Paragraph {
            id: NodeId::new(7),
            style_ref: Some(StyleId::new("phtitlepagedocument")),
            runs: vec![Inline::Run(Run {
                id: NodeId::new(8),
                content: vec![RunContent::Text("ПМТ СУС".to_owned())],
                ..Run::default()
            })],
            ..Paragraph::default()
        })];

        let layout = layout(&table, &styles);
        let cell = &layout.rows[0].cells[0];
        let Some(LayoutItem::Paragraph {
            rect, size, color, ..
        }) = cell.content.first()
        else {
            panic!("абзац ячейки разложен строкой");
        };

        assert_eq!(*size, HalfPoint::new(36), "кегль пришёл из w:pStyle");
        assert_eq!(*color, Some(0x00FF_FFFF), "цвет пришёл из w:pStyle");
        assert!(
            rect.x > cell.rect.x + 1.0,
            "w:jc=center центрирует строку в полосе ячейки: {} > {}",
            rect.x,
            cell.rect.x
        );
    }

    /// Интервалы `w:spacing` абзацев ячейки растягивают высоту строки: `before`
    /// — у всех абзацев, `after` — у всех, включая последний.
    ///
    /// Хвостовой интервал входит в высоту строки: `LibreOffice` сдвигает
    /// следующее содержимое ровно на `after` (пробник с `after=2400` поднял
    /// строку под ним на 120 pt), и на первой строке фикстуры
    /// `tables/cell_margins_valign.docx` от него не остаётся свободного места —
    /// потому `w:vAlign` её ячеек сдвига не даёт.
    #[test]
    fn cell_paragraph_spacing_stretches_the_row() {
        /// Абзац текста с интервалами `w:before`/`w:after` в twips.
        fn paragraph(id: u64, before: i32, after: i32) -> BlockItem {
            BlockItem::Paragraph(Paragraph {
                id: NodeId::new(id),
                ppr: Box::new(RawPPr {
                    spacing: Some(ParagraphSpacing {
                        before: Some(Twips::new(before)),
                        after: Some(Twips::new(after)),
                        ..ParagraphSpacing::default()
                    }),
                    ..RawPPr::default()
                }),
                runs: vec![Inline::Run(Run {
                    id: NodeId::new(id + 1),
                    content: vec![RunContent::Text("x".to_owned())],
                    ..Run::default()
                })],
                ..Paragraph::default()
            })
        }

        /// Высота единственной строки таблицы с абзацами `items`.
        fn row_height(items: Vec<BlockItem>) -> f32 {
            let mut table = table(1, 1, None, TableLook::default());
            table.rows[0].cells[0].items = items;
            layout(&table, &styles(Vec::new())).rows[0].height
        }

        // 240 twips = 16 px, а две строки не дают упереться в минимум высоты
        // строки: разница видна точно.
        let spacing = twips_to_px(Twips::new(240));
        let plain = row_height(vec![paragraph(10, 0, 0), paragraph(20, 0, 0)]);

        let before = row_height(vec![paragraph(10, 0, 0), paragraph(20, 240, 0)]);
        assert!(
            (before - plain - spacing).abs() < EPS,
            "`before` абзаца не растянул строку: {before} против {plain}"
        );

        let after = row_height(vec![paragraph(10, 0, 240), paragraph(20, 0, 0)]);
        assert!(
            (after - plain - spacing).abs() < EPS,
            "`after` не-последнего абзаца не растянул строку: {after} против {plain}"
        );

        // Хвостовой интервал: он у последнего абзаца тот же, что у прочих, и
        // строка растёт ровно на него.
        let trailing = row_height(vec![paragraph(10, 0, 0), paragraph(20, 0, 240)]);
        assert!(
            (trailing - plain - spacing).abs() < EPS,
            "`after` последнего абзаца не растянул строку: {trailing} против {plain}"
        );
    }

    /// Абзац ячейки как в фикстуре `tables/long_table.docx`: 11 pt из `w:sz`,
    /// интервал после 160 twips (8 pt), `w:line=259` как в `docDefaults`.
    fn fixture_paragraph(id: u64) -> BlockItem {
        BlockItem::Paragraph(Paragraph {
            id: NodeId::new(id),
            ppr: Box::new(RawPPr {
                spacing: Some(ParagraphSpacing {
                    after: Some(Twips::new(160)),
                    line: Some(LineSpacing::new(259)),
                    line_rule: Some(LineSpacingRule::Auto),
                    ..ParagraphSpacing::default()
                }),
                ..RawPPr::default()
            }),
            runs: vec![Inline::Run(Run {
                id: NodeId::new(id + 1),
                rpr: Box::new(RawRPr {
                    sz: Some(HalfPoint::new(22)),
                    ..RawRPr::default()
                }),
                content: vec![RunContent::Text("x".to_owned())],
                ..Run::default()
            })],
            ..Paragraph::default()
        })
    }

    /// Горизонтальная граница входит в высоту строки, как у `LibreOffice`:
    /// строка из текста 11 pt с `w:after` 8 pt, `w:line=259` и границей
    /// `single sz=4` — ровно 22.95 pt у эталона и у нас: высота кладётся
    /// целым twip ([`quantize_twips`]), а без границы строка на её толщину
    /// (0.5 pt) ниже. Числа сняты с эталона на фикстуре
    /// `tables/long_table.docx` (`soffice`: шаг строки 22.95 pt, первая
    /// страница расходилась с нами ровно на толщину границы).
    #[test]
    fn the_horizontal_border_adds_to_the_row_height() {
        /// Высота единственной строки таблицы с границами `borders`.
        fn row_height(borders: TableBorders) -> f32 {
            let mut table = table(1, 1, None, TableLook::default());
            table.borders = borders;
            table.rows[0].cells[0].items = vec![fixture_paragraph(10)];
            layout(&table, &styles(Vec::new())).rows[0].height
        }

        // Высота строки текста 11 pt с множителем 259/240, интервалом после
        // 160 twip и границей — 459.9 twip; целым twip — 459 (22.95 pt, как у
        // эталона).
        let plain = row_height(TableBorders::default());
        let bordered = row_height(all_single(4));
        assert!(
            (bordered - plain - twips_to_px(Twips::new(10))).abs() < EPS,
            "граница `sz=4` не добавила 0.5 pt к высоте: {bordered} против {plain}"
        );
        assert!(
            (bordered - twips_to_px(Twips::new(460))).abs() < EPS,
            "строка с границей — 23 pt на сетке 0,5 pt Office: {bordered}"
        );

        let thick = row_height(all_single(20));
        assert!(
            (thick - bordered - twips_to_px(Twips::new(40))).abs() < EPS,
            "граница `sz=20` добавляет 2.5 pt: {thick} против {bordered}"
        );
    }

    /// Хвостовой интервал строки, упёршейся в низ полосы, отбрасывается, а не
    /// переносит строку: Word так режет таблицы, и эталон держит на первой
    /// странице фикстуры `tables/long_table.docx` 32 строки, а не 31. Надбавка
    /// `w:line` над базовым интерлиньяжем отбрасывается вместе с ним.
    #[test]
    fn the_whole_row_moves_when_only_trailing_after_does_not_fit() {
        // Таблица 2×1 с границами: высота строки 30.65 px, из них строка
        // текста 19.32 px и интервал после 10.67 px.
        let mut table = table(2, 1, None, TableLook::default());
        table.borders = all_single(4);
        table.rows[0].cells[0].items = vec![fixture_paragraph(10)];
        table.rows[1].cells[0].items = vec![fixture_paragraph(20)];

        // Высота строки текста 11 pt: база 2500/2048 em, с множителем 259/240 —
        // `line`; отбрасываемое на разрыве — интервал после и надбавка множителя.
        let base = 11.0 * PX_PER_POINT * 2500.0 / 2048.0;
        let line = base * 259.0 / 240.0;
        let after = twips_to_px(Twips::new(160));
        let border = twips_to_px(Twips::new(10));
        let row = line + after + border;
        // Полоса: ровно одна полная строка + строка текста второй (без
        // интервала после и с верхней границей) — второй строке не хватает
        // ровно её `after`.
        let band = PageBand {
            top: 0.0,
            height: row + line + border,
        };

        let mut fonts = FontRegistry::new(64);
        let frame = compute_table_frame(&table, 0.0, 600.0);
        let fragments =
            layout_table_fragments(&table, &frame, band, band, &mut fonts, &styles(Vec::new()));

        assert_eq!(
            fragments.len(),
            2,
            "строка целиком переносится на продолжение"
        );
        assert_eq!(fragments[0].rows.len(), 1);
        assert_eq!(fragments[1].rows.len(), 1);
        assert_eq!(fragments[1].rows[0].cells[0].row, 1);
    }

    /// Надбавка `w:line` отбрасывается на разрыве вместе с хвостовым
    /// интервалом: эталон держит разрезанный ряд фикстуры
    /// `tables/long_table_header_repeat.docx` высотой 278 twip (база
    /// 268 + граница 10), а не 300 (база с множителем 289 + граница).
    #[test]
    fn the_whole_row_moves_when_only_line_excess_does_not_fit() {
        let mut table = table(2, 1, None, TableLook::default());
        table.borders = all_single(4);
        table.rows[0].cells[0].items = vec![fixture_paragraph(10)];
        table.rows[1].cells[0].items = vec![fixture_paragraph(20)];

        let base = 11.0 * PX_PER_POINT * 2500.0 / 2048.0;
        let line = base * 259.0 / 240.0;
        let excess = line - base;
        let after = twips_to_px(Twips::new(160));
        let border = twips_to_px(Twips::new(10));
        let row = line + after + border;
        // Полоса: полная строка + базовая строка второй с границей и половиной
        // надбавки — без интервала после вторая строка не влезает (не хватает
        // четверти надбавки), с отброшенной надбавкой влезает.
        let band = PageBand {
            top: 0.0,
            height: row + base + border + excess / 2.0,
        };

        let mut fonts = FontRegistry::new(64);
        let frame = compute_table_frame(&table, 0.0, 600.0);
        let fragments =
            layout_table_fragments(&table, &frame, band, band, &mut fonts, &styles(Vec::new()));

        assert_eq!(
            fragments.len(),
            2,
            "строка переносится целиком, как в Office"
        );
        assert_eq!(fragments[0].rows.len(), 1);
        assert_eq!(fragments[1].rows.len(), 1);
        assert!((fragments[1].rows[0].height - quantize_row_height(row)).abs() < EPS);
        assert!(!fragments[1].rows[0].continued_above);
    }

    /// Повторяемая шапка уменьшает полосу продолжения. Если последняя строка
    /// помещается только после отбрасывания `after` и надбавки `line`, страница
    /// не должна бесконечно повторять шапку без продвижения по строкам.
    #[test]
    fn repeated_header_leaves_room_for_a_compressed_continuation_row() {
        let mut table = table(3, 1, None, TableLook::default());
        table.borders = all_single(4);
        table.rows[0].header = true;
        for (index, id) in [10, 20, 30].into_iter().enumerate() {
            table.rows[index].cells[0].items = vec![fixture_paragraph(id)];
        }

        let base = 11.0 * PX_PER_POINT * 2500.0 / 2048.0;
        let line = base * 259.0 / 240.0;
        let after = twips_to_px(Twips::new(160));
        let border = twips_to_px(Twips::new(10));
        let row = quantize_row_height(line + after + border);
        let first = PageBand {
            top: 0.0,
            height: row * 2.0,
        };
        let next = PageBand {
            top: 0.0,
            height: row + base + border,
        };

        let mut fonts = FontRegistry::new(64);
        let frame = compute_table_frame(&table, 0.0, 600.0);
        let fragments =
            layout_table_fragments(&table, &frame, first, next, &mut fonts, &styles(Vec::new()));

        assert_eq!(fragments.len(), 2, "continuation обязан завершить таблицу");
        assert_eq!(fragments[1].rows.len(), 2, "шапка и последняя строка");
        assert!(fragments[1].rows[0].header_repeat);
        assert_eq!(fragments[1].rows[1].cells[0].row, 2);
        assert!(!fragments[1].rows[1].continues_below);
    }

    /// Полосу ряда задают поля `w:tcMar` по максимуму от ячеек, а не поля самой
    /// высокой из них: большие поля одной ячейки поднимают содержимое соседей и
    /// растят ряд. Так же ряд считает `LibreOffice` (пробники через `soffice`:
    /// ячейка с `w:top="480"` поднимает текст соседки без полей на 24 pt).
    #[test]
    fn the_row_band_takes_the_widest_cell_margins() {
        /// Три абзаца по строке в правой ячейке ряда — она самая высокая.
        fn fill_tall(table: &mut Table) {
            let mut items = Vec::new();
            for step in 0..3u64 {
                let id = 900 + step * 2;
                items.push(BlockItem::Paragraph(Paragraph {
                    id: NodeId::new(id),
                    runs: vec![Inline::Run(Run {
                        id: NodeId::new(id + 1),
                        content: vec![RunContent::Text("x".to_owned())],
                        ..Run::default()
                    })],
                    ..Paragraph::default()
                }));
            }
            table.rows[0].cells[1].items = items;
        }

        let mut plain = table(1, 2, None, TableLook::default());
        fill_tall(&mut plain);
        let plain_height = layout(&plain, &styles(Vec::new())).rows[0].height;

        let band = twips_to_px(Twips::new(480));
        let mut margined = table(1, 2, None, TableLook::default());
        fill_tall(&mut margined);
        margined.rows[0].cells[0].margins = CellMargins {
            top: Some(Twips::new(480)),
            bottom: Some(Twips::new(480)),
            ..CellMargins::default()
        };
        let laid_out = layout(&margined, &styles(Vec::new()));
        assert!(
            (laid_out.rows[0].height - plain_height - 2.0 * band).abs() < EPS,
            "ряд не вырос на поля по максимуму: {} против {plain_height}",
            laid_out.rows[0].height
        );

        // Обе ячейки начинаются на верхней кромке полосы ряда: у высокой ячейки
        // своих полей нет, но её содержимое поднимает поле соседки.
        for cell in &laid_out.rows[0].cells {
            let Some(LayoutItem::Paragraph { rect, .. }) = cell.content.first() else {
                panic!("ячейка разложена абзацем");
            };
            let expected = cell.rect.y + band;
            assert!(
                (rect.y - expected).abs() < EPS,
                "верх полосы ряда: ожидалось {expected}, получено {}",
                rect.y
            );
        }
    }

    /// Фикстура `tables/tbl_look.docx`: `TableGrid` даёт границы, `w:tblLook` — флаги.
    #[test]
    fn the_look_fixture_keeps_the_style_borders() {
        let cells = fixture_cells("tables/tbl_look.docx");

        assert_eq!(cells.len(), 4);
        for cell in &cells {
            let border = cell
                .borders
                .top
                .as_ref()
                .expect("граница из стиля TableGrid");
            assert_eq!(border.val, BorderStyle::Single);
            assert_eq!(border.sz, Some(4));
            assert!(cell.borders.left.is_some() && cell.borders.right.is_some());
            assert!(cell.borders.bottom.is_some());
        }
    }
}
