//! Сборка страниц PDF: обход ячеек листа и запись операций.
//!
//! Порядок слоёв повторяет оба «экранных» пути (Excel и `xlsx::paint`):
//! сначала заливки, поверх них рамки, поверх всего текст. Поэтому обход листа
//! идёт тремя проходами по заранее собранному списку ячеек, а не одним.
//!
//! Лист режется на страницы заранее ([`crate::pagination`]): сюда приходит
//! срез страницы и её ячейки, отсюда — только геометрия и операции.
//!
//! Диаграммы листа рисуются последним слоем — над заливками, рамками и
//! текстом; картинки лежат между текстом и диаграммами, как в `xlsx::paint`.
//!
//! Колонтитулы и водяной знак (`overlay`) рисуются здесь же: их строки несут
//! символы, которых может не быть в ячейках, и без общего зондового прохода
//! подрезка шрифтов оставила бы у них нулевые глифы.
//!
//! Ещё не перенесены настройки [`PdfOptions`], за которыми стоит заметная
//! работа: закреплённые области — следующий срез спринта.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use doc_converter_render::display_list::Color;
use doc_converter_render::font::{
    FontFaceKey, FontRegistry, DEFAULT_FONT_CACHE, DEFAULT_FONT_FAMILY, DEFAULT_FONT_ID,
};
use doc_converter_xlsx::cellref::Range as CellRange;
use doc_converter_xlsx::layout::{SheetLayout, PX_PER_POINT};
use doc_converter_xlsx::paint::{anchor_rect, display_text_edited};
use doc_converter_xlsx::{
    CellValue, Orientation, Sheet, SheetState, Span, Workbook, WorkbookImage,
};
use lopdf::Dictionary;

use crate::fonts::{EmbeddedFonts, Face};
use crate::image;
use crate::layout::{PageGeometry, RectPx};
use crate::options::{Margins, PageConfig, PageOrientation, PdfOptions};
use crate::overlay::{self, Align, OverlayMargins, PageContext, Watermark, WatermarkLayer};
use crate::pagination::{
    paginate_in_area, print_book_scale_for_area, PageSlice, PaintedCell, SheetPage,
};
use crate::pdf::content;
use crate::pdf::export;
use crate::pdf::ops::{
    ExtendedGraphicsState, ExtendedGraphicsStateId, Line, LinePoint, Op, Point, Pt, TextItem,
    TextMatrix, XObjectId,
};
use crate::pdf::session::Session;
use crate::styles::to_pdf_color;
use crate::{annot, background, border, chart, fonts, text, PdfError};

/// Цвет линий печатной сетки — тот же, что у canvas (`dl_color::GRID` в
/// `xlsx::paint`): `D9D9D9`.
const GRID_COLOR: Color = Color(0xD9_D9_D9_FF);

/// Толщина линий сетки в точках: 1 px раскладки при 96 dpi — столько же
/// кладёт canvas (`draw_grid` пишет `stroke_w: 1.0`).
const GRID_WIDTH_PT: f32 = 0.75;

/// Допуск совпадения координат, пиксели раскладки: шапка, повторяемые
/// столбцы и поток сходятся на общей границе.
const COORD_EPS: f32 = 1e-3;

/// Кегль колонтитулов, pt: умолчание диалога Excel (10 pt).
///
/// Абсолютный, без масштаба печати: колонтитул живёт в поле страницы, а не в
/// полосе набора, и при `fit_to_width` не должен ужиматься вместе с ячейками.
const STAMP_FONT_SIZE_PT: f32 = 11.0;

/// Имя `/GS` водяного знака в ресурсах документа.
///
/// Фиксировано, а не случайно: операции знака собирает и зондовый проход,
/// который идёт до начала сессии, — имя должно быть известно обеим сторонам.
const WATERMARK_GS: &str = "WatermarkAlpha";

/// Открыть лист книги и собрать PDF всеми его страницами с дополнительными
/// гарнитурами, зарегистрированными до замеров.
///
/// # Errors
/// [`PdfError::NoSuchSheet`], если индекса нет в книге; [`PdfError::Font`],
/// если байты шрифта не разобрались; [`PdfError::Io`], если приёмник
/// вернул ошибку записи.
pub fn export_with_fonts(
    book: &Workbook,
    sheet_index: usize,
    options: &PdfOptions,
    extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
) -> Result<Vec<u8>, PdfError> {
    let mut pdf = Vec::new();
    export_to_with_fonts(book, sheet_index, options, extra_fonts, &mut pdf)?;
    Ok(pdf)
}

/// Собрать PDF и писать его в приёмник страница за страницей с дополнительными
/// гарнитурами.
///
/// Частный случай [`export_book_to`] с одним листом: запись страниц общая,
/// поэтому одиночный экспорт и книга не расходятся ни пагинацией, ни
/// закладками. Страница живёт только до [`Session::write_page`]:
/// содержимое освобождается сразу после записи, поэтому пик не растёт с числом
/// страниц. Хвост (закладки, каталог, xref) дописывается в конце — приёмнику
/// не нужен `seek`.
///
/// # Errors
/// [`PdfError::NoSuchSheet`], если индекса нет в книге; [`PdfError::Font`],
/// если байты шрифта не разобрались; [`PdfError::Io`], если приёмник
/// вернул ошибку записи.
pub fn export_to_with_fonts<W: Write>(
    book: &Workbook,
    sheet_index: usize,
    options: &PdfOptions,
    extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
    out: &mut W,
) -> Result<(), PdfError> {
    export_book_to(book, &[sheet_index], options, extra_fonts, out)
}

/// Добавить в набор символы, которые страницы листа выводят каждым начертанием.
///
/// Зонды нужны потому, что сессия подрезает шрифты до записи первой страницы
/// ([`Session::add_font`]), а подрезка перенумеровывает глифы: символ, не
/// попавший в зонды, выведется нулевым глифом — молча. Поэтому символы
/// собираются до записи, и источник у них один — та же [`draw_page`], что
/// пойдёт в PDF: проход зондов рисует страницы и выбрасывает операции,
/// оставляя только символы. Вариант «пре-скан текста» стоил бы почти столько
/// же (перенос и клиппинг чисел всё равно считает `break_lines`), но
/// разъехался бы с `draw_page` при первой правке клиппинга или переноса;
/// вариант «полный шрифт» весил бы ~760 `КиБ` на начертание против бюджета
/// `content-dense` в 32 `КиБ`.
///
/// Замер двойной отрисовки (release, macOS, `scale-500-pages.xlsx` — 480
/// страниц): проход зондов 35 мс, экспорт целиком 162 мс против 152 мс до
/// правки (+7 %): вторая отрисовка с прогретым кэшем метрик дешевле, чем та
/// экономия, которую даёт стриминговая запись. Полные числа 50/100/500 — в
/// `docs/sprint-7/streaming-report.md` (B3).
///
/// Диаграммы зондируются наравне с текстом: их подписи — такие же символы,
/// которых в ячейках может не быть, и без них подрезка оставила бы у
/// диаграммы нулевые глифы. Раскладка при этом не считается второй раз — она
/// приходит готовой ([`chart_layouts`]).
///
/// Ключ накопления — `(семейство, Face)`, а не [`crate::pdf::ops::FontId`]:
/// зонды идут до сессии, и id шрифтов ещё не существует; обратное сопоставление
/// делают [`EmbeddedFonts::family`] и [`EmbeddedFonts::face`] по id, которые
/// painter сам построил заранее ([`EmbeddedFonts::from_families`]). Семейство в
/// ключе не даёт смешать подмножества двух гарнитур одного начертания.
///
/// Набор — параметр, а не результат: книга собирает его со всех своих листов
/// (шрифты подрезаются один раз на документ), поэтому лист добавляет в общий
/// набор свои символы, а не заводит собственный.
#[allow(clippy::too_many_arguments)] // Как у `draw_page`: связывать их структурой — прятать порядок слоёв.
fn collect_glyphs(
    glyphs: &mut BTreeMap<(String, Face), BTreeSet<char>>,
    sheet: SheetFrame<'_>,
    pages: &[SheetPage<'_>],
    geometry: &PageGeometry,
    fonts: &EmbeddedFonts,
    registry: &mut FontRegistry,
    charts: &[chart::Layout],
    options: &PdfOptions,
    first_page_no: usize,
    page_count: usize,
) {
    let base = StampBase::from_options(options);
    for (index, sheet_page) in pages.iter().enumerate() {
        let page_geom = geometry.with_page_top_px(sheet_page.slice.offset_y);
        let mut ops: Vec<Op> = Vec::new();
        // Картинки в зондовый проход не передаются: `Op::UseXobject` символов
        // не несёт, а `XObject`'ы к этому моменту уже декодированы —
        // повторное размещение стоило бы клипов впустую.
        // Колонтитулы и водяной знак рисуются наравне с ячейками: их символы
        // обязаны попасть в подрезку шрифтов.
        draw_page(
            &mut ops,
            registry,
            fonts,
            &page_geom,
            sheet,
            sheet_page,
            charts,
            &[],
            options.page.print_grid_lines,
            base.page(first_page_no + index, page_count),
        );
        // Обход команд общий с DOCX/PPTX: одна правка `WriteText` — все пути.
        let page_glyphs = export::collect_text_glyphs(&ops, |font| {
            (fonts.family(font).to_owned(), fonts.face(font))
        });
        for (key, chars) in page_glyphs {
            glyphs.entry(key).or_default().extend(chars);
        }
    }
}

/// Прямоугольник ячейки в координатах страницы: из координат листа вычитается
/// сдвиг среза ([`PageSlice::offset_x`] — по горизонтали, `offset_y` делает
/// геометрия) и прибавляется сдвиг центрирования, посчитанный пагинацией.
///
/// Сдвиг центрирования получают все ячейки страницы, и потока, и повторяемые
/// части: их прямоугольники уже приведены к началу координат страницы, поэтому
/// общий сдвиг двигает полосу набора целиком.
pub(crate) fn page_rect(rect: RectPx, slice: &PageSlice) -> RectPx {
    RectPx::new(
        rect.x - slice.offset_x + slice.center_x_px,
        rect.y + slice.center_y_px,
        rect.w,
        rect.h,
    )
}

/// Разложить диаграммы листа в прямоугольники их якорей.
///
/// Раскладка не зависит от страницы, а [`draw_page`] вызывается дважды —
/// зондами шрифтов и записью, — поэтому считается здесь один раз на лист:
/// страницы потом только переносят готовые примитивы сдвигом среза. Пустые
/// раскладки (нулевой якорь, ни одной серии) отсеиваются заранее, чтобы
/// `draw_page` не открывал клип вхолостую.
fn chart_layouts(sheet: &Sheet, layout: &SheetLayout) -> Vec<chart::Layout> {
    sheet
        .charts
        .iter()
        .filter_map(|placed| {
            let (x, y, w, h) = anchor_rect(layout, placed.anchor);
            let chart = chart::Layout::new(RectPx::new(x, y, w, h), &placed.chart);
            (!chart.is_empty()).then_some(chart)
        })
        .collect()
}

/// Размещения картинок листа по страницам: индекс тот же, что у
/// [`SheetPage`] в [`SheetPagination::pages`](crate::pagination::SheetPagination).
///
/// Якорь берётся той же геометрией, что у диаграмм ([`anchor_rect`] и
/// [`page_rect`]), а видимая часть — пересечение с полосой страницы: так же
/// нарезает картинку canvas-путь (`xlsx::paint::draw_images`), растягивая её
/// на видимый прямоугольник. Картинка с повреждённым якорем (неположительная
/// сторона или сторона за пределами страницы) пропускается.
///
/// Декодирование и регистрация отделены от размещения: `XObject`'ы — ресурсы
/// документа, и все они обязаны лечь в сессию до первой страницы
/// ([`Session::add_image`]), поэтому байты собираются одним проходом
/// ([`image::Registry::collect`] в [`prepare_book`]), а операции — другим
/// ([`image_ops`]), когда имена уже назначены. Одинаковые байты дают один
/// `XObject`: одна и та же media-часть в нескольких якорях — один объект на
/// документ.
fn image_placements<'b>(
    book: &'b Workbook,
    sheet: &Sheet,
    layout: &SheetLayout,
    page: &PageGeometry,
    pages: &[SheetPage<'_>],
) -> Vec<Vec<image::Placement<'b>>> {
    let registry: BTreeMap<u32, &WorkbookImage> = book
        .images()
        .iter()
        .map(|image| (image.id, image))
        .collect();
    let (content_width_px, content_height_px) = page.content_px();
    let mut pages_placements = Vec::with_capacity(pages.len());
    for sheet_page in pages {
        let band_top = sheet_page.slice.offset_y;
        let band_bottom = band_top + content_height_px;
        let mut placements: Vec<image::Placement<'_>> = Vec::new();
        // Порядок `Sheet.images` — порядок наложения: первые лежат ниже, и
        // `place_all` сохраняет его в операциях.
        for placed in &sheet.images {
            let Some(image_id) = placed.image_id else {
                continue;
            };
            let Some(media) = registry.get(&image_id) else {
                continue;
            };
            let (x, y, w, h) = anchor_rect(layout, placed.anchor);
            let band_left = sheet_page.slice.offset_x;
            let band_right = band_left + content_width_px;
            let top = y.max(band_top);
            let bottom = (y + h).min(band_bottom);
            let left = x.max(band_left);
            let right = (x + w).min(band_right);
            if bottom <= top || right <= left {
                continue;
            }
            let visible = RectPx::new(
                left - sheet_page.slice.offset_x + sheet_page.slice.center_x_px,
                top + sheet_page.slice.center_y_px,
                right - left,
                bottom - top,
            );
            placements.push(image::Placement {
                id: &media.media,
                mime: &media.mime,
                bytes: &media.bytes,
                rect: page.rect_to_pt(visible).to_pdf(page.height_pt()),
            });
        }
        pages_placements.push(placements);
    }
    pages_placements
}

/// Операции картинок по страницам: [`Op::UseXobject`] с именами из реестра.
///
/// Вызывается после того, как painter назначил имена `XObject`'ам
/// ([`image::Registry::assign`]): до этого [`image::place_all`] отметил бы
/// каждую картинку пропуском «не зарегистрирована».
fn image_ops(registry: &image::Registry, placements: &[Vec<image::Placement<'_>>]) -> Vec<Vec<Op>> {
    placements
        .iter()
        .map(|page| image::place_all(registry, page).ops)
        .collect()
}

/// Линии печатной сетки: по рёбрам ячеек области печати.
///
/// Геометрия — эталон canvas-пути (`xlsx::paint::draw_grid`): рёбра столбцов и
/// строк раскладки, включая замыкающие рёбра последней строки и последнего
/// столбца. Источник решения при этом другой: canvas смотрит на экранную
/// настройку `view.show_grid_lines`, PDF — на печатную
/// [`PageConfig::print_grid_lines`](crate::PageConfig::print_grid_lines), как
/// Excel.
///
/// Линии не выходят за область содержимого: у полосы, разрезанной разрывом
/// строки, и у колонки шире страницы рёбра лежат в поле, а сетки в поле быть
/// не должно — обрезка та же, что у страницы Excel.
fn draw_grid(ops: &mut Vec<Op>, page: &PageGeometry, layout: &SheetLayout, slice: &PageSlice) {
    // Шапка и повторяемые столбцы стоят у краёв области содержимого:
    // пагинация сдвигает их прямоугольники на `slice.offset_*` — тот же сдвиг
    // снимает `page_rect` (`- offset + center`), поэтому в координатах листа
    // их края лежат на `offset` дальше от начала полосы. Пустой диапазон
    // пропускается: у него нет ни одной ячейки, а значит и рёбер.
    let mut xs: Vec<f32> = Vec::new();
    if !slice.repeat_cols.is_empty() {
        for col in slice.repeat_cols.start..=slice.repeat_cols.end {
            push_unique(&mut xs, layout.column_x(col) + slice.offset_x);
        }
    }
    if !slice.cols.is_empty() {
        for col in slice.cols.start..=slice.cols.end {
            push_unique(&mut xs, layout.column_x(col));
        }
    }
    let mut ys: Vec<f32> = Vec::new();
    if !slice.header_rows.is_empty() {
        for row in slice.header_rows.start..=slice.header_rows.end {
            push_unique(&mut ys, layout.row_y(row) + slice.offset_y);
        }
    }
    if !slice.rows.is_empty() {
        for row in slice.rows.start..=slice.rows.end {
            push_unique(&mut ys, layout.row_y(row));
        }
    }

    // Дальше координаты проходят тот же путь, что прямоугольники ячеек
    // (`page_rect` + `rect_to_pt`): сдвиг среза вычитается, центрирование
    // прибавляется. Пересчёт в точки поэтому `px_to_pt`, а не `y_px_to_pt`:
    // вертикальный сдвиг среза снят здесь, второй раз его вычитать нельзя.
    let to_page = |x: f32, center: f32, offset: f32| x - offset + center;
    let mut xs: Vec<f32> = xs
        .into_iter()
        .map(|x| to_page(x, slice.center_x_px, slice.offset_x))
        .collect();
    let mut ys: Vec<f32> = ys
        .into_iter()
        .map(|y| to_page(y, slice.center_y_px, slice.offset_y))
        .collect();

    let (content_right_px, content_bottom_px) = page.content_px();
    xs.retain(|x| (0.0..=content_right_px).contains(x));
    ys.retain(|y| (0.0..=content_bottom_px).contains(y));
    // Одиночная линия — не ребро ячейки: у среза без строк (страница с одной
    // шапкой) или без столбцов сетки нет вовсе, а огрызок в потоке — мусор.
    if xs.len() < 2 || ys.len() < 2 {
        return;
    }
    xs.sort_by(f32::total_cmp);
    ys.sort_by(f32::total_cmp);

    let x_pt = |x: f32| page.origin_x_pt() + page.px_to_pt(x);
    let y_pt = |y: f32| page.height_pt() - (page.origin_y_pt() + page.px_to_pt(y));
    let (left, right) = (x_pt(xs[0]), x_pt(xs[xs.len() - 1]));
    let (top, bottom) = (y_pt(ys[0]), y_pt(ys[ys.len() - 1]));

    // Кисть ставится один раз на всю сетку: у всех линий цвет и толщина общие.
    ops.push(Op::SetOutlineThickness {
        pt: Pt(GRID_WIDTH_PT),
    });
    ops.push(Op::SetOutlineColor {
        col: to_pdf_color(GRID_COLOR),
    });
    for y in ys {
        let y = y_pt(y);
        ops.push(segment((left, y), (right, y)));
    }
    for x in xs {
        let x = x_pt(x);
        ops.push(segment((x, top), (x, bottom)));
    }
}

/// Добавить координату, если такой ещё нет: шапка, повторяемые столбцы и поток
/// сходятся на общей границе, и линия на ней должна быть одна.
fn push_unique(coords: &mut Vec<f32>, value: f32) {
    if !coords
        .iter()
        .any(|existing| (existing - value).abs() < COORD_EPS)
    {
        coords.push(value);
    }
}

/// Отрезок по двум точкам в точках PDF (начало координат — левый нижний угол).
fn segment(from: (f32, f32), to: (f32, f32)) -> Op {
    let point = |(x, y): (f32, f32)| LinePoint {
        p: Point { x: Pt(x), y: Pt(y) },
        bezier: false,
    };
    Op::DrawLine {
        line: Line {
            points: vec![point(from), point(to)],
            is_closed: false,
        },
    }
}

/// Книга, раскладка её листа и колонтитулы: от страницы к странице не меняются.
#[derive(Clone, Copy)]
struct SheetFrame<'a> {
    book: &'a Workbook,
    /// Индекс листа в книге: по нему painter сверяет правки интерфейса.
    index: usize,
    layout: &'a SheetLayout,
    /// Сырые строки колонтитулов листа (коды Excel, см. [`sheet_overlay`]).
    header: &'a str,
    footer: &'a str,
}

/// Полоса (и печатная область, если задана) в локальных координатах страницы,
/// за пределы которой заливки и рамки ячеек не выводятся; `None` — без предела.
fn cell_paint_limit_rect(sheet: SheetFrame<'_>, sheet_page: &SheetPage<'_>) -> Option<RectPx> {
    let cols = &sheet_page.slice.cols;
    if cols.is_empty() || !sheet_page.slice.repeat_cols.is_empty() {
        return None;
    }
    let x0 = sheet.layout.column_x(cols.start);
    let w = (sheet.layout.column_x(cols.end) - x0).max(0.0);
    let has_area = sheet
        .book
        .sheets()
        .get(sheet.index)
        .is_some_and(|s| !s.print.print_areas.is_empty());
    let (y0, y1) = if has_area {
        let r0 = sheet_page
            .slice
            .header_rows
            .start
            .min(sheet_page.slice.rows.start);
        let r1 = sheet_page
            .slice
            .rows
            .end
            .max(sheet_page.slice.header_rows.end);
        (sheet.layout.row_y(r0), sheet.layout.row_y(r1))
    } else {
        (0.0, sheet.layout.row_y(sheet.layout.rows()))
    };
    Some(page_rect(
        RectPx::new(x0, y0, w, (y1 - y0).max(0.0)),
        &sheet_page.slice,
    ))
}

/// Пересечение двух прямоугольников в одних координатах; пустое пересечение — `None`.
fn intersect_px(a: RectPx, b: RectPx) -> Option<RectPx> {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    (right > left && bottom > top).then_some(RectPx::new(left, top, right - left, bottom - top))
}

/// Записать ячейки страницы в её операции.
///
/// Начертание выбирается по стилю ячейки, но лишь для записи текста: кегль и
/// перенос считает regular, как canvas-путь.
///
/// Прямоугольники ячеек приходят в координатах листа, поэтому сдвиг полосы
/// столбцов вычитается здесь: у [`PageGeometry`] сдвига по горизонтали нет, а по
/// вертикали его делает `with_page_top_px`.
// Восемь параметров: слои страницы зависят и от книги, и от геометрии, и от
// шрифтов — связывать их структурой ради порога clippy значит прятать порядок
// слоёв, который здесь и читается.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_lines)] // отрисовка страницы: заливки, рамки и текст ячеек одним проходом
fn draw_page(
    ops: &mut Vec<Op>,
    registry: &mut FontRegistry,
    fonts: &EmbeddedFonts,
    page: &PageGeometry,
    sheet: SheetFrame<'_>,
    sheet_page: &SheetPage<'_>,
    charts: &[chart::Layout],
    images: &[Op],
    print_grid_lines: bool,
    stamp: PageStamp<'_>,
) {
    // Водяной знак «под содержимым» — раньше всего остального: ячейки,
    // картинки и диаграммы обязаны лечь поверх него.
    if let Some(watermark) = stamp.watermark {
        if watermark.layer == WatermarkLayer::Under {
            draw_watermark(ops, fonts, page, watermark);
        }
    }
    // Сетка — под всем содержимым: заливка и рамка её перекрывают, как в Excel.
    if print_grid_lines {
        draw_grid(ops, page, sheet.layout, &sheet_page.slice);
    }
    let book = sheet.book;
    let on_page = |painted: &PaintedCell<'_>| page_rect(painted.rect, &sheet_page.slice);
    // Заливки и рамки не выходят за правый край полосы столбцов страницы (и за
    // строки среза при печати по `_xlnm.Print_Area`): следующая полоса печатает
    // объединения, а в правом поле страницы не рисуются линии соседних
    // полос. Координаты ограничиваем локально, не меняя `painted.rect` и не
    // вводя лишних PDF clip-областей (клип текста ставится ниже, только когда
    // видимая строка реально пересекает край полосы).
    let limit_clip = cell_paint_limit_rect(sheet, sheet_page);
    let paint_rect = |painted: &PaintedCell<'_>| {
        let r = on_page(painted);
        limit_clip.map_or(Some(r), |c| intersect_px(r, c))
    };
    for painted in &sheet_page.cells {
        if let (Some(color), Some(cr)) = (painted.style.fill, paint_rect(painted)) {
            background::fill_rect(ops, page.rect_to_pt(cr), page.height_pt(), color);
        }
    }
    let limit_clip_pt = limit_clip.map(|c| page.rect_to_pt(c));
    for painted in &sheet_page.cells {
        if border::is_visible(&painted.style.border) {
            border::draw_border_clipped(
                ops,
                page.rect_to_pt(on_page(painted)),
                limit_clip_pt,
                page.height_pt(),
                &painted.style.border,
                book.theme(),
            );
        }
    }
    for painted in &sheet_page.cells {
        let cell = painted.cell;
        let Some((mut value, edited)) = display_text_edited(
            book,
            sheet.index,
            painted.at,
            cell,
            painted.style.number_format,
        ) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let rect = on_page(painted);
        if !edited && matches!(cell.value, CellValue::Number(_)) {
            // Замер — при 100 %, как и перенос в `draw_cell_text`: масштаб
            // печати к единицам замера не относится. Правка — текст: ширину
            // чисел ей не меряют.
            let size_px = painted.style.font_size_pt * PX_PER_POINT;
            value = text::clip_number(
                value,
                size_px,
                text::inner_width_px(rect),
                painted.style.family.as_deref(),
                FontFaceKey::of(painted.style.bold, painted.style.italic),
                registry,
            );
        }
        let drawable_family = registry.drawable_family(painted.style.family.as_deref());
        let value = text::displayed_text(&value);
        let text_rect = page_rect(painted.text_rect, &sheet_page.slice);
        let clip = if painted.text_overflow {
            let (content_w, content_h) = page.content_px();
            let left = text_rect.x.max(sheet_page.slice.center_x_px);
            let top = text_rect.y.max(sheet_page.slice.center_y_px);
            let right = (text_rect.x + text_rect.w).min(sheet_page.slice.center_x_px + content_w);
            let bottom = (text_rect.y + text_rect.h).min(sheet_page.slice.center_y_px + content_h);
            (right > left && bottom > top).then_some(RectPx::new(
                left,
                top,
                right - left,
                bottom - top,
            ))
        } else {
            None
        };
        let clip = match (clip, limit_clip) {
            (Some(a), Some(b)) => intersect_px(a, b),
            (Some(a), None) => Some(a),
            // Непереполненный текст тоже ограничен полосой колонок слева-направо:
            // длинный баннер в mergeCell иначе доходит до правого поля листа.
            (None, band) => band,
        };
        text::draw_cell_text(
            ops,
            registry,
            fonts.id_for(
                drawable_family,
                Face::of(painted.style.bold, painted.style.italic),
            ),
            page,
            value,
            &painted.style,
            text_rect,
            clip,
        );
    }
    // Картинки лежат поверх текста и под диаграммами — порядок canvas-пути
    // (`xlsx::paint::draw_images` вызывается между текстом и диаграммами).
    ops.extend_from_slice(images);
    draw_charts(ops, registry, fonts, page, sheet_page, charts);
    if let Some(watermark) = stamp.watermark {
        if watermark.layer == WatermarkLayer::Over {
            draw_watermark(ops, fonts, page, watermark);
        }
    }
    // Колонтитулы последними: они живут в поле страницы и рисуются поверх
    // всего, как в Excel.
    draw_header_footer(ops, registry, fonts, page, sheet, stamp);
}

/// Номер страницы и общие для документа части колонтитула — всё, что
/// [`draw_page`] нужно знать о месте страницы в документе.
#[derive(Clone, Copy)]
struct PageStamp<'a> {
    /// Номер страницы в документе, с 1 (код `&P`).
    page_no: usize,
    /// Всего страниц документа (код `&N`).
    page_count: usize,
    margins: OverlayMargins,
    /// `None` — водяного знака нет.
    watermark: Option<&'a Watermark>,
}

/// Части колонтитула, не зависящие от страницы: поля и водяной знак.
#[derive(Clone, Copy)]
struct StampBase<'a> {
    margins: OverlayMargins,
    watermark: Option<&'a Watermark>,
}

impl<'a> StampBase<'a> {
    fn from_options(options: &'a PdfOptions) -> Self {
        // Колонтитул живёт в поле страницы; поля листа, если их не задал
        // вызывающий, здесь не читаются — полоса колонтитула общая на
        // документ, а поля листов книги разные.
        let margins = options.page.margins.unwrap_or_default();
        Self {
            margins: OverlayMargins::from_mm(
                margins.top_mm,
                margins.right_mm,
                margins.bottom_mm,
                margins.left_mm,
            ),
            watermark: options.overlay.watermark.as_ref(),
        }
    }

    /// Страница с её номером; нумерация сквозная по документу — как у Excel.
    fn page(&self, page_no: usize, page_count: usize) -> PageStamp<'a> {
        PageStamp {
            page_no,
            page_count,
            margins: self.margins,
            watermark: self.watermark,
        }
    }
}

/// Колонтитулы листа: заданные в [`PdfOptions::overlay`] перебивают книжные
/// (`PrintSettings::odd_header`/`odd_footer`), пустая настройка берёт книжную.
///
/// `&P`/`&N` здесь ещё не разворачиваются: номера страниц известны только
/// после пагинации, и подстановку делает [`draw_header_footer`] на каждой
/// странице.
fn sheet_overlay<'a>(options: &'a PdfOptions, sheet: &'a Sheet) -> (&'a str, &'a str) {
    let header = if options.overlay.header.is_empty() {
        sheet.print.odd_header.as_deref().unwrap_or_default()
    } else {
        options.overlay.header.as_str()
    };
    let footer = if options.overlay.footer.is_empty() {
        sheet.print.odd_footer.as_deref().unwrap_or_default()
    } else {
        options.overlay.footer.as_str()
    };
    (header, footer)
}

/// Верхний и нижний колонтитулы страницы: три секции Excel в поле между краем
/// страницы и областью содержимого.
///
/// Строки приходят сырыми; `&P`/`&N` разворачиваются здесь, когда номер
/// страницы и их общее число уже известны.
fn draw_header_footer(
    ops: &mut Vec<Op>,
    registry: &mut FontRegistry,
    fonts: &EmbeddedFonts,
    page: &PageGeometry,
    sheet: SheetFrame<'_>,
    stamp: PageStamp<'_>,
) {
    const PT_PER_MM: f32 = 72.0 / 25.4;
    let ctx = PageContext::new(stamp.page_no, stamp.page_count);
    let print = sheet.book.sheets().get(sheet.index).map(|s| &s.print);
    let margins = print.and_then(|p| p.margins).map_or(stamp.margins, |m| {
        OverlayMargins::from_mm(m.top_mm, m.right_mm, m.bottom_mm, m.left_mm)
    });
    // По умолчанию колонтитул печатается основным шрифтом книги (в ECMA — шрифт
    // стиля Normal; у наших книг это font 0, Calibri 11 pt → Carlito 11 pt).
    let font_size_pt = sheet
        .book
        .styles()
        .font(0)
        .map_or(STAMP_FONT_SIZE_PT, |f| f.size);
    let size_px = font_size_pt * PX_PER_POINT;
    // Колонтитул рисуется шрифтом `DEFAULT_FONT_FAMILY` (Carlito regular):
    // метрики вертикального положения и ширины обязаны меряться тем же лицом,
    // а не лицом по умолчанию `DEFAULT_FONT_ID`.
    let stamp_face = registry.resolve_family(Some(DEFAULT_FONT_FAMILY));
    let (typo_asc, typo_desc) =
        registry.typo_line_metrics_face(stamp_face, FontFaceKey::REGULAR, size_px);
    let ascent_pt = typo_asc / PX_PER_POINT;
    let descent_pt = (-typo_desc).max(0.0) / PX_PER_POINT;
    // Базовая линия колонтитула привязана к его отступу `<pageMargins header/footer>`
    // (дефолт схемы — 0,3 дюйма = 7,62 мм), а не к внутреннему полю страницы:
    // верхний на `header_margin + ascent` ниже верха страницы, нижний на
    // `footer_margin + descent` выше низа. Так печатает LibreOffice.
    let header_baseline_y = page.height_pt()
        - (print.and_then(|p| p.header_mm).unwrap_or(7.62) * PT_PER_MM + ascent_pt);
    let footer_baseline_y =
        print.and_then(|p| p.footer_mm).unwrap_or(7.62) * PT_PER_MM + descent_pt;
    let blocks = [
        (
            overlay::parse_header_footer(sheet.header, ctx),
            overlay::header_band(page.width_pt(), page.height_pt(), margins),
            header_baseline_y,
        ),
        (
            overlay::parse_header_footer(sheet.footer, ctx),
            overlay::footer_band(page.width_pt(), margins),
            footer_baseline_y,
        ),
    ];
    for (parts, band, baseline_y) in blocks {
        for (align, text) in [
            (Align::Left, &parts.left),
            (Align::Center, &parts.center),
            (Align::Right, &parts.right),
        ] {
            if text.is_empty() {
                continue;
            }
            draw_stamp_text(
                ops,
                registry,
                fonts,
                text,
                band,
                align,
                baseline_y,
                font_size_pt,
                stamp_face,
            );
        }
    }
}

/// Секция колонтитула: выравнивание по полосе и базовая линия кегля.
#[allow(clippy::too_many_arguments)]
fn draw_stamp_text(
    ops: &mut Vec<Op>,
    registry: &mut FontRegistry,
    fonts: &EmbeddedFonts,
    text: &str,
    band: overlay::Band,
    align: Align,
    y: f32,
    font_size_pt: f32,
    stamp_face: doc_converter_render::font::FontId,
) {
    let width_pt = stamp_text_width_pt(registry, text, font_size_pt, stamp_face);
    let x = overlay::anchor_x(band, align, width_pt);
    let font = fonts.id(Face::Regular).clone();
    ops.push(Op::SetFillColor {
        col: to_pdf_color(Color::BLACK),
    });
    ops.push(Op::StartTextSection);
    ops.push(Op::SetTextCursor {
        pos: Point { x: Pt(x), y: Pt(y) },
    });
    ops.push(Op::SetFontSize {
        size: Pt(font_size_pt),
        font: font.clone(),
    });
    ops.push(Op::WriteText {
        items: vec![TextItem::Text(text.to_owned())],
        font,
    });
    ops.push(Op::EndTextSection);
}

/// Ширина строки колонтитула в точках — метриками того же regular-шрифта, что
/// рисуется.
///
/// У `overlay` метрик нет, и [`overlay::estimate_text_width`] оценивает ширину
/// средним глифом; painter считает точнее — от ширины зависит выравнивание
/// центральной и правой секций.
fn stamp_text_width_pt(
    registry: &mut FontRegistry,
    text: &str,
    font_size_pt: f32,
    stamp_face: doc_converter_render::font::FontId,
) -> f32 {
    let size_px = font_size_pt * PX_PER_POINT;
    doc_converter_render::text_measure::measure_text_face(
        registry,
        stamp_face,
        FontFaceKey::REGULAR,
        size_px,
        text,
    ) / PX_PER_POINT
}

/// Водяной знак: текст под углом, по центру страницы.
///
/// Прозрачность — только через `/GS`: сплошная заливка `opacity` не выражает,
/// а ресурс зарегистрирован до начала записи ([`watermark_gs_id`]).
fn draw_watermark(
    ops: &mut Vec<Op>,
    fonts: &EmbeddedFonts,
    page: &PageGeometry,
    watermark: &Watermark,
) {
    let Some(draw) = overlay::watermark_draw(page.width_pt(), page.height_pt(), watermark) else {
        return;
    };
    let font = fonts.id(Face::Regular).clone();
    ops.push(Op::SaveGraphicsState);
    if overlay::needs_extgstate(draw.opacity) {
        ops.push(Op::LoadGraphicsState {
            gs: watermark_gs_id(),
        });
    }
    ops.push(Op::SetFillColor {
        col: to_pdf_color(Color::BLACK),
    });
    ops.push(Op::StartTextSection);
    ops.push(Op::SetTextMatrix {
        matrix: TextMatrix::Raw(draw.matrix),
    });
    ops.push(Op::SetFontSize {
        size: Pt(draw.font_size_pt),
        font: font.clone(),
    });
    ops.push(Op::WriteText {
        items: vec![TextItem::Text(draw.text)],
        font,
    });
    ops.push(Op::EndTextSection);
    ops.push(Op::RestoreGraphicsState);
}

/// Идентификатор `/GS` водяного знака в ресурсах документа.
fn watermark_gs_id() -> ExtendedGraphicsStateId {
    ExtendedGraphicsStateId(WATERMARK_GS.to_owned())
}

/// Диаграммы страницы — поверх остальных слоёв.
///
/// Диаграмма не делится по строкам, как ячейка: каждый якорь лежит на всех
/// страницах целиком, а видимую часть задаёт клип — пересечение якоря с
/// областью содержимого страницы. Так диаграмма на границе страниц режется
/// между ними, а не оставляет след в поле. По горизонтали клипа нет: лист по
/// столбцам не делится (Спринт 7), и ячейки в правое поле не режутся —
/// диаграмма следует тому же правилу.
fn draw_charts(
    ops: &mut Vec<Op>,
    registry: &mut FontRegistry,
    fonts: &EmbeddedFonts,
    page: &PageGeometry,
    sheet_page: &SheetPage<'_>,
    charts: &[chart::Layout],
) {
    if charts.is_empty() {
        return;
    }
    let (content_width_px, content_height_px) = page.content_px();
    let band_top = sheet_page.slice.offset_y;
    let band_bottom = band_top + content_height_px;
    let band_left = sheet_page.slice.offset_x;
    let band_right = band_left + content_width_px;
    for placed in charts {
        let rect = placed.rect();
        let clip_top = rect.y.max(band_top);
        let clip_bottom = (rect.y + rect.h).min(band_bottom);
        let clip_left = rect.x.max(band_left);
        let clip_right = (rect.x + rect.w).min(band_right);
        if clip_bottom <= clip_top || clip_right <= clip_left {
            continue;
        }
        let clip = RectPx::new(
            clip_left - sheet_page.slice.offset_x + sheet_page.slice.center_x_px,
            clip_top + sheet_page.slice.center_y_px,
            clip_right - clip_left,
            clip_bottom - clip_top,
        );
        let rect = page_rect(rect, &sheet_page.slice);
        // Кегль и начертание диаграммы задаёт `layout` в пикселях, а в PDF
        // текст идёт regular: `ChartPrim::Text` начертаний не несёт.
        chart::draw(
            ops,
            registry,
            fonts.id(Face::Regular),
            page,
            rect,
            clip,
            placed,
        );
    }
}

/// Лист, подготовленный к записи: раскладка, геометрия страниц, их срезы и
/// разложенные по якорям диаграммы.
///
/// Срезы строятся один раз и живут до конца записи: пагинация — самая дорогая
/// часть подготовки, и второй проход по тому же листу ради неё не нужен. Плата
/// — память: у книги срезы всех её листов лежат в памяти одновременно (сама
/// книга и так разобрана целиком). Одиночный экспорт срезов не копит — у него
/// лист один.
struct PreparedSheet<'a> {
    sheet: &'a Sheet,
    layout: SheetLayout,
    page: PageGeometry,
    pagination: crate::pagination::SheetPagination<'a>,
    charts: Vec<chart::Layout>,
    /// Размещения картинок по страницам: по ним [`image::Registry::collect`]
    /// декодирует уникальные части до начала сессии.
    placements: Vec<Vec<image::Placement<'a>>>,
    /// Операции картинок по страницам; пусто, пока реестр не получил имена
    /// `XObject`'ов от сессии ([`image_ops`]).
    images: Vec<Vec<Op>>,
}

/// Поля страницы, объявленные листом (`<pageMargins>`), в терминах
/// [`PageConfig`]; `None` — лист их не объявляет.
fn sheet_margins(sheet: &Sheet) -> Option<Margins> {
    sheet.print.margins.map(|margins| Margins {
        top_mm: margins.top_mm,
        right_mm: margins.right_mm,
        bottom_mm: margins.bottom_mm,
        left_mm: margins.left_mm,
    })
}

/// Сколько первых строк (столбцов) листа повторять по полосе
/// `_xlnm.Print_Titles`.
///
/// Пагинация повторяет только первые строки (столбцы) листа, а полоса из файла
/// — включительный отрезок `Span` (`$1:$2` — это `first: 0, last: 1`), поэтому
/// число берётся по её концу: `last + 1`. Полоса, начатая не с первой строки
/// (`$3:$4`), повторит и строки до неё: они и так стоят выше шапки на первой
/// странице, а пропустить названные строки было бы хуже. Excel пишет полосу от
/// начала листа практически всегда, и тогда отображение точное.
fn repeat_span(span: Option<Span>) -> usize {
    // Строк и столбцов на листе много меньше u32::MAX; приведение насыщающее,
    // как у пагинации (`repeat_count`).
    span.map_or(0, |span| {
        usize::try_from(span.last)
            .unwrap_or(usize::MAX)
            .saturating_add(1)
    })
}

/// Граница «уместить на N страниц» из листового `fitToWidth`/`fitToHeight`.
///
/// `0` по семантике Excel — «сколько потребуется», то есть границы нет;
/// отсутствующий атрибут разбор уже заменил дефолтом схемы (1).
fn fit_pages(pages: u32) -> Option<u32> {
    (pages != 0).then_some(pages)
}

/// Разрешить масштаб печати в конфиге листа: явные настройки вызывающего
/// сильнее листовых, листовые — сильнее умолчания.
///
/// Уровни сверху вниз, первое сработавшее решает:
/// 1. `fit_to_width`/`fit_to_height` вызывающего (`Some`) — как есть;
/// 2. `scale` вызывающего, если он отличается от умолчания 1.0: ручной
///    масштаб и «уместить» в Excel взаимоисключающие;
/// 3. `fitToPage` листа — его `fitToWidth`/`fitToHeight` (`0` — «сколько
///    потребуется», то есть границы нет);
/// 4. `scale` листа, если это не дефолтные 100%.
///
/// Если ничего не задано, функция не меняет конфиг: лист печатается в 100 %
/// и делится полосами столбцов и строк. Так печатают и `LibreOffice`, и Excel,
/// и пагинация сверяется с ними (оракул): подставлять «уместить по ширине»
/// за пользователя нельзя — `fitToWidth`/`fitToHeight` без `fitToPage`
/// обе стороны игнорируют, а лист, который эталон режет полосами, у нас
/// сжимался бы в одну страницу (регрессия `f16ea7b`).
///
/// Уровень 2 нужен ради явных вызывающих: интерфейс зовёт `exportPdf({})` и
/// полей не присылает вовсе, а CLI передаёт `--scale` явно.
// Сравнение с умолчанием точное: `1.0` — литерал `PageConfig::default`, а не
// результат вычислений.
#[allow(clippy::float_cmp)]
pub(crate) fn resolve_page_scale(page: &mut PageConfig, sheet: &Sheet) {
    let print = &sheet.print;
    if page.fit_to_width.is_some() || page.fit_to_height.is_some() {
        return;
    }
    if page.scale != 1.0 {
        return;
    }
    if print.fit_to_page {
        page.fit_to_width = fit_pages(print.fit_to_width);
        page.fit_to_height = fit_pages(print.fit_to_height);
        return;
    }
    if print.scale != 100 {
        // Масштаб — процент, счётчик много меньше 2^24: точности f32 хватает.
        #[allow(clippy::cast_precision_loss)]
        let scale = print.scale as f32 / 100.0;
        page.scale = scale;
    }
}

/// Подготовить лист к записи: раскладка, геометрия, срезы, диаграммы.
///
/// Масштаб считается на лист: `fit_to_width`/`fit_to_height` — настройка
/// листа, и у листов одной книги он выходит разным. Поля, ориентация,
/// повторяемые заголовки и масштаб — тоже свойства листа, и незаданные
/// вызывающим подставляются из книги (`<pageMargins>`, `<pageSetup>`,
/// `_xlnm.Print_Titles`), а если лист молчит — умолчанием
/// [`resolve_page_scale`]; остальные настройки страницы общие, поэтому
/// геометрия собирается из копии конфига с итоговым масштабом. Копия берётся
/// на каждый лист, так что печать книги даёт каждому листу его заголовки, хотя
/// [`PdfOptions::page`] у них один.
fn prepare_sheet<'a>(
    book: &'a Workbook,
    sheet_index: usize,
    options: &PdfOptions,
    area: Option<CellRange>,
    metric_registry: &mut FontRegistry,
) -> Result<PreparedSheet<'a>, PdfError> {
    let sheet = book
        .sheets()
        .get(sheet_index)
        .ok_or(PdfError::NoSuchSheet(sheet_index))?;
    // Печатные ширины столбцов Excel отличаются от экранных. Одна раскладка
    // проходит через extent, pagination и painter, поэтому границы полос,
    // ячейки и двухъячеечные anchors не расходятся между собой.
    let mut layout = SheetLayout::new(sheet).for_print();
    layout.apply_auto_row_heights(book, sheet, metric_registry);
    let mut page_cfg = options.page.clone();
    // Поля лист несёт сам (`<pageMargins>`): приложение печатает лист с ними, и
    // без этой подстановки лист уезжает от эталона на разницу полей. Заданные
    // вызывающим поля сильнее — он печатает не «как Excel», а как ему сказали.
    page_cfg.margins = page_cfg.margins.or_else(|| sheet_margins(sheet));
    // Ориентация — тоже свойство листа (`<pageSetup orientation>`), и при
    // `Auto` (умолчание) она берётся из книги: без подстановки альбомный лист
    // печатался портретом. `Orientation::Default` листа (атрибута нет) — это
    // ориентация принтера по схеме; у PDF принтера нет, и Excel такой лист
    // печатает книжно. Явные Portrait/Landscape вызывающего сильнее
    // листовых — он печатает не «как Excel», а как ему сказали. Подстановка
    // до `print_scale`: подбор «уместить по ширине» считает ширину области
    // содержимого, а у альбомной страницы она другая.
    page_cfg.orientation = match page_cfg.orientation {
        PageOrientation::Auto => match sheet.print.orientation {
            Orientation::Landscape => PageOrientation::Landscape,
            Orientation::Portrait | Orientation::Default => PageOrientation::Portrait,
        },
        explicit => explicit,
    };
    // Печатаемые заголовки лист тоже несёт сам (`_xlnm.Print_Titles` книги,
    // разбор уже перенёс их в `sheet.print`): Excel повторяет шапку на каждой
    // странице, и без этой подстановки о повторяемых строках знал бы только
    // вызывающий. Ноль у вызывающего — «не задан», а не «повторять ноль
    // строк»: настройки «повторять ничего» в файле нет (её роль играет
    // отсутствие полосы), а полоса `Span` непустая по определению, так что из
    // книги ноль прийти не может и умолчание неотличимо от «не задано».
    // Заданное вызывающим сильнее — он печатает не «как Excel», а как ему
    // сказали. Подстановка до `print_scale`: подбор «уместить по высоте»
    // считает число полос вместе с шапкой.
    if page_cfg.repeat_header_rows == 0 {
        page_cfg.repeat_header_rows = repeat_span(sheet.print.repeat_header_rows);
    }
    if page_cfg.repeat_first_columns == 0 {
        page_cfg.repeat_first_columns = repeat_span(sheet.print.repeat_first_columns);
    }
    // Масштаб — из настроек листа или умолчания, до `print_scale`: без этой
    // подстановки лист, который Excel печатает ужатым по ширине (`fitToPage`),
    // режется на страницы-полосы. Без настроек лист печатается в 100 % и
    // делится полосами столбцов, как у LO/Excel.
    resolve_page_scale(&mut page_cfg, sheet);
    // `fit_to_width` пересчитывает масштаб до сборки геометрии: от него зависят
    // и полосы, и координаты ячеек.
    page_cfg.scale = print_book_scale_for_area(&page_cfg, book, sheet, &layout, area);
    let page = PageGeometry::new(&page_cfg);
    // `page_cfg` несёт и масштаб, и повтор шапки/первых столбцов: пагинация
    // читает их одним конфигом, а геометрия — уже с итоговым масштабом.
    let pagination = paginate_in_area(book, sheet, &layout, &page, &page_cfg, area);
    let charts = chart_layouts(sheet, &layout);
    Ok(PreparedSheet {
        sheet,
        layout,
        page,
        pagination,
        charts,
        placements: Vec::new(),
        images: Vec::new(),
    })
}

/// Собрать один PDF из нескольких листов книги: листы идут подряд, каждый —
/// своими страницами, закладка ведёт на первую страницу листа.
///
/// `sheets` — индексы листов в порядке вывода; пустой срез — вся книга. Это и
/// есть «печать всей книги» Excel — один документ, а не файл на лист: закладки
/// на листы остаются навигацией по книге, а не по отдельным файлам.
/// Вызывающему, которому нужна вся книга, не приходится собирать список
/// индексов: пустой срез — обычный случай.
///
/// Индексы проверяются до первой записи: приёмник уже принял бы байты, и
/// ошибка на середине оставила бы обрезанный PDF.
///
/// Шрифты подрезаются один раз на документ ([`Session::add_font`]), поэтому
/// символы собираются со всех листов в общий набор: символ листа, не попавший в
/// зонды, вывелся бы нулевым глифом — молча.
///
/// # Errors
/// [`PdfError::NoSuchSheet`], если какого-то индекса нет в книге;
/// [`PdfError::NoSheets`], если в книге нет листов; [`PdfError::Font`], если
/// байты шрифта не разобрались; [`PdfError::Io`], если приёмник вернул
/// ошибку записи.
pub(crate) fn export_book_to<W: Write>(
    book: &Workbook,
    sheets: &[usize],
    options: &PdfOptions,
    extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
    out: &mut W,
) -> Result<(), PdfError> {
    // Регистрация до подготовки и обоих проходов отрисовки: числа, переносы,
    // метрики строк и выравнивание обязаны измеряться уже нужной гарнитурой.
    let mut metric_registry = FontRegistry::new(DEFAULT_FONT_CACHE);
    for (family, key, bytes) in extra_fonts {
        metric_registry
            .register_face(family, *key, bytes.clone())
            .map_err(|err| PdfError::Font(format!("{family}: {err}")))?;
    }
    let (mut prepared, title, mut registry) =
        prepare_book(book, sheets, options, &mut metric_registry)?;
    write_book(
        &mut prepared,
        book,
        options,
        &mut registry,
        &mut metric_registry,
        &title,
        out,
    )
}

/// Подготовить листы книги: открыть листы, посчитать заголовок документа и
/// декодировать картинки в реестр.
///
/// Пустая книга отсекается здесь же: у PDF без страниц нет каталога страниц, и
/// файл невалиден.
fn prepare_book<'a>(
    book: &'a Workbook,
    sheets: &[usize],
    options: &PdfOptions,
    metric_registry: &mut FontRegistry,
) -> Result<(Vec<PreparedSheet<'a>>, String, image::Registry), PdfError> {
    // «Вся книга» — это видимые листы: скрытые Excel и LibreOffice в печать не
    // отдают. Явно названный лист печатается, даже если он скрыт: вызывающий
    // выбрал его сам.
    let selection: Vec<usize> = if sheets.is_empty() {
        (0..book.sheets().len())
            .filter(|&index| book.sheets()[index].meta.state == SheetState::Visible)
            .collect()
    } else {
        sheets.to_vec()
    };
    let mut prepared = Vec::new();
    for index in selection {
        let sheet = book
            .sheets()
            .get(index)
            .ok_or(PdfError::NoSuchSheet(index))?;
        let areas: Vec<Option<CellRange>> = if sheet.print.print_areas.is_empty() {
            vec![None]
        } else {
            sheet.print.print_areas.iter().copied().map(Some).collect()
        };
        for area in areas {
            prepared.push(prepare_sheet(book, index, options, area, metric_registry)?);
        }
    }
    prepared.first().ok_or(PdfError::NoSheets)?;

    // Заголовок документа: заданный пользователем, иначе — имя листа, если он
    // один (так же, как в одиночном экспорте). У книги своего имени нет:
    // подставить имя первого листа значило бы выдать часть за целое.
    let title = if options.title.is_empty() {
        if let [only] = prepared.as_slice() {
            only.sheet.meta.name.clone()
        } else {
            String::new()
        }
    } else {
        options.title.clone()
    };

    // Картинки декодируются с дедупликацией по байтам до начала сессии:
    // `XObject`'ы — глобальные ресурсы, и добавить их после первой страницы
    // нельзя. Имена им раздаст сессия ([`Session::add_image`]) в порядке
    // регистрации.
    let mut registry = image::Registry::default();
    for sheet in &mut prepared {
        sheet.placements = image_placements(
            book,
            sheet.sheet,
            &sheet.layout,
            &sheet.page,
            &sheet.pagination.pages,
        );
        for page in &sheet.placements {
            registry.collect(page);
        }
    }
    Ok((prepared, title, registry))
}

/// Зарегистрировать глобальные ресурсы в сессии, собрать зонды глифов и
/// записать страницы; хвост (закладки, каталог, xref) допишет
/// [`Session::finish`] — приёмнику не нужен `seek`.
///
/// Шрифты подрезаются один раз на документ ([`Session::add_font`]), поэтому
/// символы собираются со всех листов в общий набор: символ листа, не попавший в
/// зонды, вывелся бы нулевым глифом — молча. Нумерация зондов та же, что у
/// записи: `&P`/`&N` в колонтитулах обязаны совпасть.
// Регистрация шрифтов, картинок и ExtGState — один проход «до первой страницы»,
// выносить его в функции значило бы разрывать порядок регистрации.
#[allow(clippy::too_many_lines)]
fn write_book<W: Write>(
    prepared: &mut [PreparedSheet<'_>],
    book: &Workbook,
    options: &PdfOptions,
    registry: &mut image::Registry,
    metric_registry: &mut FontRegistry,
    title: &str,
    out: &mut W,
) -> Result<(), PdfError> {
    // Семейства разрешаются тем же реестром, что и замеры. Неизвестные имена и
    // синонимы умолчания сливаются с Carlito; зарегистрированные гарнитуры
    // получают независимый набор начертаний и, ниже, независимые подмножества.
    let mut by_family: BTreeMap<String, fonts::FaceSet> = BTreeMap::new();
    for sheet in prepared.iter() {
        for (family, faces) in &sheet.pagination.families {
            let drawable = metric_registry.drawable_family(family.as_deref());
            let resolved = metric_registry.resolve_family(drawable);
            let family = if resolved == DEFAULT_FONT_ID {
                DEFAULT_FONT_FAMILY
            } else {
                drawable.unwrap_or(DEFAULT_FONT_FAMILY)
            };
            by_family
                .entry(family.to_owned())
                .or_default()
                .merge(*faces);
        }
    }
    // Умолчание всегда несёт regular: на него падают неизвестные семейства,
    // колонтитулы, водяные знаки и диаграммы.
    by_family
        .entry(DEFAULT_FONT_FAMILY.to_owned())
        .or_default()
        .insert(Face::Regular);
    let families: Vec<(String, fonts::FaceSet)> = by_family.into_iter().collect();
    // Имена шрифтов («F0», «F1», …) строятся до сессии, но тем же порядком
    // семейств и начертаний, каким их зарегистрирует [`Session::add_font`]:
    // зондовый проход обязан ссылаться на шрифты, которых ещё нет.
    let embedded = EmbeddedFonts::from_families(&families);

    let page_count: usize = prepared
        .iter()
        .map(|sheet| sheet.pagination.pages.len())
        .sum();
    let mut glyphs: BTreeMap<(String, Face), BTreeSet<char>> = BTreeMap::new();
    // Нумерация зондов та же, что у записи: `&P`/`&N` в колонтитулах обязаны
    // совпасть, иначе подрезанный шрифт не покроет символы реальной страницы.
    let mut first_page_no = 1;
    for sheet in prepared.iter() {
        let (header, footer) = sheet_overlay(options, sheet.sheet);
        collect_glyphs(
            &mut glyphs,
            SheetFrame {
                book,
                index: book.sheet_index(sheet.sheet).unwrap_or(usize::MAX),
                layout: &sheet.layout,
                header,
                footer,
            },
            &sheet.pagination.pages,
            &sheet.page,
            &embedded,
            metric_registry,
            &sheet.charts,
            options,
            first_page_no,
            page_count,
        );
        first_page_no += sheet.pagination.pages.len();
    }

    let mut session = Session::begin(out, page_count, options.compress)?;
    session.set_title(title);

    // Шрифты регистрируются в порядке `ordered_faces`, которым EmbeddedFonts
    // уже раздал имена. У дополнительного семейства один файл на все начертания;
    // у Carlito остаются четыре штатных файла.
    for (family, face) in embedded.ordered_faces() {
        // Умолчание без замены — штатные файлы Carlito (у начертаний свои
        // файлы); замена (`register_family("Carlito", …)` или алиас `Calibri`)
        // берётся из реестра лицом того же начертания, как и прочие
        // дополнительные семейства. Иначе метрики уже считались по замене,
        // а в PDF попали бы другие глифы.
        let bytes = if family.eq_ignore_ascii_case(DEFAULT_FONT_FAMILY)
            && !metric_registry.default_replaced()
        {
            face.bytes()
        } else {
            metric_registry
                .family_face_bytes(family, face.key())
                .unwrap_or_else(|| face.bytes())
        };
        let used = glyphs
            .get(&(family.to_owned(), face))
            .cloned()
            .unwrap_or_default();
        let name = session.add_font_with_symbol(
            bytes,
            &used,
            doc_converter_render::font::is_symbol_font_family(family),
        )?;
        debug_assert_eq!(
            name,
            embedded.id_for(Some(family), face).0,
            "сессия раздала имя шрифта не в том порядке, что EmbeddedFonts"
        );
    }

    // Прозрачность водяного знака — только через extended graphics state:
    // ресурс обязан лечь в документ до первой страницы, имя фиксировано
    // константой, а операции знака (в том числе в зондах) на него ссылаются.
    if let Some(watermark) = options.overlay.watermark.as_ref() {
        if overlay::needs_extgstate(watermark.opacity) && !watermark.text.trim().is_empty() {
            let alpha = overlay::clamp_opacity(watermark.opacity);
            let state = ExtendedGraphicsState {
                current_stroke_alpha: alpha,
                current_fill_alpha: alpha,
            };
            let mut dict = Dictionary::new();
            dict.set("Type", "ExtGState");
            dict.set("CA", state.current_stroke_alpha);
            dict.set("ca", state.current_fill_alpha);
            session.add_graphics_state(WATERMARK_GS, dict)?;
        }
    }

    // Картинки — по той же причине: `Op::UseXobject` переводится по именам
    // `XObject`'ов, и объекты должны лежать в ресурсах до первой страницы.
    // Имена собираются отдельным проходом: `add_image` занимает сессию, а
    // `registry.decoded` — реестр, и `assign` требует реестр изменяемым.
    let names: Vec<String> = registry
        .decoded()
        .iter()
        .map(|decoded| session.add_image(decoded))
        .collect::<Result<_, _>>()?;
    for (index, name) in names.into_iter().enumerate() {
        registry.assign(index, XObjectId(name));
    }
    for sheet in prepared.iter_mut() {
        sheet.images = image_ops(registry, &sheet.placements);
    }

    // Закладки — на лист, и ведут на его первую страницу. Копятся до `finish`:
    // сессия пишет `/Outlines` в хвосте, где каталог ещё не записан.
    if options.bookmarks {
        let spans: Vec<annot::SheetSpan<'_>> = prepared
            .iter()
            .map(|sheet| annot::SheetSpan {
                name: &sheet.sheet.meta.name,
                pages: sheet.pagination.pages.len(),
            })
            .collect();
        let mut page = 0;
        let entries: Vec<(String, usize)> = spans
            .iter()
            .map(|span| {
                let entry = (span.name.to_owned(), page);
                page += span.pages;
                entry
            })
            .collect();
        session.set_outline(&entries)?;
    }

    write_pages(
        &mut session,
        prepared,
        book,
        &embedded,
        metric_registry,
        options,
    )?;
    session.finish()?;
    Ok(())
}

/// Записать страницы подготовленных листов в порядке вывода: лист за листом,
/// страница за страницей.
///
/// `#[allow]`: семь параметров — это состояние записи (сессия, шрифты, кэш
/// метрик), книга и настройки; связывать их структурой значило бы прятать
/// порядок обхода листов.
#[allow(clippy::too_many_arguments)]
fn write_pages<W: Write>(
    session: &mut Session<'_, W>,
    prepared: &[PreparedSheet<'_>],
    book: &Workbook,
    fonts: &EmbeddedFonts,
    registry: &mut FontRegistry,
    options: &PdfOptions,
) -> Result<(), PdfError> {
    let page_count: usize = prepared
        .iter()
        .map(|sheet| sheet.pagination.pages.len())
        .sum();
    let base = StampBase::from_options(options);
    // Нумерация сквозная по документу: `&P` считает страницы книги целиком, а
    // не листа — так же нумерует их Excel при печати всей книги.
    let mut page_no = 0;
    for sheet in prepared {
        let (header, footer) = sheet_overlay(options, sheet.sheet);
        let frame = SheetFrame {
            book,
            index: book.sheet_index(sheet.sheet).unwrap_or(usize::MAX),
            layout: &sheet.layout,
            header,
            footer,
        };
        // Примечания ищут свою страницу один раз на лист: `page_annotations`
        // зовётся на каждой странице, а поиск перебирает все страницы листа —
        // внутри цикла это было бы квадратом по их числу.
        let comment_placements =
            annot::comment_placements(sheet.sheet, &sheet.layout, &sheet.pagination.pages);
        for (page_index, sheet_page) in sheet.pagination.pages.iter().enumerate() {
            page_no += 1;
            let page_geom = sheet.page.with_page_top_px(sheet_page.slice.offset_y);
            // `image_ops` строит по элементу на страницу; пустой срез —
            // страховка на случай расхождения, а не рабочий режим.
            let images = sheet.images.get(page_index).map_or(&[][..], Vec::as_slice);
            let mut ops: Vec<Op> = Vec::new();
            draw_page(
                &mut ops,
                registry,
                fonts,
                &page_geom,
                frame,
                sheet_page,
                &sheet.charts,
                images,
                options.page.print_grid_lines,
                base.page(page_no, page_count),
            );
            ops.extend(annot::page_annotations(
                sheet.sheet,
                &sheet.layout,
                &sheet.pagination.pages,
                &comment_placements,
                &page_geom,
                &sheet_page.slice,
                page_index,
            ));
            // Аннотации в content stream не пишутся — они уходят словарями в
            // `/Annots` страницы; `page_ref` разрешает `/Dest` внутренних
            // ссылок в id зарезервированных сессией страниц.
            let annots: Vec<Dictionary> = ops
                .iter()
                .filter_map(|op| match op {
                    Op::Annotation { annot } => Some(annot::annotation_to_dict(annot, &|index| {
                        session.page_ref(index)
                    })),
                    _ => None,
                })
                .collect();
            ops.retain(|op| !matches!(op, Op::Annotation { .. }));
            // Карта шрифтов — та, что живёт в сессии: `translate` занимает её
            // неизменяемо и возвращает готовые байты, поэтому заимствование
            // кончается до `write_page` с его `&mut self`.
            let content = content::translate(&ops, session.prepared_fonts())?;
            session.write_page(
                content,
                [0.0, 0.0, page_geom.width_pt(), page_geom.height_pt()],
                &annots,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::PageConfig;
    use doc_converter_xlsx::{PrintSettings, SheetContent, SheetState, WorksheetMeta};

    /// Срез страницы без полос и повторов: важны только сдвиги.
    fn plain_slice() -> PageSlice {
        PageSlice {
            rows: 0..0,
            cols: 0..0,
            header_rows: 0..0,
            repeat_cols: 0..0,
            offset_y: 0.0,
            offset_x: 0.0,
            center_x_px: 0.0,
            center_y_px: 0.0,
        }
    }

    /// Раскладка листа из общей фикстуры: тесты сетки смотрят на её рёбра.
    fn layout() -> SheetLayout {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../test-fixtures/xlsx/content-mixed-types.xlsx");
        let bytes = std::fs::read(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        let book = doc_converter_xlsx::open(bytes).expect("книга открывается");
        let sheet = book.sheets().first().expect("лист есть");
        SheetLayout::new(sheet)
    }

    /// Отрезки из операций страницы: концы в точках PDF.
    fn segments(ops: &[Op]) -> Vec<((f32, f32), (f32, f32))> {
        ops.iter()
            .filter_map(|op| match op {
                Op::DrawLine { line } => {
                    let [from, to] = line.points.as_slice() else {
                        return None;
                    };
                    Some(((from.p.x.0, from.p.y.0), (to.p.x.0, to.p.y.0)))
                }
                _ => None,
            })
            .collect()
    }

    /// Шапка, повторяемые столбцы и полоса потока сходятся на общих границах:
    /// сетка page идёт по рёбрам раскладки без удвоенных линий.
    ///
    /// Срез — второй страницы листа с двумя строками шапки и первым столбцом
    /// в повторе: блоки стоят вплотную (шапка у верхнего края, повтор — у
    /// левого), поэтому рёбра на их стыке должны схлопнуться в одну линию.
    #[test]
    fn grid_merges_header_flow_and_repeat_edges() {
        let layout = layout();
        let page = PageGeometry::new(&PageConfig::default());
        let mut slice = plain_slice();
        slice.header_rows = 0..2;
        slice.repeat_cols = 0..1;
        slice.rows = 10..12;
        slice.cols = 1..3;
        slice.offset_y = layout.row_y(10) - layout.row_y(2);
        slice.offset_x = layout.column_x(1) - layout.column_x(1);

        let mut ops = Vec::new();
        draw_grid(&mut ops, &page, &layout, &slice);
        let segments = segments(&ops);
        let horizontal: Vec<_> = segments
            .iter()
            .filter(|(from, to)| (from.1 - to.1).abs() < COORD_EPS)
            .collect();
        let vertical: Vec<_> = segments
            .iter()
            .filter(|(from, to)| (from.0 - to.0).abs() < COORD_EPS)
            .collect();

        // Рёбра: строки шапки 0..2 и плотно примыкающие к ним строки потока,
        // столбцы повтора 0..1 и столбцы полосы 1..3.
        let rows = [0, 1, 2, 3, 4].map(|row| layout.row_y(row));
        assert_eq!(horizontal.len(), rows.len(), "горизонтальных линий");
        let cols = [0, 1, 2, 3].map(|col| layout.column_x(col));
        assert_eq!(vertical.len(), cols.len(), "вертикальных линий");

        let y_pt = |px: f32| page.height_pt() - (page.origin_y_pt() + page.px_to_pt(px));
        let x_pt = |px: f32| page.origin_x_pt() + page.px_to_pt(px);
        // Сравниваются множества координат: у PDF начало отсчёта внизу,
        // и порядок обхода строк в точках обратен порядку строк листа.
        let mut actual: Vec<f32> = horizontal.iter().map(|(from, _)| from.1).collect();
        let mut expected: Vec<f32> = rows.iter().map(|&row| y_pt(row)).collect();
        actual.sort_by(f32::total_cmp);
        expected.sort_by(f32::total_cmp);
        for (actual, expected) in actual.iter().zip(&expected) {
            assert!(
                (actual - expected).abs() < 1e-3,
                "горизонталь {actual} pt против ребра {expected} pt"
            );
        }
        let mut actual: Vec<f32> = vertical.iter().map(|(from, _)| from.0).collect();
        let mut expected: Vec<f32> = cols.iter().map(|&col| x_pt(col)).collect();
        actual.sort_by(f32::total_cmp);
        expected.sort_by(f32::total_cmp);
        for (actual, expected) in actual.iter().zip(&expected) {
            assert!(
                (actual - expected).abs() < 1e-3,
                "вертикаль {actual} pt против ребра {expected} pt"
            );
        }

        // Линии дотягиваются до краёв сетки: последнее ребро строк (столбцов)
        // замыкает область печати.
        for (from, to) in &horizontal {
            assert!((from.0 - x_pt(cols[0])).abs() < 1e-3 && (to.0 - x_pt(cols[3])).abs() < 1e-3);
        }
        for (from, to) in &vertical {
            assert!((from.1 - y_pt(rows[0])).abs() < 1e-3 && (to.1 - y_pt(rows[4])).abs() < 1e-3);
        }
    }

    /// Лист без данных: пустой срез описывает страницу без области печати, и
    /// сетка не рисует даже вырожденных линий.
    #[test]
    fn empty_slice_draws_no_grid() {
        let mut ops = Vec::new();
        draw_grid(
            &mut ops,
            &PageGeometry::new(&PageConfig::default()),
            &layout(),
            &plain_slice(),
        );
        assert!(segments(&ops).is_empty(), "на пустом срезе линий нет");
    }

    /// Центрирование сдвигает прямоугольник в точках: 96 px раскладки при 100%
    /// — это 72 pt, значит половинный сдвиг в 48 px — 36 pt.
    #[test]
    fn centering_shifts_cell_rect_in_points() {
        let page = PageGeometry::new(&PageConfig::default());
        let rect = RectPx::new(0.0, 0.0, 96.0, 96.0);
        let plain = page.rect_to_pt(page_rect(rect, &plain_slice()));

        let mut slice = plain_slice();
        slice.center_x_px = 48.0;
        slice.center_y_px = 48.0;
        let centered = page.rect_to_pt(page_rect(rect, &slice));

        let dx = centered.x - plain.x;
        let dy = centered.y - plain.y;
        assert!((dx - 36.0).abs() < 1e-3, "сдвиг по x: {dx} pt");
        assert!((dy - 36.0).abs() < 1e-3, "сдвиг по y: {dy} pt");
    }

    /// Срез вычитается до центрирования: сдвиг возвращает ячейку к левому краю
    /// полосы, и лишь потом она уезжает к середине страницы.
    #[test]
    fn slice_offset_is_subtracted_before_centering() {
        let mut slice = plain_slice();
        slice.offset_x = 40.0;
        slice.center_x_px = 25.0;
        slice.center_y_px = 5.0;

        let shifted = page_rect(RectPx::new(100.0, 200.0, 30.0, 10.0), &slice);
        assert_eq!(shifted, RectPx::new(85.0, 205.0, 30.0, 10.0));
    }

    /// Лист с заданными настройками печати; ячейки `resolve_page_scale` не
    /// читает, поэтому они не нужны.
    fn sheet_with(print: PrintSettings) -> Sheet {
        Sheet::new(
            WorksheetMeta {
                name: "Лист1".into(),
                part: "xl/worksheets/sheet1.xml".into(),
                state: SheetState::Visible,
            },
            SheetContent {
                print,
                ..SheetContent::default()
            },
        )
    }

    /// Без явных настроек `resolve_page_scale` не меняет конфиг: лист остаётся
    /// в 100 % без границ «уместить», и пагинация делит его полосами столбцов
    /// и строк, как печатают `LibreOffice` и Excel.
    #[test]
    fn nothing_set_keeps_full_scale() {
        let mut page = PageConfig::default();
        resolve_page_scale(&mut page, &sheet_with(PrintSettings::default()));
        assert_eq!(page.scale.to_bits(), 1.0_f32.to_bits());
        assert_eq!(page.fit_to_width, None);
        assert_eq!(page.fit_to_height, None);
    }

    /// `fitToWidth`/`fitToHeight` без `<pageSetUpPr fitToPage>` игнорируются,
    /// как у LO и Excel: подстановка «уместить по ширине» — регрессия `f16ea7b`.
    #[test]
    fn fit_attrs_without_fit_to_page_are_ignored() {
        let print = PrintSettings {
            fit_to_page: false,
            fit_to_width: 1,
            fit_to_height: 1,
            ..PrintSettings::default()
        };
        let mut page = PageConfig::default();
        resolve_page_scale(&mut page, &sheet_with(print));
        assert_eq!(page.scale.to_bits(), 1.0_f32.to_bits());
        assert_eq!(page.fit_to_width, None);
        assert_eq!(page.fit_to_height, None);
    }

    /// `fitToPage` листа применяется: границы «уместить» из `fitToWidth`/
    /// `fitToHeight`, `0` — «сколько потребуется», то есть границы нет.
    #[test]
    fn sheet_fit_to_page_applies() {
        let print = PrintSettings {
            fit_to_page: true,
            fit_to_width: 2,
            fit_to_height: 0,
            ..PrintSettings::default()
        };
        let mut page = PageConfig::default();
        resolve_page_scale(&mut page, &sheet_with(print));
        assert_eq!(page.fit_to_width, Some(2));
        assert_eq!(page.fit_to_height, None);
    }

    /// `scale` листа применяется при отсутствии `fitToPage` (уровень 4).
    #[test]
    fn sheet_scale_applies_without_fit_to_page() {
        let print = PrintSettings {
            scale: 50,
            ..PrintSettings::default()
        };
        let mut page = PageConfig::default();
        resolve_page_scale(&mut page, &sheet_with(print));
        assert_eq!(page.scale.to_bits(), 0.5_f32.to_bits());
    }

    /// Явный `fit_to_width` вызывающего сильнее листового `fitToPage`
    /// (уровень 1 сильнее уровня 3).
    #[test]
    fn caller_fit_beats_sheet_fit_to_page() {
        let print = PrintSettings {
            fit_to_page: true,
            fit_to_width: 1,
            fit_to_height: 0,
            ..PrintSettings::default()
        };
        let mut page = PageConfig {
            fit_to_width: Some(3),
            ..PageConfig::default()
        };
        resolve_page_scale(&mut page, &sheet_with(print));
        assert_eq!(page.fit_to_width, Some(3));
        assert_eq!(page.fit_to_height, None);
    }

    /// Явный масштаб вызывающего сильнее листового `scale` (уровень 2 сильнее
    /// уровня 4).
    #[test]
    fn caller_scale_beats_sheet_scale() {
        let print = PrintSettings {
            scale: 50,
            ..PrintSettings::default()
        };
        let mut page = PageConfig {
            scale: 0.25,
            ..PageConfig::default()
        };
        resolve_page_scale(&mut page, &sheet_with(print));
        assert_eq!(page.scale.to_bits(), 0.25_f32.to_bits());
    }
}
