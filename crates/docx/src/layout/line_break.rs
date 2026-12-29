//! Перенос строк для DOCX: разбивка абзаца на строки с учётом стилей.
//!
//! Использует [`doc_converter_render::text_measure`] для измерения ширин
//! (ADR-0005). Логика та же, что и для XLSX, чтобы точки разрыва не
//! разъезжались между canvas и PDF.
//!
//! Абзац Word — один поток текста, а не набор независимых отрезков: прогоны с
//! разным кеглем и гарнитурой складываются в одну строку, пока её суммарная
//! ширина помещается в полосу набора ([`LineBreaker::break_spanned`]). Поэтому
//! абзац режется по границам слов, а не по границам прогонов; метрики частей
//! строки приходят спанами [`MetricSpan`].

use std::ops::Range;

use doc_converter_render::{
    font::{FontFaceKey, FontId, FontRegistry},
    text_measure,
};

use crate::model::raw::HalfPoint;

/// Правило межстрочного интервала: как понимать `w:spacing w:line` (`w:lineRule`).
///
/// Каскад отдаёт правило раскладке в пикселях и множителях, а не в единицах XML
/// ([`super::cascade`]): twips в абсолютных правилах переводит `super::engine::twips_to_px`,
/// чтобы перевод остался в одном месте.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum LineRule {
    /// `w:line` не задан: высота строки берётся из метрики шрифта.
    #[default]
    Single,
    /// Множитель метрики; `w:line` в 240-х долях строки (`lineRule="auto"`).
    Auto(f32),
    /// Точная высота строки в пикселях (`lineRule="exact"`).
    Exact(f32),
    /// Высота строки не меньше значения в пикселях (`lineRule="atLeast"`).
    AtLeast(f32),
}

/// Разбиватель строк: кэширует измерения и управляет состоянием.
pub struct LineBreaker<'a> {
    fonts: &'a mut FontRegistry,
    _default_font_id: FontId,
}

/// Отрезок текста абзаца с одной метрикой: шрифт и кегль.
///
/// Спаны покрывают общий текст абзаца без дыр и наложений; их границы — стыки
/// прогонов, поэтому они всегда лежат на границах символов.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricSpan {
    /// Байтовый диапазон в общем тексте абзаца.
    pub range: Range<usize>,
    /// Шрифт отрезка в реестре.
    pub font_id: FontId,
    /// Кегль отрезка в полупунктах.
    pub size: HalfPoint,
    /// Начертание отрезка: полужирный и курсив — отдельные файлы шрифта.
    pub face: FontFaceKey,
}

/// Строка после переноса составного текста.
#[derive(Debug, Clone, PartialEq)]
pub struct SpannedLine {
    /// Байтовый диапазон строки в общем тексте абзаца.
    pub range: Range<usize>,
    /// Ширина строки — сумма ширин её частей.
    pub width: f32,
    /// Наибольший кегль среди частей строки: по нему Word считает высоту строки,
    /// а не по кеглю первого прогона.
    pub max_size: HalfPoint,
    /// Шрифт прогона с [`Self::max_size`]: высоту строки считают его метрикой,
    /// а не метрикой первого прогона.
    pub max_size_font: Option<FontId>,
}

impl<'a> LineBreaker<'a> {
    /// Создать новый разбиватель строк.
    #[must_use]
    pub fn new(fonts: &'a mut FontRegistry, default_font_id: FontId) -> Self {
        Self {
            fonts,
            _default_font_id: default_font_id,
        }
    }

    /// Шрифт по имени семейства (`w:rFonts`): неизвестное имя и `None` — шрифт
    /// по умолчанию, как в [`FontRegistry::resolve_family`].
    #[must_use]
    pub fn resolve_family(&self, family: Option<&str>) -> FontId {
        self.fonts.resolve_family(family)
    }

    /// Имя, которым строка с такой гарнитурой уходит в кадр.
    ///
    /// То же имя, по которому [`Self::resolve_family`] нашёл лицо: измеренное и
    /// нарисованное не разъезжаются (см. [`FontRegistry::drawable_family`]).
    #[must_use]
    pub fn drawable_family<'b>(&'b self, family: Option<&'b str>) -> Option<&'b str> {
        self.fonts.drawable_family(family)
    }

    /// Измерить ширину текста в пикселях.
    ///
    /// # Arguments
    /// * `text` - текст для измерения
    /// * `font_id` - идентификатор шрифта
    /// * `font_size_half_points` - размер шрифта в полупунктах (24 = 12 pt)
    #[must_use]
    pub fn measure_text(
        &mut self,
        text: &str,
        font_id: FontId,
        font_size_half_points: HalfPoint,
    ) -> f32 {
        self.measure_text_face(text, font_id, FontFaceKey::REGULAR, font_size_half_points)
    }

    /// [`Self::measure_text`] лицом конкретного начертания.
    ///
    /// Полужирный файл шире обычного, и `LibreOffice` переносит строку по нему:
    /// без лица ширина полужирной строки занижена, и в неё влезает лишнее слово.
    #[must_use]
    pub fn measure_text_face(
        &mut self,
        text: &str,
        font_id: FontId,
        face: FontFaceKey,
        font_size_half_points: HalfPoint,
    ) -> f32 {
        let size_px = half_points_to_px(font_size_half_points.value());
        // `w:softHyphen` не занимает места внутри слова. Если перенос состоится,
        // ширина видимого дефиса добавляется на границе строки отдельно.
        text.split('\u{00AD}')
            .map(|part| text_measure::measure_text_face(self.fonts, font_id, face, size_px, part))
            .sum()
    }

    /// Ширина диапазона составного текста: сумма ширин его частей.
    ///
    /// Каждая часть меряется своим шрифтом и кеглем — ширина строки не может
    /// быть посчитана одним лицом, если внутри неё их несколько.
    #[must_use]
    pub fn measure_spanned(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        range: Range<usize>,
    ) -> f32 {
        let mut width = 0.0;
        for span in spans {
            let start = span.range.start.max(range.start);
            let end = span.range.end.min(range.end);
            if start >= end {
                continue;
            }
            width += self.measure_text_face(&text[start..end], span.font_id, span.face, span.size);
        }
        width
    }

    /// Разбить текст на строки, которые помещаются в `max_width`.
    ///
    /// # Arguments
    /// * `text` - текст для разбивки
    /// * `font_id` - идентификатор шрифта
    /// * `font_size_half_points` - размер шрифта в полупунктах
    /// * `max_width` - максимальная ширина строки в пикселях
    ///
    /// # Returns
    /// Вектор байтовых диапазонов (`Range<usize>`) по исходному `text`.
    /// Каждый диапазон — отдельная строка.
    #[must_use]
    pub fn break_lines(
        &mut self,
        text: &str,
        font_id: FontId,
        font_size_half_points: HalfPoint,
        max_width: f32,
    ) -> Vec<Range<usize>> {
        let size_px = half_points_to_px(font_size_half_points.value());
        text_measure::break_lines(self.fonts, font_id, size_px, text, max_width)
    }

    /// Разбить составной текст на строки от байта `from`.
    ///
    /// Ширина строки — сумма ширин её частей ([`Self::measure_spanned`]): перенос
    /// идёт по суммарной ширине, поэтому прогоны с разным кеглем, начертанием и
    /// гарнитурой складываются в одну строку, а не ломаются каждый сам по себе.
    /// Интервалы между словами меряются тем прогоном, в котором записаны.
    ///
    /// Правила переноса — те же, что у [`text_measure::break_lines`]: слова не
    /// разрываются, слишком широкое слово режется по символам, `\n` форсирует
    /// разрыв. Пробелы в конце строки в диапазон не входят; начальные пробелы
    /// абзаца сохраняются, поскольку `xml:space="preserve"` использует их для
    /// горизонтального позиционирования текста.
    ///
    /// `limit` ограничивает число строк: первую строку абзаца отрезают своей,
    /// более узкой полосой набора (`w:firstLine`/`w:hanging`), и остальной текст
    /// разбирается со следующего за ней байта.
    ///
    /// # Panics
    /// Паникует, если `from` не совпадает с границей символа UTF-8.
    #[must_use]
    #[allow(clippy::too_many_lines)]
    pub fn break_spanned(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        max_width: f32,
        from: usize,
        limit: Option<usize>,
        tab_gaps: Option<&[Range<usize>]>,
    ) -> Vec<SpannedLine> {
        self.break_spanned_to(text, spans, max_width, from..text.len(), limit, tab_gaps)
    }

    /// Разбить байтовый отрезок `range` общего текста на строки шириной до `max_width`.
    ///
    /// `spans` адресуются по общему `text`, поэтому отрезки после жёсткого `\n`
    /// режутся без сдвига индексов фрагментов.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn break_spanned_to(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        max_width: f32,
        range: Range<usize>,
        limit: Option<usize>,
        tab_gaps: Option<&[Range<usize>]>,
    ) -> Vec<SpannedLine> {
        let mut lines = Vec::new();
        let from = range.start;
        let to = range.end.min(text.len());
        if spans.is_empty() || from >= to || max_width <= 0.0 {
            return lines;
        }

        // Байтовый диапазон собираемой строки: пробелы в конце не входят, но
        // начальные пробелы абзаца — часть текста и его ширины. LibreOffice и
        // Word сохраняют их у `xml:space="preserve"`; формы используют такой
        // отступ вместо `w:ind`.
        let mut line_start: Option<usize> = None;
        let mut line_end = 0usize;
        let mut line_width = 0.0;
        let mut compressible_width = 0.0;

        let mut byte = from;
        if from == 0 {
            let leading_end = text
                .char_indices()
                .find_map(|(index, ch)| (ch == '\n' || !ch.is_whitespace()).then_some(index))
                .unwrap_or(to)
                .min(to);
            if leading_end > 0 {
                line_start = Some(0);
                line_end = leading_end;
                line_width = self.measure_spanned(text, spans, 0..leading_end);
                byte = leading_end;
            }
        }
        while byte < to {
            let ch = text[byte..]
                .chars()
                .next()
                .expect("byte is a char boundary");
            if ch == '\n' {
                byte += 1;
                if let Some(start) = line_start.take() {
                    lines.push(Self::spanned_line(spans, start..line_end, line_width));
                    if limit.is_some_and(|limit| lines.len() >= limit) {
                        return lines;
                    }
                }
                line_width = 0.0;
                compressible_width = 0.0;
                continue;
            }
            if ch.is_whitespace() {
                byte += ch.len_utf8();
                continue;
            }

            // Слово режется на переносимые части по дефису (`-`), серии `/` и
            // точке в нечисловой позиции (домены/пути URL). Точка между цифрами
            // (`3.2`, IP) разрывом не является. Так `sus-ecp-back` ломается на
            // `sus-ecp-`/`back`, а не посреди слова, а `https://` не отрывается
            // от адреса посимвольным переносом.
            let word_start = byte;
            let word_end = atom_end(text, word_start).min(to);
            let width = self.measure_spanned(text, spans, word_start..word_end);
            byte = word_end;

            // Слово встаёт в текущую строку; слишком широкое для пустой строки
            // режется посимвольно, для занятой — открывает новую.
            let fits = width <= max_width;
            match line_start {
                None => {
                    if fits {
                        line_start = Some(word_start);
                        line_end = word_end;
                        line_width = width;
                    } else {
                        let (end_start, end, tail_width) = self.break_wide_word(
                            text,
                            spans,
                            word_start..word_end,
                            max_width,
                            &mut lines,
                        );
                        line_start = Some(end_start);
                        line_end = end;
                        line_width = tail_width;
                    }
                }
                Some(start) => {
                    // Пробелы и табуляции между словами занимают место в строке:
                    // их ширина — часть суммарной.
                    let gap = self.measure_spanned(text, spans, line_end..word_start);
                    let gap_compressible = tab_gaps.map_or(0.0, |gaps| {
                        self.compressible_space_width(text, spans, line_end..word_start, gaps)
                    });
                    let candidate_width = line_width + gap + width;
                    let compression = (compressible_width + gap_compressible) * 0.25;
                    if candidate_width <= max_width + compression {
                        line_width = candidate_width;
                        line_end = word_end;
                        compressible_width += gap_compressible;
                    } else {
                        let hyphen = self.discretionary_hyphen_width(text, spans, start..line_end);
                        lines.push(Self::spanned_line(
                            spans,
                            start..line_end,
                            line_width + hyphen,
                        ));
                        if limit.is_some_and(|limit| lines.len() >= limit) {
                            return lines;
                        }
                        compressible_width = 0.0;
                        if fits {
                            line_start = Some(word_start);
                            line_end = word_end;
                            line_width = width;
                        } else {
                            let (end_start, end, tail_width) = self.break_wide_word(
                                text,
                                spans,
                                word_start..word_end,
                                max_width,
                                &mut lines,
                            );
                            line_start = Some(end_start);
                            line_end = end;
                            line_width = tail_width;
                        }
                    }
                }
            }
        }
        if let Some(start) = line_start {
            lines.push(Self::spanned_line(spans, start..line_end, line_width));
        }
        lines
    }

    /// Ширина обычных пробелов промежутка, исключая диапазоны табуляций.
    fn compressible_space_width(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        range: Range<usize>,
        tab_gaps: &[Range<usize>],
    ) -> f32 {
        let mut width = 0.0;
        let mut cursor = range.start;
        for tab in tab_gaps {
            let start = tab.start.max(range.start).min(range.end);
            let end = tab.end.max(range.start).min(range.end);
            if start >= end {
                continue;
            }
            width += self.measure_spaces_only(text, spans, cursor..start);
            cursor = end;
        }
        width + self.measure_spaces_only(text, spans, cursor..range.end)
    }

    /// Ширина диапазона, если он состоит только из обычных пробелов.
    fn measure_spaces_only(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        range: Range<usize>,
    ) -> f32 {
        if range.start < range.end && text[range.clone()].chars().all(|ch| ch == ' ') {
            self.measure_spanned(text, spans, range)
        } else {
            0.0
        }
    }

    /// Ширина видимого дефиса, если диапазон заканчивается `w:softHyphen`.
    /// В самом тексте остаётся символ U+00AD: шрифт рисует его дефисом на
    /// границе, а внутри строки его нулевая ширина не влияет на перенос.
    fn discretionary_hyphen_width(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        range: Range<usize>,
    ) -> f32 {
        if !text
            .get(range.clone())
            .is_some_and(|part| part.ends_with('\u{00AD}'))
        {
            return 0.0;
        }
        let position = range.end - '\u{00AD}'.len_utf8();
        spans
            .iter()
            .find(|span| span.range.contains(&position))
            .map_or(0.0, |span| {
                self.measure_text_face("-", span.font_id, span.face, span.size)
            })
    }

    /// Собрать строку: диапазон, измеренную ширину, наибольший кегль и его шрифт.
    pub(crate) fn spanned_line(
        spans: &[MetricSpan],
        range: Range<usize>,
        width: f32,
    ) -> SpannedLine {
        let (max_size, max_size_font) = largest_span(spans, &range);
        SpannedLine {
            range,
            width,
            max_size,
            max_size_font,
        }
    }

    /// Режет слишком широкую часть посимвольно; хвост оставляет открытым.
    ///
    /// Возвращает `(start, end, width)` последнего куска: следующий переносимый
    /// кусок продолжает заполнять ту же строку, а не начинает новую после хвоста.
    fn break_wide_word(
        &mut self,
        text: &str,
        spans: &[MetricSpan],
        word: Range<usize>,
        max_width: f32,
        lines: &mut Vec<SpannedLine>,
    ) -> (usize, usize, f32) {
        let mut chunk_start: Option<usize> = None;
        let mut chunk_end = 0usize;
        let mut chunk_width = 0.0;

        for (byte, ch) in text[word.clone()].char_indices() {
            let start = word.start + byte;
            let end = start + ch.len_utf8();
            let advance = self.measure_spanned(text, spans, start..end);
            if chunk_start.is_some() && chunk_width + advance > max_width {
                let start = chunk_start.expect("chunk has a start");
                lines.push(Self::spanned_line(spans, start..chunk_end, chunk_width));
                chunk_start = None;
                chunk_width = 0.0;
            }
            // Один символ шире строки всё равно образует кусок.
            if chunk_start.is_none() {
                chunk_start = Some(start);
            }
            chunk_end = end;
            chunk_width += advance;
        }
        (chunk_start.unwrap_or(word.start), chunk_end, chunk_width)
    }

    /// Высота строки «одинарный» интерлиньяж в пикселях раскладки по модели
    /// `LibreOffice` Writer: reference device `MSO1` (`8640` dpi, `MapTwip`) с
    /// раздельными округлениями метрик до пикселей и twips
    /// ([`FontRegistry::mso1_line_metrics`]).
    #[must_use]
    pub fn line_height(&mut self, font_id: FontId, font_size_half_points: HalfPoint) -> f32 {
        mso1_twips_px(self.single_line_twips(font_id, font_size_half_points))
    }

    /// Одинарный интерлиньяж Writer в целых twips из общего API реестра
    /// (`text_height_twips + line_gap_twips`, поле `height_twips`).
    fn single_line_twips(&self, font_id: FontId, size: HalfPoint) -> i32 {
        let size_twips = size.value() * 10;
        if size_twips <= 0 {
            return 0;
        }
        self.fonts
            .mso1_line_metrics(font_id, FontFaceKey::REGULAR, size_twips)
            .height_twips
    }

    /// Высота строки по множителю `w:line` в 240-х долях: множитель применяется
    /// к целочисленному одинарному интерлиньяжу по правилу `CalcRealHeight`.
    #[must_use]
    pub fn line_height_with_spacing(
        &mut self,
        font_id: FontId,
        font_size_half_points: HalfPoint,
        line_spacing: Option<i32>,
    ) -> f32 {
        let single_twips = self.single_line_twips(font_id, font_size_half_points);
        match line_spacing {
            Some(spacing) => {
                let line_240 = i64::from(spacing).max(240);
                mso1_twips_px(auto_line_twips_240(single_twips, line_240))
            }
            None => mso1_twips_px(single_twips),
        }
    }

    /// Вычислить высоту строки по правилу `w:line` (`w:lineRule`).
    ///
    /// Единицы приходят из каскада ([`super::cascade`]): `Auto` — множитель
    /// базового интерлиньяжа, `Exact`/`AtLeast` — пиксели.
    #[must_use]
    pub fn line_height_for(&mut self, font_id: FontId, size: HalfPoint, rule: LineRule) -> f32 {
        match rule {
            LineRule::Single => self.line_height(font_id, size),
            LineRule::Auto(multiplier) => {
                let single_twips = self.single_line_twips(font_id, size);
                mso1_twips_px(auto_line_twips(single_twips, multiplier))
            }
            LineRule::Exact(height) => {
                // Ноль в `Exact` — испорченный документ: строка нулевой высоты
                // схлопнула бы весь абзац, поэтому базовый интервал.
                if height > 0.0 {
                    height
                } else {
                    self.line_height(font_id, size)
                }
            }
            LineRule::AtLeast(height) => self.line_height(font_id, size).max(height),
        }
    }
}

/// Twips в одном пикселе раскладки (96 dpi): `1440 / 96 = 15`.
const TWIPS_PER_PX: f32 = 15.0;

/// Конец следующей переносимой части неразрывной последовательности от `start`.
///
/// Границы — после `-` (кроме первого дефиса серии `--`), после серии `/` целиком
/// (чтобы `https://` не резался между двумя слешами) и после `.` между буквами.
/// Мягкий перенос `U+00AD` образует отдельную нулевую по ширине единицу — так
/// строка может закончиться на нём с видимым дефисом.
fn atom_end(text: &str, start: usize) -> usize {
    let first = text[start..]
        .chars()
        .next()
        .expect("start is before text end");
    if first == '\u{00AD}' {
        return start + first.len_utf8();
    }
    let mut chars = text[start..].char_indices().peekable();
    let mut prev: Option<char> = None;
    while let Some((offset, ch)) = chars.next() {
        let pos = start + offset;
        if ch.is_whitespace() || ch == '\u{00AD}' {
            return pos.max(start + first.len_utf8());
        }
        if ch == '-' {
            if chars.peek().is_some_and(|(_, next)| *next == '-') {
                prev = Some(ch);
                continue;
            }
            return pos + ch.len_utf8();
        }
        if ch == '/' {
            let mut end = pos + 1;
            while let Some((off, '/')) = chars.peek().copied() {
                let _ = chars.next();
                end = start + off + 1;
            }
            return end;
        }
        if ch == '.' {
            let next = chars.peek().map(|(_, c)| *c);
            let digits = prev.is_some_and(|p| p.is_ascii_digit())
                && next.is_some_and(|n| n.is_ascii_digit());
            if !digits && next.is_some_and(|n| !n.is_whitespace() && n != '.' && n != '\u{00AD}') {
                return pos + 1;
            }
        }
        prev = Some(ch);
    }
    text.len()
}

/// Перевод целых twips в пиксели раскладки точным делением на `15`.
#[allow(clippy::cast_precision_loss)]
fn mso1_twips_px(twips: i32) -> f32 {
    twips as f32 / TWIPS_PER_PX
}

/// Высота строки `Auto` (`w:lineRule="auto"`) в целых twips по C++ `CalcRealHeight`:
/// `H + (line_240 − 240) * H / 240` с целочисленным делением к нулю. Множитель из
/// каскада равен `line / 240`, поэтому `line_240` восстанавливается точно.
#[must_use]
pub(crate) fn auto_line_twips(single_twips: i32, multiplier: f32) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    let line_240 = (f64::from(multiplier) * 240.0).round() as i64;
    auto_line_twips_240(single_twips, line_240)
}

/// Тот же расчёт по целому `w:line` в 240-х долях без промежуточного `f32`.
#[must_use]
fn auto_line_twips_240(single_twips: i32, line_240: i64) -> i32 {
    let h = i64::from(single_twips);
    let auto = h + (line_240 - 240) * h / 240;
    i32::try_from(auto).unwrap_or(single_twips)
}

/// Преобразовать полупункты в пиксели: 1 pt = 1/72 дюйма, 1 px = 1/96 дюйма.
/// Отношение: (1/72) / (1/96) = 96/72 = 4/3.
///
/// Полупункты: размер в XML записан как 24 для 12pt, поэтому делим на 2.
#[must_use]
#[allow(clippy::cast_precision_loss)]
#[allow(clippy::cast_possible_truncation)]
pub fn half_points_to_px(half_points: i32) -> f32 {
    (f64::from(half_points) / 2.0 * (96.0 / 72.0)) as f32
}

/// Наибольший кегль среди спанов, пересекающих диапазон.
///
/// Высота строки в Word — по самому крупному прогону строки, а не по первому:
/// иначе крупное слово провалилось бы в высоту соседей. Диапазон без спанов
/// (пустая строка) даёт нулевой кегль — высоту ей считать не по чему.
#[must_use]
pub(crate) fn largest_span(
    spans: &[MetricSpan],
    range: &Range<usize>,
) -> (HalfPoint, Option<FontId>) {
    let span = spans
        .iter()
        .filter(|span| span.range.start < range.end && range.start < span.range.end)
        .max_by_key(|span| span.size.value());
    span.map_or((HalfPoint::new(0), None), |span| {
        (span.size, Some(span.font_id))
    })
}

/// Наибольший кегль среди спанов с видимыми (не пробельными) знаками в диапазоне.
///
/// `LibreOffice` не увеличивает высоту строки и не сдвигает базовую линию из-за
/// отдельного пробельного прогона другого кегля или отметки абзаца: в формах
/// поля между подчёркнутыми фрагментами часто набраны пробелами большего кегля.
#[must_use]
pub(crate) fn largest_text_span(
    text: &str,
    spans: &[MetricSpan],
    range: &Range<usize>,
) -> (HalfPoint, Option<FontId>) {
    let span = spans
        .iter()
        .filter(|span| {
            let start = span.range.start.max(range.start);
            let end = span.range.end.min(range.end);
            start < end && text[start..end].chars().any(|ch| !ch.is_whitespace())
        })
        .max_by_key(|span| span.size.value());
    span.map_or((HalfPoint::new(0), None), |span| {
        (span.size, Some(span.font_id))
    })
}

/// Информация о строке после разбивки.
#[derive(Debug, Clone)]
pub struct LineInfo {
    /// Байтовый диапазон строки в исходном тексте.
    pub range: Range<usize>,
    /// Ширина строки в пикселях.
    pub width: f32,
    /// Высота строки в пикселях.
    pub height: f32,
}

/// Разбить текст на строки с полной информацией.
#[must_use]
pub fn break_lines_with_info(
    fonts: &mut FontRegistry,
    font_id: FontId,
    font_size_half_points: HalfPoint,
    text: &str,
    max_width: f32,
) -> Vec<LineInfo> {
    let size_px = half_points_to_px(font_size_half_points.value());
    let line_height = size_px * 1.2;

    let ranges = text_measure::break_lines(fonts, font_id, size_px, text, max_width);

    ranges
        .into_iter()
        .map(|range| {
            let width = text_measure::measure_text(fonts, font_id, size_px, &text[range.clone()]);
            LineInfo {
                range,
                width,
                height: line_height,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use doc_converter_render::font::DEFAULT_FONT_ID;

    const PX_11PT: f32 = 11.0 * 96.0 / 72.0;

    /// Сравнение пикселей с допуском: `f32` в `assert_eq!` не пройдёт `clippy::float_cmp`.
    #[track_caller]
    fn assert_px(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.01, "{actual} != {expected}");
    }

    #[test]
    fn line_height_follows_the_rule() {
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
        let size = HalfPoint::new(24);

        let single = breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::Single);
        // Одинарный интерлиньяж лежит на сетке целых twips (1 twip = 1/15 px) и
        // близок к метрической высоте Carlito 2500/2048 em.
        assert_px(single * 15.0, (single * 15.0).round());
        let raw_base = 16.0 * 2500.0 / 2048.0;
        assert!(
            (single - raw_base).abs() < 0.08,
            "single={single} raw={raw_base}"
        );
        let single_twips = single * 15.0;

        assert_px(
            breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::Auto(2.0)),
            (single_twips * 2.0).floor() / 15.0,
        );
        assert_px(
            breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::Auto(1.0)),
            single,
        );
        assert_px(
            breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::Exact(24.0)),
            24.0,
        );
        assert_px(
            breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::AtLeast(10.0)),
            single,
        );
        assert_px(
            breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::AtLeast(30.0)),
            30.0,
        );
        assert_px(
            breaker.line_height_for(DEFAULT_FONT_ID, size, LineRule::Exact(0.0)),
            single,
        );
    }

    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn mso1_line_metrics_match_lo_37_and_out_of_sample_12() {
        // Измеренный широкий пробник LO (`sizeswide`, 37 кеглей hp = 12..48, шаг 0.5 pt).
        const SINGLE_LO: [i32; 37] = [
            138, 150, 161, 172, 184, 195, 207, 219, 231, 242, 253, 265, 276, 288, 299, 311, 322,
            333, 345, 356, 368, 379, 392, 403, 414, 426, 437, 449, 460, 472, 483, 494, 506, 517,
            529, 541, 552,
        ];
        const AUTO_LO: [i32; 37] = [
            165, 180, 193, 206, 220, 234, 248, 262, 277, 290, 303, 318, 331, 345, 358, 373, 386,
            399, 414, 427, 441, 454, 470, 483, 496, 511, 524, 538, 552, 566, 579, 592, 607, 620,
            634, 649, 662,
        ];
        // Независимый out-of-sample пробник (12 кеглей из report источника LO).
        const OOS: [(i32, i32); 12] = [
            (2, 23),
            (5, 57),
            (9, 104),
            (11, 127),
            (13, 150),
            (23, 265),
            (27, 311),
            (41, 472),
            (49, 564),
            (53, 610),
            (61, 702),
            (71, 816),
        ];
        const FONT_PATHS: [&str; 3] = [
            "/Applications/LibreOffice.app/Contents/Resources/fonts/truetype/LiberationSerif-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
            "/usr/share/fonts/truetype/liberation2/LiberationSerif-Regular.ttf",
        ];

        let mut fonts = FontRegistry::new(64);
        // Проверка на дефолтном лице выполняется в любой среде (CI без LO тоже).
        {
            let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
            let h = breaker.single_line_twips(DEFAULT_FONT_ID, HalfPoint::new(22));
            assert!(h > 0);
            assert_px(
                breaker.line_height_for(DEFAULT_FONT_ID, HalfPoint::new(22), LineRule::Single),
                h as f32 / 15.0,
            );
        }

        // C++ trunc к нулю для p < 100 (не floor отрицательного остатка).
        assert_eq!(auto_line_twips(231, 0.95), 220);
        assert_eq!(auto_line_twips(231, 1.2), 277);

        let bytes = FONT_PATHS.into_iter().find_map(|p| std::fs::read(p).ok());
        let Some(bytes) = bytes else {
            // Лицо Liberation недоступно в этой среде — проверка на дефолте уже выполнена выше.
            return;
        };
        let id = fonts
            .register_face("Times New Roman", FontFaceKey::REGULAR, bytes)
            .expect("валидный TTF Liberation Serif");

        let ten = fonts.mso1_line_metrics(id, FontFaceKey::REGULAR, 200);
        assert_eq!(ten.ascent_twips, 178);
        assert_eq!(ten.text_height_twips, 222);
        assert_eq!(ten.line_gap_twips, 9);
        assert_eq!(ten.height_twips, 231);

        let mut breaker = LineBreaker::new(&mut fonts, id);
        for (idx, hp) in (12..=48).enumerate() {
            let size = HalfPoint::new(hp);
            let got_single = breaker.line_height_for(id, size, LineRule::Single);
            assert_px(got_single, SINGLE_LO[idx] as f32 / 15.0);
            let got_auto = breaker.line_height_for(id, size, LineRule::Auto(1.2));
            assert_px(got_auto, AUTO_LO[idx] as f32 / 15.0);
        }

        for (hp, expected_twips) in OOS {
            assert_px(
                breaker.line_height_for(id, HalfPoint::new(hp), LineRule::Single),
                expected_twips as f32 / 15.0,
            );
        }
    }

    #[test]
    fn test_half_points_to_px() {
        // 24 полупункта = 12 pt
        assert!((half_points_to_px(24) - PX_11PT * 12.0 / 11.0).abs() < 0.01);
    }

    #[test]
    fn test_line_breaker_empty_text() {
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);

        let lines = breaker.break_lines("", DEFAULT_FONT_ID, HalfPoint::new(24), 100.0);
        assert!(lines.is_empty());
    }

    #[test]
    fn test_line_breaker_single_word() {
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);

        let lines = breaker.break_lines("hello", DEFAULT_FONT_ID, HalfPoint::new(24), 1000.0);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0], 0..5);
    }

    #[test]
    fn test_line_breaker_multiple_lines() {
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);

        let text = "word1 word2 word3";
        // Measure width of "word1 word2 "
        let width_2_words =
            breaker.measure_text("word1 word2 ", DEFAULT_FONT_ID, HalfPoint::new(24));

        let lines = breaker.break_lines(text, DEFAULT_FONT_ID, HalfPoint::new(24), width_2_words);
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn soft_hyphen_breaks_a_word_with_a_visible_hyphen() {
        let text = "протя\u{00AD}женности";
        let size = HalfPoint::new(20);
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
        let spans = vec![MetricSpan {
            range: 0..text.len(),
            font_id: DEFAULT_FONT_ID,
            size,
            face: FontFaceKey::REGULAR,
        }];
        let prefix_width = breaker.measure_spanned(text, &spans, 0.."протя".len())
            + breaker.measure_text("-", DEFAULT_FONT_ID, size);
        let whole_width = breaker.measure_spanned(text, &spans, 0..text.len());

        let lines = breaker.break_spanned(
            text,
            &spans,
            f32::midpoint(prefix_width, whole_width),
            0,
            None,
            None,
        );

        assert_eq!(lines.len(), 2);
        assert_eq!(&text[lines[0].range.clone()], "протя\u{00AD}");
        assert_px(lines[0].width, prefix_width);
    }

    #[test]
    fn line_height_size_ignores_whitespace_only_spans() {
        let text = "x  y";
        let spans = [
            MetricSpan {
                range: 0..1,
                font_id: DEFAULT_FONT_ID,
                face: FontFaceKey::REGULAR,
                size: HalfPoint::new(20),
            },
            MetricSpan {
                range: 1..3,
                font_id: DEFAULT_FONT_ID,
                face: FontFaceKey::REGULAR,
                size: HalfPoint::new(24),
            },
            MetricSpan {
                range: 3..4,
                font_id: DEFAULT_FONT_ID,
                face: FontFaceKey::REGULAR,
                size: HalfPoint::new(18),
            },
        ];
        assert_eq!(
            largest_text_span(text, &spans, &(0..4)).0,
            HalfPoint::new(20)
        );
        assert_eq!(
            largest_text_span(text, &spans, &(1..3)).0,
            HalfPoint::new(0)
        );
    }

    fn span_for(text: &str, size: i32) -> Vec<MetricSpan> {
        vec![MetricSpan {
            range: 0..text.len(),
            font_id: DEFAULT_FONT_ID,
            face: FontFaceKey::REGULAR,
            size: HalfPoint::new(size),
        }]
    }

    fn line_texts<'t>(text: &'t str, lines: &[SpannedLine]) -> Vec<&'t str> {
        lines.iter().map(|line| &text[line.range.clone()]).collect()
    }

    #[test]
    fn hyphenated_word_wraps_at_hyphen_not_orphan_ck() {
        let text = "sus-ecp-back";
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
        let spans = span_for(text, 20);
        let prefix_width = breaker.measure_spanned(text, &spans, 0.."sus-ecp-".len());
        let lines = breaker.break_spanned(text, &spans, prefix_width + 0.5, 0, None, None);
        assert_eq!(line_texts(text, &lines), ["sus-ecp-", "back"]);
    }

    #[test]
    fn hyphen_opportunity_uses_tail_of_current_line() {
        let text = "ab sus-ecp-back";
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
        let spans = span_for(text, 20);
        let first_width = breaker.measure_spanned(text, &spans, 0.."ab sus-ecp-".len());
        let lines = breaker.break_spanned(text, &spans, first_width + 0.5, 0, None, None);
        assert_eq!(line_texts(text, &lines), ["ab sus-ecp-", "back"]);
    }

    #[test]
    fn url_wraps_at_scheme_slashes_and_dots_without_losing_chars() {
        let text = "https://git.devzone.local/s220001969/ecobrd-sus";
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
        let spans = span_for(text, 20);
        let band = 95.0;
        let lines = breaker.break_spanned(text, &spans, band, 0, None, None);
        assert!(lines.len() > 2, "URL обязан переноситься в узкой полосе");
        let joined: String = lines.iter().map(|line| &text[line.range.clone()]).collect();
        assert_eq!(joined, text, "перенос URL не должен терять символы");
        for line in lines.iter().skip(1) {
            let piece = &text[line.range.clone()];
            assert!(
                !piece.starts_with('/'),
                "серия // не режется пополам: {piece}"
            );
        }
        for line in &lines {
            assert!(
                line.width <= band + 1.0,
                "строка шире полосы: {}",
                line.width
            );
        }
    }

    #[test]
    fn overlong_token_keeps_tail_open_for_following_word() {
        let word = "a".repeat(45);
        let text = format!("{word} ok");
        let mut fonts = FontRegistry::new(64);
        let mut breaker = LineBreaker::new(&mut fonts, DEFAULT_FONT_ID);
        let spans = span_for(&text, 20);
        let lines = breaker.break_spanned(&text, &spans, 80.0, 0, None, None);
        assert!(lines.len() >= 2);
        let last = &text[lines.last().expect("есть строка").range.clone()];
        assert!(
            last.contains("ok"),
            "хвост длинного слова не отрывается от следующего слова: {last}"
        );
        let joined: String = lines.iter().fold(String::new(), |mut acc, line| {
            acc.push_str(&text[line.range.clone()].replace(' ', ""));
            acc
        });
        assert_eq!(joined, format!("{word}ok"));
    }
}
