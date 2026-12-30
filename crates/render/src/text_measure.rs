//! Измерение и перенос текста поверх [`crate::font::FontRegistry`].
//!
//! Единый источник ширин для canvas и PDF (ADR-0005): обе стороны зовут один
//! и тот же код, поэтому точки разрыва у них не разъезжаются. Ширина строки —
//! сумма advance'ов глифов; перенос — жадный word wrap, детерминированный и
//! без shaping: кернинг и лигатуры — надстройка следующих фаз.

use std::ops::Range;

use crate::font::{FontFaceKey, FontId, FontRegistry};

/// Ширина строки в пикселях при заданном кегле.
#[must_use]
pub fn measure_text(fonts: &mut FontRegistry, font_id: FontId, size_px: f32, text: &str) -> f32 {
    fonts.measure(font_id, size_px, text).width
}

/// Ширина строки лицом конкретного начертания.
#[must_use]
pub fn measure_text_face(
    fonts: &mut FontRegistry,
    font_id: FontId,
    key: FontFaceKey,
    size_px: f32,
    text: &str,
) -> f32 {
    fonts.measure_face(font_id, key, size_px, text).width
}

/// Разбивает текст на строки, которые помещаются в `max_width`.
///
/// Диапазоны — байтовые (`Range<usize>`) по исходному `text`, без пробелов по
/// краям: разрыв ставится только между словами. Правила жадного переноса:
///
/// - слова — группы не-whitespace символов, соседние пробелы склеиваются;
/// - `\n` форсирует разрыв;
/// - слово, не влезающее в остаток строки, переносится на следующую;
/// - слово, шире всей строки, режется по символам (каждый кусок непустой,
///   кусок шире `max_width` остаётся один);
/// - пустой или только из пробелов текст и `max_width <= 0` дают пустой
///   результат.
#[must_use]
pub fn break_lines(
    fonts: &mut FontRegistry,
    font_id: FontId,
    size_px: f32,
    text: &str,
    max_width: f32,
) -> Vec<Range<usize>> {
    break_lines_face(
        fonts,
        font_id,
        FontFaceKey::REGULAR,
        size_px,
        text,
        max_width,
    )
}

/// [`break_lines`] лицом конкретного начертания: полужирный и курсив меряются
/// своим файлом, как их меряет LibreOffice.
#[must_use]
pub fn break_lines_face(
    fonts: &mut FontRegistry,
    font_id: FontId,
    key: FontFaceKey,
    size_px: f32,
    text: &str,
    max_width: f32,
) -> Vec<Range<usize>> {
    if text.is_empty() || text.trim().is_empty() || max_width <= 0.0 {
        return Vec::new();
    }

    let space = measure_text_face(fonts, font_id, key, size_px, " ");

    let mut lines = Vec::new();
    // Байтовый диапазон собираемой строки: от начала текста/абзаца (включая
    // ведущие пробелы абзаца) или от первого слова авто-перенесённой строки до
    // конца последнего слова.
    let mut line_start: Option<usize> = None;
    let mut line_end = 0usize;
    let mut line_width = 0.0;
    let mut after_newline = false;
    // Смещение начала текущего абзаца (сразу после `\n`): ведущие пробелы
    // первой строки абзаца `LibreOffice` сохраняет в строке (отступ в исходном
    // тексте, например `" - пункт"`), в отличие от пробела на месте авто-переноса.
    let mut para_start_byte = 0usize;
    let mut para_has_line = false;

    let mut byte = 0usize;
    while byte < text.len() {
        let ch = text[byte..]
            .chars()
            .next()
            .expect("byte is a char boundary");
        if ch == '\n' {
            // Пустой абзац (последовательные `\n` или `\n` сразу после текста)
            // занимает строку макета: `LibreOffice` резервирует её высоту и
            // межстрочный шаг, просто не рисует глифов на ней.
            if let Some(start) = line_start.take() {
                lines.push(start..line_end);
            } else {
                lines.push(byte..byte);
            }
            line_width = 0.0;
            byte += 1;
            para_start_byte = byte;
            para_has_line = false;
            after_newline = true;
            continue;
        }
        if ch.is_whitespace() {
            byte += ch.len_utf8();
            continue;
        }

        // Слово — до первого пробела или перевода строки.
        let word_start = byte;
        let mut word_end = byte + ch.len_utf8();
        while word_end < text.len() {
            let next = text[word_end..]
                .chars()
                .next()
                .expect("byte is a char boundary");
            if next.is_whitespace() {
                break;
            }
            word_end += next.len_utf8();
        }
        let width = measure_text_face(fonts, font_id, key, size_px, &text[word_start..word_end]);
        byte = word_end;
        after_newline = false;

        // Слово встаёт в текущую строку; слишком широкое для пустой строки
        // режется посимвольно, для занятой — открывает новую.
        let fits = width <= max_width;
        match line_start {
            None => {
                let begin = if para_has_line {
                    word_start
                } else {
                    para_start_byte
                };
                para_has_line = true;
                if fits {
                    line_start = Some(begin);
                    line_end = word_end;
                    line_width = width;
                } else {
                    lines.extend(break_word(
                        fonts,
                        font_id,
                        key,
                        size_px,
                        &text[word_start..word_end],
                        word_start,
                        max_width,
                    ));
                }
            }
            Some(start) => {
                if line_width + space + width <= max_width {
                    line_width += space + width;
                    line_end = word_end;
                } else {
                    lines.push(start..line_end);
                    line_start = None;
                    line_width = 0.0;
                    if fits {
                        line_start = Some(word_start);
                        line_end = word_end;
                        line_width = width;
                    } else {
                        lines.extend(break_word(
                            fonts,
                            font_id,
                            key,
                            size_px,
                            &text[word_start..word_end],
                            word_start,
                            max_width,
                        ));
                    }
                }
            }
        }
    }
    if let Some(start) = line_start {
        lines.push(start..line_end);
    } else if after_newline {
        lines.push(text.len()..text.len());
    }
    lines
}

/// Разрываемый пробел для XLSX: обычный whitespace, кроме неразрывного пробела NBSP.
///
/// `LibreOffice` не ставит точку переноса внутри серий `\u{00a0}` из YAML и шаблонов:
/// NBSP склеивает соседние куски в одно слово и входит в их ширину целиком.
fn is_xlsx_break_ws(ch: char) -> bool {
    ch.is_whitespace() && ch != '\u{00a0}'
}

/// Перенос строк ячейки XLSX (PDF-экспорт, авто-высота и canvas) по правилам, близким
/// к EditEngine LibreOffice.
///
/// Отличия от общего [`break_lines_face`] (который использует и DOCX):
/// - `line_width` всегда равен ширине реального рисуемого среза `start..line_end`:
///   учитываются ведущие пробелы первой строки абзаца и полные ширины пробельных
///   ранов, а не один пробел на стык слов. Иначе строка с двойными пробелами или
///   ведущим отступом помещается при проверке, но вылезает за рамку при рисовании.
/// - NBSP не разрывает слово и измеряется в его ширине.
/// - Разрыв после `'-'` допустим только перед буквой (не перед цифрой и не перед
///   пробелом): дефис остаётся на конце левого среза, а разделитель между
///   сегментами дефиса имеет нулевую ширину. Перед цифрой разрыва нет (`HY × NU`).
/// - В шаблонных метках вида `${...}` допустим разрыв между `'$'` и `'{'`:
///   `'$'` остаётся в конце левого среза (так переносит `EditEngine` LibreOffice).
/// - Разрывов по `'/'` и посимвольного заполнения остатка занятой строки длинным
///   словом нет: оба варианта на контрольных листах ухудшали совпадение с LO.
///
/// Ширина пробельного рана измеряется отдельно за один проход, поэтому сложность
/// остаётся O(N) по символам (без перемеривания всей строки на каждое слово).
#[must_use]
pub fn break_lines_xlsx_face(
    fonts: &mut FontRegistry,
    font_id: FontId,
    key: FontFaceKey,
    size_px: f32,
    text: &str,
    max_width: f32,
) -> Vec<Range<usize>> {
    if text.is_empty() || text.trim().is_empty() || max_width <= 0.0 {
        return Vec::new();
    }

    let mut lines = Vec::new();
    let mut line_start: Option<usize> = None;
    let mut line_end = 0usize;
    let mut line_width = 0.0;
    let mut after_newline = false;
    let mut para_start_byte = 0usize;
    let mut para_has_line = false;

    let mut byte = 0usize;
    while byte < text.len() {
        let ch = text[byte..]
            .chars()
            .next()
            .expect("byte is a char boundary");
        if ch == '\n' {
            if let Some(start) = line_start.take() {
                lines.push(start..line_end);
            } else {
                lines.push(byte..byte);
            }
            line_width = 0.0;
            byte += 1;
            para_start_byte = byte;
            para_has_line = false;
            after_newline = true;
            continue;
        }
        if is_xlsx_break_ws(ch) {
            byte += ch.len_utf8();
            continue;
        }

        // Сегмент — слово или кусок слова до дефиса, за которым стоит буква.
        let word_start = byte;
        while byte < text.len() {
            let c = text[byte..]
                .chars()
                .next()
                .expect("byte is a char boundary");
            if c == '\n' || is_xlsx_break_ws(c) {
                break;
            }
            if c == '{' && byte > word_start && text[..byte].ends_with('$') {
                break;
            }
            byte += c.len_utf8();
            if c == '-' && byte < text.len() {
                let next = text[byte..]
                    .chars()
                    .next()
                    .expect("byte is a char boundary");
                if !is_xlsx_break_ws(next) && next.is_alphabetic() {
                    break;
                }
            }
        }
        let word_end = byte;
        let width = measure_text_face(fonts, font_id, key, size_px, &text[word_start..word_end]);
        after_newline = false;

        match line_start {
            None => {
                let begin = if para_has_line {
                    word_start
                } else {
                    para_start_byte
                };
                para_has_line = true;
                // Ведущие пробелы первой строки абзаца входят в рисуемый срез
                // `begin..word_end`, поэтому входят и в измеряемую ширину.
                let lead_w = if begin < word_start {
                    measure_text_face(fonts, font_id, key, size_px, &text[begin..word_start])
                } else {
                    0.0
                };
                if lead_w + width <= max_width {
                    line_start = Some(begin);
                    line_end = word_end;
                    line_width = lead_w + width;
                } else {
                    lines.extend(break_word(
                        fonts,
                        font_id,
                        key,
                        size_px,
                        &text[word_start..word_end],
                        word_start,
                        max_width,
                    ));
                }
            }
            Some(start) => {
                // Между `line_end` и `word_start` лежит только пропущенный
                // пробельный ран (либо нулевой интервал после дефиса).
                let gap_w = if line_end < word_start {
                    measure_text_face(fonts, font_id, key, size_px, &text[line_end..word_start])
                } else {
                    0.0
                };
                if line_width + gap_w + width <= max_width {
                    line_width += gap_w + width;
                    line_end = word_end;
                } else {
                    lines.push(start..line_end);
                    line_start = None;
                    line_width = 0.0;
                    if width <= max_width {
                        line_start = Some(word_start);
                        line_end = word_end;
                        line_width = width;
                    } else {
                        lines.extend(break_word(
                            fonts,
                            font_id,
                            key,
                            size_px,
                            &text[word_start..word_end],
                            word_start,
                            max_width,
                        ));
                    }
                }
            }
        }
    }
    if let Some(start) = line_start {
        lines.push(start..line_end);
    } else if after_newline {
        lines.push(text.len()..text.len());
    }
    lines
}

/// Диапазоны строк без переноса по ширине: разбиение ровно по `\n`, включая
/// пустые строки между последовательными переводами строк и последнюю пустую
/// строку после финального `\n`.
#[must_use]
pub fn paragraph_ranges(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    for (byte, ch) in text.char_indices() {
        if ch == '\n' {
            out.push(start..byte);
            start = byte + 1;
        }
    }
    out.push(start..text.len());
    out
}

/// Режет слово шире `max_width` по символам; каждый кусок непустой.
///
/// `base` — байтовое смещение слова в исходной строке: возвращаются абсолютные
/// диапазоны, пригодные для `&text[range]`.
fn break_word(
    fonts: &mut FontRegistry,
    font_id: FontId,
    key: FontFaceKey,
    size_px: f32,
    word: &str,
    base: usize,
    max_width: f32,
) -> Vec<Range<usize>> {
    let mut chunks = Vec::new();
    let mut chunk_start: Option<usize> = None;
    let mut chunk_end = 0usize;
    let mut chunk_width = 0.0;

    for (byte, ch) in word.char_indices() {
        let end = byte + ch.len_utf8();
        let advance = measure_text_face(fonts, font_id, key, size_px, &word[byte..end]);
        if chunk_start.is_some() && chunk_width + advance > max_width {
            chunks.push(base + chunk_start.expect("chunk has a start")..base + chunk_end);
            chunk_start = None;
            chunk_width = 0.0;
        }
        // Один символ шире строки всё равно образует кусок.
        if chunk_start.is_none() {
            chunk_start = Some(byte);
            chunk_end = end;
        } else {
            chunk_end = end;
        }
        chunk_width += advance;
    }
    if let Some(start) = chunk_start {
        chunks.push(base + start..base + chunk_end);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::font::DEFAULT_FONT_ID;

    const PX_11PT: f32 = 11.0 * 96.0 / 72.0;

    fn ranges<'a>(text: &'a str, lines: &[Range<usize>]) -> Vec<&'a str> {
        lines.iter().map(|r| &text[r.clone()]).collect()
    }

    #[test]
    fn short_text_is_one_line() {
        let mut fonts = FontRegistry::new(64);
        let text = "привет";
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, 1000.0);
        assert_eq!(lines.len(), 1);
        assert_eq!(ranges(text, &lines), vec!["привет"]);
    }

    #[test]
    fn wraps_on_words() {
        let mut fonts = FontRegistry::new(64);
        let text = "aa bb cc";
        // «aa bb» влезает ровно впритык, «aa bb cc» — уже нет.
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "aa bb");
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, max);
        assert_eq!(lines.len(), 2);
        assert_eq!(ranges(text, &lines), vec!["aa bb", "cc"]);
    }

    #[test]
    fn long_word_breaks_by_char() {
        let mut fonts = FontRegistry::new(64);
        let text = "abcdef";
        // Два символа влезают, третий — нет.
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "ab");
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, max);
        assert_eq!(ranges(text, &lines), vec!["ab", "cd", "ef"]);
    }

    #[test]
    fn newline_forces_break() {
        let mut fonts = FontRegistry::new(64);
        let text = "aa\nbb";
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, 1000.0);
        assert_eq!(ranges(text, &lines), vec!["aa", "bb"]);
    }

    #[test]
    fn whitespace_only_is_empty() {
        let mut fonts = FontRegistry::new(64);
        assert!(break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "  \n\t ", 100.0).is_empty());
        assert!(break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "abc", 0.0).is_empty());
        assert!(break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "", 100.0).is_empty());
    }

    #[test]
    fn ranges_stay_on_utf8_boundaries() {
        let mut fonts = FontRegistry::new(64);
        let text = "файл большой";
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "большой");
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, max);
        for line in &lines {
            assert!(text.is_char_boundary(line.start));
            assert!(text.is_char_boundary(line.end));
        }
        assert_eq!(ranges(text, &lines), vec!["файл", "большой"]);
    }

    #[test]
    fn chunk_wider_than_max_stays_alone() {
        let mut fonts = FontRegistry::new(64);
        let text = "ab";
        // Ширина одного символа больше max — кусок всё равно из одного символа.
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "a") - 0.01;
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, max);
        assert_eq!(ranges(text, &lines), vec!["a", "b"]);
    }

    #[test]
    fn paragraph_leading_spaces_and_blank_lines_survive_wrap() {
        let mut fonts = FontRegistry::new(64);
        let text = "a\n  b\n\nc";
        let lines = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, text, 1000.0);
        assert_eq!(ranges(text, &lines), vec!["a", "  b", "", "c"]);
        let lead = break_lines(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "   x", 1000.0);
        assert_eq!(ranges("   x", &lead), vec!["   x"]);
    }

    #[test]
    fn xlsx_wrap_counts_leading_space_of_first_line() {
        let mut fonts = FontRegistry::new(64);
        // Ведущий пробел делает строку « i W» шире, чем «i W»: при старом
        // подсчёте `line_width` без него «i W» проходил проверку целиком.
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "i W");
        let text = " i W";
        let lines = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            text,
            max,
        );
        assert_eq!(ranges(text, &lines), vec![" i", "W"]);
    }

    #[test]
    fn xlsx_wrap_counts_full_whitespace_run_width() {
        let mut fonts = FontRegistry::new(64);
        // Два пробела шире одного: «i  W» не обязан умещаться в ширину «i W».
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "i W");
        let text = "i  W";
        let lines = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            text,
            max,
        );
        assert_eq!(ranges(text, &lines), vec!["i", "W"]);

        // Общий инвариант: ни один не-overlong срез не шире max_width.
        let mixed = " a  bb   c d\u{00a0}e  f\n  g h";
        let cap = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "bb");
        let wrapped = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            mixed,
            cap,
        );
        for range in &wrapped {
            let slice = &mixed[range.clone()];
            if !slice.is_empty() {
                assert!(
                    measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, slice) <= cap + 0.05,
                    "срез {slice:?} шире окна {cap}"
                );
            }
        }
    }

    #[test]
    fn xlsx_wrap_nbsp_stays_inside_word_not_break_separator() {
        let mut fonts = FontRegistry::new(64);
        let text = "ab\u{00a0}cd";
        // Ширины хватает только на «ab», но NBSP не является точкой разрыва:
        // слово режется по символам, а не разделяется по NBSP с потерей NBSP.
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "ab");
        let lines = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            text,
            max,
        );
        assert!(
            lines.len() >= 2,
            "слово с NBSP шире окна и обязано резаться"
        );
        let joined: String = lines.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(joined, text);
        assert_ne!(ranges(text, &lines), vec!["ab", "cd"]);
    }

    #[test]
    fn xlsx_wrap_hyphen_breaks_only_before_letter() {
        let mut fonts = FontRegistry::new(64);
        let text = "cust-prj";
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "cust-") + 0.5;
        let lines = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            text,
            max,
        );
        assert_eq!(ranges(text, &lines), vec!["cust-", "prj"]);

        // Дефис перед цифрой — не точка переноса: при окне, куда входит «cust-1»,
        // но не всё «cust-15», посимвольная резка берёт первым куском «cust-1»,
        // а не сегмент «cust-» (первый кусок начинается не с 0..5).
        let digits = "cust-15";
        let max_d = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "cust-1") + 0.5;
        assert!(max_d < measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, digits));
        let lines_d = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            digits,
            max_d,
        );
        assert_eq!(lines_d.first().cloned(), Some(0..6));
    }

    #[test]
    fn xlsx_wrap_dollar_brace_breaks_before_open_brace() {
        let mut fonts = FontRegistry::new(64);
        let text = "doc [(${number})]";
        let max = measure_text(&mut fonts, DEFAULT_FONT_ID, PX_11PT, "doc [($").max(measure_text(
            &mut fonts,
            DEFAULT_FONT_ID,
            PX_11PT,
            "{number})]",
        )) + 0.5;
        let lines = break_lines_xlsx_face(
            &mut fonts,
            DEFAULT_FONT_ID,
            FontFaceKey::REGULAR,
            PX_11PT,
            text,
            max,
        );
        assert_eq!(ranges(text, &lines), vec!["doc [($", "{number})]"]);
    }
}
