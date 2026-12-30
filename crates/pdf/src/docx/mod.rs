//! PDF-экспорт DOCX: страницы готовой раскладки в точки PDF.
//!
//! Раскладка приходит целиком от `doc-converter-docx`
//! ([`doc_converter_docx::layout::layout_document`]): движок уже разбил абзацы
//! на строки и по страницам, а координаты отдал в пикселях при 96 dpi от
//! левого верхнего угла страницы. Здесь они переводятся в точки той же
//! геометрией, что и лист XLSX ([`PageGeometry`]): вторая конвенция пересчёта
//! разошлась бы с первой на первой же правке.
//!
//! Шрифт по умолчанию — Carlito из `doc-converter-render`, тот же, которым
//! раскладка мерила текст, поэтому точки переноса в PDF совпадают с
//! canvas-путём по построению (ADR-0005). Дополнительные гарнитуры вызывающий
//! регистрирует байтами (`extra_fonts`): раскладка меряет строку уже этим
//! семейством, и [`LayoutItem::Paragraph::font_family`] несёт его имя — по
//! нему запись выбирает встроенную программу. Незарегистрированная гарнитура
//! мерилась умолчанием, поэтому и рисуется умолчанием: своей программы она не
//! получает, иначе PDF разошёлся бы с измеренной шириной — так же решает и
//! canvas-путь (`doc_converter_docx::render`).

mod floats;
mod images;
mod tables;

use std::collections::{BTreeMap, BTreeSet};

use doc_converter_core::NodeId;

use doc_converter_core::units::MM_PER_PX;
use doc_converter_docx::layout::cascade::{resolve_paragraph, StyleCache};
use doc_converter_docx::layout::{
    half_points_to_px, LayoutItem, Page, PageChrome, PageLayout, Rect,
};
use doc_converter_docx::{
    BlockItem, Document, HalfPoint, Inline, Justification, LayoutOptions, Twips,
};
use doc_converter_render::display_list::Color;
use doc_converter_render::font::{
    FontFaceKey, FontRegistry, DEFAULT_FONT_CACHE, DEFAULT_FONT_FAMILY,
};
use lopdf::Dictionary;
use skrifa::raw::TableProvider;

use crate::fonts::{EmbeddedFonts, Face, FaceSet};
use crate::layout::PageGeometry;
use crate::options::{Margins, PageConfig, PageSize, PdfOptions};
use crate::pdf::content;
use crate::pdf::export;
use crate::pdf::ops::{Line, LinePoint, Op, Point, Pt, TextItem, XObjectId};
use crate::pdf::session::Session;
use crate::styles::to_pdf_color;
use crate::PdfError;

/// Собрать PDF из всех страниц документа.
///
/// `extra_fonts` — лица гарнитур, загруженные вызывающим: `(имя семейства,
/// лицо, байты TTF/OTF)`. Они регистрируются до раскладки, поэтому строки
/// меряются и рисуются одним шрифтом; имя — то, что документ называет в
/// `w:rFonts`, лицо — начертание прогона.
///
/// # Errors
/// [`PdfError::DocxLayout`], если раскладка не собралась; [`PdfError::NoPages`],
/// если она не дала ни одной страницы; [`PdfError::Font`], если байты шрифта не
/// разобрались; [`PdfError::Image`], если сессия не приняла картинку;
/// [`PdfError::Io`], если приёмник вернул ошибку записи.
pub(crate) fn export(
    doc: &Document,
    options: &PdfOptions,
    extra_fonts: &[(String, FontFaceKey, Vec<u8>)],
) -> Result<Vec<u8>, PdfError> {
    let mut registry = FontRegistry::new(DEFAULT_FONT_CACHE);
    for (family, key, bytes) in extra_fonts {
        // Битый файл — ошибка, а не пропуск: молчаливая подмена умолчанием
        // оставила бы документ с чужими переносами, и вызывающий не узнал бы,
        // что его шрифт не применился.
        registry
            .register_face(family, *key, bytes.clone())
            .map_err(|err| PdfError::Font(format!("{family}: {err}")))?;
    }
    // Кернинг пар — по `w:kern` документа, как у LibreOffice: без `w:kern` Word
    // и LO кернинг не применяют, и раскладка обязана мерить без поправок (см.
    // `FontRegistry::set_pair_kerning_min_size`). Порог ставится до раскладки,
    // чтобы и переносы, и `TJ` считались в одном режиме.
    if let Some(min_half_points) = doc_kern_min_half_points(doc) {
        registry.set_pair_kerning_min_size(half_points_to_px(min_half_points.value()));
    }
    let layout = doc_converter_docx::layout::layout_document_sdt(
        doc,
        &LayoutOptions::default(),
        &mut registry,
    )
    .map_err(PdfError::DocxLayout)?;
    // PDF без страниц невалиден: у него нет каталога страниц.
    layout.pages.first().ok_or(PdfError::NoPages)?;

    let (paragraph_justify, cell_right_margins) = collect_paragraph_justify(doc);
    let families = collect_faces(&layout, &registry);
    // Имена шрифтов («F0», «F1», …) строятся до сессии, но тем же порядком
    // семейств и начертаний, каким их зарегистрирует [`Session::add_font`]:
    // зондовый проход обязан ссылаться на шрифты, которых ещё нет.
    let embedded = EmbeddedFonts::from_families(&families);
    let mut images = images::Images::collect(doc);

    // Шрифты подрезаются до записи первой страницы (`Session::add_font`), а
    // подрезка перенумеровывает глифы: символ, не попавший в зонды, вывелся бы
    // нулевым глифом — молча. Поэтому символы собираются первой отрисовкой, той
    // же `draw_page`, что пойдёт в PDF, — так же, как у листа XLSX
    // (`painter::collect_glyphs`).
    let glyphs = collect_glyphs(
        &layout,
        &embedded,
        &mut registry,
        &images,
        &paragraph_justify,
        &cell_right_margins,
    );

    let mut out = Vec::new();
    let mut session = Session::begin(&mut out, layout.pages.len(), options.compress)?;
    session.set_title(&title(doc, options));
    apply_metadata(&mut session, doc, options);

    // Шрифты — в порядке [`EmbeddedFonts::ordered_faces`]: семейства по имени
    // (умолчание первым), внутри них Regular → Bold → Italic → BoldItalic.
    // Умолчание всегда несёт regular: без него текст с начертанием вне набора
    // вывелся бы нулевым глифом.
    for (family, face) in embedded.ordered_faces() {
        let bytes = font_bytes(&registry, family, face);
        let used = glyphs
            .get(&(family.to_owned(), face))
            .cloned()
            .unwrap_or_default();
        let name = session.add_font(bytes, &used)?;
        debug_assert_eq!(
            name,
            embedded.id_for(Some(family), face).0,
            "сессия раздала имя шрифта не в том порядке, что EmbeddedFonts"
        );
    }

    // Картинки — по той же причине: `Op::UseXobject` переводится по именам
    // `XObject`'ов, и объекты обязаны лежать в ресурсах до первой страницы.
    // Имена собираются отдельным проходом: `add_image` занимает сессию, а
    // `decoded` — реестр, и `assign` требует реестр изменяемым.
    let names: Vec<String> = images
        .decoded()
        .iter()
        .map(|decoded| session.add_image(decoded))
        .collect::<Result<_, _>>()?;
    for (index, name) in names.into_iter().enumerate() {
        images.assign(index, XObjectId(name));
    }

    for (index, page) in layout.pages.iter().enumerate() {
        let geometry = geometry(page);
        let mut ops = draw_page(
            page,
            layout.chrome.get(index),
            &geometry,
            &embedded,
            &mut registry,
            &images,
            &paragraph_justify,
            &cell_right_margins,
        );
        // Аннотации в content stream не пишутся — они уходят словарями в
        // `/Annots` страницы; `page_ref` разрешает `/Dest` внутренних ссылок
        // в id зарезервированных сессией страниц.
        let annots: Vec<Dictionary> = ops
            .iter()
            .filter_map(|op| match op {
                Op::Annotation { annot } => Some(crate::annot::annotation_to_dict(annot, &|i| {
                    session.page_ref(i)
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
            [0.0, 0.0, geometry.width_pt(), geometry.height_pt()],
            &annots,
        )?;
    }
    session.finish()?;
    Ok(out)
}

/// Заголовок документа: заданный пользователем перебивает книжный.
fn title(doc: &Document, options: &PdfOptions) -> String {
    if !options.title.is_empty() {
        return options.title.clone();
    }
    doc.metadata.title.clone().unwrap_or_default()
}

/// Подставить свойства пакета `docProps/core.xml` в `/Info`, если настройки не
/// заданы.
///
/// Ключевые слова — одна строка через запятую: в модели это список, а
/// `/Keywords` — строка (так же соединял их вендоренный бэкенд).
fn apply_metadata(session: &mut Session<'_, Vec<u8>>, source: &Document, options: &PdfOptions) {
    session.set_info(&[
        (
            String::from("Author"),
            pick(&options.author, source.metadata.creator.as_deref()),
        ),
        (
            String::from("Subject"),
            pick(&options.subject, source.metadata.subject.as_deref()),
        ),
        (String::from("Keywords"), options.keywords.join(",")),
    ]);
}

/// Непустая настройка, иначе значение из документа.
fn pick(option: &str, fallback: Option<&str>) -> String {
    if option.is_empty() {
        fallback.unwrap_or_default().to_owned()
    } else {
        option.to_owned()
    }
}

/// Геометрия страницы: раскладка DOCX уже в пикселях 96 dpi, а координаты
/// элементов — от левого верхнего угла самой страницы.
///
/// Поэтому поля нулевые: полосу набора движок учёл сам, и геометрии остаётся
/// только пересчёт единиц. Ориентация не задаётся отдельно — раскладка уже
/// отдала повернутые `width`/`height` секции.
fn geometry(page: &Page) -> PageGeometry {
    let cfg = PageConfig {
        size: PageSize::Custom {
            w_mm: page.width * MM_PER_PX,
            h_mm: page.height * MM_PER_PX,
        },
        margins: Some(Margins {
            top_mm: 0.0,
            right_mm: 0.0,
            bottom_mm: 0.0,
            left_mm: 0.0,
        }),
        scale: 1.0,
        ..PageConfig::default()
    };
    PageGeometry::new(&cfg)
}

/// Начертания каждого семейства, встретившиеся на страницах: ими подрезаются
/// встроенные шрифты.
///
/// Обход рекурсивный: содержимое ячеек таблицы — такие же элементы раскладки,
/// и начертание из ячейки обязано попасть в набор, даже пока таблицы не
/// рисуются. Семейство берётся из [`LayoutItem::Paragraph::font_family`] —
/// имени, которым строка мерилась; незарегистрированные гарнитуры в набор не
/// попадают: их строки измерены умолчанием и рисуются им же.
fn collect_faces(layout: &PageLayout, registry: &FontRegistry) -> Vec<(String, FaceSet)> {
    // Рекурсивный обход раскладки остаётся здесь: ячейки таблиц — вложенные
    // срезы элементов, цепочкой итераторов они не выражаются.
    fn walk(items: &[LayoutItem], pairs: &mut Vec<(Option<String>, bool, bool)>) {
        for item in items {
            match item {
                LayoutItem::Paragraph {
                    font_family,
                    bold,
                    italic,
                    fragments,
                    ..
                } => {
                    pairs.push((font_family.clone(), *bold, *italic));
                    // PDF рисует каждый `LineFragment` своим лицом. Если ни одна
                    // строка не начинается полужирным прогоном, набор лиц строк
                    // без фрагментов лишил бы встроенный шрифт Bold/Italic, и
                    // `EmbeddedFonts::id_for` подставил бы regular.
                    for fragment in fragments {
                        pairs.push((fragment.font_family.clone(), fragment.bold, fragment.italic));
                    }
                }
                LayoutItem::Table { cells, .. } => {
                    for cell in cells {
                        walk(&cell.content, pairs);
                    }
                }
                LayoutItem::Float(_)
                | LayoutItem::Image { .. }
                | LayoutItem::Borders(_)
                | LayoutItem::PageBreak
                | LayoutItem::ColumnBreak => {}
            }
        }
    }

    let mut pairs = Vec::new();
    for page in &layout.pages {
        walk(&page.items, &mut pairs);
    }
    // Начертания колонтитулов нужны так же: шрифт подрезается до записи первой
    // страницы, и полужирный колонтитул без своей грани вышел бы regular'ом.
    for chrome in &layout.chrome {
        walk(&chrome.header, &mut pairs);
        walk(&chrome.footer, &mut pairs);
    }

    let mut by_family: BTreeMap<String, FaceSet> = BTreeMap::new();
    for (family, bold, italic) in pairs {
        let family = family.unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_owned());
        if !registry.has_family(&family) {
            continue;
        }
        by_family
            .entry(family)
            .or_default()
            .insert(Face::of(bold, italic));
    }
    // Умолчание есть всегда, даже если весь документ набран чужой гарнитурой:
    // [`EmbeddedFonts::id_for`] отдаёт его для неназванных и неизвестных
    // семейств, а запись текста без шрифта невозможна.
    by_family
        .entry(DEFAULT_FONT_FAMILY.to_owned())
        .or_default()
        .insert(Face::Regular);
    by_family.into_iter().collect()
}

/// Символы каждой страницы по паре (семейство, начертание): то, что реально
/// попадёт в PDF.
///
/// Источник — те же операции, что уйдут в запись ([`draw_page`]): пре-скан
/// текста по элементам раскладки разошёлся бы с отрисовкой при первой же правке
/// (например, когда таблицы начнут рисовать своё содержимое). Ключ накопления —
/// не [`crate::pdf::ops::FontId`]: зонды идут до сессии, и id шрифтов ещё не
/// существует; обратное сопоставление делают [`EmbeddedFonts::face`] и
/// [`EmbeddedFonts::family`].
fn collect_glyphs(
    layout: &PageLayout,
    embedded: &EmbeddedFonts,
    registry: &mut FontRegistry,
    images: &images::Images,
    paragraph_justify: &BTreeMap<NodeId, ParagraphJustify>,
    cell_right_margins: &BTreeMap<NodeId, f32>,
) -> BTreeMap<(String, Face), BTreeSet<char>> {
    let mut glyphs: BTreeMap<(String, Face), BTreeSet<char>> = BTreeMap::new();
    for (index, page) in layout.pages.iter().enumerate() {
        let geometry = geometry(page);
        let ops = draw_page(
            page,
            layout.chrome.get(index),
            &geometry,
            embedded,
            registry,
            images,
            paragraph_justify,
            cell_right_margins,
        );
        // Обход команд общий с XLSX/PPTX: одна правка `WriteText` — все пути.
        let page_glyphs = export::collect_text_glyphs(&ops, |font| {
            (embedded.family(font).to_owned(), embedded.face(font))
        });
        for (key, chars) in page_glyphs {
            glyphs.entry(key).or_default().extend(chars);
        }
    }
    glyphs
}

/// Операции одной страницы в порядке рисования.
///
/// `chrome` — колонтитулы этой страницы; `None` — у раскладки их нет (короткий
/// `chrome` при рассинхроне): страница выходит без колонтитулов, без паники —
/// так же решает canvas-путь ([`doc_converter_docx::render::build`]).
///
/// Порядок — тело, затем верхний колонтитул, затем нижний: колонтитул лежит в
/// полосе полей и с телом не пересекается, но если он перерос своё поле, поверх
/// текста должен остаться он — там же, где его ждёт Word, раздвигая полосу
/// набора. Так же поступает и canvas-путь: два слоя одного документа не должны
/// расходиться на первой же правке.
#[allow(clippy::too_many_arguments)]
fn draw_page(
    page: &Page,
    chrome: Option<&PageChrome>,
    geometry: &PageGeometry,
    embedded: &EmbeddedFonts,
    registry: &mut FontRegistry,
    images: &images::Images,
    paragraph_justify: &BTreeMap<NodeId, ParagraphJustify>,
    cell_right_margins: &BTreeMap<NodeId, f32>,
) -> Vec<Op> {
    let mut ops = Vec::new();
    // Диспетчер общий с телом: абзацы, таблицы и рисунки колонтитула рисуются
    // теми же путями, что и элементы страницы.
    let band_right_px = page.width - page.margins.right;
    draw_items(
        &page.items,
        &mut ops,
        geometry,
        embedded,
        registry,
        images,
        0.0,
        band_right_px,
        paragraph_justify,
        cell_right_margins,
    );
    if let Some(chrome) = chrome {
        for items in [&chrome.header, &chrome.footer] {
            draw_items(
                items,
                &mut ops,
                geometry,
                embedded,
                registry,
                images,
                0.0,
                band_right_px,
                paragraph_justify,
                cell_right_margins,
            );
        }
    }
    ops
}

/// Диспетчер по вариантам [`LayoutItem`].
///
/// Ячейки таблицы сюда не спускаются: их содержимое рисует сам слайс таблиц
/// (`tables::draw`) — иначе он не смог бы разложить содержимое по ячейкам.
///
/// `offset_y` — вертикальный сдвиг в пикселях раскладки: им содержимое ячейки
/// смещается по `w:vAlign` (`VAlign::Center`/`Bottom`), на верхнем уровне он
/// нулевой.
#[allow(clippy::too_many_arguments)]
fn draw_items(
    items: &[LayoutItem],
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    embedded: &EmbeddedFonts,
    registry: &mut FontRegistry,
    images: &images::Images,
    offset_y: f32,
    band_right_px: f32,
    paragraph_justify: &BTreeMap<NodeId, ParagraphJustify>,
    cell_right_margins: &BTreeMap<NodeId, f32>,
) {
    for (idx, item) in items.iter().enumerate() {
        match item {
            LayoutItem::Paragraph {
                node_id,
                rect,
                text,
                size,
                color,
                bold,
                italic,
                underline,
                fragments,
                font_family,
                ..
            } => {
                // Подсветка — фон под текстом: прямоугольник на всю высоту
                // строки, по ширине фрагмента. Рисуется до текста, иначе
                // заливка перекрыла бы знаки.
                draw_highlights(ops, page, rect, fragments, offset_y);
                let justify_info = paragraph_justify.get(node_id);
                let is_last_line = !items[idx + 1..].iter().any(|next| {
                    matches!(next, LayoutItem::Paragraph { node_id: next_id, .. } if next_id == node_id)
                });
                draw_line(
                    ops,
                    page,
                    embedded,
                    registry,
                    LineRun {
                        // Сдвиг снимается здесь: дальше строка живёт в своих
                        // координатах, как и любая строка тела документа.
                        rect: Rect::new(rect.x, rect.y + offset_y, rect.width, rect.height),
                        text,
                        size: *size,
                        color: *color,
                        bold: *bold,
                        italic: *italic,
                        underline: *underline,
                        fragments,
                        family: font_family.as_deref(),
                        band_right_px: (justify_info.is_some_and(|info| info.both)
                            && !is_last_line)
                            .then(|| {
                                band_right_px - justify_info.map_or(0.0, |info| info.right_ind_px)
                            }),
                    },
                );
            }
            LayoutItem::Table { cells, .. } => {
                tables::draw(
                    ops,
                    cells,
                    page,
                    embedded,
                    registry,
                    images,
                    offset_y,
                    paragraph_justify,
                    cell_right_margins,
                );
            }
            LayoutItem::Float(float) => {
                floats::draw(ops, float, page, embedded, registry, images, offset_y);
            }
            LayoutItem::Borders(borders) => draw_borders(ops, page, borders, offset_y),
            // Разрывы — метки раскладки: страницы уже разрезаны, рисовать нечего.
            LayoutItem::PageBreak | LayoutItem::ColumnBreak => {}
            // Без байтов (`image_id: None`) рисунок не рисуется — поведение
            // экспорта до этого среза: места в раскладке он уже занял, но
            // показать нечего.
            LayoutItem::Image { rect, image_id, .. } => {
                ops.extend(images.ops(*image_id, *rect, offset_y, page));
            }
        }
    }
}

/// Залить фоном подсвеченные фрагменты строки.
///
/// Фрагмент несёт смещение и ширину в пикселях раскладки; высота — вся строка,
/// как рисует подсветку Word. Строки без подсветки не дают ни одной операции.
fn draw_highlights(
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    rect: &Rect,
    fragments: &[doc_converter_docx::layout::LineFragment],
    offset_y: f32,
) {
    for fragment in fragments {
        let Some(rgb) = fragment.highlight else {
            continue;
        };
        let rect = crate::layout::RectPt {
            x: page.px_to_pt(rect.x + fragment.x),
            y: page.px_to_pt(rect.y + offset_y),
            w: page.px_to_pt(fragment.width),
            h: page.px_to_pt(rect.height),
        };
        crate::background::fill_rect(ops, rect, page.height_pt(), highlight_color(rgb));
    }
}

/// Нарисовать рамку абзаца (`w:pBdr`) и черту `w:bar`.
///
/// Линии раскладка уже посчитала в пикселях: здесь только перевод в пункты и
/// заливка прямоугольников — толщина линии в PDF не меньше пикселя раскладки,
/// поэтому линия и прямоугольник совпадают.
fn draw_borders(
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    borders: &doc_converter_docx::layout::borders::ParagraphBorderLayout,
    offset_y: f32,
) {
    let mut line = |x: f32, y: f32, w: f32, h: f32, color: Option<u32>| {
        let rect = crate::layout::RectPt {
            x: page.px_to_pt(x),
            y: page.px_to_pt(y + offset_y),
            w: page.px_to_pt(w),
            h: page.px_to_pt(h),
        };
        crate::background::fill_rect(ops, rect, page.height_pt(), text_color(color));
    };
    for border in &borders.lines {
        line(
            border.x1,
            border.y - border.width / 2.0,
            border.x2 - border.x1,
            border.width,
            border.color,
        );
    }
    if let Some((x, y1, y2, width, color)) = borders.bar {
        line(x, y1, width, y2 - y1, color);
    }
}

/// Цвет подсветки `RRGGBB` → `RRGGBBAA`, как у [`text_color`].
fn highlight_color(rgb: u32) -> Color {
    Color(((rgb & 0x00FF_FFFF) << 8) | 0xFF)
}

/// Строка абзаца для отрисовки: поля [`LayoutItem::Paragraph`] без
/// идентификатора узла.
#[derive(Clone, Copy)]
struct LineRun<'a> {
    /// Прямоугольник строки: `y` — её верх.
    rect: Rect,
    /// Текст строки, уже разбитый раскладкой по словам.
    text: &'a str,
    /// Кегль в полупунктах.
    size: HalfPoint,
    /// Цвет знаков (`RRGGBB`); `None` — цвет по умолчанию.
    color: Option<u32>,
    /// Полужирный.
    bold: bool,
    /// Курсив.
    italic: bool,
    /// Подчёркивание первого прогона строки (`w:u`).
    underline: bool,
    /// Прогоны строки: у каждого своё начертание и своё подчёркивание.
    fragments: &'a [doc_converter_docx::layout::LineFragment],
    /// Гарнитура, которой строка мерилась; `None` — шрифт по умолчанию.
    family: Option<&'a str>,
    /// Правый край полосы набора строки в пикселях страницы, если строка
    /// растягивается по `w:jc="both"`; `None` — строка не растягивается.
    band_right_px: Option<f32>,
}

/// Записать прогоны justified/смешанной строки, каждый своим шрифтом.
///
/// При растянутых пробелах (`w:jc="both"`) X следующего фрагмента накапливается
/// по целым `/W` ширинам PDF, а не по float `fragment.x`: `space_extra_px`
/// посчитан от `/W`, поэтому только такой курсор ставит конец строки ровно в
/// `band_right` (иначе последние слова уезжают вправо на 0,4–0,7 pt). Модель
/// совпадает с `justify_space_extra_px` для непрерывных диапазонов; разрывные
/// диапазоны остаются на float.
#[allow(clippy::cast_precision_loss)]
fn write_fragments(
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    embedded: &EmbeddedFonts,
    registry: &mut FontRegistry,
    run: &LineRun<'_>,
    baseline_pt: f32,
    space_extra_px: f32,
) {
    // При растянутых пробелах (`w:jc="both"`) X следующего фрагмента накапливается
    // по целым `/W` ширинам PDF, а не по float `fragment.x`: `space_extra_px`
    // посчитан от `/W`, поэтому такой курсор ставит конец строки ровно в
    // `band_right`. Для непрерывных диапазонов курсор идёт только по ширинам PDF;
    // когда между фрагментами пропущен сегмент табуляции (`tab_gap` не входит в
    // `fragments`), его ширина из раскладки сохраняется как неменяемый зазор, а
    // растягиваются только пробелы внутри самих фрагментов.
    let contiguous_ranges = run
        .fragments
        .iter()
        .fold((0usize, true), |(end, contiguous), fragment| {
            (
                fragment.range.end,
                contiguous && fragment.range.start == end,
            )
        })
        .1;
    let use_pdf_cursor = space_extra_px != 0.0 && contiguous_ranges;
    let use_gap_cursor = space_extra_px != 0.0 && !contiguous_ranges;
    let lo_space_add = if run.fragments.len() == 1 {
        lo_space_add_twips(registry, run)
    } else {
        None
    };
    let mut cursor_x_px = run.rect.x;
    let mut prev_layout_end_px = 0.0f32;
    let mut spaces_before = 0usize;
    for fragment in run.fragments {
        let text = run.text.get(fragment.range.clone()).unwrap_or_default();
        let fragment_spaces = text.chars().filter(|&ch| ch == ' ').count();
        if text.is_empty() {
            continue;
        }
        let fragment_size_px = doc_converter_docx::layout::half_points_to_px(fragment.size.value());
        let fragment_family = fragment.font_family.as_deref();
        let fragment_face = Face::of(fragment.bold, fragment.italic);
        let fragment_font = embedded.id_for(fragment_family, fragment_face).clone();
        let fragment_font_id = registry.resolve_family(fragment_family);
        let x_px = if use_pdf_cursor {
            cursor_x_px
        } else if use_gap_cursor {
            cursor_x_px + (fragment.x - prev_layout_end_px).max(0.0)
        } else {
            run.rect.x + fragment.x + space_extra_px * spaces_before as f32
        };
        write_fragment(
            ops,
            page,
            registry,
            x_px,
            baseline_pt,
            text,
            fragment_family,
            fragment_face,
            fragment_size_px,
            &fragment_font,
            fragment_font_id,
            space_extra_px,
            lo_space_add,
        );
        if use_pdf_cursor || use_gap_cursor {
            let width_pt = pdf_natural_width_pt(
                registry,
                fragment_family,
                fragment_face,
                page.px_to_pt(fragment_size_px),
                text,
            );
            cursor_x_px =
                x_px + width_pt / page.px_to_pt(1.0) + space_extra_px * fragment_spaces as f32;
        }
        prev_layout_end_px = fragment.x + fragment.width;
        spaces_before += fragment_spaces;
    }
}

/// Нарисовать строку абзаца.
///
/// PDF ставит текст по базовой линии, а раскладка знает верх строки: подъём
/// берётся из `hhea.ascender` шрифта семейства, каким мерила раскладка, с
/// фолбэком на метрики реестра — так «чернила» ставит `LibreOffice`.
/// Выравнивание повторно не применяется: оно уже учтено в `rect.x` при
/// раскладке.
#[allow(clippy::cast_precision_loss)]
fn draw_line(
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    embedded: &EmbeddedFonts,
    registry: &mut FontRegistry,
    run: LineRun<'_>,
) {
    if run.text.is_empty() || run.rect.width <= 0.0 || run.rect.height <= 0.0 {
        return;
    }
    let size_px = doc_converter_docx::layout::half_points_to_px(run.size.value());
    let font_id = registry.resolve_family(run.family);
    let face = Face::of(run.bold, run.italic);
    // `Tf` остаётся исходным кеглем, а подъём базовой линии считается общим
    // reference-device API LibreOffice (MSO1 8640 DPI, MapTwip):
    // `llround(a_px / 6)` целых twips — для 10 pt Liberation Serif 178 twips =
    // 8,90 pt. Источник — тот же, что у раскладки DOCX, без отдельного hhea
    // округления в PDF.
    let size_twips = run.size.value() * 10;
    let ascent_twips = registry
        .mso1_line_metrics(font_id, face.key(), size_twips)
        .ascent_twips;
    let baseline_pt = page.px_to_pt(run.rect.y) + ascent_twips as f32 / 20.0;
    let font = embedded.id_for(run.family, face).clone();
    let space_extra_px = justify_space_extra_px(page, registry, &run);
    // Для одиночного прогона `w:jc="both"` повторяем LO целиком: integer
    // `spaceAdd` в twips, half-space распределение и pairwise TJ. Для строк с
    // несколькими прогонами остаётся общий `/W`-курсор + uniform fallback.
    let lo_space_add = lo_space_add_twips(registry, &run);

    ops.push(Op::SetFillColor {
        col: to_pdf_color(text_color(run.color)),
    });
    // Каждая строка — своё `BT`/`ET`: `Td` внутри текстовой секции смещает
    // начало относительно предыдущего, а координаты у нас абсолютные.
    //
    // Фрагменты строки пишутся каждый со своим шрифтом и кеглем: у прогонов
    // они различаются, а один `Tj` всей строкой ставил бы все знаки шрифтом
    // первого прогона. Кернинг внутри фрагмента — числа `TJ`, как у
    // LibreOffice; между фрагментами кернинга нет, их стык — граница прогона.
    if run.fragments.is_empty() {
        write_fragment(
            ops,
            page,
            registry,
            run.rect.x,
            baseline_pt,
            run.text,
            run.family,
            face,
            size_px,
            &font,
            font_id,
            space_extra_px,
            lo_space_add,
        );
    } else {
        write_fragments(
            ops,
            page,
            embedded,
            registry,
            &run,
            baseline_pt,
            space_extra_px,
        );
    }

    // Фрагменты несут стиль каждого прогона. Если они есть, рисуем только их
    // линии: дополнительная линия по `run.underline` дублировала бы первый
    // прогон и ошибочно подчёркивала остальные. Пустой список — старый кадр
    // без прогонов, тогда действует сведённый флаг всей строки.
    if run.fragments.is_empty() {
        if run.underline {
            draw_underline(
                ops,
                page,
                run.rect.x,
                baseline_pt,
                run.rect.width,
                size_px,
                run.color,
            );
        }
    } else {
        let mut spaces_before = 0usize;
        for fragment in run.fragments.iter().filter(|fragment| fragment.underline) {
            let fragment_size_px =
                doc_converter_docx::layout::half_points_to_px(fragment.size.value());
            let fragment_spaces = run
                .text
                .get(fragment.range.clone())
                .unwrap_or_default()
                .chars()
                .filter(|&ch| ch == ' ')
                .count();
            draw_underline(
                ops,
                page,
                run.rect.x + fragment.x + space_extra_px * spaces_before as f32,
                baseline_pt,
                fragment.width + space_extra_px * fragment_spaces as f32,
                fragment_size_px,
                fragment.color,
            );
            spaces_before += fragment_spaces;
        }
    }
}

/// Вывести один прогон текста своим шрифтом, с кернингом в числах `TJ`.
///
/// `x_px` — левый край прогона в пикселях раскладки, `baseline_pt` — базовая
/// линия строки от верха страницы в точках: у прогонов одной строки она общая,
/// различаются только шрифт и кегль. Пары берутся из общего источника
/// реестра ([`FontRegistry::kern_pairs_face`]) — того же, по которому
/// [`FontRegistry::measure_face`] считает ширины и переносы; шрифт без пар
/// уходит одним `Tj`.
///
/// Поправка в `TJ` — сдвиг курсора против направления письма в тысячных em,
/// поэтому керн из font units делится на `upem`, умножается на 1000 и меняет
/// знак. Дробные тысячные сохраняются: округление до целых при 7–10 pt давало
/// бы ошибку до 0,005 pt на пару, а `LibreOffice` пишет и целые, и дробные.
#[allow(clippy::too_many_arguments)]
fn write_fragment(
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    registry: &mut FontRegistry,
    x_px: f32,
    baseline_pt: f32,
    text: &str,
    family: Option<&str>,
    face: Face,
    size_px: f32,
    font: &crate::pdf::ops::FontId,
    font_id: doc_converter_render::font::FontId,
    space_extra_px: f32,
    lo_space_add_twips: Option<i32>,
) {
    ops.push(Op::StartTextSection);
    // Три знака после запятой, как пишет LibreOffice: убираем f32-шум вида
    // `7.0000005` и `95.84999`, не меняя координату по существу.
    let clean = |value: f32| (value * 1000.0).round() / 1000.0;
    // LibreOffice ставит начало текстовой строки по целым twips (0,05 pt) и
    // пишет координаты с тремя знаками после запятой.
    let x_twips = ((page.px_to_pt(x_px) * 20.0).round() / 20.0 * 1000.0).round() / 1000.0;
    ops.push(Op::SetTextCursor {
        pos: Point {
            x: Pt(x_twips),
            y: Pt(clean(page.height_pt() - baseline_pt)),
        },
    });
    ops.push(Op::SetFontSize {
        size: Pt(clean(page.px_to_pt(size_px))),
        font: font.clone(),
    });
    let family = family.unwrap_or(DEFAULT_FONT_FAMILY);
    let space_extra_px = if lo_space_add_twips.is_some() {
        0.0
    } else {
        space_extra_px
    };
    let extra_tj = if space_extra_px != 0.0 && size_px > 0.0 {
        // Отрицательное число `TJ` отодвигает следующий знак вправо: пробел
        // получает добавку `space_extra_px` поверх своего `/W` advance.
        -page.px_to_pt(space_extra_px) / page.px_to_pt(size_px) * 1000.0
    } else {
        0.0
    };
    let use_kern = registry.pair_kerning_applies(size_px);
    let pairs = registry.kern_pairs_face(font_id, face.key());
    let use_pairs = use_kern && !pairs.is_empty();
    let items = if let Some(space_add) = lo_space_add_twips.filter(|add| *add != 0) {
        lo_justified_items(text, registry, family, face, size_px, space_add)
    } else if !use_pairs && (extra_tj == 0.0 || !text.contains(' ')) {
        vec![TextItem::Text(text.to_owned())]
    } else {
        // Без включённого кернинга передаём пустую карту: иначе justified-
        // строка с растяжением пробелов пошла бы в `kerned_items` и кернировалась,
        // тогда как раскладка мерила её без пар.
        let upem = if use_pairs {
            skrifa::FontRef::new(font_bytes(registry, family, face))
                .ok()
                .and_then(|font| font.head().ok())
                .map(|head| f32::from(head.units_per_em()))
                .filter(|upem| *upem > 0.0)
                .unwrap_or(1000.0)
        } else {
            1000.0
        };
        let empty_pairs = doc_converter_render::kern::KernPairs::new();
        let active_pairs = if use_pairs {
            pairs.as_ref()
        } else {
            &empty_pairs
        };
        kerned_items(text, active_pairs, upem, extra_tj, registry, family, face)
    };
    ops.push(Op::WriteText {
        items,
        font: font.clone(),
    });
    ops.push(Op::EndTextSection);
}

/// Текст в элементы `TJ`: сегменты между ненулевыми поправками и сами поправки.
///
/// Пары смотрятся по gid исходного шрифта (так записаны `kern`/GPOS), а не по
/// CID подмножества: подрезка перенумеровывает глифы позже, и `PreparedFont`
/// кодирует каждый символ своим CID — текст и `ToUnicode` не меняются.
fn kerned_items(
    text: &str,
    pairs: &doc_converter_render::kern::KernPairs,
    upem: f32,
    space_extra_tj: f32,
    registry: &FontRegistry,
    family: &str,
    face: Face,
) -> Vec<TextItem> {
    let bytes = font_bytes(registry, family, face);
    let font = skrifa::FontRef::new(bytes).ok();
    let charmap = font.as_ref().map(skrifa::MetadataProvider::charmap);
    let mut items = Vec::new();
    let mut segment = String::new();
    let mut previous: Option<u16> = None;
    for ch in text.chars() {
        let gid = charmap
            .as_ref()
            .and_then(|charmap| charmap.map(ch))
            .map_or(0, |glyph| u16::try_from(glyph.to_u32()).unwrap_or(0));
        if let Some(previous) = previous {
            if let Some(&value) = pairs.get(&(previous, gid)) {
                if value != 0 {
                    if !segment.is_empty() {
                        items.push(TextItem::Text(std::mem::take(&mut segment)));
                    }
                    // Поправка `kern`/GPOS — знаковое 16-битное font units,
                    // поэтому i32 → f32 здесь без потери точности.
                    #[allow(clippy::cast_precision_loss)]
                    let offset = -(value as f32) * 1000.0 / upem;
                    items.push(TextItem::Offset(offset));
                }
            }
        }
        segment.push(ch);
        if ch == ' ' && space_extra_tj != 0.0 {
            if !segment.is_empty() {
                items.push(TextItem::Text(std::mem::take(&mut segment)));
            }
            items.push(TextItem::Offset(space_extra_tj));
        }
        previous = Some(gid);
    }
    if !segment.is_empty() {
        items.push(TextItem::Text(segment));
    }
    items
}

/// Целый `spaceAdd` `LibreOffice` для одиночного прогона `w:jc="both"`.
///
/// `CalcNewBlock` хранит `trunc(slack_twips * 100 / spaces)` в 1/100 twips,
/// а PDF-ветка `SwFntObj::DrawText` вторым целочисленным делением `/100`
/// получает целые twips (для компрессии — trunc к нулю, не floor). Натуральная
/// ширина — double twips из исходных hmtx advance, как `GetPartialTextArray`;
/// полоса раскладки переводится обратно в целые twips. Остаток `slack mod N`
/// LO не распределяет, поэтому строка не обязана дойти до правого края.
fn lo_space_add_twips(registry: &FontRegistry, run: &LineRun<'_>) -> Option<i32> {
    let (family, face, size_half_points, text) = if run.fragments.is_empty() {
        (run.family, face_of_run(run), run.size.value(), run.text)
    } else if run.fragments.len() == 1 {
        let fragment = &run.fragments[0];
        (
            fragment.font_family.as_deref(),
            Face::of(fragment.bold, fragment.italic),
            fragment.size.value(),
            run.text.get(fragment.range.clone()).unwrap_or_default(),
        )
    } else {
        return None;
    };
    let band_right_px = run.band_right_px?;
    if band_right_px <= run.rect.x {
        return None;
    }
    let spaces = text.chars().filter(|&ch| ch == ' ').count();
    if spaces == 0 {
        return None;
    }
    let size_twips = size_half_points * 10;
    let natural_twips = lo_natural_width_twips(registry, family, face, size_twips, text);
    if natural_twips <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    let band_twips = ((band_right_px - run.rect.x) * 15.0).round() as i32;
    Some(lo_space_add_from_natural(band_twips, natural_twips, spaces))
}

fn face_of_run(run: &LineRun<'_>) -> Face {
    Face::of(run.bold, run.italic)
}

/// Два целочисленных деления LO: 1/100 twips на пробел, затем целые twips.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn lo_space_add_from_natural(band_twips: i32, natural_twips: f64, spaces: usize) -> i32 {
    // `SwLinePortion::PrtWidth` — целые twips: сначала округляется вся
    // натуральная ширина строки, затем `GetPrtGlue()` берёт целый slack.
    let natural_rounded = natural_twips.round() as i32;
    let slack_twips = band_twips - natural_rounded;
    let Ok(divisor) = i64::try_from(spaces) else {
        return 0;
    };
    if divisor == 0 {
        return 0;
    }
    let space_add_100 = (i64::from(slack_twips) * 100 / divisor) as i32;
    space_add_100 / 100
}

/// Натуральная ширина текста в double twips из raw hmtx, без `/W` trunc.
fn lo_natural_width_twips(
    registry: &FontRegistry,
    family: Option<&str>,
    face: Face,
    size_twips: i32,
    text: &str,
) -> f64 {
    let family = family.unwrap_or(DEFAULT_FONT_FAMILY);
    let Ok(font) = skrifa::FontRef::new(font_bytes(registry, family, face)) else {
        return 0.0;
    };
    let upem = font.head().map_or(1000, |head| head.units_per_em());
    if upem == 0 {
        return 0.0;
    }
    let charmap = skrifa::MetadataProvider::charmap(&font);
    let location = skrifa::instance::Location::default();
    let metrics =
        skrifa::metrics::GlyphMetrics::new(&font, skrifa::instance::Size::unscaled(), &location);
    let mut width = 0.0_f64;
    for ch in text.chars() {
        let advance = charmap
            .map(ch)
            .and_then(|glyph| metrics.advance_width(glyph))
            .unwrap_or(0.0);
        width += f64::from(advance) * f64::from(size_twips) / f64::from(upem);
    }
    width
}

/// Pairwise TJ `LibreOffice` для justified-строки: half-space распределение,
/// trunc кумулятивных позиций до целых twips и `trunc(native - advance + 0.5)`.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn lo_justified_items(
    text: &str,
    registry: &FontRegistry,
    family: &str,
    face: Face,
    size_px: f32,
    space_add_twips: i32,
) -> Vec<TextItem> {
    let Ok(font) = skrifa::FontRef::new(font_bytes(registry, family, face)) else {
        return vec![TextItem::Text(text.to_owned())];
    };
    let upem = font.head().map_or(1000, |head| head.units_per_em());
    if upem == 0 {
        return vec![TextItem::Text(text.to_owned())];
    }
    let charmap = skrifa::MetadataProvider::charmap(&font);
    let location = skrifa::instance::Location::default();
    let metrics =
        skrifa::metrics::GlyphMetrics::new(&font, skrifa::instance::Size::unscaled(), &location);
    let size_twips = (size_px * 15.0).round() as i32;
    let mut chars = Vec::with_capacity(text.len());
    let mut native = Vec::with_capacity(text.len());
    let mut natural = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let advance = charmap
            .map(ch)
            .and_then(|glyph| metrics.advance_width(glyph))
            .unwrap_or(0.0);
        chars.push(ch);
        native.push((advance * 1000.0 / f32::from(upem)) as i32);
        natural.push(f64::from(advance) * f64::from(size_twips) / f64::from(upem));
    }
    let adjustments =
        lo_pairwise_adjustments(&native, &natural, &chars, size_twips, space_add_twips);
    let mut items = Vec::new();
    let mut segment = String::new();
    for (index, ch) in chars.iter().enumerate() {
        if index > 0 && adjustments[index - 1] != 0 {
            if !segment.is_empty() {
                items.push(TextItem::Text(std::mem::take(&mut segment)));
            }
            items.push(TextItem::Offset(adjustments[index - 1] as f32));
        }
        segment.push(*ch);
    }
    if !segment.is_empty() {
        items.push(TextItem::Text(segment));
    }
    items
}

/// Кумулятивные позиции концов глифов после `SpaceDistribution`, целые twips.
fn lo_distributed_positions(natural: &[f64], chars: &[char], space_add_twips: i32) -> Vec<i64> {
    let mut base = Vec::with_capacity(natural.len());
    let mut sum = 0.0_f64;
    for advance in natural {
        sum += advance;
        base.push(sum);
    }
    let mut distributed = base.clone();
    let add = f64::from(space_add_twips);
    let half = add / 2.0;
    let other = add - half;
    let mut space_sum = if chars.first() == Some(&' ') {
        half
    } else {
        0.0
    };
    let mut previous_blank = false;
    for index in 1..chars.len() {
        if previous_blank {
            space_sum += other;
        }
        if chars[index] == ' ' {
            space_sum += if index + 1 == chars.len() { add } else { half };
        }
        distributed[index - 1] = base[index - 1] + space_sum;
        previous_blank = chars[index] == ' ';
    }
    if let Some(last) = distributed.last_mut() {
        *last = base[base.len() - 1] + space_sum;
    }
    #[allow(clippy::cast_possible_truncation)]
    distributed
        .iter()
        .map(|position| position.trunc() as i64)
        .collect()
}

/// Поправки между соседними глифами (длина = числу границ), 1/1000 em.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn lo_pairwise_adjustments(
    native: &[i32],
    natural: &[f64],
    chars: &[char],
    size_twips: i32,
    space_add_twips: i32,
) -> Vec<i32> {
    let positions = lo_distributed_positions(natural, chars, space_add_twips);
    let mut adjustments = Vec::with_capacity(chars.len().saturating_sub(1));
    for index in 1..chars.len() {
        let previous = if index > 1 { positions[index - 2] } else { 0 };
        let advance_twips = positions[index - 1] - previous;
        adjustments.push(lo_tj_adjustment(
            native[index - 1],
            advance_twips,
            size_twips,
        ));
    }
    adjustments
}

/// C++ `static_cast<int>(native - advance + 0.5)` из `drawHorizontalGlyphs`.
/// Для отрицательной поправки это намеренно даёт PDF advance на 1/1000 em
/// меньше целевого — накапливаемый LO сдвиг слов влево.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn lo_tj_adjustment(native_width: i32, advance_twips: i64, size_twips: i32) -> i32 {
    let advance = advance_twips as f64 * 1000.0 / f64::from(size_twips);
    (f64::from(native_width) - advance + 0.5).trunc() as i32
}

/// Размер добавки к каждому пробелу строки при `w:jc="both"` (пиксели).
#[allow(clippy::cast_precision_loss)]
fn justify_space_extra_px(
    page: &PageGeometry,
    registry: &mut FontRegistry,
    run: &LineRun<'_>,
) -> f32 {
    let Some(band_right_px) = run.band_right_px else {
        return 0.0;
    };
    if band_right_px <= run.rect.x {
        return 0.0;
    }
    // PDF рисует по целым `/W` в тысячных em (trunc, как и LibreOffice), а не
    // по float advance: считать естественную ширину по float завышало её на
    // несколько пунктов на строку и недооценивало растяжение пробелов.
    let mut natural_pt = 0.0f32;
    let mut gaps_pt = 0.0f32;
    let mut spaces = 0usize;
    if run.fragments.is_empty() {
        let size_pt = page.px_to_pt(half_points_to_px(run.size.value()));
        natural_pt += pdf_natural_width_pt(
            registry,
            run.family,
            Face::of(run.bold, run.italic),
            size_pt,
            run.text,
        );
        spaces += run.text.chars().filter(|&ch| ch == ' ').count();
    } else {
        let ranges_contiguous = run
            .fragments
            .iter()
            .fold((0usize, true), |(end, contiguous), fragment| {
                (
                    fragment.range.end,
                    contiguous && fragment.range.start == end,
                )
            })
            .1;
        let mut prev_layout_end_px = 0.0f32;
        for fragment in run.fragments {
            let text = run.text.get(fragment.range.clone()).unwrap_or_default();
            if text.is_empty() {
                continue;
            }
            // Непрерывные байтовые диапазоны фрагментов не имеют пропущенных
            // сегментов: их `fragment.x` PDF-курсор намеренно игнорирует. Зазор
            // из раскладки учитываем только когда диапазоны разорваны (`tab_gap`
            // исключён из `fragments`).
            if !ranges_contiguous {
                gaps_pt += page.px_to_pt((fragment.x - prev_layout_end_px).max(0.0));
            }
            prev_layout_end_px = fragment.x + fragment.width;
            let size_pt = page.px_to_pt(half_points_to_px(fragment.size.value()));
            let face = Face::of(fragment.bold, fragment.italic);
            natural_pt += pdf_natural_width_pt(
                registry,
                fragment.font_family.as_deref(),
                face,
                size_pt,
                text,
            );
            spaces += text.chars().filter(|&ch| ch == ' ').count();
        }
    }
    let band_pt = page.px_to_pt(band_right_px - run.rect.x);
    if spaces == 0 || natural_pt <= 0.0 {
        return 0.0;
    }
    // Выключка `w:jc="both"` растягивает пробелы, но не сжимает их ниже
    // естественной ширины: отрицательная добавка давала наложение соседних слов
    // и склейку текста в `pdftotext`. Ширину строки ограничивает разбиватель,
    // а растяжение вверх потолка не имеет (как в Word/LO).
    let extra_pt = ((band_pt - gaps_pt - natural_pt) / spaces as f32).max(0.0);
    extra_pt / page.px_to_pt(1.0)
}

/// Естественная ширина текста в пунктах по тем же целым `/W`, что пишет PDF.
fn pdf_natural_width_pt(
    registry: &FontRegistry,
    family: Option<&str>,
    face: Face,
    size_pt: f32,
    text: &str,
) -> f32 {
    let family_name = family.unwrap_or(DEFAULT_FONT_FAMILY);
    let Ok(font) = skrifa::FontRef::new(font_bytes(registry, family_name, face)) else {
        return 0.0;
    };
    let upem = font
        .head()
        .map_or(1000.0, |head| f32::from(head.units_per_em()))
        .max(1.0);
    let charmap = skrifa::MetadataProvider::charmap(&font);
    let location = skrifa::instance::Location::default();
    let metrics =
        skrifa::metrics::GlyphMetrics::new(&font, skrifa::instance::Size::unscaled(), &location);
    let mut width_thousandths: i64 = 0;
    for ch in text.chars() {
        let advance = charmap
            .map(ch)
            .and_then(|glyph| metrics.advance_width(glyph))
            .unwrap_or(0.0);
        #[allow(clippy::cast_possible_truncation)]
        {
            width_thousandths += (advance * 1000.0 / upem) as i64;
        }
    }
    #[allow(clippy::cast_precision_loss)]
    let value = width_thousandths as f32;
    value * size_pt / 1000.0
}

/// Сведения `w:jc` абзаца и правый отступ для растягивания строк.
#[derive(Clone, Copy)]
struct ParagraphJustify {
    right_ind_px: f32,
    both: bool,
}

/// Собирает `w:jc` по `node_id` абзацев через тот же `resolve_paragraph`, что и
/// раскладка, и правые поля ячеек таблиц (`w:tcMar` → `w:tblCellMar` → 108 twips).
fn collect_paragraph_justify(
    doc: &Document,
) -> (BTreeMap<NodeId, ParagraphJustify>, BTreeMap<NodeId, f32>) {
    fn blocks(
        doc: &Document,
        items: &[BlockItem],
        cache: &mut StyleCache,
        jc: &mut BTreeMap<NodeId, ParagraphJustify>,
        margins: &mut BTreeMap<NodeId, f32>,
        table_cell_right_twips: Option<i32>,
    ) {
        for item in items {
            match item {
                BlockItem::Paragraph(paragraph) => {
                    let resolved = resolve_paragraph(doc, paragraph, cache);
                    jc.insert(
                        paragraph.id,
                        ParagraphJustify {
                            right_ind_px: resolved.ppr.ind.right_px,
                            both: matches!(resolved.ppr.jc, Some(Justification::Both)),
                        },
                    );
                }
                BlockItem::Table(table) => {
                    let tbl_right = table.cell_margins.right.map(Twips::value);
                    for row in &table.rows {
                        for cell in &row.cells {
                            let right_twips = cell
                                .margins
                                .right
                                .map(Twips::value)
                                .or(tbl_right)
                                .or(table_cell_right_twips)
                                .unwrap_or(108);
                            #[allow(clippy::cast_precision_loss)]
                            let right_px = right_twips as f32 * 96.0 / 1440.0;
                            margins.insert(cell.id, right_px);
                            blocks(doc, &cell.items, cache, jc, margins, tbl_right);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut jc = BTreeMap::new();
    let mut margins = BTreeMap::new();
    let mut cache = StyleCache::new();
    blocks(
        doc,
        &doc.body.items,
        &mut cache,
        &mut jc,
        &mut margins,
        None,
    );
    for hf in doc.headers.values().chain(doc.footers.values()) {
        blocks(doc, &hf.body.items, &mut cache, &mut jc, &mut margins, None);
    }
    for note in doc.footnotes.iter().chain(doc.endnotes.iter()) {
        blocks(doc, &note.body, &mut cache, &mut jc, &mut margins, None);
    }
    (jc, margins)
}

/// Подчеркнуть текст одиночной линией (`w:u`).
///
/// Левый край и ширина берутся из раскладки; линия стоит на 1,2 pt ниже общей
/// базовой линии строки и имеет толщину 0,6 pt — так пишет `LibreOffice` для
/// всех проверенных кеглей (7–10 pt).
fn draw_underline(
    ops: &mut Vec<Op>,
    page: &PageGeometry,
    x_px: f32,
    baseline_pt: f32,
    width_px: f32,
    _size_px: f32,
    color: Option<u32>,
) {
    if width_px <= 0.0 {
        return;
    }
    // У LibreOffice подчёркивание стоит ровно на 1,2 pt ниже базовой линии и
    // рисуется толщиной 0,6 pt независимо от кегля прогона.
    let underline_pdf_y = page.height_pt() - baseline_pt - 1.2;
    let point = |x_px: f32| LinePoint {
        p: Point {
            x: Pt(page.px_to_pt(x_px)),
            y: Pt(underline_pdf_y),
        },
        bezier: false,
    };
    ops.push(Op::SetOutlineColor {
        col: to_pdf_color(text_color(color)),
    });
    ops.push(Op::SetOutlineThickness { pt: Pt(0.6) });
    ops.push(Op::DrawLine {
        line: Line {
            points: vec![point(x_px), point(x_px + width_px)],
            is_closed: false,
        },
    });
}

/// Байты начертания семейства для подрезки: у умолчания без замены — четыре
/// лица Carlito, у зарегистрированных гарнитур — файл того же начертания.
///
/// Лицо без собственного файла (вызывающий зарегистрировал только regular)
/// берётся regular'ом семейства — тем же, которым оно мерялось; семейства в
/// реестре нет — штатным файлом Carlito, как и раньше.
/// Наименьший порог `w:kern` (в полупунктах) среди `w:kern` документа: в
/// `w:docDefaults`, стилях и свойствах run'ов. `w:kern` не разобран в модели
/// `RawRPr`, но парсер сохраняет его XML в `RawRPr::unknown` — оттуда и
/// читается `w:val`. `None` — ни одного `w:kern` нет, кернинг выключен.
fn doc_kern_min_half_points(doc: &Document) -> Option<HalfPoint> {
    let mut unknowns: Vec<&[(String, String)]> = Vec::new();
    unknowns.push(&doc.styles.doc_defaults.r_pr.unknown);
    for style in doc
        .styles
        .paragraph
        .values()
        .map(|style| &style.rpr)
        .chain(doc.styles.character.values().map(|style| &style.rpr))
        .chain(doc.styles.table.values().map(|style| &style.rpr))
    {
        unknowns.push(&style.unknown);
    }
    for hf in doc.headers.values().chain(doc.footers.values()) {
        kern_blocks(&hf.body.items, &mut unknowns);
    }
    for note in doc.footnotes.iter().chain(doc.endnotes.iter()) {
        kern_blocks(&note.body, &mut unknowns);
    }
    kern_blocks(&doc.body.items, &mut unknowns);
    doc_converter_render::kern::w_kern_min_half_points(unknowns).map(HalfPoint::new)
}

fn kern_blocks<'a>(items: &'a [BlockItem], out: &mut Vec<&'a [(String, String)]>) {
    for item in items {
        match item {
            BlockItem::Paragraph(paragraph) => {
                out.push(&paragraph.mark_rpr.unknown);
                kern_inlines(&paragraph.runs, out);
            }
            BlockItem::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        kern_blocks(&cell.items, out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn kern_inlines<'a>(inlines: &'a [Inline], out: &mut Vec<&'a [(String, String)]>) {
    for inline in inlines {
        match inline {
            Inline::Run(run) => out.push(&run.rpr.unknown),
            Inline::Hyperlink(link) => kern_inlines(&link.runs, out),
            Inline::Field(field) => kern_inlines(&field.result, out),
            _ => {}
        }
    }
}

fn font_bytes<'a>(registry: &'a FontRegistry, family: &str, face: Face) -> &'a [u8] {
    if family.eq_ignore_ascii_case(DEFAULT_FONT_FAMILY) && !registry.default_replaced() {
        return face.bytes();
    }
    registry
        .family_face_bytes(family, face.key())
        .unwrap_or_else(|| face.bytes())
}

/// Цвет знака: раскладка хранит `w:color` как `RRGGBB`, а [`Color`] ждёт
/// `RRGGBBAA` — каналы меняются местами, альфа добавляется непрозрачная.
///
/// Значение без `w:color` — чёрный: `auto` в OOXML и есть цвет текста по
/// умолчанию. То же преобразование, что у canvas-пути
/// (`doc_converter_docx::render`).
fn text_color(rgb: Option<u32>) -> Color {
    match rgb {
        Some(rgb) => Color(((rgb & 0x00FF_FFFF) << 8) | 0xFF),
        None => Color::BLACK,
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn space_stretch_offsets_widen_gaps_without_changing_text() {
        let registry = FontRegistry::new(64);
        let text = "AV space test";
        let items = kerned_items(
            text,
            &doc_converter_render::kern::KernPairs::new(),
            2048.0,
            -25.0,
            &registry,
            "Carlito",
            Face::Regular,
        );
        let mut rebuilt = String::new();
        let mut offsets = 0;
        for item in items {
            match item {
                TextItem::Text(t) => rebuilt.push_str(&t),
                TextItem::Offset(v) => {
                    offsets += 1;
                    assert!((v - -25.0).abs() < 1e-6);
                }
            }
        }
        assert_eq!(rebuilt, text);
        assert_eq!(offsets, 2, "одна добавка на каждый пробел");
    }

    /// LO `CalcNewBlock` + `fntcache.cxx:1439`: natural округляется в целые
    /// twips, затем два целочисленных деления (1/100 twips → twips).
    #[test]
    fn lo_space_add_matches_writer_integer_steps() {
        // Две измеренные строки LO: 9638 twips полоса, 9 и 11 пробелов.
        assert_eq!(lo_space_add_from_natural(9638, 8_809.179_687_5, 9), 92);
        assert_eq!(lo_space_add_from_natural(9638, 8_431.152_343_75, 11), 109);
        // Компрессия: C++ trunc к нулю на обоих делениях, не floor.
        assert_eq!(lo_space_add_from_natural(8700, 8_809.179_687_5, 9), -12);
        // Дробный остаток `slack mod N` не распределяется никому.
        assert_eq!(lo_space_add_from_natural(9638, 8800.0, 9), 93);
    }

    /// `SpaceDistribution`: пробел центрируется в расширенном зазоре, затем
    /// `ImplLayout` усекает каждую кумулятивную END-позицию до целых twips.
    #[test]
    fn lo_positions_center_space_and_truncate_fractional_residue() {
        let chars = ['a', ' ', 'b'];
        let natural = [10.2, 50.0, 20.0];
        assert_eq!(lo_distributed_positions(&natural, &chars, 3), [11, 63, 83]);
        // Отрицательный `spaceAdd` сохраняет знак half-space и trunc к нулю.
        assert_eq!(lo_distributed_positions(&natural, &chars, -3), [8, 57, 77]);
    }

    /// Известные LO `drawHorizontalGlyphs` значения: целевой advance 275/525
    /// пишется в PDF как 274/524 (`TJ = -24`), положительная поправка точна,
    /// а дробный кегль проверяет `trunc(native - advance + 0.5)`.
    #[test]
    fn lo_tj_adjustment_matches_known_libreoffice_offsets() {
        assert_eq!(lo_tj_adjustment(250, 55, 200), -24);
        assert_eq!(lo_tj_adjustment(500, 105, 200), -24);
        assert_eq!(lo_tj_adjustment(500, 80, 200), 100);
        assert_eq!(lo_tj_adjustment(500, 100, 200), 0);
        // 55 twips при 201 twips кегля = 273.631… thousandths: trunc, не round.
        assert_eq!(lo_tj_adjustment(250, 55, 201), -23);
    }

    #[test]
    fn lo_pairwise_adjustments_use_distributed_twip_positions() {
        let chars = ['a', ' ', 'b'];
        let natural = [10.2, 50.0, 20.0];
        let native = [50, 250, 100];
        // Позиции [11, 63, 83] → advances 11 и 52 twips (55 и 260 thousandths).
        assert_eq!(
            lo_pairwise_adjustments(&native, &natural, &chars, 200, 3),
            [-4, -9]
        );
    }

    #[test]
    fn justified_space_extra_spans_band_and_last_line_is_not_stretched() {
        let mut registry = FontRegistry::new(64);
        let page = PageGeometry::new(&PageConfig::default());
        let line_text = "alpha beta gamma delta";
        let size_pt = page.px_to_pt(half_points_to_px(20));
        let natural_pt = pdf_natural_width_pt(&registry, None, Face::Regular, size_pt, line_text);
        // Полоса на 9 pt шире текста: 3 пробела -> по 3 pt на пробел (ниже cap).
        let target_band_pt = natural_pt + 9.0;
        let band_right_px = 100.0 + target_band_pt / page.px_to_pt(1.0);
        let make = |justify: bool, band_right: f32| LineRun {
            rect: Rect::new(100.0, 0.0, 300.0, 20.0),
            text: line_text,
            size: HalfPoint::new(20),
            color: None,
            bold: false,
            italic: false,
            underline: false,
            fragments: &[],
            family: None,
            band_right_px: if justify { Some(band_right) } else { None },
        };
        let extra = justify_space_extra_px(&page, &mut registry, &make(true, band_right_px));
        assert!((extra * 3.0 - (target_band_pt - natural_pt) / page.px_to_pt(1.0)).abs() < 1e-2);
        assert!(
            justify_space_extra_px(&page, &mut registry, &make(false, band_right_px)).abs() < 1e-6
        );

        // Растяжение не ограничено прежним потолком 40% кегля: полоса на 30 pt
        // шире текста даёт ровно по 10 pt на каждый из трёх пробелов.
        let wide_band_pt = natural_pt + 30.0;
        let wide_right_px = 100.0 + wide_band_pt / page.px_to_pt(1.0);
        let wide = justify_space_extra_px(&page, &mut registry, &make(true, wide_right_px));
        assert!(
            (wide * page.px_to_pt(1.0) - 10.0).abs() < 1e-2,
            "wide={}",
            wide * page.px_to_pt(1.0)
        );
    }
    /// При `w:jc="both"` с прогонами X следующего фрагмента накапливается по
    /// целым `/W` ширинам PDF (а не float `fragment.x`): конец строки садится
    /// ровно в `band_right`, последние слова не уезжают вправо.
    #[test]
    fn justified_fragments_advance_cursor_by_pdf_widths() {
        let mut registry = FontRegistry::new(64);
        let page = PageGeometry::new(&PageConfig::default());
        let mut faces = FaceSet::default();
        faces.insert(Face::Regular);
        let embedded = EmbeddedFonts::from_faces(faces);
        let text = "alpha beta";
        let fragments = [
            doc_converter_docx::layout::LineFragment {
                range: 0..6,
                x: 0.0,
                width: 0.0,
                font_family: None,
                size: HalfPoint::new(20),
                bold: false,
                italic: false,
                underline: false,
                color: None,
                highlight: None,
                rtl: false,
                paragraph_index: None,
                run_index: None,
            },
            doc_converter_docx::layout::LineFragment {
                range: 6..10,
                // Специально неверный float X: PDF-курсор обязан его игнорировать.
                x: 1.0,
                width: 0.0,
                font_family: None,
                size: HalfPoint::new(20),
                bold: false,
                italic: false,
                underline: false,
                color: None,
                highlight: None,
                rtl: false,
                paragraph_index: None,
                run_index: None,
            },
        ];
        let size_pt = page.px_to_pt(half_points_to_px(20));
        let first_pt = pdf_natural_width_pt(&registry, None, Face::Regular, size_pt, "alpha ");
        let last_pt = pdf_natural_width_pt(&registry, None, Face::Regular, size_pt, "beta");
        let band_pt = first_pt + last_pt + 30.0;
        let band_right_px = 100.0 + band_pt / page.px_to_pt(1.0);
        let run = LineRun {
            rect: Rect::new(100.0, 0.0, 300.0, 20.0),
            text,
            size: HalfPoint::new(20),
            color: None,
            bold: false,
            italic: false,
            underline: false,
            fragments: &fragments,
            family: None,
            band_right_px: Some(band_right_px),
        };
        let mut ops = Vec::new();
        draw_line(&mut ops, &page, &embedded, &mut registry, run);
        let cursors: Vec<f32> = ops
            .iter()
            .filter_map(|op| match op {
                Op::SetTextCursor { pos } => Some(pos.x.0),
                _ => None,
            })
            .collect();
        assert_eq!(cursors.len(), 2, "по BT/ET на фрагмент");
        let expected_second = page.px_to_pt(100.0) + first_pt + 30.0;
        assert!(
            (cursors[1] - expected_second).abs() <= 0.051,
            "cursor={} expected={expected_second}",
            cursors[1]
        );
        // Конец строки = курсор последнего фрагмента + его /W ширина = band.
        let end_pt = cursors[1] + last_pt;
        let expected_band = page.px_to_pt(100.0) + band_pt;
        assert!(
            (end_pt - expected_band).abs() <= 0.051,
            "end={end_pt} band={expected_band}"
        );
    }

    #[test]
    fn justified_space_never_compresses_below_natural_width() {
        let mut registry = FontRegistry::new(64);
        let page = PageGeometry::new(&PageConfig::default());
        let line_text = "alpha beta gamma delta";
        let size_pt = page.px_to_pt(half_points_to_px(20));
        let natural_pt = pdf_natural_width_pt(&registry, None, Face::Regular, size_pt, line_text);
        // Полоса уже естественной ширины текста: выключка НЕ сжимает пробелы
        // (компрессия до -0,4 и -20 pt на пробел давала наложение и склейку слов
        // на заголовках с меткой списка). Ширину строки обеспечивает разбиватель.
        for deficit_pt in [1.2f32, 60.0] {
            let band_pt = natural_pt - deficit_pt;
            let band_right_px = 100.0 + band_pt / page.px_to_pt(1.0);
            let run = LineRun {
                rect: Rect::new(100.0, 0.0, 300.0, 20.0),
                text: line_text,
                size: HalfPoint::new(20),
                color: None,
                bold: false,
                italic: false,
                underline: false,
                fragments: &[],
                family: None,
                band_right_px: Some(band_right_px),
            };
            let extra = justify_space_extra_px(&page, &mut registry, &run);
            assert!(
                extra.abs() < 1e-6,
                "при natural > band добавка пробела равна 0, получено {extra}"
            );
        }
    }
}
