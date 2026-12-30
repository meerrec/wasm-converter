//! Вычисление видимых меток списков (`w:numPr` → `w:lvlText`/`w:numFmt`).
//!
//! Метки считаются один раз на проход раскладки до пагинации в порядке обхода
//! тела (абзацы тела и абзацы ячеек таблиц в порядке строк и ячеек). Поэтому
//! пагинация, повтор шапки таблицы и повторные измерения ячеек не двигают
//! счётчики: строка `ParagraphLayout` лишь получает готовую метку по `NodeId`
//! абзаца, и ни `Paragraph`, ни `Run` в памяти не растут.

use doc_converter_core::NodeId;

use crate::layout::cascade::{resolve_paragraph_styled, StyleCache};
use crate::model::{
    BlockItem, Document, LevelSuffix, Lvl, NumFmt, NumId, Paragraph, Toggle, Twips,
};

/// Готовая метка списка и её оформление для `paragraph.rs`.
#[derive(Debug, Clone)]
pub(crate) struct ListLabel {
    /// Текст маркера без разделителя (`3.`, `3.1.2`, `•`).
    pub text: String,
    /// Отступ слева уровня (`w:lvl/w:pPr/w:ind/@w:left`), если абзац не задал свой.
    pub left_twips: i32,
    /// Выступ маркера (`w:hanging` уровня), если абзац не задал свой.
    pub hanging_twips: i32,
    /// Разделитель после маркера (`w:suff`).
    pub suff: LevelSuffix,
    /// Гарнитура маркера (`w:lvl/w:rPr/w:rFonts` либо гарнитура абзаца).
    pub family: Option<String>,
    /// Кегль маркера в полупунктах.
    pub size: crate::model::HalfPoint,
    /// Полужирность маркера.
    pub bold: bool,
    /// Курсив маркера.
    pub italic: bool,
    /// Цвет маркера `RRGGBB` (из уровня либо абзаца).
    pub color: Option<u32>,
}

/// Карта вычисленных меток по `Paragraph::id`: отсортированный вектор без BTree-узлов.
#[derive(Default)]
pub(crate) struct LabelMap(Vec<(NodeId, ListLabel)>);

impl LabelMap {
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub(crate) fn get(&self, id: &NodeId) -> Option<&ListLabel> {
        self.0
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, label)| label)
    }

    #[cfg(test)]
    #[allow(clippy::trivially_copy_pass_by_ref)] // как у `get` выше: единый сигнатурный стиль `LabelMap`
    pub(crate) fn contains_key(&self, id: &NodeId) -> bool {
        self.get(id).is_some()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
impl std::ops::Index<&NodeId> for LabelMap {
    type Output = ListLabel;
    fn index(&self, id: &NodeId) -> &ListLabel {
        self.get(id).expect("метка абзаца есть в карте")
    }
}

fn counters_for(counters: &mut Vec<(ListKey, Counters)>, key: ListKey) -> &mut Counters {
    let found = counters.iter().position(|(k, _)| *k == key);
    if let Some(pos) = found {
        &mut counters[pos].1
    } else {
        counters.push((key, Counters::default()));
        let last = counters.len() - 1;
        &mut counters[last].1
    }
}

/// Ключ непрерывного списка.
///
/// В Word несколько `w:num` с одним `abstractNum` и непустым `w:nsid` могут быть
/// сегментами одного списка (первая строка таблицы несёт `startOverride=1`,
/// следующие строки — новые `w:num` без `startOverride`, но с тем же `nsid`):
/// тогда они продолжают общий счётчик. Без общего `nsid` разные `w:numId` —
/// отдельные экземпляры списка со своими счётчиками.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ListKey {
    /// Общий список по `abstractNumId` и непустому `w:nsid`.
    SharedNsid(crate::model::AbstractNumId, String),
    /// Отдельный счётчик на `w:numId`.
    Num(NumId),
}

/// Состояние счётчиков одного списка за проход документа.
#[derive(Default)]
struct Counters {
    /// Текущие значения уровней.
    counts: [u32; 9],
    /// Уровень уже встречался и счётчик инициализирован.
    started: [bool; 9],
    /// Метка времени последнего появления уровня (для `w:lvlRestart`).
    last_tick: [u64; 9],
    /// Общий монотонный счётчик пунктов списка.
    tick: u64,
}

impl Counters {
    /// Провести пункт уровня `ilvl` и вернуть значения уровней для `lvlText`.
    fn advance(
        &mut self,
        ilvl: usize,
        level: &Lvl,
        start_override: Option<u32>,
        numbering: &crate::model::NumberingTable,
        num_id: NumId,
    ) -> [u32; 9] {
        self.tick += 1;
        // `w:lvlRestart` задаёт 1-based номер уровня, после которого уровень
        // начинается заново; 0 — никогда не перезапускать. По умолчанию — свой
        // уровень (`ilvl` 0-based), то есть перезапуск после любого более высокого.
        let restart_1 = level
            .restart
            .unwrap_or_else(|| u8::try_from(ilvl).unwrap_or(0));
        let mut reset = !self.started[ilvl];
        if !reset && restart_1 > 0 {
            let limit = usize::from(restart_1).min(9);
            let last_self = self.last_tick[ilvl];
            if self.last_tick[..limit].iter().any(|&tick| tick > last_self) {
                reset = true;
            }
        }
        let start = start_override.unwrap_or(level.start);
        self.counts[ilvl] = if reset {
            start
        } else {
            self.counts[ilvl].saturating_add(1)
        };
        self.started[ilvl] = true;
        self.last_tick[ilvl] = self.tick;
        // Более глубокие уровни начинают с начального значения при следующем пункте.
        for deeper in ilvl + 1..9 {
            self.started[deeper] = false;
            self.last_tick[deeper] = 0;
        }

        // Значения для подстановки в шаблон: невстречавшийся уровень показывает `start`.
        let mut values = self.counts;
        for (index, value) in values.iter_mut().enumerate() {
            if !self.started[index] {
                *value = lookup_level(numbering, num_id, u8::try_from(index).unwrap_or(0))
                    .map_or(0, |(lvl, so)| so.unwrap_or(lvl.start));
            }
        }
        values
    }
}

/// Вычислить метки всех абзацев с активной нумерацией в документе.
#[must_use]
#[inline(never)]
pub(crate) fn compute_labels(document: &Document) -> LabelMap {
    let mut labels = LabelMap::default();
    let mut cache = StyleCache::new();
    let mut counters: Vec<(ListKey, Counters)> = Vec::new();
    collect_block_labels(
        document,
        &document.body.items,
        &mut cache,
        &mut counters,
        &mut labels,
    );
    labels
}

fn collect_block_labels(
    document: &Document,
    items: &[BlockItem],
    cache: &mut StyleCache,
    counters: &mut Vec<(ListKey, Counters)>,
    labels: &mut LabelMap,
) {
    for item in items {
        match item {
            BlockItem::Paragraph(paragraph) => {
                paragraph_label(document, paragraph, cache, counters, labels);
            }
            BlockItem::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_block_labels(document, &cell.items, cache, counters, labels);
                    }
                }
            }
            BlockItem::SectPr(_) | BlockItem::Unknown { .. } => {}
        }
    }
}

fn paragraph_label(
    document: &Document,
    paragraph: &Paragraph,
    cache: &mut StyleCache,
    counters: &mut Vec<(ListKey, Counters)>,
    labels: &mut LabelMap,
) {
    let resolved = resolve_paragraph_styled(&document.styles, paragraph, cache);
    let Some(num_pr) = resolved.ppr.num_pr.as_ref() else {
        return;
    };
    let Some(num_id) = num_pr.num_id else {
        return;
    };
    // `w:numId w:val="0"` снимает нумерацию, унаследованную от стиля (ECMA-376 §17.9.19).
    if num_id.value() == 0 {
        return;
    }
    let Some(num) = document.numbering.nums.get(&num_id) else {
        return;
    };
    let list_key = match document
        .numbering
        .abstract_nums
        .get(&num.abstract_id)
        .and_then(|scheme| scheme.nsid.as_deref())
        .filter(|nsid| !nsid.is_empty())
    {
        Some(nsid) => ListKey::SharedNsid(num.abstract_id, nsid.to_owned()),
        None => ListKey::Num(num_id),
    };
    let ilvl = num_pr.ilvl.unwrap_or(0).min(8);
    let Some((level, start_override)) = find_level(document, num_id, ilvl) else {
        return;
    };

    let values = counters_for(counters, list_key).advance(
        usize::from(ilvl),
        level,
        start_override,
        &document.numbering,
        num_id,
    );
    if matches!(level.num_fmt, NumFmt::None) {
        return;
    }
    let rpr = &level.rpr;
    let theme = &document.styles.theme_fonts;
    let mut family_name: Option<&str> = None;
    if let Some(fonts) = &rpr.r_fonts {
        if let Some(key) = fonts.ascii_theme.as_deref() {
            family_name = theme.resolve(key);
        }
        family_name = family_name
            .or(fonts.ascii.as_deref())
            .or(fonts.h_ansi.as_deref());
    }
    let family = match family_name {
        Some(name) => Some(name.to_owned()),
        None => resolved.rpr.font_family.clone(),
    };
    let text = if matches!(level.num_fmt, NumFmt::Bullet) {
        format_bullet_label(&level.lvl_text, family.as_deref())
    } else {
        render_lvl_text(&level.lvl_text, &values, level.is_lgl, document, num_id)
    };
    if text.is_empty() {
        return;
    }
    let color = match &rpr.color {
        Some(crate::model::Color::Rgb(value)) => Some(*value),
        _ => resolved.rpr.color,
    };
    let (ind_left, ind_hanging) = level.ppr.ind.as_ref().map_or((0, 0), |ind| {
        (
            ind.left.map_or(0, Twips::value),
            ind.hanging.map_or(0, Twips::value),
        )
    });

    labels.0.push((
        paragraph.id,
        ListLabel {
            text,
            left_twips: ind_left,
            hanging_twips: ind_hanging,
            suff: level.suff,
            family,
            size: rpr.sz.unwrap_or(resolved.rpr.size),
            bold: toggle_value(rpr.b, resolved.rpr.bold),
            italic: toggle_value(rpr.i, resolved.rpr.italic),
            color,
        },
    ));
}

/// Найти действующий `Lvl` с учётом `w:lvlOverride` и `w:numStyleLink`.
fn find_level(document: &Document, num_id: NumId, ilvl: u8) -> Option<(&Lvl, Option<u32>)> {
    let mut visited = [0u32; 8];
    find_level_inner(document, num_id, ilvl, &mut visited, 0)
}

fn find_level_inner<'a>(
    document: &'a Document,
    num_id: NumId,
    ilvl: u8,
    visited: &mut [u32; 8],
    depth: usize,
) -> Option<(&'a Lvl, Option<u32>)> {
    if depth >= 8 || visited[..depth].contains(&num_id.value()) {
        return None;
    }
    visited[depth] = num_id.value();
    if let Some(found) = lookup_level(&document.numbering, num_id, ilvl) {
        return Some(found);
    }
    // Схема с `w:numStyleLink` берёт уровни из стиля нумерации, на который ссылается.
    let num = document.numbering.nums.get(&num_id)?;
    let abstract_num = document.numbering.abstract_nums.get(&num.abstract_id)?;
    let linked = document
        .styles
        .numbering
        .get(abstract_num.num_style_link.as_ref()?)
        .and_then(|style| style.ppr.num_pr.as_ref())
        .and_then(|pr| pr.num_id)?;
    find_level_inner(document, linked, ilvl, visited, depth + 1)
}

/// Уровень с учётом `lvlOverride` и пара `(lvl, start_override)`.
fn lookup_level(
    numbering: &crate::model::NumberingTable,
    num_id: NumId,
    ilvl: u8,
) -> Option<(&Lvl, Option<u32>)> {
    let num = numbering.nums.get(&num_id)?;
    let override_entry = num.overrides.get(&ilvl);
    if let Some(lvl) = override_entry.and_then(|entry| entry.lvl.as_ref()) {
        return Some((lvl, override_entry.and_then(|entry| entry.start_override)));
    }
    let start_override = override_entry.and_then(|entry| entry.start_override);
    let abstract_num = numbering.abstract_nums.get(&num.abstract_id)?;
    abstract_num
        .levels
        .get(&ilvl)
        .map(|lvl| (lvl, start_override))
}

fn toggle_value(toggle: Option<Toggle>, inherited: bool) -> bool {
    match toggle {
        Some(Toggle::On) => true,
        Some(Toggle::Off) => false,
        Some(Toggle::Inherit) | None => inherited,
    }
}

/// Построить текст буллита из `lvlText` с гарантией глифа в OpenSymbol/Carlito.
///
/// OOXML для символьных шрифтов пишет байт Adobe Symbol как PUA (`U+F0B7`) или
/// сырой Latin-1 код (`U+00B7` при шрифте `Symbol`). В Unicode-`cmap` `OpenSymbol`
/// (подстановка `Symbol` в PDF) и встроенного Carlito ни `U+F0xx`, ни `U+00B7`
/// нет — сырой код давал в PDF `.notdef` (CID 0) без `ToUnicode`. Поэтому:
/// - известные коды `U+F0B7` (bullet) и `U+F02D` (dash) переводятся в `•`/`–`;
/// - любой другой PUA-код (`U+E000..=U+F8FF`) сводится к `•` — он гарантированно
///   есть в обоих шрифтах и не порождает квадрат `.notdef`;
/// - при шрифте `Symbol` символ `U+00B7` трактуется как байт `0xB7` Symbol (bullet)
///   и тоже переводится в `•`.
///
/// Остальные обычные Unicode-символы (`–`, `-`, `o` и др.) не меняются.
fn format_bullet_label(template: &str, family: Option<&str>) -> String {
    let symbol_font = family.is_some_and(doc_converter_render::font::is_symbol_font_family);
    template
        .chars()
        .map(|ch| match ch {
            '\u{f0b7}' => '•',
            '\u{f02d}' => '–',
            ch if ('\u{e000}'..='\u{f8ff}').contains(&ch) => '•',
            '\u{00b7}' if symbol_font => '•',
            other => other,
        })
        .collect()
}

fn render_lvl_text(
    template: &str,
    values: &[u32; 9],
    is_lgl: bool,
    document: &Document,
    num_id: NumId,
) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            out.push(ch);
            continue;
        }
        match chars.peek().copied() {
            Some(digit @ '1'..='9') => {
                let _ = chars.next();
                let level_idx = usize::try_from(u32::from(digit) - u32::from('1')).unwrap_or(0);
                let (fmt, is_lgl_level) = lookup_level(
                    &document.numbering,
                    num_id,
                    u8::try_from(level_idx).unwrap_or(0),
                )
                .map_or((&DECIMAL_FMT, false), |(lvl, _)| (&lvl.num_fmt, lvl.is_lgl));
                let fmt = if is_lgl || is_lgl_level {
                    &DECIMAL_FMT
                } else {
                    fmt
                };
                format_counter(values[level_idx], fmt, &mut out);
            }
            _ => out.push('%'),
        }
    }
    out
}

const DECIMAL_FMT: NumFmt = NumFmt::Decimal;

fn format_counter(value: u32, fmt: &NumFmt, out: &mut String) {
    match fmt {
        NumFmt::DecimalZero => push_decimal(value, 2, out),
        NumFmt::LowerLetter => letter_counter(value, false, out),
        NumFmt::UpperLetter => letter_counter(value, true, out),
        NumFmt::LowerRoman => {
            if value == 0 || value > 3999 {
                push_decimal(value, 1, out);
            } else {
                roman(value, true, out);
            }
        }
        NumFmt::UpperRoman => {
            if value == 0 || value > 3999 {
                push_decimal(value, 1, out);
            } else {
                roman(value, false, out);
            }
        }
        _ => push_decimal(value, 1, out),
    }
}

/// Десятичные цифры `u32` из стекового буфера (не более 10 знаков), без `format!`.
fn push_decimal(value: u32, min_digits: usize, out: &mut String) {
    let mut buf = [0u8; 10];
    let mut pos = buf.len();
    let mut n = value;
    loop {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(n % 10).unwrap_or(0);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    for _ in (buf.len() - pos)..min_digits {
        out.push('0');
    }
    for &b in &buf[pos..] {
        out.push(char::from(b));
    }
}

/// Буквенный номер: 1→a, 26→z, 27→aa. Для `u32` не больше 7 букв (26^7 > 2^32).
fn letter_counter(value: u32, upper: bool, out: &mut String) {
    if value == 0 {
        out.push('0');
        return;
    }
    let base = if upper { b'A' } else { b'a' };
    let mut buf = [0u8; 8];
    let mut pos = buf.len();
    let mut n = value;
    while n > 0 {
        n -= 1;
        pos -= 1;
        buf[pos] = base + u8::try_from(n % 26).unwrap_or(0);
        n /= 26;
    }
    for &b in &buf[pos..] {
        out.push(char::from(b));
    }
}

fn roman(mut value: u32, lower: bool, out: &mut String) {
    const DIGITS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    for (n, s) in DIGITS {
        while value >= n {
            for b in s.bytes() {
                let b = if lower { b.to_ascii_lowercase() } else { b };
                out.push(char::from(b));
            }
            value -= n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::numbering::{AbstractNum, AbstractNumId, MultiLevelType, Num};
    use crate::model::raw::{Ind, NumPr, RawPPr, RawRPr};
    use crate::model::style::ParagraphStyle;
    use crate::model::{Justification, NumberingTable, StyleId, StyleTable};
    use std::collections::BTreeMap;

    fn level(ilvl: u8, fmt: NumFmt, text: &str, start: u32) -> Lvl {
        Lvl {
            ilvl,
            start,
            num_fmt: fmt,
            lvl_text: text.to_owned(),
            lvl_jc: Some(Justification::Left),
            suff: LevelSuffix::Tab,
            ppr: RawPPr::default(),
            rpr: RawRPr::default(),
            restart: None,
            pstyle: None,
            is_lgl: false,
            pic_bullet_id: None,
            tentative: false,
        }
    }

    fn paragraph(id: u64, num_id: u32, ilvl: u8) -> Paragraph {
        Paragraph {
            id: NodeId::new(id),
            ppr: Box::new(RawPPr {
                num_pr: Some(NumPr {
                    ilvl: Some(ilvl),
                    num_id: Some(NumId::new(num_id)),
                }),
                ..RawPPr::default()
            }),
            ..Paragraph::default()
        }
    }

    fn doc_with_list(levels: Vec<Lvl>) -> Document {
        let mut map = BTreeMap::new();
        for lvl in levels {
            map.insert(lvl.ilvl, lvl);
        }
        Document {
            id: NodeId::new(0),
            body: crate::model::Body {
                id: NodeId::new(100),
                items: Vec::new(),
                sections: Vec::new(),
            },
            styles: StyleTable::default(),
            numbering: NumberingTable {
                abstract_nums: BTreeMap::from([(
                    AbstractNumId::new(1),
                    AbstractNum {
                        id: AbstractNumId::new(1),
                        multi_level_type: MultiLevelType::Multilevel,
                        levels: map,
                        num_style_link: None,
                        style_link: None,
                        nsid: None,
                        tmpl: None,
                    },
                )]),
                nums: BTreeMap::from([(
                    NumId::new(7),
                    Num {
                        id: NumId::new(7),
                        abstract_id: AbstractNumId::new(1),
                        overrides: BTreeMap::new(),
                        picture_bullet_id: None,
                    },
                )]),
            },
            settings: crate::model::Settings::default(),
            metadata: crate::model::Metadata::default(),
            rels: crate::model::Relationships::default(),
            footnotes: Vec::new(),
            endnotes: Vec::new(),
            comments: Vec::new(),
            headers: BTreeMap::new(),
            footers: BTreeMap::new(),
            warnings: Vec::new(),
            media: Vec::new(),
            edits: crate::model::RunEdits::default(),
        }
    }

    #[test]
    fn multilevel_labels_reset_deeper_levels() {
        let mut doc = doc_with_list(vec![
            level(0, NumFmt::Decimal, "%1.", 1),
            level(1, NumFmt::Decimal, "%1.%2", 1),
            level(2, NumFmt::Decimal, "%1.%2.%3", 1),
        ]);
        doc.body.items = vec![
            BlockItem::Paragraph(paragraph(1, 7, 0)),
            BlockItem::Paragraph(paragraph(2, 7, 1)),
            BlockItem::Paragraph(paragraph(3, 7, 2)),
            BlockItem::Paragraph(paragraph(4, 7, 1)),
            BlockItem::Paragraph(paragraph(5, 7, 2)),
            BlockItem::Paragraph(paragraph(6, 7, 0)),
            BlockItem::Paragraph(paragraph(7, 7, 1)),
        ];
        let labels = compute_labels(&doc);
        let texts: Vec<&str> = (1..=7u64)
            .map(|id| labels[&NodeId::new(id)].text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec!["1.", "1.1", "1.1.1", "1.2", "1.2.1", "2.", "2.1"]
        );
    }

    #[test]
    fn letters_romans_bullets_and_start_override_work() {
        let mut doc = doc_with_list(vec![
            level(0, NumFmt::UpperLetter, "%1)", 3),
            level(1, NumFmt::LowerRoman, "%2.", 1),
            level(2, NumFmt::Bullet, "•", 1),
        ]);
        if let Some(num) = doc.numbering.nums.get_mut(&NumId::new(7)) {
            num.overrides.insert(
                1,
                crate::model::LvlOverride {
                    start_override: Some(4),
                    lvl: None,
                },
            );
        }
        doc.body.items = vec![
            BlockItem::Paragraph(paragraph(1, 7, 0)),
            BlockItem::Paragraph(paragraph(2, 7, 0)),
            BlockItem::Paragraph(paragraph(3, 7, 1)),
            BlockItem::Paragraph(paragraph(4, 7, 1)),
            BlockItem::Paragraph(paragraph(5, 7, 2)),
        ];
        let labels = compute_labels(&doc);
        assert_eq!(labels[&NodeId::new(1)].text, "C)");
        assert_eq!(labels[&NodeId::new(2)].text, "D)");
        assert_eq!(labels[&NodeId::new(3)].text, "iv.");
        assert_eq!(labels[&NodeId::new(4)].text, "v.");
        assert_eq!(labels[&NodeId::new(5)].text, "•");
    }

    #[test]
    fn num_id_zero_and_missing_num_produce_no_label() {
        let mut doc = doc_with_list(vec![level(0, NumFmt::Decimal, "%1.", 1)]);
        doc.body.items = vec![
            BlockItem::Paragraph(paragraph(1, 0, 0)),
            BlockItem::Paragraph(paragraph(2, 99, 0)),
        ];
        assert!(compute_labels(&doc).is_empty());
    }

    #[test]
    fn style_num_pr_and_direct_num_id_zero_override_work() {
        let mut doc = doc_with_list(vec![level(0, NumFmt::Decimal, "%1.", 1)]);
        let style_id = StyleId::new("List");
        doc.styles.paragraph.insert(
            style_id.clone(),
            ParagraphStyle {
                id: style_id.clone(),
                name: None,
                based_on: None,
                next: None,
                link: None,
                is_default: false,
                hidden: false,
                custom: false,
                aliases: Vec::new(),
                ppr: RawPPr {
                    num_pr: Some(NumPr {
                        ilvl: Some(0),
                        num_id: Some(NumId::new(7)),
                    }),
                    ind: Some(Ind {
                        left: Some(Twips::new(720)),
                        first_line: None,
                        hanging: Some(Twips::new(360)),
                        right: None,
                    }),
                    ..RawPPr::default()
                },
                rpr: RawRPr::default(),
            },
        );
        let mut inherit = paragraph(1, 0, 0);
        inherit.ppr.num_pr = None;
        inherit.style_ref = Some(style_id.clone());
        inherit.ppr.style = Some(style_id);
        let mut off = paragraph(2, 0, 0);
        off.ppr.num_pr = Some(NumPr {
            ilvl: None,
            num_id: Some(NumId::new(0)),
        });
        doc.body.items = vec![BlockItem::Paragraph(inherit), BlockItem::Paragraph(off)];
        let labels = compute_labels(&doc);
        assert!(labels.contains_key(&NodeId::new(1)));
        assert!(!labels.contains_key(&NodeId::new(2)));
        assert_eq!(labels[&NodeId::new(1)].left_twips, 0);
    }

    #[test]
    fn counter_formats_letter_and_roman_edges() {
        let mut s = String::new();
        letter_counter(26, false, &mut s);
        letter_counter(27, false, &mut s);
        letter_counter(28, true, &mut s);
        assert_eq!(s, "zaaAB");
        s.clear();
        roman(14, false, &mut s);
        assert_eq!(s, "XIV");
        s.clear();
        format_counter(7, &NumFmt::DecimalZero, &mut s);
        assert_eq!(s, "07");
    }

    #[test]
    fn table_cell_paragraphs_share_list_counter_with_body() {
        let mut doc = doc_with_list(vec![level(0, NumFmt::Decimal, "%1.", 1)]);
        let mut cell_para = paragraph(10, 7, 0);
        cell_para.id = NodeId::new(10);
        let cell = crate::model::Cell {
            id: NodeId::new(20),
            grid_span: 1,
            v_merge: None,
            width: None,
            margins: crate::model::CellMargins::default(),
            v_align: crate::model::CellVAlign::Top,
            borders: Box::default(),
            shading: None,
            items: vec![BlockItem::Paragraph(cell_para)],
        };
        doc.body.items = vec![
            BlockItem::Paragraph(paragraph(1, 7, 0)),
            BlockItem::Table(crate::model::Table {
                id: NodeId::new(30),
                style_ref: None,
                grid: Vec::new(),
                rows: vec![crate::model::Row {
                    id: NodeId::new(31),
                    cells: vec![cell],
                    height: None,
                    cant_split: false,
                    header: false,
                    grid_before: 0,
                }],
                layout: crate::model::TableLayout::Autofit,
                width: None,
                borders: crate::model::TableBorders::default(),
                look: crate::model::TableLook::default(),
                jc: None,
                indent: None,
                cell_margins: crate::model::CellMargins::default(),
                bidi_visual: false,
                position: None,
            }),
            BlockItem::Paragraph(paragraph(2, 7, 0)),
        ];
        let labels = compute_labels(&doc);
        assert_eq!(labels[&NodeId::new(1)].text, "1.");
        assert_eq!(labels[&NodeId::new(10)].text, "2.");
        assert_eq!(labels[&NodeId::new(2)].text, "3.");
    }

    #[test]
    fn num_ids_with_shared_nsid_continue_list_without_nsid_stay_separate() {
        let mut doc = doc_with_list(vec![level(0, NumFmt::Decimal, "%1.", 1)]);
        doc.numbering
            .abstract_nums
            .get_mut(&AbstractNumId::new(1))
            .expect("abstract 1")
            .nsid = Some("SHARED-NSID".into());
        // Второй abstractNum с другим nsid и третий без nsid.
        let base_abs = doc.numbering.abstract_nums[&AbstractNumId::new(1)].clone();
        let mut abs2 = base_abs.clone();
        abs2.id = AbstractNumId::new(2);
        abs2.nsid = Some("OTHER-NSID".into());
        let mut abs3 = base_abs;
        abs3.id = AbstractNumId::new(3);
        abs3.nsid = None;
        doc.numbering
            .abstract_nums
            .insert(AbstractNumId::new(2), abs2);
        doc.numbering
            .abstract_nums
            .insert(AbstractNumId::new(3), abs3);
        for (num_val, abs_val) in [
            (24, 1),
            (25, 1),
            (26, 1),
            (40, 2),
            (41, 2),
            (50, 3),
            (51, 3),
        ] {
            doc.numbering.nums.insert(
                NumId::new(num_val),
                Num {
                    id: NumId::new(num_val),
                    abstract_id: AbstractNumId::new(abs_val),
                    overrides: BTreeMap::new(),
                    picture_bullet_id: None,
                },
            );
        }
        doc.body.items = [24, 25, 26, 40, 41, 50, 51]
            .into_iter()
            .enumerate()
            .map(|(idx, num_val)| {
                BlockItem::Paragraph(paragraph(100 + u64::try_from(idx).unwrap_or(0), num_val, 0))
            })
            .collect();
        let labels = compute_labels(&doc);
        let texts: Vec<&str> = [100, 101, 102, 103, 104, 105, 106]
            .into_iter()
            .map(|id| labels[&NodeId::new(id)].text.as_str())
            .collect();
        assert_eq!(texts, ["1.", "2.", "3.", "1.", "2.", "1.", "1."]);
    }

    /// Glyph ID из первой доступной `cmap` format 4 (`0` = `.notdef`, глифа нет).
    #[allow(clippy::cast_possible_truncation)]
    fn cmap_glyph_id(ttf: &[u8], cp: u32) -> u16 {
        if cp > 0xFFFF {
            return 0;
        }
        let u16_at = |off: usize| u16::from_be_bytes([ttf[off], ttf[off + 1]]);
        let u32_at =
            |off: usize| u32::from_be_bytes([ttf[off], ttf[off + 1], ttf[off + 2], ttf[off + 3]]);
        let num_tables = usize::from(u16_at(4));
        let mut cmap_off = None;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            if &ttf[rec..rec + 4] == b"cmap" {
                cmap_off = Some(u32_at(rec + 8) as usize);
                break;
            }
        }
        let Some(base) = cmap_off else { return 0 };
        let num_sub = usize::from(u16_at(base + 2));
        for i in 0..num_sub {
            let pid = u16_at(base + 4 + i * 8);
            let eid = u16_at(base + 6 + i * 8);
            let sub = base + u32_at(base + 8 + i * 8) as usize;
            if u16_at(sub) != 4 || !(pid == 0 || (pid == 3 && (eid == 1 || eid == 10))) {
                continue;
            }
            let seg_count = usize::from(u16_at(sub + 6)) / 2;
            let ends = sub + 14;
            let starts = ends + 2 * seg_count + 2;
            let deltas = starts + 2 * seg_count;
            let range_offsets = deltas + 2 * seg_count;
            for s in 0..seg_count {
                let start = u32::from(u16_at(starts + 2 * s));
                let end = u32::from(u16_at(ends + 2 * s));
                if cp < start || cp > end {
                    continue;
                }
                let ro = usize::from(u16_at(range_offsets + 2 * s));
                let delta = u16_at(deltas + 2 * s);
                if ro == 0 {
                    return u16::try_from(cp).unwrap_or(0).wrapping_add(delta);
                }
                let offset = usize::try_from(cp - start).unwrap_or(0);
                let addr = range_offsets + 2 * s + ro + 2 * offset;
                if addr + 2 > ttf.len() {
                    return 0;
                }
                let g = u16_at(addr);
                return if g == 0 { 0 } else { g.wrapping_add(delta) };
            }
            return 0;
        }
        0
    }

    #[test]
    fn bullet_mapping_produces_only_glyphs_present_in_both_fonts() {
        let open_symbol: &[u8] =
            include_bytes!("../../../packages/fonts/fonts/opensymbol-regular.ttf");
        let carlito: &[u8] = doc_converter_render::font::default_font_bytes();

        let cases = [
            ("·", Some("Symbol"), "•", true),
            ("\u{f0b7}", Some("Symbol"), "•", true),
            ("\u{f02d}", Some("Symbol"), "–", true),
            ("-", Some("Symbol"), "-", true),
            ("–", Some("Arial"), "–", false),
            ("o", Some("Courier New"), "o", false),
            ("\u{f0a7}", Some("Wingdings"), "•", true),
            ("\u{f0d8}", Some("Wingdings"), "•", true),
        ];
        for (src, family, expected, check_open_symbol) in cases {
            let got = format_bullet_label(src, family);
            assert_eq!(got, expected, "буллит {src:?} шрифта {family:?}");
            for ch in got.chars() {
                if check_open_symbol {
                    assert_ne!(
                        cmap_glyph_id(open_symbol, u32::from(ch)),
                        0,
                        "глиф {ch:?} шрифта Symbol должен быть в OpenSymbol (не .notdef)"
                    );
                }
                assert_ne!(
                    cmap_glyph_id(carlito, u32::from(ch)),
                    0,
                    "глиф {ch:?} должен быть во встроенном Carlito (не .notdef)"
                );
            }
        }

        // Любой PUA-код символьного шрифта переводится в не-PUA знак с глифом.
        for cp in 0xE000u32..=0xF8FF {
            let src = char::from_u32(cp)
                .expect("валидный PUA codepoint")
                .to_string();
            let out = format_bullet_label(&src, Some("Symbol"));
            let expected = if cp == 0xF02D { "–" } else { "•" };
            assert_eq!(out, expected, "PUA {cp:#x} сводится к {expected}");
            for ch in out.chars() {
                assert_ne!(cmap_glyph_id(open_symbol, u32::from(ch)), 0);
                assert_ne!(cmap_glyph_id(carlito, u32::from(ch)), 0);
            }
        }
        // Без шрифта Symbol обычный `·` остаётся как есть; при Symbol — переводится в `•`.
        assert_eq!(format_bullet_label("·", Some("Arial")), "·");
        assert_eq!(format_bullet_label("·", Some("Symbol")), "•");
    }
}
