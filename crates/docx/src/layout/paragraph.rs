//! Раскладка одного абзаца: строки, интервалы и флаги переноса.
//!
//! [`layout_paragraph`] отдаёт строки с готовыми координатами, а о разрывах
//! страниц только сообщает (`w:keepNext`, `w:keepLines`, `w:pageBreakBefore`,
//! `w:widowControl`): решения принимает движок, у которого есть страница целиком.
//!
//! Метрики и начертание приходят из каскада ([`super::cascade`]): кегль, цвет,
//! гарнитура, жирный/курсив/подчёркивание, интервалы и отступы резолвятся из
//! `docDefaults`, стиля абзаца и прямого форматирования. Гарнитура резолвится в
//! шрифт реестра по имени семейства (`w:rFonts`), а строка несёт имя того лица,
//! которым измерена: painter ставит canvas'у ровно его, поэтому точки переноса
//! совпадают с картинкой.
//!
//! Абзац раскладывается как один поток текста: прогоны с разным кеглем,
//! начертанием и гарнитурой складываются в одну строку, пока её суммарная ширина
//! помещается в полосу набора ([`LineBreaker::break_spanned`]). Стиль знака
//! строка берёт у первого прогона (`Segment::at`): пока у строки нет спанов —
//! отдельного слайса, — «обычный **жирный** обычный» рисуется начертанием
//! первого слова, но переносится уже целиком.

use std::collections::HashMap;

use doc_converter_core::NodeId;
use doc_converter_render::font::{FontFaceKey, FontId};
use unicode_bidi::BidiClass;

use crate::list_label::ListLabel;
use crate::model::raw::{
    HalfPoint, ParagraphBorders, TabLeader, TabStop, TabStopKind, Twips, Underline,
};
use crate::model::{
    Anchor, Document, Highlight, Inline, InlineOrAnchor, Justification, LevelSuffix, Paragraph,
    Run, RunContent, RunEdits, StyleTable,
};

use super::cascade::{resolve_paragraph_styled, resolve_run_styled, ResolvedParagraph, StyleCache};
use super::engine::{twips_to_px, LayoutOptions, LayoutState};
use super::line_break::{largest_text_span, LineBreaker, LineRule, MetricSpan};

/// Строка абзаца после раскладки.
#[derive(Debug, Clone)]
pub struct Line {
    /// Текст строки.
    pub text: String,
    /// Позиция X от левого края страницы.
    pub x: f32,
    /// Ширина строки.
    pub width: f32,
    /// Высота строки.
    pub height: f32,
    /// Надбавка `w:line` (множитель) над базовым интерлиньяжем.
    ///
    /// `Exact`/`AtLeast` сюда не попадают — их высота не «надбавка»: на разрыве
    /// страницы в таблице отбрасывается только множитель, как и хвостовой
    /// `w:after` (см. `MeasuredBlock::line_rule_excess` в `layout/tables.rs`).
    pub line_rule_excess: f32,
    /// Цвет текста; `None` — цвет по умолчанию.
    pub color: Option<u32>,
    /// Имя гарнитуры, которым строка измерена и будет нарисована.
    ///
    /// Это `w:rFonts` прогона, если реестр знает такое семейство, и имя
    /// запасного лица ([`doc_converter_render::font::DEFAULT_FONT_FAMILY`]),
    /// если не знает: в кадр уходит ровно то имя, которое разрешилось в
    /// измеренный шрифт. `None` — документ гарнитуры не называл, и обе стороны
    /// берут умолчание реестра. Стиль знака берётся у первого прогона строки
    /// (см. `Segment::at`).
    pub font_family: Option<String>,
    /// Кегль (`w:sz`); в пиксели переводит [`half_points_to_px`].
    ///
    /// [`half_points_to_px`]: super::engine::half_points_to_px
    pub size: HalfPoint,
    /// Полужирный (`w:b`).
    pub bold: bool,
    /// Курсив (`w:i`).
    pub italic: bool,
    /// Подчёркивание (`w:u`), сведённое к факту: вид линии несёт только `DisplayList`.
    pub underline: bool,
    /// Фрагменты строки — по одному на отрезок с одним стилем знака.
    ///
    /// `Line` по-прежнему несёт стиль первого прогона: так её рисует canvas и
    /// так её читает PDF. Фрагменты — второй, аддитивный слой для `TextLayer`:
    /// они дают стиль и ширину каждой части, не меняя картинку.
    pub fragments: Vec<LineFragment>,
    /// Физическое выравнивание строки в её полосе набора.
    pub align: LineAlign,
    /// База строки по UAX #9: `true` — справа налево.
    pub rtl: bool,
}

/// Физическое выравнивание строки — без `w:jc`-семантики `Both`/`Distribute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineAlign {
    Left,
    Center,
    Right,
}

/// Отрезок строки с одним стилем знака.
///
/// `range` — байтовый диапазон в [`Line::text`] (не в тексте абзаца), поэтому
/// текст фрагмента — `line.text[range]` без второго хранилища строк.
#[derive(Debug, Clone)]
pub struct LineFragment {
    /// Байтовый диапазон в тексте строки.
    pub range: std::ops::Range<usize>,
    /// Смещение X от начала строки.
    pub x: f32,
    /// Ширина фрагмента.
    pub width: f32,
    /// Гарнитура, которой фрагмент измерен и будет нарисован.
    pub font_family: Option<String>,
    /// Кегль (`w:sz`) в полупунктах.
    pub size: HalfPoint,
    /// Полужирный (`w:b`).
    pub bold: bool,
    /// Курсив (`w:i`).
    pub italic: bool,
    /// Подчёркивание (`w:u`).
    pub underline: bool,
    /// Цвет текста `RRGGBB`; `None` — по умолчанию.
    pub color: Option<u32>,
    /// Фон под фрагментом `RRGGBB` (`w:highlight` или `w:rPr/w:shd`);
    /// `None` — подсветки нет.
    pub highlight: Option<u32>,
    /// Направление сильного скрипта фрагмента по UAX #9.
    pub rtl: bool,
    /// Индекс абзаца в теле документа (0-based); `None` — текст вне тела
    /// (ячейка таблицы, колонтитул).
    pub paragraph_index: Option<u32>,
    /// Индекс run'а в потоке абзаца (0-based); `None` — фрагмент не адресует
    /// правимый run (например, вычисленное поле).
    pub run_index: Option<u32>,
}

/// Результат раскладки абзаца.
#[derive(Debug, Clone)]
pub struct ParagraphLayout {
    /// Строки сверху вниз.
    pub lines: Vec<Line>,
    /// Интервал перед абзацем.
    pub space_before: f32,
    /// Интервал после абзаца.
    pub space_after: f32,
    /// Абзац начинает новую страницу (`w:pageBreakBefore`).
    pub page_break_before: bool,
    /// Не отрывать абзац от следующего (`w:keepNext`).
    pub keep_next: bool,
    /// Не разрывать абзац между страницами (`w:keepLines`).
    pub keep_lines: bool,
    /// Не оставлять одну строку в начале или конце страницы (`w:widowControl`).
    pub widow_control: bool,
    /// Плавающие объекты абзаца.
    pub anchors: Vec<Anchor>,
    /// Уровень заголовка из `w:outlineLvl` (0–8 соответствует h1–h9);
    /// `None` — обычный абзац.
    pub heading_level: Option<u8>,
    /// Границы абзаца (`w:pBdr`) с резолвленными отступами полосы набора.
    pub borders: ParagraphBordersSpec,
}

/// Границы абзаца (`w:pBdr`) вместе с полосой набора, по которой они рисуются.
///
/// Полоса здесь, а не в `Line`: она одна на абзац, а строка несёт ширину
/// текста, а не полосы. Двигатель добавляет сюда вертикаль и рисует линии
/// ([`super::borders::layout_paragraph_borders`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParagraphBordersSpec {
    /// Границы из каскада; `None` — абзац без рамки.
    pub borders: Option<ParagraphBorders>,
    /// Левая граница полосы набора с учётом `w:ind/@w:left`.
    pub left: f32,
    /// Правая граница полосы набора с учётом `w:ind/@w:right`.
    pub right: f32,
    /// Рисовать `w:between`: следующий абзац имеет те же границы.
    pub between_next: bool,
}

/// Отрезок абзаца с одним стилем знака: текст, метрики и начертание.
///
/// Абзац Word — один поток текста, а не набор независимых отрезков: отрезки
/// склеиваются в общий текст ([`ParagraphText`]), перенос идёт по суммарной
/// ширине ([`LineBreaker::break_spanned`]), и лишь метрики у частей строки
/// разные. Отрезок отвечает за две вещи: своими шрифтом и кеглем он меряет свою
/// часть строки, а его стиль знака строка берёт, если он её открыл.
///
/// Цвет, начертание и подчёркивание на ширину не влияют намеренно: одна система
/// ширин на экран и PDF держится на regular (ADR-0007), и нарезка по стилю знака
/// развалила бы «обычный **жирный** обычный» на три строки.
#[derive(Clone)]
struct Segment {
    /// Текст отрезка.
    text: String,
    /// Промежуток табуляции: занимает ширину, но не рисуется как пробелы.
    tab_gap: bool,
    /// Направление сильного скрипта отрезка по UAX #9.
    rtl: bool,
    /// Шрифт отрезка: разрешённый `w:rFonts` или запасное лицо реестра.
    font_id: FontId,
    /// Имя, которым отрезок уходит в кадр: совпадает с измеренным лицом.
    draw_family: Option<String>,
    /// Кегль (`w:sz`), полупункты.
    size: HalfPoint,
    /// Полужирный (`w:b`).
    bold: bool,
    /// Курсив (`w:i`).
    italic: bool,
    /// Подчёркивание (`w:u`).
    underline: bool,
    /// Цвет текста (`w:color`).
    color: Option<u32>,
    /// Фон под текстом (`w:highlight` или `w:rPr/w:shd`), `RRGGBB`.
    highlight: Option<u32>,
    /// Индекс абзаца в теле документа; `None` — текст вне тела.
    paragraph_index: Option<u32>,
    /// Индекс run'а в потоке абзаца; `None` — отрезок не адресует run.
    run_index: Option<u32>,
}

impl Segment {
    /// Начертание отрезка в реестре шрифтов.
    fn face(&self) -> FontFaceKey {
        FontFaceKey::of(self.bold, self.italic)
    }

    /// Отрезок, к которому относится байт `pos`.
    ///
    /// Строка начинается с него, и его стиль знака она несёт: спанов внутри
    /// строки пока нет, поэтому у строки один стиль на всю ширину.
    fn at<'a>(segments: &'a [Segment], starts: &[usize], pos: usize) -> &'a Segment {
        let index = starts
            .partition_point(|start| *start <= pos)
            .saturating_sub(1);
        &segments[index.min(segments.len() - 1)]
    }
}

/// Абзац как один текст: склеенные отрезки и спаны метрик по нему.
struct ParagraphText {
    /// Общий текст всех отрезков — то, по чему идёт перенос.
    text: String,
    /// Начало каждого отрезка в `text`: строка находит по нему свой стиль знака.
    starts: Vec<usize>,
    /// Спаны метрик по `text`: соседние отрезки с одним шрифтом и кеглем слиты,
    /// чтобы измерение слова не перебирало сотню прогонов абзаца.
    spans: Vec<MetricSpan>,
    /// Промежутки табуляций: их ширина не сжимается при `w:jc="both"`.
    tab_gaps: Vec<std::ops::Range<usize>>,
}

impl ParagraphText {
    /// Склеить отрезки в один текст и собрать спаны метрик.
    fn new(segments: &[Segment]) -> Self {
        let mut text = String::new();
        let mut starts = Vec::with_capacity(segments.len());
        let mut spans: Vec<MetricSpan> = Vec::new();
        let mut tab_gaps = Vec::new();

        for segment in segments {
            let start = text.len();
            text.push_str(&segment.text);
            if segment.tab_gap {
                tab_gaps.push(start..text.len());
            }
            starts.push(start);
            match spans.last_mut() {
                Some(last)
                    if last.font_id == segment.font_id
                        && last.size == segment.size
                        && last.face == segment.face() =>
                {
                    last.range.end = text.len();
                }
                _ => spans.push(MetricSpan {
                    range: start..text.len(),
                    font_id: segment.font_id,
                    size: segment.size,
                    face: segment.face(),
                }),
            }
        }
        Self {
            text,
            starts,
            spans,
            tab_gaps,
        }
    }

    /// Нарезать диапазон строки на фрагменты по границам отрезков.
    ///
    /// X считается той же меркой, что и ширина строки: префикс до фрагмента
    /// меряется спанами `MetricSpan`, поэтому второй системы ширин не
    /// появляется. Диапазоны фрагментов относительны тексту строки.
    fn fragments(
        &self,
        segments: &[Segment],
        line_range: std::ops::Range<usize>,
        breaker: &mut LineBreaker,
    ) -> Vec<LineFragment> {
        let mut fragments = Vec::new();
        let mut cursor = line_range.start;
        let mut x = 0.0;
        for (index, segment) in segments.iter().enumerate() {
            let start = self.starts[index].max(line_range.start);
            let end = self
                .starts
                .get(index + 1)
                .copied()
                .unwrap_or(self.text.len())
                .min(line_range.end);
            if start >= end {
                continue;
            }
            // Промежуток между фрагментами — обычно нулевой; если отрезок
            // начался до строки или между ними остались байты, они тоже
            // занимают ширину и не должны теряться.
            if start > cursor {
                x += breaker.measure_spanned(&self.text, &self.spans, cursor..start);
            }
            let width = breaker.measure_spanned(&self.text, &self.spans, start..end);
            if !segment.tab_gap {
                fragments.push(LineFragment {
                    range: (start - line_range.start)..(end - line_range.start),
                    x,
                    width,
                    font_family: segment.draw_family.clone(),
                    size: segment.size,
                    bold: segment.bold,
                    italic: segment.italic,
                    underline: segment.underline,
                    color: segment.color,
                    highlight: segment.highlight,
                    rtl: segment.rtl,
                    paragraph_index: segment.paragraph_index,
                    run_index: segment.run_index,
                });
            }
            x += width;
            cursor = end;
        }
        merge_adjacent(fragments)
    }
}

/// Слить соседние фрагменты строки, которые рисуются одинаково.
///
/// Word и `LibreOffice` пишут строку прогонами стиля знака, а не прогонами
/// документа: подчёркнутое поле даты в форме набрано десятком `w:r` по одному
/// символу, и без слияния каждый из них становится отдельным `Td` в PDF.
/// Слияние — только там, где оно ничего не меняет на картинке: совпадают
/// гарнитура, кегль, начертание, подчёркивание, цвет и фон, а границы
/// непрерывны — следующий фрагмент начинается ровно там, где кончился
/// предыдущий. Разрыв из-за табуляции или смены начертания даёт зазор в `x`,
/// и такие фрагменты остаются раздельными.
fn merge_adjacent(fragments: Vec<LineFragment>) -> Vec<LineFragment> {
    /// Допуск непрерывности: `x` и `width` — `f32` из сумм ширин глифов.
    const CONTINUOUS: f32 = 0.01;

    let mut merged: Vec<LineFragment> = Vec::with_capacity(fragments.len());
    for fragment in fragments {
        match merged.last_mut() {
            Some(last)
                if last.font_family == fragment.font_family
                    && last.size == fragment.size
                    && last.bold == fragment.bold
                    && last.italic == fragment.italic
                    && last.underline == fragment.underline
                    && last.color == fragment.color
                    && last.highlight == fragment.highlight
                    && last.rtl == fragment.rtl
                    && last.range.end == fragment.range.start
                    && (last.x + last.width - fragment.x).abs() <= CONTINUOUS =>
            {
                last.range.end = fragment.range.end;
                last.width = fragment.x + fragment.width - last.x;
            }
            _ => merged.push(fragment),
        }
    }
    merged
}

/// Подчёркивание знака, сведённое к факту.
///
/// У `ResolvedRPr.underline` три состояния, а не два: `None` — наследование не
/// тронуто, `Some(Underline::None)` — подчёркивание снято явно (`w:val="none"`).
/// Раскладке важен только факт, поэтому оба «нет» дают `false`.
fn is_underlined(underline: Option<&Underline>) -> bool {
    match underline {
        None | Some(Underline::None) => false,
        Some(_) => true,
    }
}

/// Собрать отрезки абзаца: текст прогонов с резолвленными метриками и стилем.
///
/// Гарнитура прогона разрешается в шрифт реестра по имени семейства — тем же
/// именем строка потом рисуется. Незарегистрированное семейство даёт запасное
/// лицо, и строка несёт его имя, а не имя из документа: иначе painter поставил
/// бы canvas'у шрифт, которым раскладка не мерила.
///
/// Гиперссылки и поля обходятся тем же `collect_runs`, что и в таблицах: текст
/// ссылки/оглавления — часть абзаца, и без него не только `TextLayer`, но и
/// canvas теряли содержимое.
#[allow(clippy::too_many_arguments)]
fn segments(
    styles: &StyleTable,
    paragraph: &Paragraph,
    resolved: &ResolvedParagraph,
    cache: &mut StyleCache,
    line_breaker: &LineBreaker,
    edits: Option<(&RunEdits, u32)>,
    run_indices: Option<&HashMap<NodeId, u32>>,
) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    let mut items = Vec::new();
    collect_segment_inlines(&paragraph.runs, &mut items);
    // Правок нет — замок слоя правок не трогается вовсе: горячий путь раскладки
    // платит за фичу только одним сравнением на абзац.
    let has_edits = edits.is_some_and(|(layer, _)| !layer.is_empty());
    let mut next = 0u32;
    for item in items {
        let Inline::Run(run) = item else {
            // Standalone `Inline::Break(Line)` (не внутри `Run`): явный разрыв строки.
            let rpr = &resolved.rpr;
            let family = rpr.font_family.as_deref();
            segments.push(Segment {
                text: "\n".to_owned(),
                tab_gap: false,
                rtl: false,
                font_id: line_breaker.resolve_family(family),
                draw_family: line_breaker.drawable_family(family).map(str::to_owned),
                size: rpr.size,
                bold: rpr.bold,
                italic: rpr.italic,
                underline: is_underlined(rpr.underline.as_ref()),
                color: rpr.color,
                highlight: rpr
                    .highlight
                    .as_ref()
                    .and_then(Highlight::rgb)
                    .or(rpr.shading),
                paragraph_index: edits.map(|(_, index)| index),
                run_index: None,
            });
            continue;
        };
        // Адрес run'а: карта по `NodeId` — когда абзац переписан подстановкой
        // вычисляемых полей и сквозная нумерация сдвинута; иначе — порядковый
        // номер в потоке.
        let run_index = if let Some(indices) = run_indices {
            indices.get(&run.id).copied()
        } else {
            let index = next;
            next += 1;
            Some(index)
        };
        let paragraph_index = edits.map(|(_, index)| index);
        let edited = if has_edits {
            edits.and_then(|(layer, index)| run_index.and_then(|run| layer.text(index, run)))
        } else {
            None
        };
        push_segment(
            &mut segments,
            styles,
            resolved,
            run,
            paragraph_index,
            run_index,
            edited.as_deref(),
            cache,
            line_breaker,
        );
    }
    segments
}

#[derive(Default)]
struct TabLayoutState {
    column: f32,
    rendered_column: f32,
    tab_index: usize,
    cursor: usize,
}

/// Развернуть `w:tab` в эквивалентный advance пробелами текущего run'а.
///
/// Позиции заданы от левого поля абзаца. Следующая явная left/start-остановка
/// заменяет default-сетку до себя; после последней явной работает сетка
/// `defaultTabStop`. Повторный tab на уже достигнутой остановке идёт к следующей.
/// Такой же порядок дают пробники `LibreOffice`.
/// Пробелы сохраняют один текстовый кадр для canvas и PDF; ошибка квантования —
/// не больше половины ширины пробела.
fn expand_tabs(
    segments: &mut Vec<Segment>,
    resolved: &ResolvedParagraph,
    default_tab_stop: Option<Twips>,
    line_band: f32,
    breaker: &mut LineBreaker,
    line_local_tabs: Option<&[Option<(f32, f32)>]>,
) -> Vec<std::ops::Range<usize>> {
    if !segments.iter().any(|segment| segment.text.contains('\t')) {
        return Vec::new();
    }
    let source = std::mem::take(segments);
    let default_step = twips_to_px(default_tab_stop.unwrap_or(Twips::new(720)));
    // `column`, `pos` таба и `line_local_tabs` отсчитываются от левого поля
    // страницы (`state.x`), а `line_band` — уже ширина без `ind.left` (от
    // `origin`); правая граница полосы в той же базе, что `pos`, — `line_band + left`.
    let right_limit = line_band + resolved.ppr.ind.left_px;
    let start_column = resolved.ppr.ind.left_px + resolved.ppr.ind.first_line_px;
    let mut state = TabLayoutState {
        column: start_column,
        rendered_column: start_column,
        ..TabLayoutState::default()
    };
    let mut tab_ranges = Vec::new();
    let mut expanded_segments = Vec::with_capacity(source.len());
    for seg_idx in 0..source.len() {
        expand_tab_segment(
            &source,
            seg_idx,
            resolved,
            default_step,
            right_limit,
            line_band,
            breaker,
            line_local_tabs,
            &mut state,
            &mut expanded_segments,
            &mut tab_ranges,
        );
    }
    *segments = expanded_segments;
    tab_ranges
}

#[allow(clippy::too_many_arguments)]
fn expand_tab_segment(
    source: &[Segment],
    seg_idx: usize,
    resolved: &ResolvedParagraph,
    default_step: f32,
    right_limit: f32,
    line_band: f32,
    breaker: &mut LineBreaker,
    line_local_tabs: Option<&[Option<(f32, f32)>]>,
    state: &mut TabLayoutState,
    expanded_segments: &mut Vec<Segment>,
    tab_ranges: &mut Vec<std::ops::Range<usize>>,
) {
    let segment = &source[seg_idx];
    if !segment.text.contains('\t') {
        let width =
            breaker.measure_text_face(&segment.text, segment.font_id, segment.face(), segment.size);
        state.column += width;
        state.rendered_column += width;
        state.cursor += segment.text.len();
        expanded_segments.push(segment.clone());
        return;
    }
    let mut pieces = segment.text.split('\t').peekable();
    while let Some(piece) = pieces.next() {
        let width = breaker.measure_text_face(piece, segment.font_id, segment.face(), segment.size);
        state.column += width;
        state.rendered_column += width;
        state.cursor += piece.len();
        if !piece.is_empty() {
            expanded_segments.push(Segment {
                text: piece.to_owned(),
                tab_gap: false,
                ..segment.clone()
            });
        }
        let Some(next) = pieces.peek().copied() else {
            break;
        };
        expand_tab_gap(
            source,
            seg_idx,
            next,
            resolved,
            default_step,
            right_limit,
            line_band,
            breaker,
            line_local_tabs,
            state,
            expanded_segments,
            tab_ranges,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_tab_gap(
    source: &[Segment],
    seg_idx: usize,
    next: &str,
    resolved: &ResolvedParagraph,
    default_step: f32,
    right_limit: f32,
    line_band: f32,
    breaker: &mut LineBreaker,
    line_local_tabs: Option<&[Option<(f32, f32)>]>,
    state: &mut TabLayoutState,
    expanded_segments: &mut Vec<Segment>,
    tab_ranges: &mut Vec<std::ops::Range<usize>>,
) {
    let segment = &source[seg_idx];
    if let Some(Some((lookup_col, rendered_col))) = line_local_tabs
        .and_then(|tabs| tabs.get(state.tab_index))
        .copied()
    {
        // Табулятор на перенесённой строке меряется от начала этой
        // строки; override в базе origin, переводим в базу левого поля.
        state.column = resolved.ppr.ind.left_px + lookup_col;
        state.rendered_column = resolved.ppr.ind.left_px + rendered_col;
    }
    state.tab_index += 1;
    let explicit = pick_explicit_tab(resolved, state.column, right_limit);

    // Right/End таб ставит конец следующего текста в позицию остановки,
    // Center — середину: для этого мерим текст сразу за этим табом до
    // следующего таба или конца строки (в т.ч. в следующих run'ах).
    let is_aligned_tab = explicit.is_some_and(|(_, kind, _)| {
        matches!(
            kind,
            TabStopKind::Right | TabStopKind::End | TabStopKind::Center
        )
    });
    let after_width = if is_aligned_tab {
        measure_after_tab(source, seg_idx, next, breaker, segment, line_band)
    } else {
        0.0
    };

    let (target_start, leader) = if let Some((pos, kind, leader)) = explicit {
        let start = match kind {
            TabStopKind::Right | TabStopKind::End => pos - after_width,
            TabStopKind::Center => pos - after_width / 2.0,
            _ => pos,
        }
        .max(state.rendered_column);
        (start, leader.clone())
    } else {
        let default = if default_step > 0.0 {
            ((state.column / default_step).floor() + 1.0) * default_step
        } else {
            right_limit
        };
        (
            default.min(right_limit.max(state.rendered_column)),
            TabLeader::None,
        )
    };
    let gap = (target_start - state.rendered_column).max(0.0);
    let (gap_text, is_space_gap) = tab_leader_text(&leader, gap, breaker, segment);
    let gap_start = state.cursor;
    state.cursor += gap_text.len();
    tab_ranges.push(gap_start..state.cursor);
    if !gap_text.is_empty() {
        let measured =
            breaker.measure_text_face(&gap_text, segment.font_id, segment.face(), segment.size);
        state.rendered_column += measured;
        expanded_segments.push(Segment {
            text: gap_text,
            tab_gap: is_space_gap,
            ..segment.clone()
        });
    }
    if target_start.is_finite() {
        state.column = target_start;
    }
}

fn pick_explicit_tab(
    resolved: &ResolvedParagraph,
    column: f32,
    right_limit: f32,
) -> Option<(f32, &TabStopKind, &TabLeader)> {
    // Правые/центральные остановки Word ставит вплотную к правому полю
    // (в этом TOC pos=9639 при ширине полосы 9637 твипов): такая
    // остановка прижимается к правому краю полосы, а не игнорируется.
    let right_edge = right_limit + twips_to_px(Twips::new(120));
    resolved
        .ppr
        .tabs
        .iter()
        .filter_map(|stop| {
            let is_rightish = matches!(
                stop.kind,
                TabStopKind::Right | TabStopKind::End | TabStopKind::Center
            );
            if !is_rightish && !matches!(stop.kind, TabStopKind::Left | TabStopKind::Start) {
                return None;
            }
            let raw_pos = twips_to_px(stop.val);
            let max_pos = if is_rightish {
                right_edge
            } else {
                right_limit + 0.01
            };
            (raw_pos > column + 0.01 && raw_pos <= max_pos).then_some((
                raw_pos.min(right_limit),
                &stop.kind,
                &stop.leader,
            ))
        })
        .filter(|(pos, _, _)| *pos > column + 0.01)
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

fn before_tab_or_break(s: &str) -> &str {
    s.split(['\t', '\n']).next().unwrap_or("")
}

/// Ширина текста сразу за табулятором (до следующего `\t` или `\n`) — для right/center выключки.
fn measure_after_tab(
    source: &[Segment],
    seg_idx: usize,
    immediate: &str,
    breaker: &mut LineBreaker,
    tab_segment: &Segment,
    line_band: f32,
) -> f32 {
    let first = before_tab_or_break(immediate);
    let mut width = breaker.measure_text_face(
        first,
        tab_segment.font_id,
        tab_segment.face(),
        tab_segment.size,
    );
    // `immediate` — остаток текущего сегмента до следующего `\t`; если в нём был
    // `\n`, дальше уже новая строка и ширина после неё не относится к этому табу.
    if !immediate.contains('\n') {
        for seg in source.iter().skip(seg_idx + 1) {
            if width > line_band {
                break;
            }
            let part = before_tab_or_break(&seg.text);
            width += breaker.measure_text_face(part, seg.font_id, seg.face(), seg.size);
            if seg.text.contains('\t') || seg.text.contains('\n') {
                break;
            }
        }
    }
    width
}

/// Текст заполнителя таба и флаг пробельного промежутка (`tab_gap`).
fn tab_leader_text(
    leader: &TabLeader,
    gap: f32,
    breaker: &mut LineBreaker,
    segment: &Segment,
) -> (String, bool) {
    let ch: Option<char> = match leader {
        TabLeader::Dot => Some('.'),
        TabLeader::MiddleDot => Some('·'),
        TabLeader::Hyphen | TabLeader::Heavy => Some('-'),
        TabLeader::Underscore => Some('_'),
        TabLeader::None | TabLeader::Other(_) => None,
    };
    if let Some(ch) = ch {
        let mut single = String::new();
        single.push(ch);
        let lw = breaker.measure_text_face(&single, segment.font_id, segment.face(), segment.size);
        if lw > 0.01 && gap > 0.0 {
            // `floor`, а не `round`: округление вверх на полточки увеличивало ширину
            // строки на доли px сверх полосы, и `break_spanned` переносил последнее
            // слово перед лидером на следующую строку вместе с точками.
            let mut count = 0usize;
            let mut remaining = gap - 0.5;
            while remaining >= lw {
                count += 1;
                remaining -= lw;
            }
            return ((0..count).map(|_| ch).collect(), false);
        }
    }

    let space = breaker.measure_text_face(" ", segment.font_id, segment.face(), segment.size);
    let mut text = String::new();
    if gap > 0.0 && space > 0.0 {
        let mut remaining = gap;
        loop {
            text.push(' ');
            remaining -= space;
            if remaining <= space * 0.5 {
                break;
            }
        }
    }
    (text, true)
}

/// Прогоны inline-элементов в порядке текста, с заходом в ссылки и поля.
///
/// `PAGE`/`NUMPAGES` уже подставлены `fields::resolve_paragraph` в обычные
/// `Inline::Run` до вызова раскладки. Поля, которые движок не вычисляет
/// (`PAGEREF`, `TOC`, `MERGEFIELD` и др.), показывают свой кэшированный
/// результат между `separate` и `end` (ADR-0069), а не исчезают.
/// Прогоны и standalone-разрывы строк в порядке потока (поля — через кэш `result`).
fn collect_segment_inlines<'a>(inlines: &'a [Inline], out: &mut Vec<&'a Inline>) {
    for inline in inlines {
        match inline {
            Inline::Run(_) | Inline::Break(crate::model::BreakKind::Line) => out.push(inline),
            Inline::Hyperlink(link) => collect_segment_inlines(&link.runs, out),
            Inline::Field(field) => collect_segment_inlines(&field.result, out),
            _ => {}
        }
    }
}

/// Отрезок одного прогона: текст с разрешённым по каскаду стилем знака.
///
/// `edited` — текст правки интерфейса: он замещает содержимое `w:t` run'а,
/// не трогая форматирование.
#[allow(clippy::too_many_arguments)]
fn push_segment(
    segments: &mut Vec<Segment>,
    styles: &StyleTable,
    resolved: &ResolvedParagraph,
    run: &Run,
    paragraph_index: Option<u32>,
    run_index: Option<u32>,
    edited: Option<&str>,
    cache: &mut StyleCache,
    line_breaker: &LineBreaker,
) {
    let raw_text = edited.map_or_else(|| run_text(run), str::to_owned);
    if raw_text.is_empty() {
        return;
    }
    let rpr = resolve_run_styled(styles, resolved, run, cache);
    // `w:caps` переводит текст в верхний регистр до измерения ширины и переносов:
    // и экран, и PDF получают один и тот же строковый текст в том же регистре,
    // что и LibreOffice, и меряют ширину уже заглавных глифов.
    let text = if rpr.all_caps {
        raw_text.to_uppercase()
    } else {
        raw_text
    };
    for (chunk, rtl) in split_script(&text, rpr.rtl) {
        // RTL-кусок меряется гарнитурой и кеглем сложной раскладки (`w:cs`/
        // `w:szCs`), LTR — обычными `w:rFonts`/`w:sz`. Координаты строки
        // складываются из этих ширин, поэтому смешивать их нельзя.
        let (family, size) = if rtl {
            (
                rpr.cs_font_family.as_deref().or(rpr.font_family.as_deref()),
                rpr.size_cs.unwrap_or(rpr.size),
            )
        } else {
            (rpr.font_family.as_deref(), rpr.size)
        };
        segments.push(Segment {
            text: chunk.to_owned(),
            tab_gap: false,
            rtl,
            font_id: line_breaker.resolve_family(family),
            draw_family: line_breaker.drawable_family(family).map(str::to_owned),
            size,
            bold: rpr.bold,
            italic: rpr.italic,
            underline: is_underlined(rpr.underline.as_ref()),
            color: rpr.color,
            // Именованное выделение сильнее заливки: Word пишет `w:highlight`,
            // когда его выбрали в интерфейсе, а `w:shd` — когда покрасили фон.
            highlight: rpr
                .highlight
                .as_ref()
                .and_then(Highlight::rgb)
                .or(rpr.shading),
            paragraph_index,
            run_index,
        });
    }
}

/// Разбить текст run'а на куски сильного направления.
///
/// Нейтральные символы (пробелы, знаки) примыкают к предыдущему сильному куску:
/// иначе пробел между арабскими словами уезжал бы в латинскую мерку. В начале
/// строки направление нейтралов задаёт `w:rtl` прогона.
fn split_script(text: &str, default_rtl: bool) -> Vec<(&str, bool)> {
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut current: Option<bool> = None;
    for (index, ch) in text.char_indices() {
        let rtl = match super::bidi::class(ch) {
            BidiClass::R | BidiClass::AL | BidiClass::AN => true,
            BidiClass::L => false,
            _ => current.unwrap_or(default_rtl),
        };
        match current {
            Some(previous) if previous != rtl => {
                chunks.push((&text[start..index], previous));
                start = index;
                current = Some(rtl);
            }
            None => current = Some(rtl),
            Some(_) => {}
        }
    }
    if start < text.len() {
        chunks.push((&text[start..], current.unwrap_or(default_rtl)));
    }
    chunks
}

/// Разложить абзац в строки.
///
/// Отступы `w:ind` сужают полосу набора абзаца, а `w:firstLine`/`w:hanging`
/// сдвигает только её первую строку. `state` задаёт левую границу и ширину
/// полосы набора, но не позицию Y: строки ставит движок, который ведёт курсор
/// страницы.
#[must_use]
pub fn layout_paragraph(
    document: &Document,
    paragraph: &Paragraph,
    state: &LayoutState,
    options: &LayoutOptions,
    cache: &mut StyleCache,
    line_breaker: &mut LineBreaker,
) -> ParagraphLayout {
    layout_paragraph_styled(
        &document.styles,
        paragraph,
        state,
        options,
        cache,
        line_breaker,
        None,
        document.settings.default_tab_stop,
        None,
        None,
    )
}

/// Разложить абзац тела (`paragraph_index` и адреса правок) или колонтитула
/// (`paragraph_index = None`) с опциональной меткой списка.
///
/// `run_indices` — адреса run'ов по `NodeId`, когда абзац переписан подстановкой
/// вычисляемых полей (без них сквозная нумерация совпадает с модельной).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn layout_paragraph_labeled(
    document: &Document,
    paragraph: &Paragraph,
    state: &LayoutState,
    options: &LayoutOptions,
    cache: &mut StyleCache,
    line_breaker: &mut LineBreaker,
    paragraph_index: Option<u32>,
    run_indices: Option<&HashMap<NodeId, u32>>,
    list_label: Option<&ListLabel>,
) -> ParagraphLayout {
    layout_paragraph_styled(
        &document.styles,
        paragraph,
        state,
        options,
        cache,
        line_breaker,
        list_label,
        document.settings.default_tab_stop,
        paragraph_index.map(|index| (&document.edits, index)),
        run_indices,
    )
}

type LaidLine = (super::line_break::SpannedLine, f32, f32);

// Параметры полосы/отступов и длина метки приходят из одного вызова `expand_and_break`
// (как у соседних функций раскладки строк этого модуля).
/// Первая визуальная строка с атомарной меткой списка: префикс `0..body_start`
/// (метка и разделитель) не разрывается, а тело укладывается в остаток полосы
/// `width_band - prefix_w`. Возвращает строку и байт, с которого продолжать тело.
#[allow(clippy::too_many_arguments)] // параметры одной строки из единого вызова `break_flow_lines`
fn break_labeled_first_line(
    flow: &ParagraphText,
    line_breaker: &mut LineBreaker,
    width_band: f32,
    line_x: f32,
    end: usize,
    lbl_len: usize,
    space_compression: Option<&[std::ops::Range<usize>]>,
) -> (LaidLine, usize) {
    let skip_ws = flow.text[lbl_len..end]
        .char_indices()
        .find(|(_, ch)| !ch.is_whitespace())
        .map_or(end - lbl_len, |(offset, _)| offset);
    let body_start = (lbl_len + skip_ws).min(end);
    let prefix_w = line_breaker.measure_spanned(&flow.text, &flow.spans, 0..body_start);
    let body_band = (width_band - prefix_w).max(1.0);
    let body_first = line_breaker
        .break_spanned_to(
            &flow.text,
            &flow.spans,
            body_band,
            body_start..end,
            Some(1),
            space_compression,
        )
        .into_iter()
        .next();
    let full_end = body_first.map_or(end, |line| line.range.end.max(body_start));
    let range = 0..full_end.max(body_start).min(end.max(lbl_len));
    let width = line_breaker.measure_spanned(&flow.text, &flow.spans, range.clone());
    (
        (
            LineBreaker::spanned_line(&flow.spans, range, width),
            line_x,
            width_band,
        ),
        full_end,
    )
}

#[allow(clippy::too_many_arguments)]
fn break_flow_lines(
    flow: &ParagraphText,
    line_breaker: &mut LineBreaker,
    origin: f32,
    band: f32,
    first_line_band: f32,
    first_line_indent: f32,
    space_compression: Option<&[std::ops::Range<usize>]>,
    label_len: Option<usize>,
) -> Vec<LaidLine> {
    let mut broken = Vec::new();
    let text = flow.text.as_str();
    let mut start = 0usize;
    let mut first_visual = true;
    loop {
        if start > text.len() {
            break;
        }
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |rel| start + rel);
        // Жёсткий сегмент `start..end` не содержит `\n`; первая полоса с отступом
        // первой строки действует только на самую первую визуальную строку абзаца,
        // хвост этого же жёсткого сегмента добивается обычной шириной `band`.
        let mut sub = start;
        let mut first_sub = true;
        loop {
            let is_para_first = first_visual && first_sub;
            let (width_band, line_x, limit) = if is_para_first && first_line_indent != 0.0 {
                (first_line_band, origin + first_line_indent, Some(1))
            } else {
                (band, origin, None)
            };
            // Метка списка атомарна: её байты не разбиваются на строки; полоса
            // тела первой строки сужается на измеренную ширину метки и разделителя.
            if let Some(lbl_len) = label_len.filter(|len| is_para_first && *len > 0 && *len <= end)
            {
                let (laid, next_sub) = break_labeled_first_line(
                    flow,
                    line_breaker,
                    width_band,
                    line_x,
                    end,
                    lbl_len,
                    space_compression,
                );
                broken.push(laid);
                sub = next_sub;
                first_sub = false;
                if sub >= end {
                    break;
                }
                continue;
            }
            let mut lines = line_breaker.break_spanned_to(
                &flow.text,
                &flow.spans,
                width_band,
                sub..end,
                limit,
                space_compression,
            );
            if limit == Some(1) && lines.len() == 1 {
                let line = lines.pop().expect("одна строка при limit=1");
                let next_sub = line.range.end;
                broken.push((line, line_x, width_band));
                first_sub = false;
                if next_sub >= end {
                    break;
                }
                sub = next_sub;
                continue;
            }
            if lines.is_empty() {
                if sub == end && !text.is_empty() {
                    broken.push((
                        LineBreaker::spanned_line(&flow.spans, sub..sub, 0.0),
                        line_x,
                        width_band,
                    ));
                }
                break;
            }
            broken.extend(lines.into_iter().map(|line| (line, line_x, width_band)));
            break;
        }
        if end == text.len() {
            break;
        }
        start = end + 1;
        first_visual = false;
    }
    broken
}

/// Развернуть табуляторы и разбить строки; для табуляторов на перенесённых
/// строках уточнить их целевую позицию от начала своей строки (второй проход).
#[allow(clippy::too_many_arguments)]
fn expand_and_break(
    base_segments: &[Segment],
    resolved: &ResolvedParagraph,
    default_tab_stop: Option<Twips>,
    line_breaker: &mut LineBreaker,
    origin: f32,
    band: f32,
    first_line_band: f32,
    first_line_indent: f32,
    jc_both: bool,
    label_len: Option<usize>,
) -> (Vec<Segment>, ParagraphText, Vec<LaidLine>) {
    let mut segments = base_segments.to_vec();
    let tab_ranges = expand_tabs(
        &mut segments,
        resolved,
        default_tab_stop,
        band,
        line_breaker,
        None,
    );
    let mut flow = ParagraphText::new(&segments);
    let compression = jc_both.then_some(flow.tab_gaps.as_slice());
    let mut broken = break_flow_lines(
        &flow,
        line_breaker,
        origin,
        band,
        first_line_band,
        first_line_indent,
        compression,
        label_len,
    );
    if broken.len() > 1 && !tab_ranges.is_empty() {
        let mut overrides: Vec<Option<(f32, f32)>> = vec![None; tab_ranges.len()];
        for (line, _, _) in broken.iter().skip(1) {
            for (tab_idx, gap) in tab_ranges.iter().enumerate() {
                if gap.start >= line.range.start && gap.start < line.range.end {
                    let local = line_breaker.measure_spanned(
                        &flow.text,
                        &flow.spans,
                        line.range.start..gap.start,
                    );
                    overrides[tab_idx] = Some((local, local));
                }
            }
        }
        if overrides.iter().any(Option::is_some) {
            let mut refined = base_segments.to_vec();
            let _ = expand_tabs(
                &mut refined,
                resolved,
                default_tab_stop,
                band,
                line_breaker,
                Some(&overrides),
            );
            let refined_flow = ParagraphText::new(&refined);
            let refined_compression = jc_both.then_some(refined_flow.tab_gaps.as_slice());
            let refined_broken = break_flow_lines(
                &refined_flow,
                line_breaker,
                origin,
                band,
                first_line_band,
                first_line_indent,
                refined_compression,
                label_len,
            );
            segments = refined;
            flow = refined_flow;
            broken = refined_broken;
        }
    }
    (segments, flow, broken)
}

/// Разложить абзац по явно данным стилям — путь абзаца в ячейке таблицы.
///
/// Тело документа приходит сюда через [`layout_paragraph`]; таблица знает только
/// `&StyleTable` (ею же разрешается `w:tblStyle`), и абзац ячейки резолвится тем
/// же каскадом, что и абзац тела. Раскладка у обоих путей одна: кегль, цвет,
/// начертание, `w:jc`, `w:ind` и межстрочный интервал считаются здесь, а
/// вертикаль строк ведёт владелец абзаца.
#[must_use]
#[allow(clippy::too_many_arguments)]
// Разбивка «текст → строки → фрагменты» живёт одним проходом: вынести
// фрагменты в отдельную функцию значило бы заново передать туда каскад,
// сегменты и мерку.
#[allow(clippy::too_many_lines)]
pub(crate) fn layout_paragraph_styled(
    styles: &StyleTable,
    paragraph: &Paragraph,
    state: &LayoutState,
    options: &LayoutOptions,
    cache: &mut StyleCache,
    line_breaker: &mut LineBreaker,
    list_label: Option<&ListLabel>,
    default_tab_stop: Option<Twips>,
    edits: Option<(&RunEdits, u32)>,
    run_indices: Option<&HashMap<NodeId, u32>>,
) -> ParagraphLayout {
    let mut resolved = resolve_paragraph_styled(styles, paragraph, cache);
    if let Some(label) = list_label {
        // Приоритет `w:ind` проверен пробниками LibreOffice: прямой `w:numPr` на
        // абзаце подтягивает `left` уровня нумерации (если нет прямого `ind.left`),
        // а `numPr`, унаследованный от стиля абзаца (`pStyle`), оставляет `left`
        // из каскада стилей (например `993` в стиле заголовка), дополняя его
        // `hanging` уровня. Выступ строки метки считается от `origin`.
        let direct_ind = paragraph.ppr.ind.as_ref();
        resolved.ppr.ind.left_px = match direct_ind.and_then(|ind| ind.left) {
            Some(left) => super::engine::twips_to_px(left),
            None if paragraph.ppr.num_pr.is_some() => {
                super::engine::twips_to_px(Twips::new(label.left_twips))
            }
            None => resolved.ppr.ind.left_px,
        };
        resolved.ppr.ind.first_line_px = match direct_ind.and_then(|ind| ind.hanging) {
            Some(hanging) => -super::engine::twips_to_px(hanging),
            None => match direct_ind.and_then(|ind| ind.first_line) {
                Some(first_line) => super::engine::twips_to_px(first_line),
                None => {
                    if label.hanging_twips != 0 {
                        -super::engine::twips_to_px(Twips::new(label.hanging_twips))
                    } else {
                        0.0
                    }
                }
            },
        };
        if label.suff == LevelSuffix::Tab {
            // Остановка табулятора на позиции начала текста (`left_px` от `state.x`).
            #[allow(clippy::cast_possible_truncation)]
            let pos_twips = (resolved.ppr.ind.left_px * 15.0).round() as i32;
            let val = Twips::new(pos_twips);
            if !resolved.ppr.tabs.iter().any(|stop| {
                stop.val == val && matches!(stop.kind, TabStopKind::Left | TabStopKind::Start)
            }) {
                resolved.ppr.tabs.push(TabStop {
                    val,
                    kind: TabStopKind::Left,
                    leader: TabLeader::None,
                });
            }
        }
    }
    let ind = resolved.ppr.ind;
    let jc = resolved.ppr.jc.as_ref();

    // Отступы слева и справа сужают полосу набора; первая строка получает ещё и
    // свой сдвиг — положительный отступ её сужает, выступ расширяет.
    let band = (options.effective_width(state.column_width) - ind.left_px - ind.right_px).max(0.0);
    let first_line_band = (band - ind.first_line_px).max(0.0);
    let origin = state.x + ind.left_px;

    let mut lines = Vec::new();
    let mut base_segments = segments(
        styles,
        paragraph,
        &resolved,
        cache,
        line_breaker,
        edits,
        run_indices,
    );
    if let Some(label) = list_label.filter(|label| !label.text.is_empty()) {
        let mut label_text = label.text.clone();
        match label.suff {
            LevelSuffix::Tab => label_text.push('\t'),
            LevelSuffix::Space => label_text.push(' '),
            LevelSuffix::Nothing => {}
        }
        let family = label
            .family
            .as_deref()
            .or(resolved.rpr.font_family.as_deref());
        base_segments.insert(
            0,
            Segment {
                text: label_text,
                tab_gap: false,
                rtl: false,
                font_id: line_breaker.resolve_family(family),
                draw_family: line_breaker.drawable_family(family).map(str::to_owned),
                size: label.size,
                bold: label.bold,
                italic: label.italic,
                underline: false,
                color: label.color,
                highlight: None,
                paragraph_index: None,
                run_index: None,
            },
        );
    }
    let label_len = list_label
        .filter(|label| !label.text.is_empty())
        .map(|label| label.text.len());
    let (segments, flow, broken) = expand_and_break(
        &base_segments,
        &resolved,
        default_tab_stop,
        line_breaker,
        origin,
        band,
        first_line_band,
        ind.first_line_px,
        matches!(jc, Some(Justification::Both)),
        label_len,
    );

    // База абзаца — из `w:bidi` или первого сильного символа. От неё зависят
    // выравнивание и направление строки в TextLayer.
    let rtl = super::bidi::base_rtl(&flow.text, resolved.ppr.bidi);

    // Стиль `Line` берётся у текста абзаца, а не у префикса маркера списка:
    // маркер рисуется своим `LineFragment` (например, шрифтом Symbol), а высота
    // строки и базовая линия PDF считаются по основному прогону.
    let first_body_pos = segments
        .iter()
        .position(|segment| segment.run_index.is_some())
        .and_then(|index| flow.starts.get(index))
        .copied()
        .unwrap_or(0);

    for (line, x, line_band) in broken {
        // Строка из одних мягко перенесённых пробелов (расширенный tab) не несёт
        // ни текста, ни явного разрыва: пустой кадр сверху абзаца не нужен. Строки
        // с явным `\n` пропускаем как обычные пустые строки Word. Если после
        // пропуска строк не осталось, ниже добавляется одна строка знака абзаца.
        let raw_text = &flow.text[line.range.clone()];
        if !line.range.is_empty() && raw_text.trim().is_empty() {
            continue;
        }
        // Начальные пробелы — позиционирование, а не повод сменить шрифт
        // видимого текста на шрифт пробельного run'а. Диапазон кадра начинается
        // с первого видимого символа, а измеренная ширина префикса сдвигает X.
        let line_text = &flow.text[line.range.clone()];
        let content_start = line.range.start + line_text.len()
            - line_text.trim_start_matches(char::is_whitespace).len();
        let leading_width =
            line_breaker.measure_spanned(&flow.text, &flow.spans, line.range.start..content_start);
        // Начальные пробелы занимают левую часть полосы при любом `w:jc`.
        // Выключка центрирует/прижимает уже видимый текст в оставшейся полосе:
        // для center это половина ширины префикса, для right префикс сокращается
        // из обеих частей формулы и итог совпадает с обычной правой выключкой.
        let positioned_width = leading_width;
        let style_pos = if line.range.start < first_body_pos && first_body_pos < line.range.end {
            first_body_pos
        } else {
            content_start
        };
        let style = Segment::at(&segments, &flow.starts, style_pos);
        // Высоту и шрифт берём по видимому тексту абзаца (не по маркеру списка);
        // у полностью пробельной строки остаётся прежний fallback.
        let span_end = line.range.end.max(style_pos);
        let (visible_size, visible_font) = largest_text_span(
            &flow.text,
            &flow.spans,
            &(style_pos.min(span_end)..span_end),
        );
        let size = if visible_size.value() > 0 {
            visible_size
        } else if line.max_size.value() > 0 {
            line.max_size
        } else {
            style.size
        };
        // Шрифт — того же прогона, что задал кегль; без спанов — отрезка,
        // открывшего строку. Высоту считает метрика именно этого шрифта.
        let font_id = visible_font.or(line.max_size_font).unwrap_or(style.font_id);
        let align = line_align(jc, rtl);
        let aligned_x = x + align_shift(
            jc,
            (line_band - positioned_width).max(0.0),
            line.width - leading_width,
            rtl,
        );
        let mut fragments = flow.fragments(&segments, content_start..line.range.end, line_breaker);
        let mut text = flow.text[content_start..line.range.end].to_owned();
        // `w:softHyphen` становится видимым дефисом только там, где перенос
        // действительно состоялся. `break_spanned` уже добавил его ширину к
        // строке; в кадр он уходит обычным `-`, чтобы PDF/TextLayer не отдавали
        // невидимый U+00AD вместо знака переноса.
        if text.ends_with('\u{00AD}') {
            let content_width = line_breaker.measure_spanned(
                &flow.text,
                &flow.spans,
                content_start..line.range.end,
            );
            let hyphen_width = line.width - leading_width - content_width;
            if hyphen_width > 0.01 {
                let source_len = text.len();
                if let Some(fragment) = fragments
                    .last_mut()
                    .filter(|fragment| fragment.range.end == source_len)
                {
                    fragment.range.end = source_len - '\u{00AD}'.len_utf8() + 1;
                    fragment.width += hyphen_width;
                }
                text.pop();
                text.push('-');
            }
        }
        lines.push(Line {
            text,
            x: aligned_x + if rtl { 0.0 } else { positioned_width },
            width: line.width - leading_width,
            height: line_breaker.line_height_for(font_id, size, resolved.ppr.spacing.line),
            line_rule_excess: line_rule_excess(
                line_breaker,
                font_id,
                size,
                resolved.ppr.spacing.line,
            ),
            color: style.color,
            font_family: style.draw_family.clone(),
            size: style.size,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            fragments,
            align,
            rtl,
        });
    }

    // Абзац без текста всё равно занимает строку — как метка абзаца в Word.
    // Высота и гарнитура берутся из `w:pPr/w:rPr`: в формах пустые абзацы
    // задают вертикальный интервал кеглем знака, а не кеглем обычного текста.
    if lines.is_empty() {
        let mark = &resolved.mark_rpr;
        let font_id = line_breaker.resolve_family(mark.font_family.as_deref());
        lines.push(Line {
            text: String::new(),
            x: origin + ind.first_line_px + align_shift(jc, first_line_band, 0.0, rtl),
            width: 0.0,
            height: line_breaker.line_height_for(font_id, mark.size, resolved.ppr.spacing.line),
            line_rule_excess: line_rule_excess(
                line_breaker,
                font_id,
                mark.size,
                resolved.ppr.spacing.line,
            ),
            color: None,
            // Пустая строка — метка абзаца: её стиль знака берётся из `pPr/rPr`,
            // откуда пришла и высота, а не из каскада обычных runs.
            font_family: line_breaker
                .drawable_family(mark.font_family.as_deref())
                .map(str::to_owned),
            size: mark.size,
            bold: mark.bold,
            italic: mark.italic,
            underline: is_underlined(mark.underline.as_ref()),
            fragments: Vec::new(),
            align: line_align(jc, rtl),
            rtl,
        });
    }

    // Прямой `<w:object>` хранится как `RunContent::Unknown` и не даёт текста в
    // `run_text`. Резервируем для его превью инлайн-бокс ширины и высоты из
    // `v:shape`: пустой текст ничего не рисует в PDF/канвасе, но строка получает
    // ровно высоту превью вместо высоты пустого знака абзаца, как в LibreOffice.
    let ole_boxes = super::ole::object_box_sizes(paragraph);
    if !ole_boxes.is_empty() {
        if let Some(template) = lines.first().cloned() {
            let all_empty = lines.iter().all(|l| l.text.trim().is_empty());
            let start_x = if all_empty {
                lines.clear();
                origin + ind.first_line_px
            } else {
                origin + ind.left_px
            };
            for (w_px, h_px) in ole_boxes {
                let mut line = template.clone();
                line.x = start_x;
                line.width = w_px;
                line.height = h_px;
                line.line_rule_excess = 0.0;
                lines.push(line);
            }
        }
    }

    let (border_before, border_after) =
        crate::layout::borders::vertical_spacing(resolved.ppr.p_bdr.as_ref());
    ParagraphLayout {
        lines,
        space_before: resolved.ppr.spacing.before_px + border_before,
        space_after: resolved.ppr.spacing.after_px + border_after,
        page_break_before: resolved.ppr.page_break_before,
        keep_next: resolved.ppr.keep_next,
        keep_lines: resolved.ppr.keep_lines,
        widow_control: resolved.ppr.widow_control,
        anchors: collect_anchors(paragraph),
        // `w:outlineLvl` 0-based; ARIA/HTML ждут 1-based уровень заголовка.
        heading_level: resolved
            .ppr
            .outline_lvl
            .map(|level| level.saturating_add(1).min(9)),
        borders: ParagraphBordersSpec {
            borders: resolved.ppr.p_bdr.clone(),
            left: origin,
            right: origin + band,
            between_next: false,
        },
    }
}

/// Собрать плавающие рисунки абзаца в порядке появления.
///
/// Встроенные рисунки (`wp:inline`) пропускаются: их место — в строке текста, а
/// не в списке размещаемых объектов. `w:drawing` встречается на двух уровнях —
/// прямо в абзаце (`Inline::Drawing`) и внутри run'а (`RunContent::Drawing`), —
/// поэтому обход рекурсивный.
fn collect_anchors(paragraph: &Paragraph) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    collect_inline_anchors(&paragraph.runs, &mut anchors);
    anchors
}

/// Обойти `Inline` и собрать анкоры; вложенные списки (гиперссылка, поле)
/// обходятся тем же порядком, что и текст в них.
fn collect_inline_anchors(inlines: &[Inline], anchors: &mut Vec<Anchor>) {
    for inline in inlines {
        match inline {
            Inline::Drawing(drawing) => push_anchor(drawing, anchors),
            Inline::Run(run) => {
                for content in &run.content {
                    if let RunContent::Drawing(drawing) = content {
                        push_anchor(drawing, anchors);
                    }
                }
            }
            Inline::Hyperlink(hyperlink) => collect_inline_anchors(&hyperlink.runs, anchors),
            Inline::Field(field) => collect_inline_anchors(&field.result, anchors),
            _ => {}
        }
    }
}

/// Добавить анкор рисунка; у встроенной картинки его нет.
fn push_anchor(drawing: &InlineOrAnchor, anchors: &mut Vec<Anchor>) {
    if let Some(anchor) = &drawing.anchor {
        anchors.push(anchor.clone());
    }
}

/// Текст run'а: `w:t` и `w:tab`; разрывы строк и рисунки обрабатываются отдельно.
fn run_text(run: &Run) -> String {
    run.content
        .iter()
        .filter_map(|content| match content {
            RunContent::Text(text) => Some(text.as_str()),
            RunContent::Tab => Some("\t"),
            // Мягкий разрыв строки (`w:br`/`w:cr` line): разделитель потока в
            // `ParagraphText.text`; `break_flow_lines` режет по нему диапазоны
            // без самого `\n`, поэтому в PDF/фрагменты `\n` не уходит.
            RunContent::Break(crate::model::BreakKind::Line) => Some("\n"),
            _ => None,
        })
        .collect()
}

/// Сдвиг строки внутри её полосы по `w:jc`.
///
/// `Both` и `Distribute` идут как начало строки: растянуть строку можно, лишь
/// зная, какие пробелы в ней растяжимы, — это отдельный слайс.
fn align_shift(jc: Option<&Justification>, band: f32, width: f32, rtl: bool) -> f32 {
    match line_align(jc, rtl) {
        LineAlign::Center => (band - width) / 2.0,
        LineAlign::Right => band - width,
        LineAlign::Left => 0.0,
    }
}

/// Физическое выравнивание строки для `TextLayer` и правого якоря canvas.
///
/// `Start`/`End` зависят от направления: в RTL `Start` — справа, `End` — слева.
/// Без явного `w:jc` RTL-абзац выравнивается вправо, как в Word.
fn line_align(jc: Option<&Justification>, rtl: bool) -> LineAlign {
    let start = if rtl {
        LineAlign::Right
    } else {
        LineAlign::Left
    };
    let end = if rtl {
        LineAlign::Left
    } else {
        LineAlign::Right
    };
    match jc {
        Some(Justification::Center) => LineAlign::Center,
        Some(Justification::Right) => LineAlign::Right,
        Some(Justification::Left) => LineAlign::Left,
        Some(Justification::Start) => start,
        Some(Justification::End) => end,
        Some(Justification::Both | Justification::Distribute | Justification::Other(_)) | None => {
            start
        }
    }
}

/// Надбавка `w:line` над базовым интерлиньяжем: только множитель `Auto` больше
/// единицы. `Exact`/`AtLeast` — не надбавка, а явная высота: на разрыве
/// страницы в таблице она не отбрасывается (см. `MeasuredBlock::line_rule_excess`
/// в `layout/tables.rs`).
fn line_rule_excess(
    breaker: &mut LineBreaker,
    font_id: FontId,
    size: HalfPoint,
    rule: LineRule,
) -> f32 {
    match rule {
        LineRule::Auto(multiplier) if multiplier > 1.0 => {
            let single = breaker.line_height_for(font_id, size, LineRule::Single);
            breaker.line_height_for(font_id, size, rule) - single
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::layout::engine::{half_points_to_px, twips_to_px};
    use crate::layout::float::emu_to_px;
    use crate::model::raw::{
        Color, HalfPoint, Highlight, Ind, LineSpacing, LineSpacingRule, ParagraphSpacing, RFonts,
        RawPPr, RawRPr, Shading, ShadingPattern, TabLeader, TabStop, Toggle, Underline,
    };
    use crate::model::{
        BlockItem, Body, DocDefaults, Extent, Hyperlink, InlineImage, InlineOrAnchor, Metadata,
        NumberingTable, PositionH, PositionV, RelFromH, RelFromV, Relationships, RunEdits,
        Settings, StyleTable, WrapKind,
    };
    use crate::Twips;
    use doc_converter_core::NodeId;
    use doc_converter_render::font::FontRegistry;

    /// Сравнить пиксели с допуском: `f32` в `assert_eq!` не пройдёт `clippy::float_cmp`.
    #[track_caller]
    fn assert_px(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < 0.01,
            "{what}: ожидалось {expected} px, получено {actual} px"
        );
    }

    /// Документ с пустым телом и заданными `docDefaults`.
    fn document_with_defaults(r_pr: RawRPr, p_pr: RawPPr) -> Document {
        Document {
            id: NodeId::ROOT,
            body: Body {
                id: NodeId::new(1),
                items: Vec::new(),
                sections: Vec::new(),
            },
            styles: StyleTable {
                doc_defaults: DocDefaults { r_pr, p_pr },
                ..StyleTable::default()
            },
            numbering: NumberingTable::default(),
            settings: Settings::default(),
            metadata: Metadata::default(),
            rels: Relationships::default(),
            footnotes: Vec::new(),
            endnotes: Vec::new(),
            comments: Vec::new(),
            headers: std::collections::BTreeMap::new(),
            footers: std::collections::BTreeMap::new(),
            warnings: Vec::new(),
            media: Vec::new(),
            edits: RunEdits::default(),
        }
    }

    /// Документ без стилей: каскад отдаёт умолчание `docDefaults` — 10 pt без `w:line`.
    fn document() -> Document {
        document_with_defaults(RawRPr::default(), RawPPr::default())
    }

    /// Полоса набора шириной 600 px от левого края страницы.
    fn state() -> LayoutState {
        LayoutState {
            x: 0.0,
            y: 0.0,
            column_index: 0,
            column_width: 600.0,
            column_x: 0.0,
            content_top: 0.0,
            content_bottom: 1000.0,
        }
    }

    /// Абзац из одного run'а с текстом и заданным `w:pPr`.
    fn paragraph(text: &str, ppr: RawPPr) -> Paragraph {
        Paragraph {
            runs: vec![Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Text(text.to_owned())],
                ..Run::default()
            })],
            ppr: Box::new(ppr),
            ..Paragraph::default()
        }
    }

    /// Разложить абзац в заданной полосе набора.
    fn layout(document: &Document, paragraph: &Paragraph, state: &LayoutState) -> ParagraphLayout {
        layout_with(document, paragraph, state, &mut FontRegistry::new(64))
    }

    /// Разложить абзац реестром с зарегистрированными семействами.
    fn layout_with(
        document: &Document,
        paragraph: &Paragraph,
        state: &LayoutState,
        fonts: &mut FontRegistry,
    ) -> ParagraphLayout {
        let mut line_breaker = LineBreaker::new(fonts, FontId::default());
        layout_paragraph(
            document,
            paragraph,
            state,
            &LayoutOptions::default(),
            &mut StyleCache::new(),
            &mut line_breaker,
        )
    }

    /// Полоса набора заданной ширины: ею проверяется перенос.
    fn state_with_width(column_width: f32) -> LayoutState {
        LayoutState {
            column_width,
            ..state()
        }
    }

    /// Абзац из прогонов: у каждого свой текст и свои `w:rPr`.
    fn paragraph_of_runs(runs: &[(&str, RawRPr)]) -> Paragraph {
        Paragraph {
            runs: runs
                .iter()
                .enumerate()
                .map(|(index, (text, r_pr))| {
                    Inline::Run(Run {
                        id: NodeId::new(index as u64 + 2),
                        content: vec![RunContent::Text((*text).to_owned())],
                        rpr: Box::new(r_pr.clone()),
                        ..Run::default()
                    })
                })
                .collect(),
            ..Paragraph::default()
        }
    }

    /// `w:rFonts` с одной гарнитурой.
    fn family(name: &str) -> RawRPr {
        RawRPr {
            r_fonts: Some(RFonts {
                ascii: Some(name.to_owned()),
                ..RFonts::default()
            }),
            ..RawRPr::default()
        }
    }

    /// Длинный текст: на 600 px он переносится, иначе проверить первую строку не на чем.
    const LONG_TEXT: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do \
                             eiusmod tempor incididunt ut labore et dolore magna aliqua ut enim";

    /// Подсветка и заливка знака доезжают до фрагмента строки: по нему оба
    /// рендерера рисуют фон под текстом.
    ///
    /// `w:highlight` (именованный цвет) сильнее `w:shd` (`w:fill`): Word пишет
    /// первое из интерфейса выделения, второе — когда красят фон знака.
    #[test]
    fn highlight_and_run_shading_reach_the_fragment() {
        let highlight = RawRPr {
            highlight: Some(Highlight::Yellow),
            ..RawRPr::default()
        };
        let shading = RawRPr {
            shd: Some(Shading {
                val: ShadingPattern::Clear,
                color: None,
                fill: Some(Color::Rgb(0x00FF_00CC)),
            }),
            ..RawRPr::default()
        };
        let paragraph = paragraph_of_runs(&[
            ("жёлтый ", highlight),
            ("заливка ", shading),
            ("обычный", RawRPr::default()),
        ]);
        let laid = layout(&document(), &paragraph, &state());
        let fragments = &laid.lines[0].fragments;

        assert_eq!(fragments.len(), 3, "стили знаков дают три фрагмента");
        assert_eq!(
            fragments[0].highlight,
            Some(0x00FF_FF00),
            "жёлтое выделение"
        );
        assert_eq!(fragments[1].highlight, Some(0x00FF_00CC), "заливка `w:shd`");
        assert_eq!(fragments[2].highlight, None, "обычный текст без фона");
    }

    #[test]
    fn underlined_date_fields_merge_runs_without_losing_tab_stops() {
        let underlined = RawRPr {
            u: Some(Underline::Single),
            ..RawRPr::default()
        };
        let caption = layout(
            &document(),
            &paragraph("(месяц, год)", RawPPr::default()),
            &state(),
        );
        assert_eq!(caption.lines[0].fragments.len(), 1, "подпись — один прогон");

        for label in ["Начало работ", "Окончание работ"] {
            let mut runs = vec![Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Text(label.to_owned())],
                ..Run::default()
            })];
            let contents = [
                RunContent::Tab,
                RunContent::Tab,
                RunContent::Text("   ".to_owned()),
                RunContent::Tab,
                RunContent::Text("0".to_owned()),
                RunContent::Text("8".to_owned()),
                RunContent::Text(".".to_owned()),
                RunContent::Text("10".to_owned()),
                RunContent::Text(".202".to_owned()),
                RunContent::Text("6".to_owned()),
                RunContent::Text(" ".to_owned()),
                RunContent::Text("г".to_owned()),
                RunContent::Text(".".to_owned()),
            ];
            runs.extend(contents.into_iter().enumerate().map(|(index, content)| {
                Inline::Run(Run {
                    id: NodeId::new(index as u64 + 3),
                    content: vec![content],
                    rpr: Box::new(underlined.clone()),
                    ..Run::default()
                })
            }));
            let paragraph = Paragraph {
                runs,
                ppr: Box::new(RawPPr {
                    tabs: vec![TabStop {
                        val: Twips::new(1985),
                        kind: TabStopKind::Left,
                        leader: TabLeader::None,
                    }],
                    ind: Some(Ind {
                        left: Some(Twips::new(284)),
                        ..Ind::default()
                    }),
                    ..RawPPr::default()
                }),
                ..Paragraph::default()
            };

            let laid = layout(&document(), &paragraph, &state());
            let fragments = &laid.lines[0].fragments;
            assert_eq!(
                fragments.len(),
                3,
                "{label}: label, пробелы поля и единая подчёркнутая дата, как у LibreOffice"
            );
            assert_eq!(&laid.lines[0].text[fragments[0].range.clone()], label);
            let blanks = &laid.lines[0].text[fragments[1].range.clone()];
            assert!(
                !blanks.is_empty() && blanks.trim().is_empty(),
                "{label}: литеральные пробелы поля сохранены: {blanks:?}"
            );
            let date = &laid.lines[0].text[fragments[2].range.clone()];
            assert_eq!(date, "08.10.2026 г.", "{label}: runs даты слиты");
            assert!(
                fragments[2].x > fragments[1].x + fragments[1].width,
                "{label}: табуляция перед датой осталась разрывом X"
            );
            assert!(fragments[2].underline, "{label}: поле подчёркнуто");
        }
    }

    #[test]
    fn flags_and_spacing_come_from_the_cascade() {
        let ppr = RawPPr {
            keep_next: Some(Toggle::On),
            keep_lines: Some(Toggle::Off),
            page_break_before: Some(Toggle::On),
            widow_control: Some(Toggle::Inherit),
            spacing: Some(ParagraphSpacing {
                before: Some(Twips::new(240)),
                after: Some(Twips::new(120)),
                ..ParagraphSpacing::default()
            }),
            ..RawPPr::default()
        };

        let layout = layout(&document(), &paragraph("hello", ppr), &state());

        assert!(layout.keep_next, "keepNext включён");
        assert!(!layout.keep_lines, "keepLines выключен явно");
        assert!(layout.page_break_before, "pageBreakBefore включён");
        assert!(
            layout.widow_control,
            "widowControl включён в Word по умолчанию, а `inherit` его не снимает"
        );
        assert_px(layout.space_before, 16.0, "before 240 twips");
        assert_px(layout.space_after, 8.0, "after 120 twips");
        assert!(
            layout.anchors.is_empty(),
            "в текстовом абзаце плавающих рисунков нет"
        );
        assert_eq!(layout.lines.len(), 1, "короткий текст — одна строка");
        assert_eq!(layout.lines[0].text, "hello");
        assert_px(layout.lines[0].x, 0.0, "без отступов строка у левого края");
        assert_px(layout.lines[0].height, 16.276_041, "10 pt без `w:line`");
        assert_eq!(layout.lines[0].color, None);
    }

    /// Ожидаемая высота строки через общий API `mso1_line_metrics` (проверяем,
    /// что каскад передал верный кегль/множитель, а не старую формулу кегля).
    #[allow(clippy::cast_precision_loss)]
    fn expected_line_height(hp: HalfPoint, multiplier: f32) -> f32 {
        let fonts = FontRegistry::new(64);
        let m = fonts.mso1_line_metrics(
            doc_converter_render::font::DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            hp.value() * 10,
        );
        let twips = crate::layout::line_break::auto_line_twips(m.height_twips, multiplier);
        twips as f32 / 15.0
    }

    #[test]
    fn size_comes_from_the_document_defaults() {
        let document = document_with_defaults(
            RawRPr {
                sz: Some(HalfPoint::new(22)),
                ..RawRPr::default()
            },
            RawPPr::default(),
        );

        let layout = layout(&document, &paragraph("hello", RawPPr::default()), &state());

        // 11 pt с квантованием mm100/twips по метрике Carlito 2500/2048 em.
        assert_px(
            layout.lines[0].height,
            expected_line_height(HalfPoint::new(22), 1.0),
            "кегль docDefaults",
        );
    }

    #[test]
    fn line_rule_sets_the_height() {
        // 10 pt с множителем 1.5 — от квантованного одинарного интерлиньяжа;
        // абсолютные правила — twips без изменений.
        let cases = [
            (
                LineSpacing::new(360),
                LineSpacingRule::Auto,
                expected_line_height(HalfPoint::new(20), 1.5),
            ),
            (LineSpacing::new(240), LineSpacingRule::Exact, 16.0),
            (LineSpacing::new(720), LineSpacingRule::AtLeast, 48.0),
        ];

        for (line, rule, expected) in cases {
            let ppr = RawPPr {
                spacing: Some(ParagraphSpacing {
                    line: Some(line),
                    line_rule: Some(rule),
                    ..ParagraphSpacing::default()
                }),
                ..RawPPr::default()
            };
            let layout = layout(&document(), &paragraph("hello", ppr), &state());
            assert_px(
                layout.lines[0].height,
                expected,
                "высота строки по `w:line`",
            );
        }
    }

    #[test]
    fn inline_break_line_and_page_run_break_behave_as_line_and_page_only() {
        let run = |id: u64, text: &str| {
            Inline::Run(Run {
                id: NodeId::new(id),
                content: vec![RunContent::Text(text.to_owned())],
                ..Run::default()
            })
        };
        let mut p = paragraph("Хвост", RawPPr::default());
        p.runs = vec![
            run(1, "Голова"),
            Inline::Break(crate::model::BreakKind::Line),
            Inline::Run(Run {
                id: NodeId::new(3),
                content: vec![RunContent::Break(crate::model::BreakKind::Line)],
                ..Run::default()
            }),
            run(4, "Конец"),
        ];
        let layout = layout(&document(), &p, &state());
        assert_eq!(
            layout
                .lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>(),
            vec!["Голова", "", "Конец"],
        );
        assert!(layout.lines.iter().all(|l| !l.text.contains('\n')));

        // Прямой page break в run не превращается в строку `\n`.
        assert_eq!(
            run_text(&Run {
                content: vec![RunContent::Break(crate::model::BreakKind::Page)],
                ..Run::default()
            }),
            ""
        );
    }

    fn make_list_label(text: &str, size_hp: i32) -> ListLabel {
        ListLabel {
            text: text.to_owned(),
            left_twips: 240,
            hanging_twips: 240,
            suff: LevelSuffix::Tab,
            family: None,
            size: HalfPoint::new(size_hp),
            bold: false,
            italic: false,
            color: None,
        }
    }

    fn layout_with_label_for_test(
        text: &str,
        ppr: RawPPr,
        label: Option<&ListLabel>,
        width: f32,
    ) -> ParagraphLayout {
        let doc = document();
        let mut p = paragraph(text, ppr);
        if let Some(Inline::Run(run)) = p.runs.first_mut() {
            run.rpr.sz = Some(HalfPoint::new(20));
        }
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        layout_paragraph_styled(
            &doc.styles,
            &p,
            &state_with_width(width),
            &LayoutOptions::default(),
            &mut StyleCache::new(),
            &mut breaker,
            label,
            Some(Twips::new(720)),
            None,
            None,
        )
    }

    #[test]
    fn list_label_never_wraps_internally_and_body_does_not_overlap() {
        let ppr = RawPPr {
            ind: Some(crate::model::raw::Ind {
                left: Some(Twips::new(240)),
                hanging: Some(Twips::new(240)),
                ..crate::model::raw::Ind::default()
            }),
            ..RawPPr::default()
        };
        // Ширина полосы 90 px при left=16 px: first_line_band узкая и уже метки «БТ-01.».
        let laid = layout_with_label_for_test(
            "СловоПеренос ДлинноеСловоДляПереносаСтроки",
            ppr.clone(),
            Some(&make_list_label("БТ-01.", 20)),
            90.0,
        );
        assert!(
            laid.lines.len() >= 2,
            "тело должно переноситься: {}",
            laid.lines.len()
        );
        let l0 = &laid.lines[0];
        let label_frag = l0
            .fragments
            .iter()
            .find(|f| &l0.text[f.range.clone()] == "БТ-01.")
            .unwrap_or_else(|| panic!("полная метка одним фрагментом в строке 1: {:?}", l0.text));
        assert!(
            !l0.text.contains("БТ-\n") && !l0.text.contains("БТ-\r"),
            "в строке метки нет перевода строки"
        );
        assert!(
            laid.lines
                .iter()
                .skip(1)
                .all(|line| !line.text.contains("01.")),
            "суффикс 01. метки не уходит на строки переноса тела"
        );
        let label_end_x = label_frag.x + label_frag.width;
        for frag in &l0.fragments {
            if frag.range.start >= label_frag.range.end {
                assert!(
                    frag.x >= label_end_x - 0.05,
                    "текст после метки не накладывается на неё: frag.x={} label_end_x={label_end_x}",
                    frag.x
                );
            }
        }

        let long_label = make_list_label("10.20.30.", 20);
        let laid2 = layout_with_label_for_test("Текст проверки", ppr, Some(&long_label), 70.0);
        assert!(
            laid2.lines[0]
                .fragments
                .iter()
                .any(|f| &laid2.lines[0].text[f.range.clone()] == "10.20.30."),
            "точечная метка тоже не разрывается: {:?}",
            laid2.lines[0].text
        );
    }

    #[test]
    fn list_label_fragment_never_raises_body_line_height() {
        let ppr = RawPPr::default();
        let plain = layout_with_label_for_test("Строка с кеглем десять", ppr.clone(), None, 300.0);
        let big_label = make_list_label("•", 48);
        let labeled =
            layout_with_label_for_test("Строка с кеглем десять", ppr, Some(&big_label), 300.0);
        assert_eq!(plain.lines.len(), labeled.lines.len());
        assert!(
            (labeled.lines[0].height - plain.lines[0].height).abs() < 0.01,
            "метка 24 pt не должна раздувать высоту строки текста 10 pt: label_h={} plain_h={}",
            labeled.lines[0].height,
            plain.lines[0].height
        );
    }

    #[test]
    fn indents_narrow_the_band_and_shift_the_first_line() {
        let indented = RawPPr {
            ind: Some(Ind {
                left: Some(Twips::new(720)),
                right: Some(Twips::new(240)),
                ..Ind::default()
            }),
            ..RawPPr::default()
        };
        let layout = layout(&document(), &paragraph(LONG_TEXT, indented), &state());

        assert!(layout.lines.len() > 1, "длинный текст переносится");
        for line in &layout.lines {
            assert_px(line.x, 48.0, "отступ слева 720 twips");
            assert!(
                line.width <= 600.0 - 48.0 - 16.0 + 0.01,
                "строка шире полосы между отступами: {}",
                line.width
            );
        }
    }

    #[test]
    fn first_line_indent_moves_only_the_first_line() {
        let ppr = RawPPr {
            ind: Some(Ind {
                first_line: Some(Twips::new(720)),
                ..Ind::default()
            }),
            ..RawPPr::default()
        };
        let layout = layout(&document(), &paragraph(LONG_TEXT, ppr), &state());

        assert!(layout.lines.len() > 1, "длинный текст переносится");
        assert_px(layout.lines[0].x, 48.0, "первая строка со отступом");
        assert_px(layout.lines[1].x, 0.0, "последующие строки — без отступа");
    }

    #[test]
    fn hanging_indent_pulls_the_first_line_left() {
        let ppr = RawPPr {
            ind: Some(Ind {
                left: Some(Twips::new(1440)),
                hanging: Some(Twips::new(360)),
                ..Ind::default()
            }),
            ..RawPPr::default()
        };
        let layout = layout(&document(), &paragraph(LONG_TEXT, ppr), &state());

        assert!(layout.lines.len() > 1, "длинный текст переносится");
        assert_px(layout.lines[0].x, 96.0 - 24.0, "выступ первой строки");
        assert_px(
            layout.lines[1].x,
            96.0,
            "последующие строки — по отступу слева",
        );
    }

    #[test]
    fn alignment_shifts_the_line_inside_its_band() {
        let document = document();
        let jc = |value: Justification| RawPPr {
            jc: Some(value),
            ..RawPPr::default()
        };

        let left = layout(
            &document,
            &paragraph("short", jc(Justification::Left)),
            &state(),
        );
        let center = layout(
            &document,
            &paragraph("short", jc(Justification::Center)),
            &state(),
        );
        let right = layout(
            &document,
            &paragraph("short", jc(Justification::Right)),
            &state(),
        );
        let both = layout(
            &document,
            &paragraph("short", jc(Justification::Both)),
            &state(),
        );
        let width = left.lines[0].width;

        assert_px(left.lines[0].x, 0.0, "по левому краю");
        assert_px(center.lines[0].x, (600.0 - width) / 2.0, "по центру");
        assert_px(right.lines[0].x, 600.0 - width, "по правому краю");
        assert_px(both.lines[0].x, 0.0, "по ширине пока как по левому краю");
    }

    #[test]
    fn a_paragraph_without_text_takes_one_empty_line() {
        let defaults = document_with_defaults(
            RawRPr {
                sz: Some(HalfPoint::new(22)),
                ..RawRPr::default()
            },
            RawPPr::default(),
        );

        let layout = layout(&defaults, &paragraph("", RawPPr::default()), &state());

        assert_eq!(
            layout.lines.len(),
            1,
            "абзац без текста — одна пустая строка"
        );
        assert_eq!(layout.lines[0].text, "");
        assert_px(layout.lines[0].x, 0.0, "строка стоит у левого края полосы");
        assert_px(
            layout.lines[0].height,
            expected_line_height(HalfPoint::new(22), 1.0),
            "высота пустой строки — из каскада, а не из умолчания движка",
        );
    }

    #[test]
    fn empty_paragraph_height_uses_the_paragraph_mark_size() {
        let defaults = document_with_defaults(
            RawRPr {
                sz: Some(HalfPoint::new(22)),
                ..RawRPr::default()
            },
            RawPPr::default(),
        );
        let paragraph = Paragraph {
            mark_rpr: Box::new(RawRPr {
                sz: Some(HalfPoint::new(2)),
                ..RawRPr::default()
            }),
            ..paragraph("", RawPPr::default())
        };

        let layout = layout(&defaults, &paragraph, &state());

        assert_eq!(layout.lines.len(), 1);
        assert_eq!(layout.lines[0].size, HalfPoint::new(2));
        // `w:sz=2` — 1 pt (метрика Carlito с квантованием mm100/twips);
        // кегль docDefaults (11 pt) здесь применяться не должен.
        assert_px(
            layout.lines[0].height,
            expected_line_height(HalfPoint::new(2), 1.0),
            "пустой абзац имеет высоту строки знака абзаца",
        );
    }

    #[test]
    fn run_colour_reaches_the_line() {
        let paragraph = Paragraph {
            runs: vec![Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Text("colored".to_owned())],
                rpr: Box::new(RawRPr {
                    color: Some(Color::Rgb(0x00FF_0000)),
                    ..RawRPr::default()
                }),
                ..Run::default()
            })],
            ..Paragraph::default()
        };

        let layout = layout(&document(), &paragraph, &state());

        assert_eq!(layout.lines[0].color, Some(0xFF_0000), "цвет run'а");
    }

    /// Абзац из одного run'а с заданными `w:rPr`: проверяются свойства знака,
    /// а не абзаца.
    fn styled_paragraph(text: &str, r_pr: RawRPr) -> Paragraph {
        Paragraph {
            runs: vec![Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Text(text.to_owned())],
                rpr: Box::new(r_pr),
                ..Run::default()
            })],
            ..Paragraph::default()
        }
    }

    /// Стиль знака run'а доезжает до строки: гарнитура, курсив и подчёркивание.
    ///
    /// Кегль здесь — умолчание каскада (10 pt); кегль из `docDefaults` проверяет
    /// соседний тест, а `bold` — тест заголовка.
    #[test]
    fn run_style_reaches_the_line() {
        let paragraph = styled_paragraph(
            "styled",
            RawRPr {
                r_fonts: Some(RFonts {
                    ascii: Some("Georgia".to_owned()),
                    ..RFonts::default()
                }),
                i: Some(Toggle::On),
                u: Some(Underline::Single),
                ..RawRPr::default()
            },
        );

        let fallback = layout(&document(), &paragraph, &state());
        assert_eq!(
            fallback.lines[0].font_family.as_deref(),
            Some(doc_converter_render::font::DEFAULT_FONT_FAMILY),
            "гарнитуры нет в реестре — строка несёт имя запасного лица"
        );

        let mut fonts = FontRegistry::new(64);
        fonts
            .register_family(
                "Georgia",
                doc_converter_render::font::default_font_bytes().to_vec(),
            )
            .expect("Georgia регистрируется");
        let styled = layout_with(&document(), &paragraph, &state(), &mut fonts);
        let line = &styled.lines[0];

        assert_eq!(
            line.font_family.as_deref(),
            Some("Georgia"),
            "w:rFonts w:ascii"
        );
        assert!(line.italic, "w:i");
        assert!(line.underline, "w:u single");
        assert!(!line.bold, "w:b не задан");
        assert_eq!(line.size, HalfPoint::new(20), "10 pt по умолчанию");
        assert_px(
            half_points_to_px(line.size.value()),
            13.333_333,
            "кегль в пикселях",
        );
    }

    /// Гарнитура решает, где строке переноситься: одно и то же предложение в
    /// разных семействах ломается по-разному, и меряет его то самое лицо,
    /// которым строка названа.
    ///
    /// Байты для семейств берутся готовые — regular и bold Carlito: проверяется
    /// не конкретный шрифт, а то, что имя `w:rFonts` доводит до измерения и до кадра.
    #[test]
    fn family_decides_where_the_line_breaks() {
        let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor";
        let size = HalfPoint::new(20);
        let mut fonts = FontRegistry::new(1024);
        let narrow = fonts
            .register_family(
                "Arial",
                doc_converter_render::font::default_font_bytes().to_vec(),
            )
            .expect("Arial регистрируется");
        let wide = fonts
            .register_family(
                "Times New Roman",
                doc_converter_render::font::bold_font_bytes().to_vec(),
            )
            .expect("Times New Roman регистрируется");
        assert_ne!(narrow, wide, "семейства — разные лица реестра");

        // Полосу берём между ширинами одного и того же куска у двух лиц: узкому
        // он влезает, широкому — нет, и первые строки обязаны разойтись.
        // Половина предложения этого не даёт: разница в считаные проценты тонет
        // в запасе до границы соседнего слова, и перенос совпадает.
        let clause = "Lorem ipsum dolor sit amet,";
        let (narrow_clause, wide_clause) = {
            let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
            (
                breaker.measure_text(clause, narrow, size),
                breaker.measure_text(clause, wide, size),
            )
        };
        assert!(
            (narrow_clause - wide_clause).abs() > 1.0,
            "тест вырождается, если лица меряют одинаково: {narrow_clause} и {wide_clause}"
        );

        let band = f32::midpoint(narrow_clause, wide_clause);
        let arial = layout_with(
            &document(),
            &paragraph_of_runs(&[(text, family("Arial"))]),
            &state_with_width(band),
            &mut fonts,
        );
        let times = layout_with(
            &document(),
            &paragraph_of_runs(&[(text, family("Times New Roman"))]),
            &state_with_width(band),
            &mut fonts,
        );

        assert_eq!(
            arial.lines[0].font_family.as_deref(),
            Some("Arial"),
            "строка названа семейством документа"
        );
        assert_eq!(
            times.lines[0].font_family.as_deref(),
            Some("Times New Roman"),
            "и второе — своим"
        );
        let arial_lines: Vec<&str> = arial.lines.iter().map(|line| line.text.as_str()).collect();
        let times_lines: Vec<&str> = times.lines.iter().map(|line| line.text.as_str()).collect();
        assert_ne!(
            arial_lines, times_lines,
            "разные лица — разные точки переноса"
        );
        assert!(
            times_lines.len() > 1,
            "предложение шире полосы — строка обязана переноситься"
        );
        // И мерена каждая строка своим лицом: ширина равна измерению тем
        // шрифтом, которым строка названа.
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        for (layout, font_id) in [(&arial, narrow), (&times, wide)] {
            for line in &layout.lines {
                assert_px(
                    line.width,
                    breaker.measure_text(&line.text, font_id, size),
                    "ширина строки мерена её лицом",
                );
            }
        }
    }

    #[test]
    fn leading_spaces_stay_in_the_first_line() {
        let spaced = layout(
            &document(),
            &paragraph("   positioned", RawPPr::default()),
            &state(),
        );
        let plain = layout(
            &document(),
            &paragraph("positioned", RawPPr::default()),
            &state(),
        );

        assert_eq!(spaced.lines[0].text, "positioned");
        assert!(
            spaced.lines[0].x > plain.lines[0].x,
            "начальные пробелы сдвигают видимый текст вправо"
        );
        assert_px(
            spaced.lines[0].width,
            plain.lines[0].width,
            "пробельный префикс не входит в ширину кадра текста",
        );

        let centered_spaced = layout(
            &document(),
            &paragraph(
                "   positioned",
                RawPPr {
                    jc: Some(Justification::Center),
                    ..RawPPr::default()
                },
            ),
            &state(),
        );
        let centered_plain = layout(
            &document(),
            &paragraph(
                "positioned",
                RawPPr {
                    jc: Some(Justification::Center),
                    ..RawPPr::default()
                },
            ),
            &state(),
        );
        assert_px(
            centered_spaced.lines[0].x - centered_plain.lines[0].x,
            (spaced.lines[0].x - plain.lines[0].x) / 2.0,
            "center выравнивает видимый текст в полосе после начальных пробелов",
        );
    }

    #[test]
    fn leading_space_run_does_not_raise_the_visible_line() {
        let spaced = layout(
            &document(),
            &paragraph_of_runs(&[
                (
                    "   ",
                    RawRPr {
                        sz: Some(HalfPoint::new(22)),
                        ..RawRPr::default()
                    },
                ),
                (
                    "positioned",
                    RawRPr {
                        sz: Some(HalfPoint::new(18)),
                        ..RawRPr::default()
                    },
                ),
            ]),
            &state(),
        );
        let plain = layout(
            &document(),
            &paragraph_of_runs(&[(
                "positioned",
                RawRPr {
                    sz: Some(HalfPoint::new(18)),
                    ..RawRPr::default()
                },
            )]),
            &state(),
        );

        assert_px(
            spaced.lines[0].height,
            plain.lines[0].height,
            "кегль positioning-пробелов не увеличивает строку",
        );
        assert_eq!(spaced.lines[0].text, plain.lines[0].text);
    }

    #[test]
    fn leading_spaces_add_to_the_left_indent() {
        let indented = RawPPr {
            ind: Some(Ind {
                left: Some(Twips::new(284)),
                right: Some(Twips::new(72)),
                ..Ind::default()
            }),
            ..RawPPr::default()
        };
        let spaced = layout(
            &document(),
            &paragraph("   positioned", indented.clone()),
            &state(),
        );
        let plain = layout(&document(), &paragraph("positioned", indented), &state());

        assert!(spaced.lines[0].x > plain.lines[0].x + 1.0);
        assert_eq!(spaced.lines[0].text, "positioned");

        let justified = layout(
            &document(),
            &paragraph(
                "   positioned",
                RawPPr {
                    jc: Some(Justification::Both),
                    ..RawPPr::default()
                },
            ),
            &state(),
        );
        assert!(justified.lines[0].x > 1.0);
    }

    #[test]
    fn tab_on_second_line_uses_stops_from_that_lines_start() {
        let document = document();
        let stop = |tw| crate::model::TabStop {
            val: Twips::new(tw),
            kind: crate::model::TabStopKind::Left,
            leader: crate::model::TabLeader::None,
        };
        let mut p = paragraph(
            "",
            RawPPr {
                tabs: vec![stop(2500), stop(3500)],
                ..RawPPr::default()
            },
        );
        let contents = [
            RunContent::Text("first line prefix text that is wide enough\n".to_owned()),
            RunContent::Text("ab".to_owned()),
            RunContent::Tab,
            RunContent::Text("Z".to_owned()),
        ];
        p.runs = contents
            .into_iter()
            .enumerate()
            .map(|(index, content)| {
                Inline::Run(Run {
                    id: NodeId::new(index as u64 + 1),
                    content: vec![content],
                    ..Run::default()
                })
            })
            .collect();

        let laid = layout(&document, &p, &state());
        assert_eq!(
            laid.lines.len(),
            2,
            "явный перенос \\n делит абзац на две строки"
        );
        let line = &laid.lines[1];
        let prefix = line.text.strip_suffix('Z').expect("текст после tab");
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        let z_x = line.x + breaker.measure_text(prefix, FontId::default(), HalfPoint::new(20));
        let expected_x = twips_to_px(Twips::new(2500));
        let space = breaker.measure_text(" ", FontId::default(), HalfPoint::new(20));
        assert!(
            (z_x - expected_x).abs() <= space,
            "tab второй строки обязан идти на первый left-stop от начала своей строки: {z_x} против {expected_x}"
        );
        assert!(
            z_x < twips_to_px(Twips::new(3500)) - 20.0,
            "ширина первой строки не должна переносить tab на второй stop"
        );
    }

    #[test]
    fn right_tab_with_dot_leader_fills_gap_and_ends_text_at_stop() {
        let document = document();
        let stop_pos = Twips::new(6000);
        let mut p = paragraph(
            "",
            RawPPr {
                tabs: vec![crate::model::TabStop {
                    val: stop_pos,
                    kind: crate::model::TabStopKind::Right,
                    leader: crate::model::TabLeader::Dot,
                }],
                ..RawPPr::default()
            },
        );
        p.runs = vec![
            Inline::Run(Run {
                id: NodeId::new(1),
                content: vec![RunContent::Text("Пункт".to_owned())],
                ..Run::default()
            }),
            Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Tab],
                ..Run::default()
            }),
            Inline::Run(Run {
                id: NodeId::new(3),
                content: vec![RunContent::Text("42".to_owned())],
                ..Run::default()
            }),
        ];
        let laid = layout(&document, &p, &state());
        assert_eq!(
            laid.lines.len(),
            1,
            "строка с точечным лидером не переносится"
        );
        let text = &laid.lines[0].text;
        assert!(
            text.starts_with("Пункт"),
            "начинается с текста пункта: {text}"
        );
        assert!(text.ends_with("42"), "заканчивается кэшем/номером: {text}");
        assert!(
            text.matches('.').count() >= 10,
            "промежуток заполнен точками: {text}"
        );

        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        let total_w = breaker.measure_text(text, FontId::default(), HalfPoint::new(20));
        let expected = twips_to_px(stop_pos);
        assert!(
            (total_w - expected).abs() < 12.0,
            "конец текста после right tab близок к позиции остановки: ширина {total_w} против {expected}"
        );
    }

    #[test]
    fn center_tab_centers_following_text_at_stop() {
        let document = document();
        let stop_pos = Twips::new(4320);
        let mut p = paragraph(
            "",
            RawPPr {
                tabs: vec![crate::model::TabStop {
                    val: stop_pos,
                    kind: crate::model::TabStopKind::Center,
                    leader: crate::model::TabLeader::None,
                }],
                ..RawPPr::default()
            },
        );
        p.runs = vec![
            Inline::Run(Run {
                id: NodeId::new(1),
                content: vec![RunContent::Tab],
                ..Run::default()
            }),
            Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Text("Центр".to_owned())],
                ..Run::default()
            }),
        ];
        let laid = layout(&document, &p, &state());
        assert_eq!(laid.lines.len(), 1);
        let line = &laid.lines[0];
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        let line_w = breaker.measure_text(&line.text, FontId::default(), HalfPoint::new(20));
        let expected_center = twips_to_px(stop_pos);
        let actual_center = line.x + line_w / 2.0;
        assert!(
            (actual_center - expected_center).abs() < 10.0,
            "текст центрирован около остановки: центр {actual_center} против {expected_center}"
        );
    }

    #[test]
    fn right_tab_slightly_past_band_clamps_to_right_edge() {
        // Как у оглавления реального документа: pos чуть за правым краем полосы 600px.
        for pos_tw in [8980, 9020, 9045, 9060, 9120] {
            let document = document();
            let p = paragraph(
                "Краткое название раздела\t42",
                RawPPr {
                    tabs: vec![crate::model::TabStop {
                        val: Twips::new(pos_tw),
                        kind: crate::model::TabStopKind::Right,
                        leader: crate::model::TabLeader::Dot,
                    }],
                    ..RawPPr::default()
                },
            );
            let laid = layout(&document, &p, &state());
            assert_eq!(
                laid.lines.len(),
                1,
                "pos={pos_tw}: точки не должны выталкивать текст на вторую строку"
            );
            let text = &laid.lines[0].text;
            assert!(
                text.ends_with("42") && text.contains("...."),
                "точки и номер справа: {text}"
            );
            let mut fonts = FontRegistry::new(64);
            let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
            let total_w = breaker.measure_text(text, FontId::default(), HalfPoint::new(20));
            assert!(
                total_w <= 600.5,
                "pos={pos_tw}: ширина {total_w} в пределах полосы 600"
            );
        }
    }

    #[test]
    fn leading_tab_beyond_right_band_does_not_wrap_into_blank_line() {
        let document = document();
        let mut p = paragraph(
            "",
            RawPPr {
                tabs: vec![crate::model::TabStop {
                    val: Twips::new(10_065),
                    kind: crate::model::TabStopKind::Left,
                    leader: crate::model::TabLeader::None,
                }],
                ..RawPPr::default()
            },
        );
        p.runs = vec![
            Inline::Run(Run {
                id: NodeId::new(1),
                content: vec![RunContent::Tab],
                ..Run::default()
            }),
            Inline::Run(Run {
                id: NodeId::new(2),
                content: vec![RunContent::Text("Видимый текст".to_owned())],
                ..Run::default()
            }),
        ];

        let laid = layout(&document, &p, &state());
        assert_eq!(
            laid.lines.len(),
            1,
            "tab с остановкой за правым полем не переносит абзац на пустую строку"
        );
        assert_eq!(laid.lines[0].text, "Видимый текст");
    }

    #[test]
    fn tabs_advance_to_explicit_and_default_stops() {
        let mut document = document();
        document.settings.default_tab_stop = Some(Twips::new(708));
        let mut spaced = paragraph(
            "",
            RawPPr {
                ind: Some(Ind {
                    left: Some(Twips::new(284)),
                    ..Ind::default()
                }),
                tabs: vec![crate::model::TabStop {
                    val: Twips::new(1985),
                    kind: crate::model::TabStopKind::Left,
                    leader: crate::model::TabLeader::None,
                }],
                ..RawPPr::default()
            },
        );
        let contents = [
            RunContent::Text("T".to_owned()),
            RunContent::Tab,
            RunContent::Tab,
            RunContent::Text("   ".to_owned()),
            RunContent::Tab,
            RunContent::Text("X".to_owned()),
        ];
        spaced.runs = contents
            .into_iter()
            .enumerate()
            .map(|(index, content)| {
                Inline::Run(Run {
                    id: NodeId::new(index as u64 + 10),
                    content: vec![content],
                    ..Run::default()
                })
            })
            .collect();

        let laid = layout(&document, &spaced, &state());
        let line = &laid.lines[0];
        assert!(!line.text.contains('\t'));
        let prefix = line.text.strip_suffix('X').expect("текст после tab");
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        let date_x = line.x + breaker.measure_text(prefix, FontId::default(), HalfPoint::new(20));
        let space = breaker.measure_text(" ", FontId::default(), HalfPoint::new(20));
        // Два tab, три пробела и ещё tab ведут на четвёртую default-остановку
        // 4 × 708 twips от левого поля (пробник LibreOffice S2).
        assert!(
            (date_x - 4.0 * twips_to_px(Twips::new(708))).abs() <= space * 0.5,
            "позиция после tab: {date_x}, текст: {prefix:?}"
        );

        let mut consecutive = paragraph(
            "",
            RawPPr {
                ind: Some(Ind {
                    left: Some(Twips::new(284)),
                    ..Ind::default()
                }),
                tabs: vec![crate::model::TabStop {
                    val: Twips::new(1985),
                    kind: crate::model::TabStopKind::Left,
                    leader: crate::model::TabLeader::None,
                }],
                ..RawPPr::default()
            },
        );
        consecutive.runs = [
            RunContent::Text("T".to_owned()),
            RunContent::Tab,
            RunContent::Tab,
            RunContent::Tab,
            RunContent::Text("X".to_owned()),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, content)| {
            Inline::Run(Run {
                id: NodeId::new(index as u64 + 30),
                content: vec![content],
                ..Run::default()
            })
        })
        .collect();
        let laid = layout(&document, &consecutive, &state());
        let line = &laid.lines[0];
        let prefix = line.text.strip_suffix('X').expect("текст после трёх tab");
        let date_x = line.x + breaker.measure_text(prefix, FontId::default(), HalfPoint::new(20));
        assert!(
            (date_x - 4.0 * twips_to_px(Twips::new(708))).abs() <= space * 0.5,
            "три подряд tab: {date_x}, текст: {prefix:?}"
        );
    }

    /// Ширина строки — сумма ширин её частей: ровно столько места она займёт на
    /// картинке, и по этой ширине её выравнивают.
    #[test]
    fn line_width_is_the_sum_of_its_parts() {
        let mut fonts = FontRegistry::new(1024);
        fonts
            .register_family(
                "Times New Roman",
                doc_converter_render::font::bold_font_bytes().to_vec(),
            )
            .expect("Times New Roman регистрируется");

        let mut small = RawRPr {
            sz: Some(HalfPoint::new(22)),
            ..RawRPr::default()
        };
        small.r_fonts = None;
        let mut big = family("Times New Roman");
        big.sz = Some(HalfPoint::new(44));

        let paragraph = paragraph_of_runs(&[("Мелкий ", small), ("Крупный конец", big)]);
        let layout = layout_with(&document(), &paragraph, &state(), &mut fonts);
        assert_eq!(layout.lines.len(), 1, "оба прогона помещаются в полосу");

        let times = fonts.resolve_family(Some("Times New Roman"));
        let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
        let expected = breaker.measure_text("Мелкий ", FontId::default(), HalfPoint::new(22))
            + breaker.measure_text("Крупный конец", times, HalfPoint::new(44));
        assert_px(layout.lines[0].width, expected, "ширина строки");
    }

    #[test]
    fn wrapped_soft_hyphen_becomes_a_visible_hyphen_in_the_line() {
        let text = "протя\u{00AD}женности";
        let size = HalfPoint::new(24);
        let mut fonts = FontRegistry::new(64);
        let band = {
            let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
            let prefix = breaker.measure_text("протя-", FontId::default(), size);
            let whole = breaker.measure_text(text, FontId::default(), size);
            f32::midpoint(prefix, whole)
        };

        let laid = layout_with(
            &document(),
            &paragraph(text, RawPPr::default()),
            &state_with_width(band),
            &mut fonts,
        );

        assert_eq!(laid.lines.len(), 2, "перенос идёт по мягкому дефису");
        assert_eq!(laid.lines[0].text, "протя-");
        assert_eq!(laid.lines[1].text, "женности");
        let fragment = laid.lines[0]
            .fragments
            .last()
            .expect("есть текстовый прогон");
        assert_eq!(&laid.lines[0].text[fragment.range.clone()], "протя-");
        assert_px(
            fragment.width,
            laid.lines[0].width,
            "видимый дефис входит в ширину фрагмента",
        );
    }

    /// Кегль прогона (`w:sz`) влияет на перенос: крупное слово занимает больше
    /// места и выдавливает следующее на другую строку.
    #[test]
    fn run_size_decides_where_the_line_breaks() {
        // Прогон без `w:sz` получает кегль умолчания документа — 12 pt
        // (`DEFAULT_SIZE_HALF_POINTS`); им же надо мерить и полосу, иначе
        // «aaa bbb» в неё не влезет уже в раскладке.
        let default_size = HalfPoint::new(24);
        let band = {
            let mut fonts = FontRegistry::new(64);
            let mut breaker = LineBreaker::new(&mut fonts, FontId::default());
            breaker.measure_text("aaa bbb", FontId::default(), default_size)
        };

        let mut plain = FontRegistry::new(64);
        let default_layout = layout_with(
            &document(),
            &paragraph_of_runs(&[("aaa bbb ccc", RawRPr::default())]),
            &state_with_width(band),
            &mut plain,
        );
        assert_eq!(
            default_layout.lines.len(),
            2,
            "одним кеглем «aaa bbb» влезает целиком"
        );

        let sized = RawRPr {
            sz: Some(HalfPoint::new(44)),
            ..RawRPr::default()
        };
        let mut fonts = FontRegistry::new(64);
        let sized_layout = layout_with(
            &document(),
            &paragraph_of_runs(&[
                ("aaa ", RawRPr::default()),
                ("bbb", sized),
                (" ccc", RawRPr::default()),
            ]),
            &state_with_width(band),
            &mut fonts,
        );
        let texts: Vec<&str> = sized_layout
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect();
        assert_eq!(
            texts,
            ["aaa", "bbb", "ccc"],
            "крупный прогон не влезает в остаток строки"
        );
        assert_px(
            sized_layout.lines[1].height,
            half_points_to_px(44) * 2500.0 / 2048.0,
            "высота строки — по крупному прогону",
        );
    }

    /// Подчёркивание сводится к факту: `None` и явное `w:val="none"` — «нет».
    #[test]
    fn underline_value_is_reduced_to_a_flag() {
        let cases = [
            (None, false, "не задано"),
            (Some(Underline::None), false, "снято явно"),
            (Some(Underline::Single), true, "одинарное"),
            (Some(Underline::Wave), true, "волнистое"),
        ];

        for (u, expected, what) in cases {
            let paragraph = styled_paragraph(
                "underlined",
                RawRPr {
                    u: u.clone(),
                    ..RawRPr::default()
                },
            );
            let layout = layout(&document(), &paragraph, &state());

            assert_eq!(layout.lines[0].underline, expected, "w:u {what}");
        }
    }

    /// `formatting/heading_1.docx`: абзац целиком набран жирным стилем, все его
    /// run'ы жирные — единственный отрезок несёт начертание заголовка.
    #[test]
    fn fixture_heading_style_reaches_the_line() {
        let heading = layout_fixture("formatting/heading_1.docx", 0);
        let line = &heading.lines[0];

        assert!(line.bold, "жирный из стиля Heading1");
        assert!(!line.italic, "курсива в стиле нет");
        assert!(!line.underline, "подчёркивания в стиле нет");
        assert_eq!(line.size, HalfPoint::new(32), "16 pt из стиля");
        assert_px(
            half_points_to_px(line.size.value()),
            16.0 * 96.0 / 72.0,
            "кегль в пикселях",
        );
        assert_eq!(
            line.font_family.as_deref(),
            Some("Carlito"),
            "гарнитура docDefaults"
        );
    }

    /// `basic/multiple_runs.docx`: семь прогонов с разным начертанием, кеглем и
    /// цветом — один поток текста, и весь он помещается в полосу: строка одна,
    /// как в Word. Стиль знака строка берёт у первого прогона — долг: пока у
    /// строки нет спанов, начертание и цвет внутри неё не появятся.
    #[test]
    fn fixture_runs_of_one_paragraph_share_a_line() {
        let layout = layout_fixture("basic/multiple_runs.docx", 0);

        assert_eq!(
            layout.lines.len(),
            1,
            "семь прогонов абзаца — одна строка, а не четыре"
        );
        let line = &layout.lines[0];
        assert_eq!(
            line.text, "Plain bold italic underlined colored sized emphasized",
            "текст строки — все прогоны подряд"
        );
        assert!(!line.bold, "первый прогон строки обычный");
        assert!(
            !line.italic,
            "курсив второго прогона строка не подхватывает"
        );
        assert!(
            !line.underline,
            "подчёркивание третьего прогона строка не подхватывает"
        );
    }

    /// Путь к фикстуре от корня репозитория.
    fn fixture_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../test-fixtures/docx")
            .join(name)
    }

    /// Разобрать фикстуру; её отсутствие роняет тест, а не пропускает его.
    fn fixture(name: &str) -> Document {
        let path = fixture_path(name);
        let bytes =
            std::fs::read(&path).unwrap_or_else(|_| panic!("нет фикстуры {}", path.display()));
        crate::open(bytes).expect("фикстура разбирается")
    }

    /// Полоса набора из `w:sectPr` фикстуры: левое поле и ширина между полями.
    fn fixture_state(document: &Document) -> LayoutState {
        let section = document
            .body
            .sections
            .first()
            .expect("в фикстуре есть секция");
        let left = twips_to_px(section.margins.left);
        LayoutState {
            x: left,
            y: 0.0,
            column_index: 0,
            column_width: twips_to_px(section.page_size.width)
                - left
                - twips_to_px(section.margins.right),
            column_x: left,
            content_top: 0.0,
            content_bottom: 1000.0,
        }
    }

    /// Разложить абзац № `index` фикстуры её же полосой набора.
    fn layout_fixture(name: &str, index: usize) -> ParagraphLayout {
        let document = fixture(name);
        let paragraph = document
            .body
            .items
            .iter()
            .filter_map(|item| match item {
                BlockItem::Paragraph(paragraph) => Some(paragraph),
                _ => None,
            })
            .nth(index)
            .expect("абзац с таким номером есть в фикстуре");
        let state = fixture_state(&document);
        layout(&document, paragraph, &state)
    }

    /// `basic/indentation.docx`: отступы 720 twips = 48 px, 1440 = 96 px, выступ
    /// 360 twips = 24 px; левое поле 1134 twips = 75.6 px.
    #[test]
    fn fixture_indentation_places_the_lines() {
        let left = layout_fixture("basic/indentation.docx", 0);
        assert_px(left.lines[0].x, 123.6, "отступ слева 720 twips");

        let right = layout_fixture("basic/indentation.docx", 1);
        assert_px(
            right.lines[0].x,
            75.6,
            "отступ справа начало строки не сдвигает",
        );

        let first = layout_fixture("basic/indentation.docx", 2);
        assert_px(first.lines[0].x, 123.6, "отступ первой строки 720 twips");

        let hanging = layout_fixture("basic/indentation.docx", 3);
        assert_px(hanging.lines[0].x, 147.6, "отступ 1440 с выступом 360");
    }

    /// `basic/paragraph_spacing.docx`: `docDefaults` дают 11 pt (17.9 px) и
    /// `w:line="259"` (множитель 259/240); абсолютные правила — в twips.
    #[test]
    fn fixture_spacing_sets_heights_and_gaps() {
        let plain = layout_fixture("basic/paragraph_spacing.docx", 0);
        assert_px(plain.space_before, 16.0, "before 240 twips");
        assert_px(plain.space_after, 8.0, "after 120 twips");
        assert_px(
            plain.lines[0].height,
            expected_line_height(HalfPoint::new(22), 259.0 / 240.0),
            "множитель docDefaults",
        );

        let auto = layout_fixture("basic/paragraph_spacing.docx", 1);
        assert_px(
            auto.lines[0].height,
            expected_line_height(HalfPoint::new(22), 1.5),
            "line 360, lineRule auto",
        );

        let exact = layout_fixture("basic/paragraph_spacing.docx", 2);
        assert_px(exact.lines[0].height, 16.0, "line 240, lineRule exact");
        assert_px(exact.space_before, 0.0, "before 0");

        let at_least = layout_fixture("basic/paragraph_spacing.docx", 3);
        assert_px(at_least.lines[0].height, 48.0, "line 720, lineRule atLeast");
        assert_px(at_least.space_before, 24.0, "before 360 twips");
        assert_px(at_least.space_after, 24.0, "after 360 twips");
    }

    #[test]
    fn fixture_alignment_shifts_the_line() {
        let band = fixture_state(&fixture("basic/paragraph_alignment.docx")).column_width;
        let left = layout_fixture("basic/paragraph_alignment.docx", 0);
        let center = layout_fixture("basic/paragraph_alignment.docx", 1);
        let right = layout_fixture("basic/paragraph_alignment.docx", 2);
        let both = layout_fixture("basic/paragraph_alignment.docx", 3);

        assert_px(left.lines[0].x, 75.6, "по левому краю");
        assert_px(
            center.lines[0].x,
            75.6 + (band - center.lines[0].width) / 2.0,
            "по центру",
        );
        assert_px(
            right.lines[0].x,
            75.6 + band - right.lines[0].width,
            "по правому краю",
        );
        assert_px(both.lines[0].x, 75.6, "по ширине пока как по левому краю");
    }

    /// `formatting/heading_1.docx`: стиль `Heading1` даёт 16 pt (`w:sz w:val="32"`),
    /// а множитель интерлиньяжа 259/240 приходит из `docDefaults`.
    #[test]
    fn fixture_heading_uses_the_style_size() {
        let heading = layout_fixture("formatting/heading_1.docx", 0);
        let expected = expected_line_height(HalfPoint::new(32), 259.0 / 240.0);

        assert_px(heading.lines[0].height, expected, "кегль стиля Heading1");
        assert!(
            heading.lines[0].height > 19.53125,
            "заголовок выше строки обычных 12 pt"
        );
        assert_eq!(
            heading.lines[0].color,
            Some(0x2F_5496),
            "цвет стиля Heading1"
        );
        assert!(heading.keep_next, "keepNext из стиля");
        assert!(heading.keep_lines, "keepLines из стиля");
        assert_px(heading.space_before, 16.0, "before 240 twips из стиля");
    }

    /// `basic/multiple_runs.docx`: у прогонов разный кегль и цвет, а строка одна —
    /// её метрики берутся у прогона, который её открыл (цвет и кегль docDefaults),
    /// а высота — по самому крупному прогону (`w:sz 32`), как считает строку Word.
    #[test]
    fn fixture_run_metrics_reach_the_line() {
        let layout = layout_fixture("basic/multiple_runs.docx", 0);
        let line = &layout.lines[0];

        assert_eq!(
            line.color, None,
            "цвет строки — у первого прогона, `w:color` нет"
        );
        assert_eq!(
            line.size,
            HalfPoint::new(22),
            "кегль строки — у первого прогона, 11 pt из docDefaults"
        );
        assert_px(
            line.height,
            expected_line_height(HalfPoint::new(32), 259.0 / 240.0),
            "высота — по прогону `w:sz 32`, а не по первому",
        );
    }

    /// Плавающий рисунок с заданным номером узла: раскладке анкоров важен только он.
    fn anchor(id: u64) -> Anchor {
        let extent = Extent {
            cx: 914_400,
            cy: 457_200,
        };
        Anchor {
            id: NodeId::new(id),
            extent: extent.clone(),
            horizontal: PositionH {
                relative_from: RelFromH::Column,
                align: None,
                offset: Some(0),
                percent: None,
            },
            vertical: PositionV {
                relative_from: RelFromV::Paragraph,
                align: None,
                offset: Some(0),
                percent: None,
            },
            wrap: WrapKind::Square,
            behind_text: false,
            image: InlineImage {
                id: NodeId::new(id),
                rel_id: format!("rId{id}"),
                part: None,
                name: None,
                description: None,
                extent,
            },
        }
    }

    /// `InlineOrAnchor` с плавающим рисунком.
    fn anchored(id: u64) -> InlineOrAnchor {
        InlineOrAnchor {
            id: NodeId::new(id),
            inline: None,
            anchor: Some(anchor(id)),
        }
    }

    /// `w:drawing` с плавающим рисунком на верхнем уровне абзаца или в гиперссылке.
    fn anchored_drawing(id: u64) -> Inline {
        Inline::Drawing(anchored(id))
    }

    /// `w:drawing` со встроенной картинкой: анкора у неё нет.
    fn inline_drawing(id: u64) -> RunContent {
        let extent = Extent {
            cx: 914_400,
            cy: 685_800,
        };
        RunContent::Drawing(InlineOrAnchor {
            id: NodeId::new(id),
            inline: Some(InlineImage {
                id: NodeId::new(id),
                rel_id: format!("rId{id}"),
                part: None,
                name: None,
                description: None,
                extent,
            }),
            anchor: None,
        })
    }

    /// Run из одного рисунка-анкора.
    fn anchored_run(id: u64) -> Inline {
        Inline::Run(Run {
            id: NodeId::new(id),
            content: vec![RunContent::Drawing(anchored(id))],
            ..Run::default()
        })
    }

    /// `w:drawing` лежит и в run'е, и в гиперссылке: анкоры собираются обходом обоих
    /// уровней и в порядке появления, а встроенная картинка в список не попадает.
    #[test]
    fn anchors_follow_inline_order_across_nesting() {
        let paragraph = Paragraph {
            runs: vec![
                anchored_run(2),
                Inline::Hyperlink(Hyperlink {
                    id: NodeId::new(3),
                    runs: vec![anchored_drawing(4), anchored_run(5)],
                    ..Hyperlink::default()
                }),
                anchored_drawing(6),
                Inline::Run(Run {
                    id: NodeId::new(7),
                    content: vec![inline_drawing(8)],
                    ..Run::default()
                }),
            ],
            ..Paragraph::default()
        };

        let layout = layout(&document(), &paragraph, &state());
        let ids: Vec<u64> = layout.anchors.iter().map(|item| item.id.value()).collect();

        assert_eq!(ids, [2, 4, 5, 6], "плавающие рисунки по порядку обхода");
    }

    /// Сайдекары `images/*.json` дают размеры в EMU; 914400 EMU = 96 px.
    #[test]
    fn fixture_anchored_drawings_keep_their_sidecar_metrics() {
        let cases = [
            (
                "images/anchor_wrap_square.docx",
                120.0,
                90.0,
                WrapKind::Square,
                false,
            ),
            (
                "images/anchor_behind_text.docx",
                144.0,
                96.0,
                WrapKind::None,
                true,
            ),
            (
                "images/anchor_top_and_bottom.docx",
                288.0,
                72.0,
                WrapKind::TopAndBottom,
                false,
            ),
            (
                "images/anchor_wrap_tight.docx",
                72.0,
                72.0,
                WrapKind::Tight,
                false,
            ),
        ];

        for (name, width, height, wrap, behind) in cases {
            let layout = layout_fixture(name, 0);
            assert_eq!(layout.anchors.len(), 1, "{name}: один плавающий рисунок");
            let anchor = &layout.anchors[0];
            assert_px(emu_to_px(anchor.extent.cx), width, name);
            assert_px(emu_to_px(anchor.extent.cy), height, name);
            assert_eq!(anchor.wrap, wrap, "{name}: обтекание");
            assert_eq!(anchor.behind_text, behind, "{name}: под текстом");
            assert!(
                !anchor.image.rel_id.is_empty(),
                "{name}: ссылка на картинку"
            );
        }
    }

    /// Встроенные рисунки остаются в потоке текста и анкорами не становятся.
    #[test]
    fn fixture_inline_drawings_are_not_anchors() {
        for name in ["images/inline.docx", "images/multiple_sizes.docx"] {
            let document = fixture(name);
            let state = fixture_state(&document);
            let anchors: Vec<Anchor> = document
                .body
                .items
                .iter()
                .filter_map(|item| match item {
                    BlockItem::Paragraph(paragraph) => Some(paragraph),
                    _ => None,
                })
                .flat_map(|paragraph| layout(&document, paragraph, &state).anchors)
                .collect();

            assert!(anchors.is_empty(), "{name}: встроенные рисунки не плавают");
        }
    }

    /// Строки абзаца собираются из прогонов, а не режутся по одному на прогон:
    /// семь прогонов `basic/multiple_runs.docx` дают одну строку, а сотня
    /// прогонов `basic/many_runs_paragraph.docx` — семь строк, а не сто.
    #[test]
    fn fixture_runs_share_lines_within_the_page() {
        for (name, lines) in [
            ("basic/multiple_runs.docx", 1usize),
            ("basic/many_runs_paragraph.docx", 7),
        ] {
            let document = fixture(name);
            let layout = crate::layout::layout_document(
                &document,
                &LayoutOptions::default(),
                &mut FontRegistry::new(64),
            )
            .expect("раскладка не должна падать");
            let texts: Vec<&str> = layout
                .pages
                .iter()
                .flat_map(|page| page.items.iter())
                .filter_map(|item| match item {
                    crate::layout::LayoutItem::Paragraph { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(texts.len(), lines, "{name}: строк в раскладке документа");
        }
    }
}
