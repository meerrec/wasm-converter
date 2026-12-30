//! Раскладка листа: где проходят границы столбцов и строк.
//!
//! Excel не выводит ширину столбца из содержимого — она записана в файле, — и
//! измеряет её не в точках, а в **ширине символа `0`** основного шрифта:
//! объявленная ширина в символах переводится в пиксели по метрике цифры
//! (Carlito 11 pt — 0,5068 em, то есть 111 твипов = 7,4 px при 96 dpi), а
//! произведение округляется до целого твипа — 1/15 пикселя. Числа сверены с
//! печатью `LibreOffice` калибровочной таблицей ширин: 8,43 символа → 62,4 px,
//! 40 символов → 296 px; формула Excel (7 px на символ плюс 5 px полей) дала бы
//! 64,0 и 285 px, и расхождение копилось бы по ширине листа. Столбец, ширину
//! которого файл не объявил, остаётся умолчанием листа (64 px) — так же
//! поступает и `LibreOffice` (64,2 px). Высоты строк заданы в пунктах и
//! переводятся по обычной типографской мере: 96/72.
//!
//! Раскладка считается без масштаба: зум и DPR — дело того, кто рисует.
//! Столбцов в листе бывает 16 384, поэтому позиция не накапливается по одному
//! столбцу, а складывается из отрезков: полосы одинаковой ширины из `<cols>` и
//! общая ширина между ними.

use crate::cellref::{MAX_COL, MAX_ROW};
use crate::dims::SheetFormat;
use crate::model::Sheet;

/// Пикселей на пункт: 96 dpi против 72 pt — канон в `doc_converter_core::units`.
pub use doc_converter_core::units::PX_PER_POINT;
use doc_converter_core::units::TWIPS_PER_PX;
/// Ширина символа `0` у шрифта по умолчанию, твипы (1/1440 дюйма).
///
/// Carlito 11 pt: 0,5068 em × 11 pt ≈ 111,5 твипа. Это ширина цифры, а не
/// шаг столбца: шаг Excel — целое число пикселей (см. [`width_to_px`]).
const MAX_DIGIT_TWIPS: f32 = 111.0;
/// Ширина символа `0`, пиксели: 7,4 при шрифте по умолчанию (Carlito 11 pt).
pub const MAX_DIGIT_WIDTH: f32 = MAX_DIGIT_TWIPS / TWIPS_PER_PX;
/// Ширина столбца, которую файл не объявил, пиксели.
///
/// `LibreOffice` печатает такой столбец 64,2 px; своё умолчание оставлено
/// прежним — оно совпадает с эталоном в пределах пятой доли пикселя.
pub const DEFAULT_COL_WIDTH_PX: f32 = 64.0;

/// Шаг отступа `indent` в пикселях раскладки 96 dpi: 7,5 pt (10 px) на единицу.
///
/// Замерено по PDF `LibreOffice` для ячеек `indent="1"`: левый край текста стоит
/// на 8,53 pt от бордюра против базовых 1,02 pt у ячеек без отступа. Шаг один
/// раз сдвигает начало левой строки и один раз вычитается из ширины переноса.
pub const INDENT_UNIT_PX: f32 = 10.0;

/// Сколько целых шагов укладывается в отрезок.
///
/// Отрицательного смещения тут быть не может — координата уже проверена, — а
/// дробная часть и есть попадание внутрь шага.
///
/// Допуск в сотые доли пикселя — против `f32`: ширины столбцов после перевода
/// из символов дробные (296 px, 62,4 px), координата такого столбца хранится
/// округлённой, и обратный поиск [`SheetLayout::column_at`] на её границе
/// промахивался бы на столбец назад. Допуск на порядок меньше того, что
/// вычитают `columns_in`/`rows_in` (`0,001`), — иначе окно захватывало бы
/// столбец, начинающийся сразу за ним. Общая точность здесь пиксельная: на
/// листе в миллион пикселей погрешность `f32` уже больше допуска, и граница
/// разрешается «в чью сторону повезло».
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn steps(offset: f32, step: f32) -> u32 {
    const EPS: f32 = 1e-4;
    if step <= 0.0 || offset <= 0.0 {
        return 0;
    }
    // `row_y`/`column_x` вычисляют границу умножением в f32. На сотнях строк
    // её ULP уже больше фиксированного EPS, и обратный поиск возвращал
    // предыдущую строку прямо на границе. Допуск ограничен одним ULP
    // координаты и не переносит видимую часть ячейки через границу.
    let tolerance = EPS.max(f32::EPSILON * offset);
    ((offset + tolerance) / step) as u32
}

/// Привести счётчик (строки, столбцы, их количество) к `f32`.
///
/// Точность здесь не нужна и не важна: координата в листе не превышает
/// 1 048 576 × 20 пикселей, а это меньше 2^25 — то есть заведомо точнее, чем
/// мантисса `f32` позволит измерить.
#[allow(clippy::cast_precision_loss)]
fn to_px(count: u32) -> f32 {
    count as f32
}

/// Перевести ширину Excel («символы») в пиксели.
///
/// Объявленная ширина умножается на ширину цифры `0` шрифта по умолчанию в
/// твипах, произведение округляется до целого твипа и переводится в пиксели —
/// так же считает `LibreOffice`, эталон оракула: 20,7109375 символа дают
/// 153,25 px. Формула Excel (7 px на символ плюс 5 px полей) расходится с ним
/// тем сильнее, чем шире столбец.
#[must_use]
pub fn width_to_px(chars: f32) -> f32 {
    // Скрытый столбец не занимает места вовсе.
    if chars <= 0.0 {
        return 0.0;
    }
    (chars * MAX_DIGIT_TWIPS).round() / TWIPS_PER_PX
}

/// Перевести высоту строки из пунктов в пиксели.
///
/// `LibreOffice` при переводе высоты строки из пунктов сначала отсекает дробную
/// часть до целого пикселя устройства 96 dpi, а затем хранит высоту в целых
/// 1/100 mm (тоже вниз). Проверено на `customHeight="1"`: 21,95 pt → 29 px →
/// 767 mm100, 24,95 pt → 33 px → 873 mm100, 66,6 pt → 88 px → 2328 mm100,
/// 12,75 pt → 17 px → 449 mm100, 15 pt → 20 px → 529 mm100. Правило общее для
/// `defaultRowHeight` и `customHeight="1"`.
#[must_use]
pub fn height_to_px(points: f32) -> f32 {
    const PX_PER_MM100: f32 = 96.0 / 2540.0;
    let device_px = (points * PX_PER_POINT).floor();
    let mm100 = (device_px * 2540.0 / 96.0).floor();
    mm100 * PX_PER_MM100
}

/// Английская метрическая единица (EMU): 914 400 на дюйм — канон в
/// `doc_converter_core::units`.
pub use doc_converter_core::units::EMU_PER_PIXEL;

/// Перевести длину из EMU в пиксели раскладки.
///
/// Так записаны размеры и смещения якорей изображений: `cx`/`cy` и `colOff`/
/// `rowOff` в `drawing*.xml`.
pub use doc_converter_core::units::emu_to_px;

/// Полоса столбцов одинаковой ширины.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ColSpan {
    first: u32,
    last: u32,
    width: f32,
}

/// Раскладка листа в пикселях, без масштаба.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetLayout {
    /// Ширина столбца по умолчанию.
    default_col_width: f32,
    /// Высота строки по умолчанию.
    default_row_height: f32,
    /// Полосы столбцов своей ширины, по возрастанию.
    spans: Vec<ColSpan>,
    /// Левые границы полос, пиксели: `span_x0[i]` — координата `spans[i].first`.
    ///
    /// Суммы набраны тем же порядком сложений, что и [`Self::column_x`];
    /// поэтому граница полосы, посчитанная по префиксу, битово совпадает с
    /// прежним линейным обходом.
    span_x0: Vec<f32>,
    /// Строки своей высоты: номер и высота, по возрастанию.
    row_heights: Vec<(u32, f32)>,
    /// Сколько столбцов и строк в раскладке.
    cols: u32,
    rows: u32,
}

impl SheetLayout {
    /// Разложить лист, отведя под прокрутку используемый диапазон и по одной
    /// строке с столбцом запаса: без запаса лист выглядит обрезанным по краю.
    #[must_use]
    pub fn new(sheet: &Sheet) -> Self {
        Self::with_margin(sheet, 1)
    }

    /// То же, но с явным запасом строк и столбцов за используемым диапазоном.
    #[must_use]
    pub fn with_margin(sheet: &Sheet, margin: u32) -> Self {
        // Границы — по видимым ячейкам: пустой стилевой запас листа за
        // значениями не должен растягивать ни прокрутку, ни печать.
        let used = sheet.visible_used_range();
        let (cols, rows) = used.map_or((1, 1), |range| {
            (
                (range.last.col + 1 + margin).min(MAX_COL + 1),
                (range.last.row + 1 + margin).min(MAX_ROW + 1),
            )
        });
        Self::with_size(sheet, cols, rows)
    }

    /// Полный интерактивный лист Excel: от `A1` до `XFD1048576`.
    ///
    /// Пустые адреса не материализуются: полосы столбцов и нестандартные
    /// высоты строк остаются разреженными, как у сокращённой раскладки.
    #[must_use]
    pub fn full(sheet: &Sheet) -> Self {
        Self::with_size(sheet, MAX_COL + 1, MAX_ROW + 1)
    }

    /// Раскладка с явным числом адресов по осям.
    fn with_size(sheet: &Sheet, cols: u32, rows: u32) -> Self {
        let format = sheet.dims.format;
        let default_col_width = if format.default_col_width_declared {
            width_to_px(format.default_col_width)
        } else {
            DEFAULT_COL_WIDTH_PX
        };

        let mut spans: Vec<ColSpan> = sheet
            .dims
            .cols
            .spans()
            .iter()
            .filter(|span| span.first < cols)
            .map(|span| ColSpan {
                first: span.first,
                last: span.last.min(cols - 1),
                width: width_to_px(span.effective_width()),
            })
            .collect();
        // Порядок полос из файла Excel — по возрастанию, но контракт OOXML его
        // не требует, а `column_x`/`column_width` ищут полосу бинарно. Сортировка
        // стабильная: при одинаковом `first` порядок файла сохраняется.
        #[allow(clippy::stable_sort_primitive)]
        spans.sort_by_key(|span| span.first);

        // Префиксные левые границы полос. Сумма набирается ровно тем порядком
        // сложений, что прежний линейный `column_x`: промежуток до полосы —
        // умножением на умолчание, сама полоса — умножением на свою ширину.
        // Другая группировка сместила бы дробные f32 и границы `column_at`.
        let mut span_x0: Vec<f32> = Vec::with_capacity(spans.len());
        {
            let mut x = 0.0_f32;
            let mut done = 0_u32;
            for span in &spans {
                x += to_px(span.first - done) * default_col_width;
                span_x0.push(x);
                x += to_px(span.last - span.first + 1) * span.width;
                done = span.last + 1;
            }
        }

        // `<row ht="…">` без `customHeight` — автоподбор записавшего
        // приложения, а не заданная высота: `LibreOffice` пересчитывает её по
        // шрифту ячеек и печатает строку высотой по умолчанию листа (см.
        // `dims::SheetDims::row_height`). Пользовательская высота сохраняется.
        let row_heights = sheet
            .dims
            .rows
            .rows()
            .iter()
            .filter(|entry| entry.row < rows)
            .map(|entry| {
                (
                    entry.row,
                    height_to_px(if entry.hidden || !entry.custom {
                        if entry.hidden {
                            0.0
                        } else {
                            format.effective_row_height()
                        }
                    } else {
                        entry.height
                    }),
                )
            })
            .collect();

        Self {
            default_col_width,
            default_row_height: height_to_px(format.effective_row_height()),
            spans,
            span_x0,
            row_heights,
            cols,
            rows,
        }
    }

    /// Печатная раскладка листа.
    ///
    /// Ширины столбцов на печати те же, что на экране: `LibreOffice` печатает
    /// объявленный столбец ровно той шириной, которую показывает, — 20,7109375
    /// символа дают 153,27 px и там, и там. Прежний масштаб 1,0640625 (Excel
    /// Online выводит 64 px как 51,075 pt) раздувал столбец на 10 px и копил
    /// расхождение по ширине листа. Копия остаётся, чтобы вызывающий не зависел
    /// от того, совпадают ли раскладки сейчас.
    #[must_use]
    pub fn for_print(&self) -> Self {
        self.clone()
    }

    /// Ширина столбца по умолчанию.
    #[must_use]
    pub fn default_col_width(&self) -> f32 {
        self.default_col_width
    }

    /// Высота строки по умолчанию.
    #[must_use]
    pub fn default_row_height(&self) -> f32 {
        self.default_row_height
    }

    /// Число столбцов в раскладке.
    #[must_use]
    pub fn cols(&self) -> u32 {
        self.cols
    }

    /// Число строк в раскладке.
    #[must_use]
    pub fn rows(&self) -> u32 {
        self.rows
    }

    /// Ширина столбца в пикселях; у скрытого она нулевая.
    #[must_use]
    pub fn column_width(&self, col: u32) -> f32 {
        let index = self.spans.partition_point(|span| span.last < col);
        self.spans
            .get(index)
            .filter(|span| span.first <= col)
            .map_or(self.default_col_width, |span| span.width)
    }

    /// Пересчитать высоты строк с `<row ht>` без `customHeight` по содержимому.
    ///
    /// Без `customHeight` файл хранит лишь кэш автоподбора записавшего
    /// приложения: `LibreOffice` на открытии пересчитывает высоту таких строк
    /// по числу перенесённых строк текста и метрикам своего шрифта. Высота
    /// берётся как `max(defaultRowHeight_mm100, lines * lineStep_mm100 + pad_mm100)`
    /// прямо в целых mm100, как её считает `EditEngine`. Многострочные
    /// объединения в высоту одной строки не включаются: их текст
    /// распределяется по всему объединению.
    pub fn apply_auto_row_heights(
        &mut self,
        book: &crate::model::Workbook,
        sheet: &Sheet,
        fonts: &mut doc_converter_render::font::FontRegistry,
    ) {
        use doc_converter_render::font::FontFaceKey;
        use doc_converter_render::text_measure::break_lines_xlsx_face;

        // Межстрочный шаг авто-высоты и вертикальная добавка в целых 1/100 mm:
        // EditEngine `LibreOffice` ведёт высоты строк в mm100, а не в дробных pt.
        // Перевод целого Win32-шага 96 dpi в mm100 без поправки даёт 450 mm100
        // (при 17 px) и 397 mm100 (при 15 px) вместо измеренных в LO 448 и 395 mm100;
        // вычитание 2 mm100 перед округлением совпадает с обоими шагами, а добавка
        // 50 mm100 (0,5 mm) повторяет вертикальный зазор авто-высоты LO.
        const ROW_VERTICAL_PAD_MM100: f32 = 50.0;
        const STEP_MM100_TRIM: f32 = 2.0;
        const PX_PER_MM100: f32 = 96.0 / 2540.0;
        const MM100_PER_PX: f32 = 2540.0 / 96.0;
        let sheet_index = book.sheet_index(sheet).unwrap_or(usize::MAX);
        let default_mm100 = (self.default_row_height * MM100_PER_PX).floor();
        let mut heights: Vec<(u32, f32)> = Vec::new();
        for entry in sheet.dims.rows.rows() {
            if entry.custom || entry.row >= self.rows || entry.hidden {
                continue;
            }
            let row = entry.row;
            let mut best_mm100 = default_mm100;
            for cell in sheet.cells.cells_of_row(row) {
                let at = cell.at(row);
                let mut width_px = self.column_width(at.col);
                if let Some(mr) = sheet.merged_range(at) {
                    if mr.first != at || mr.last.row > mr.first.row {
                        continue;
                    }
                    width_px = self.column_x(mr.last.col + 1) - self.column_x(mr.first.col);
                }
                let format = book.styles().resolve(cell.style);
                let font = book.styles().font(format.font).cloned().unwrap_or_default();
                let Some(text) =
                    crate::paint::display_text(book, sheet_index, at, cell, format.num_fmt)
                else {
                    continue;
                };
                if text.trim().is_empty() {
                    continue;
                }
                let key = FontFaceKey::of(font.bold, font.italic);
                let family = (!font.name.is_empty()).then_some(font.name.as_str());
                let font_id = fonts.resolve_family(family);
                let size_px = font.size * PX_PER_POINT;
                let metrics = fonts.measure_face(font_id, key, size_px, "");
                // Межстрочный шаг авто-высоты — целые пиксели устройства 96 dpi
                // (Win32 tmAscent/tmDescent), а не дробная сумма метрик шрифта.
                let line_step_px = (metrics.ascent.round() - metrics.descent.round()).max(1.0);
                let line_step_mm100 = (line_step_px * MM100_PER_PX - STEP_MM100_TRIM)
                    .round()
                    .max(1.0);
                let lines = if format.alignment.wrap_text {
                    // Окно `OptimalHeight` в EditEngine LibreOffice чуть уже окна
                    // отрисовки: дополнительные 3 px раскладки воспроизводят его
                    // запас и переносы авто-высоты без смены переносов при рисовании.
                    const AUTOH_EXTRA_INSET_PX: f32 = 3.0;
                    let indent_px = f32::from(format.alignment.indent) * INDENT_UNIT_PX;
                    let inner_w =
                        (width_px - 2.0 * (4.0 / 3.0) - indent_px - AUTOH_EXTRA_INSET_PX).max(1.0);
                    break_lines_xlsx_face(fonts, font_id, key, size_px, &text, inner_w)
                        .len()
                        .max(1)
                } else {
                    doc_converter_render::text_measure::paragraph_ranges(&text)
                        .len()
                        .max(1)
                };
                #[allow(clippy::cast_precision_loss)]
                let lines_f = lines as f32;
                let need_mm100 =
                    (lines_f * line_step_mm100 + ROW_VERTICAL_PAD_MM100).max(default_mm100);
                if need_mm100 > best_mm100 {
                    best_mm100 = need_mm100;
                }
            }
            heights.push((entry.row, best_mm100 * PX_PER_MM100));
        }
        for (row, px) in heights {
            if let Ok(i) = self.row_heights.binary_search_by_key(&row, |(r, _)| *r) {
                self.row_heights[i].1 = px;
            }
        }
    }

    /// Высота строки в пикселях; у скрытой она нулевая.
    #[must_use]
    pub fn row_height(&self, row: u32) -> f32 {
        self.row_heights
            .binary_search_by_key(&row, |(r, _)| *r)
            .map_or(self.default_row_height, |i| self.row_heights[i].1)
    }

    /// Левая граница столбца.
    ///
    /// Сумма набирается в том же порядке, что и обход в [`Self::column_at`]:
    /// промежуток до полосы — умолчанием, полоса — своей шириной. Считать
    /// иначе (например, прибавляя `ширина − умолчание`) нельзя: ширины
    /// столбцов после перевода в пиксели дробные, и другая группировка
    /// слагаемых даёт другой `f32` — обратный поиск [`Self::column_at`] тогда
    /// уезжает на столбец назад прямо на границе.
    #[must_use]
    pub fn column_x(&self, col: u32) -> f32 {
        // Полоса, накрывающая `col`, или полоса перед ним, если `col` лежит в
        // промежутке: `partition_point` по `first` находит первую полосу с
        // `first > col`.
        let next = self.spans.partition_point(|span| span.first <= col);
        if next == 0 {
            // Перед первой полосой: сумма — сплошное умолчание.
            return (to_px(col) * self.default_col_width).max(0.0);
        }
        let index = next - 1;
        let span = self.spans[index];
        let x0 = self.span_x0[index];
        let x = if col <= span.last {
            // Внутри полосы: префикс до её начала плюс пройденная часть.
            // Умножение и сложение — те же операции, что в прежнем цикле.
            x0 + to_px(col - span.first) * span.width
        } else {
            // После полосы: префикс до её конца плюс промежуток умолчанием.
            let after = x0 + to_px(span.last - span.first + 1) * span.width;
            after + to_px(col - span.last - 1) * self.default_col_width
        };
        x.max(0.0)
    }

    /// Верхняя граница строки.
    ///
    /// Порядок сложения — как в обходе [`Self::row_at`] (см. [`Self::column_x`]):
    /// высоты строк тоже дробные, и обратный поиск обязан попадать в ту же
    /// точку.
    #[must_use]
    pub fn row_y(&self, row: u32) -> f32 {
        let mut y = 0.0_f32;
        let mut done = 0_u32;
        for (number, height) in &self.row_heights {
            if *number >= row {
                break;
            }
            y += to_px(*number - done) * self.default_row_height;
            y += *height;
            done = *number + 1;
        }
        y += to_px(row - done) * self.default_row_height;
        y.max(0.0)
    }

    /// Полная ширина листа.
    #[must_use]
    pub fn total_width(&self) -> f32 {
        self.column_x(self.cols)
    }

    /// Полная высота листа.
    #[must_use]
    pub fn total_height(&self) -> f32 {
        self.row_y(self.rows)
    }

    /// Столбец, в который попадает координата `x`.
    #[must_use]
    pub fn column_at(&self, x: f32) -> u32 {
        if x <= 0.0 {
            return 0;
        }
        let mut left = 0.0_f32;
        let mut col = 0_u32;
        for span in &self.spans {
            let gap = to_px(span.first - col) * self.default_col_width;
            if x < left + gap && self.default_col_width > 0.0 {
                return (col + steps(x - left, self.default_col_width)).min(self.cols);
            }
            left += gap;
            if span.width <= 0.0 {
                // Скрытые столбцы места не занимают, но номер пропускают.
                col = span.last + 1;
                continue;
            }
            let span_width = to_px(span.last - span.first + 1) * span.width;
            if x < left + span_width {
                return (span.first + steps(x - left, span.width)).min(self.cols);
            }
            left += span_width;
            col = span.last + 1;
        }
        if self.default_col_width <= 0.0 {
            return col.min(self.cols);
        }
        (col + steps(x - left, self.default_col_width)).min(self.cols)
    }

    /// Строка, в которую попадает координата `y`.
    #[must_use]
    pub fn row_at(&self, y: f32) -> u32 {
        if y <= 0.0 {
            return 0;
        }
        let mut top = 0.0_f32;
        let mut row = 0_u32;
        for (number, height) in &self.row_heights {
            let gap = to_px(*number - row) * self.default_row_height;
            if y < top + gap && self.default_row_height > 0.0 {
                return (row + steps(y - top, self.default_row_height)).min(self.rows);
            }
            top += gap;
            row = *number;
            if *height <= 0.0 {
                row += 1;
                continue;
            }
            if y < top + height {
                return (*number).min(self.rows);
            }
            top += height;
            row += 1;
        }
        if self.default_row_height <= 0.0 {
            return row.min(self.rows);
        }
        (row + steps(y - top, self.default_row_height)).min(self.rows)
    }

    /// Столбцы, попадающие в горизонтальный отрезок `[from, to)`.
    ///
    /// Границы включительные: частично видимый столбец рисуется целиком, иначе
    /// на краю окна появлялась бы полоса пустоты.
    #[must_use]
    pub fn columns_in(&self, from: f32, to: f32) -> (u32, u32) {
        let first = self.column_at(from);
        let last = self.column_at((to - 0.001).max(from));
        (first, last.min(self.cols.saturating_sub(1)))
    }

    /// Строки, попадающие в вертикальный отрезок `[from, to)`.
    #[must_use]
    pub fn rows_in(&self, from: f32, to: f32) -> (u32, u32) {
        let first = self.row_at(from);
        let last = self.row_at((to - 0.001).max(from));
        (first, last.min(self.rows.saturating_sub(1)))
    }
}

/// Формат листа, каким он был бы у пустого листа Excel.
#[must_use]
pub fn default_format() -> SheetFormat {
    SheetFormat::default()
}

#[cfg(test)]
// Ширины и высоты в тестах — точные литералы, представимые в `f32`.
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::model::{Cell, CellValue, SheetContent, WorksheetBuilder, WorksheetMeta};
    use crate::{Pane, Sheet, SheetState};

    const PART: &str = "xl/worksheets/sheet1.xml";

    /// Лист с ячейками в указанных строках и столбцах.
    fn sheet_with(content: SheetContent) -> Sheet {
        Sheet::new(
            WorksheetMeta {
                name: "Лист1".into(),
                part: PART.into(),
                state: SheetState::Visible,
            },
            content,
        )
    }

    fn grid(rows: &[u32], cols: &[u32]) -> Sheet {
        build(rows, cols, |_| {})
    }

    /// Лист с ячейками-заглушками и правкой геометрии поверх них.
    ///
    /// Ячейки нужны не для красоты: раскладка отводит место по используемому
    /// диапазону, и лист без ячеек — это одна строка и один столбец.
    fn build(rows: &[u32], cols: &[u32], tweak: impl FnOnce(&mut SheetContent)) -> Sheet {
        let mut builder = WorksheetBuilder::new(PART);
        for row in rows {
            for col in cols {
                builder
                    .push(*row, Cell::new(*col, 0, CellValue::Number(1.0)))
                    .unwrap();
            }
        }
        let mut content = SheetContent {
            cells: builder.finish(),
            ..SheetContent::default()
        };
        tweak(&mut content);
        sheet_with(content)
    }

    /// Раскладка листа с ячейками в столбцах `0..cols` и строках `0..rows`.
    fn layout_of(rows: u32, cols: u32, tweak: impl FnOnce(&mut SheetContent)) -> SheetLayout {
        let rows: Vec<u32> = (0..rows).collect();
        let cols: Vec<u32> = (0..cols).collect();
        SheetLayout::new(&build(&rows, &cols, tweak))
    }

    #[test]
    fn default_geometry_matches_excel() {
        let layout = SheetLayout::new(&grid(&[0], &[0]));

        // Необъявленная ширина столбца — умолчание листа (64 px), объявленные
        // 8,43 символа — метрика цифры (62,4 px), 15 пунктов — 529 mm100.
        assert_eq!(layout.default_col_width(), 64.0);
        assert!((layout.default_row_height() - 19.993_701).abs() < 1e-4);
        assert_eq!(width_to_px(8.43), 62.4);
        assert_eq!(width_to_px(40.0), 296.0);
        assert!((height_to_px(15.0) - 19.993_701).abs() < 1e-4);
    }

    #[test]
    fn declared_width_matches_libreoffice_print() {
        // Столбец книги 1.13.1: `LibreOffice` печатает его 153,27 px (2299
        // твипов), и шаг вертикалей на странице — 153 px.
        assert_eq!(width_to_px(20.710_938), 2299.0 / 15.0);
    }

    #[test]
    fn print_geometry_keeps_screen_columns_and_rows() {
        let screen = layout_of(2, 12, |content| {
            content.dims.cols.push(crate::ColWidth {
                first: 2,
                last: 4,
                width: 20.0,
                custom: true,
                hidden: false,
                best_fit: false,
            });
        });
        let print = screen.for_print();

        assert_eq!(screen.default_col_width(), 64.0);
        assert_eq!(
            screen.column_x(10),
            640.0 - 3.0 * 64.0 + 3.0 * width_to_px(20.0)
        );
        assert_eq!(print.default_col_width(), 64.0);
        assert_eq!(print.column_width(2), width_to_px(20.0));
        assert_eq!(print.column_x(10), screen.column_x(10));
        assert_eq!(print.row_y(1), screen.row_y(1));
        assert_eq!(print.column_at(print.column_x(7)), 7);
    }

    #[test]
    fn row_heights_match_libreoffice_mm100_floor() {
        let layout = layout_of(6, 1, |content| {
            for (row, height, custom) in [
                (0, 15.0, true),
                (1, 15.0, false),
                (2, 62.25, true),
                (3, 62.25, false),
                (4, 12.75, true),
                (5, 12.75, false),
            ] {
                content.dims.rows.push(crate::RowHeight {
                    row,
                    height,
                    custom,
                    hidden: false,
                    outline_level: 0,
                });
            }
            content.dims.rows.sort();
        });

        // Значения получены из сетки LO PDF probe: 529, 2196 и 449 mm100.
        // `customHeight="0"` игнорирует `ht` и использует defaultRowHeight=15.
        let expected = [
            19.993_7,  // 15 pt, customHeight=1
            19.993_7,  // 15 pt, customHeight=0
            82.998_42, // 62,25 pt, customHeight=1
            19.993_7,  // 62,25 pt, customHeight=0 → default 15 pt
            16.970_08, // 12,75 pt, customHeight=1
            19.993_7,  // 12,75 pt, customHeight=0 → default 15 pt
        ];
        for (row, want) in (0_u32..).zip(expected) {
            let got = layout.row_height(row);
            assert!((got - want).abs() < 1e-4, "row {row}: {got} != {want}");
        }
        let print = layout.for_print();
        for (row, want) in (0_u32..).zip(expected) {
            let got = print.row_height(row);
            assert!(
                (got - want).abs() < 1e-4,
                "print row {row}: {got} != {want}"
            );
        }
    }

    #[test]
    fn positions_accumulate_over_spans() {
        let layout = layout_of(3, 4, |content| {
            content.dims.cols.push(crate::ColWidth {
                first: 1,
                last: 1,
                width: 20.0,
                custom: true,
                hidden: false,
                best_fit: false,
            });
            content.dims.rows.push(crate::RowHeight {
                row: 1,
                height: 30.0,
                custom: true,
                hidden: false,
                outline_level: 0,
            });
        });

        assert_eq!(layout.column_width(0), 64.0);
        assert_eq!(layout.column_width(1), width_to_px(20.0));
        assert_eq!(layout.column_x(0), 0.0);
        assert_eq!(layout.column_x(1), 64.0);
        assert_eq!(layout.column_x(2), 64.0 + width_to_px(20.0));
        assert_eq!(layout.column_x(3), 64.0 + width_to_px(20.0) + 64.0);

        assert_eq!(layout.row_y(0), 0.0);
        assert_eq!(layout.row_y(1), height_to_px(15.0));
        assert_eq!(layout.row_y(2), height_to_px(15.0) + height_to_px(30.0));

        // Пустой лист всё равно даёт одну строку и столбец.
        let empty = SheetLayout::new(&sheet_with(SheetContent::default()));
        assert_eq!((empty.cols(), empty.rows()), (1, 1));
    }

    #[test]
    fn hidden_tracks_take_no_space() {
        let layout = layout_of(1, 5, |content| {
            for col in [1, 3] {
                content.dims.cols.push(crate::ColWidth {
                    first: col,
                    last: col,
                    width: 8.43,
                    custom: true,
                    hidden: true,
                    best_fit: false,
                });
            }
        });

        assert_eq!(layout.column_width(1), 0.0);
        // Столбцы 0…3 занимают 64 + 0 + 64 + 0 пикселя.
        assert_eq!(layout.column_x(2), 64.0);
        assert_eq!(layout.column_x(3), 128.0);
        assert_eq!(layout.column_x(4), 128.0);
        // Скрытый столбец не занимает места, поэтому координата в нём попадает
        // в следующий за ним.
        assert_eq!(layout.column_at(64.0), 2);
        assert_eq!(layout.column_at(0.0), 0);
    }

    #[test]
    fn lookup_is_the_inverse_of_position() {
        let layout = layout_of(12, 12, |content| {
            content.dims.cols.push(crate::ColWidth {
                first: 0,
                last: 2,
                width: 4.0,
                custom: true,
                hidden: false,
                best_fit: false,
            });
        });

        for col in 0..12 {
            let x = layout.column_x(col);
            assert_eq!(layout.column_at(x), col, "столбец {col} по x={x}");
            // Внутри столбца координата тоже даёт его номер.
            assert_eq!(layout.column_at(x + layout.column_width(col) / 2.0), col);
        }
        for row in 0..12 {
            assert_eq!(layout.row_at(layout.row_y(row)), row, "строка {row}");
        }
    }

    #[test]
    fn row_lookup_round_trips_quantized_boundaries_far_down_sheet() {
        let layout = layout_of(600, 1, |_| {});
        for row in [1, 239, 240, 288, 599] {
            let y = layout.row_y(row);
            assert_eq!(layout.row_at(y), row, "row {row}, y={y}");
        }
    }

    #[test]
    fn visible_ranges_cover_partial_cells() {
        let layout = SheetLayout::new(&grid(&[0, 1, 2], &[0, 1, 2]));

        // Окно шириной в полтора столбца: второй показан частично, но целиком.
        assert_eq!(layout.columns_in(0.0, 96.0), (0, 1));
        assert_eq!(layout.columns_in(64.0, 200.0), (1, 3));
        assert_eq!(layout.rows_in(0.0, 30.0), (0, 1));
        assert_eq!(layout.rows_in(0.0, 10_000.0).1, layout.rows() - 1);
        assert_eq!(layout.columns_in(0.0, 10_000.0).1, layout.cols() - 1);
    }

    #[test]
    fn total_size_follows_content() {
        let layout = SheetLayout::new(&grid(&[0, 4], &[0, 2]));

        // Запас в строку и столбец за используемым диапазоном.
        assert_eq!(layout.cols(), 4);
        assert_eq!(layout.rows(), 6);
        assert_eq!(layout.total_width(), 4.0 * 64.0);
        assert!((layout.total_height() - 119.962_204).abs() < 1e-4);
    }

    #[test]
    fn frozen_pane_is_just_a_pane() {
        // Раскладка о закреплении не знает: его разыгрывает тот, кто рисует.
        let mut content = SheetContent::default();
        content.view.pane = Some(Pane {
            cols: 1,
            rows: 1,
            state: crate::PaneState::Frozen,
            active: crate::PaneKind::BottomRight,
            top_left: None,
        });
        let layout = SheetLayout::new(&sheet_with(content));

        assert_eq!(layout.column_x(1), 64.0);
    }

    /// Прежний линейный `column_x` — дословно, по хранимым полосам раскладки:
    /// страж битового равенства префиксной версии. Другая группировка
    /// f32-сложений сместила бы дробные границы полос.
    fn naive_column_x(layout: &SheetLayout, col: u32) -> f32 {
        let mut x = 0.0_f32;
        let mut done = 0_u32;
        for span in &layout.spans {
            if span.first >= col {
                break;
            }
            // Пересечение полосы с `[0, col)`.
            let end = span.last.min(col - 1);
            x += to_px(span.first - done) * layout.default_col_width;
            x += to_px(end - span.first + 1) * span.width;
            done = end + 1;
        }
        x += to_px(col - done) * layout.default_col_width;
        x.max(0.0)
    }

    #[test]
    fn column_x_prefix_matches_naive_bitwise() {
        // Полосы с дробными ширинами и скрытая, умолчание — дробное:
        // перегруппировка слагаемых проявилась бы именно здесь.
        let layout = layout_of(3, 8, |content| {
            content.dims.format.default_col_width_declared = true;
            content.dims.format.default_col_width = 11.37;
            content.dims.cols.push(crate::ColWidth {
                first: 1,
                last: 1,
                width: 20.0,
                custom: true,
                hidden: false,
                best_fit: false,
            });
            content.dims.cols.push(crate::ColWidth {
                first: 3,
                last: 5,
                width: 8.43,
                custom: true,
                hidden: false,
                best_fit: false,
            });
            content.dims.cols.push(crate::ColWidth {
                first: 7,
                last: 7,
                width: 40.0,
                custom: true,
                hidden: true,
                best_fit: false,
            });
        });

        // От нуля до запаса, плюс далеко за последней полосой и крайний столбец.
        for col in (0..=layout.cols() + 2).chain([10_000, MAX_COL]) {
            assert_eq!(
                layout.column_x(col).to_bits(),
                naive_column_x(&layout, col).to_bits(),
                "столбец {col}: префикс разошёлся с линейной суммой"
            );
        }

        // Лист без полос: сплошное умолчание тоже обязано совпасть битово.
        let plain = SheetLayout::new(&grid(&[0], &[0]));
        for col in 0..=plain.cols() + 1 {
            assert_eq!(
                plain.column_x(col).to_bits(),
                naive_column_x(&plain, col).to_bits(),
                "столбец {col} без полос"
            );
        }
    }

    #[test]
    fn full_layout_covers_all_excel_addresses_without_cells() {
        let layout = SheetLayout::full(&grid(&[0], &[0]));
        assert_eq!(layout.cols(), MAX_COL + 1);
        assert_eq!(layout.rows(), MAX_ROW + 1);
        assert!(layout.column_x(MAX_COL) > 0.0);
        assert!(layout.row_y(MAX_ROW) > 0.0);
        assert_eq!(layout.column_at(layout.column_x(MAX_COL)), MAX_COL);
        assert_eq!(layout.row_at(layout.row_y(MAX_ROW)), MAX_ROW);
    }

    #[test]
    fn auto_row_heights_refit_non_custom_and_keep_custom_height() {
        let styles = crate::styles::parse(
            r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                <fonts count="1"><font><sz val="11"/><name val="Arial"/></font></fonts>
                <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
                <borders count="1"><border/></borders>
                <cellXfs count="2">
                  <xf fontId="0" fillId="0" borderId="0"/>
                  <xf fontId="0" fillId="0" borderId="0" applyAlignment="1"><alignment wrapText="1"/></xf>
                </cellXfs>
              </styleSheet>"#
                .as_bytes(),
            "xl/styles.xml",
        )
        .unwrap();
        let content = crate::worksheet::parse(
            br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                <sheetFormatPr defaultRowHeight="15"/>
                <cols><col min="1" max="1" width="6" customWidth="1"/></cols>
                <sheetData>
                  <row r="1" ht="18"><c r="A1" s="1" t="inlineStr"><is><t>alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi</t></is></c></row>
                  <row r="2" ht="50" customHeight="1"><c r="A2" s="1" t="inlineStr"><is><t>alpha beta gamma delta epsilon zeta eta theta</t></is></c></row>
                </sheetData>
              </worksheet>"#,
            PART,
            None,
        )
        .unwrap();
        let sheet = sheet_with(content);
        let book = crate::Workbook::new(
            vec![sheet],
            crate::SharedStrings::default(),
            styles,
            crate::Theme::default(),
            false,
        );
        let sheet = &book.sheets()[0];
        let mut layout = SheetLayout::new(sheet).for_print();
        assert!((layout.row_height(0) - height_to_px(15.0)).abs() < 1e-4);
        layout.apply_auto_row_heights(
            &book,
            sheet,
            &mut doc_converter_render::font::FontRegistry::new(64),
        );
        assert!(
            layout.row_height(0) > height_to_px(40.0),
            "высота строки 0: {}",
            layout.row_height(0)
        );
        assert!((layout.row_height(1) - height_to_px(50.0)).abs() < 1e-3);
    }

    #[test]
    fn preview_and_print_bases_get_same_auto_fit_row_heights() {
        let styles = crate::styles::parse(
            br#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                <fonts count="1"><font><sz val="11"/><name val="Arial"/></font></fonts>
                <fills count="1"><fill><patternFill patternType="none"/></fill></fills>
                <borders count="1"><border/></borders>
                <cellXfs count="2">
                  <xf fontId="0" fillId="0" borderId="0"/>
                  <xf fontId="0" fillId="0" borderId="0" applyAlignment="1"><alignment wrapText="1"/></xf>
                </cellXfs>
              </styleSheet>"#,
            "xl/styles.xml",
        )
        .unwrap();
        let content = crate::worksheet::parse(
            br#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
                <sheetFormatPr defaultRowHeight="15"/>
                <cols><col min="1" max="1" width="6" customWidth="1"/></cols>
                <sheetData>
                  <row r="1" ht="18"><c r="A1" s="1" t="inlineStr"><is><t>alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi</t></is></c></row>
                  <row r="2" ht="50" customHeight="1"><c r="A2" s="1" t="inlineStr"><is><t>short</t></is></c></row>
                </sheetData>
              </worksheet>"#,
            PART,
            None,
        )
        .unwrap();
        let sheet = sheet_with(content);
        let book = crate::Workbook::new(
            vec![sheet],
            crate::SharedStrings::default(),
            styles,
            crate::Theme::default(),
            false,
        );
        let sheet = &book.sheets()[0];
        let mut preview = SheetLayout::full(sheet);
        let mut print = SheetLayout::new(sheet).for_print();
        let mut f1 = doc_converter_render::font::FontRegistry::new(64);
        let mut f2 = doc_converter_render::font::FontRegistry::new(64);
        preview.apply_auto_row_heights(&book, sheet, &mut f1);
        print.apply_auto_row_heights(&book, sheet, &mut f2);
        for row in 0..2u32 {
            assert!((preview.row_height(row) - print.row_height(row)).abs() < 1e-4);
        }
        assert!(preview.row_height(0) > height_to_px(40.0));
        assert!((preview.row_height(1) - height_to_px(50.0)).abs() < 1e-3);
    }
}
