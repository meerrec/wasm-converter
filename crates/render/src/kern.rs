//! Парные поправки глифов (`kern`/GPOS `PairAdjustment`) — общий источник
//! ширин и PDF.
//!
//! `LibreOffice`, эталон оракула, шейпит строку с кернингом: ширины в раскладке
//! и числа `TJ` в PDF считаются по одним и тем же парам. Здесь читаются те же
//! таблицы, что видит `LibreOffice`: `kern` формата 0 (Liberation Serif/Sans)
//! и GPOS-lookups `PairAdjustment` (у Carlito только GPOS). Значения — в
//! единицах шрифта (font units), поэтому масштабирование на кегль делает
//! вызывающий: [`crate::font::FontRegistry::measure_face`] для ширин и
//! раскладки, PDF-экспорт — для тысячных em в `TJ`.
//!
//! В `TJ` число — сдвиг курсора *против* направления письма, а кернинг сужает
//! пару, поэтому отрицательный керн даёт положительное число. Нулевые поправки
//! не записываются — массив не раздувается нулями.

use std::collections::BTreeMap;

use skrifa::raw::types::Tag;
use skrifa::raw::FontData;
use skrifa::FontRef;

/// Тег `kern`-таблицы: `read-fonts` её не разбирает, тег нужен для доступа
/// к сырым байтам.
const KERN_TAG: Tag = Tag::new(b"kern");
/// Тег GPOS: читается сырым `FontData`, чтобы не линковать разбор всех типов
/// GPOS-lookup'ов в wasm-модули (бюджеты `.size-limit.mjs`).
const GPOS_TAG: Tag = Tag::new(b"GPOS");

/// Кернинг пары глифов в единицах шрифта (font units): `(левый, правый) →
/// поправка`. Пустая карта — ни `kern`, ни GPOS-пар в шрифте нет: ширины
/// считаются без поправок, строка выводится одним `Tj`.
pub type KernPairs = BTreeMap<(u16, u16), i32>;

/// Прочитать парные поправки шрифта.
///
/// Есть `kern` — читается он, GPOS тогда не добавляется: у одного лица обе
/// таблицы дублируют одни и те же пары (Liberation), и суммирование дало бы
/// двойной керн. Без `kern` берутся GPOS `PairAdjustment` — у Carlito это
/// единственный источник. Ошибки разбора — не ошибка экспорта: шрифт без
/// читаемых пар просто не даёт поправок.
#[must_use]
pub fn kern_pairs(font: &FontRef<'_>) -> KernPairs {
    let mut pairs = kern_format0(font);
    if pairs.is_empty() {
        gpos_pair_adjustments(font, &mut pairs);
    }
    pairs
}

/// `kern`-таблица, формат 0: горизонтальный кернинг, значения в font units.
///
/// Читаются только подтаблицы format 0 с горизонтальным направлением и без
/// cross-stream/overrides: именно их пишут Liberation и это единственный
/// формат, который понимает `LibreOffice` для TrueType. Другие форматы
/// пропускаются по длине подтаблицы.
fn kern_format0(font: &FontRef<'_>) -> KernPairs {
    let mut pairs = KernPairs::new();
    let Some(data) = font.table_data(KERN_TAG) else {
        return pairs;
    };
    let data = FontData::new(data.as_bytes());
    // Заголовок: version u16, nTables u16. Версия 0 — Windows/OpenType
    // `kern`; версия 1 (AAT, u32) здесь не читается. Сама таблица есть —
    // дальше не возвращаемся к GPOS: двойного керна быть не должно.
    let Ok(version) = data.read_at::<u16>(0) else {
        return pairs;
    };
    if version != 0 {
        return pairs;
    }
    let Ok(n_tables) = data.read_at::<u16>(2) else {
        return pairs;
    };
    let mut offset = 4usize;
    for _ in 0..n_tables {
        // Подзаголовок: version u16, length u16, coverage u16.
        let (Ok(length), Ok(coverage)) = (
            data.read_at::<u16>(offset + 2),
            data.read_at::<u16>(offset + 4),
        ) else {
            break;
        };
        let length = usize::from(length);
        if length < 6 {
            break;
        }
        let body = offset + 6;
        let end = offset + length;
        let format = coverage >> 8;
        // coverage: бит 0 — horizontal, бит 1 — minimum, бит 2 — cross-stream,
        // бит 3 — override. Нужен только горизонтальный некросс-поточный керн.
        let horizontal = coverage & 1 != 0;
        let cross_stream = coverage & 4 != 0;
        if format == 0 && horizontal && !cross_stream {
            read_kern_subtable0(data, body, end, &mut pairs);
        }
        offset = end;
    }
    pairs
}

/// Тело подтаблицы формата 0: nPairs u16, searchRange u16, entrySelector u16,
/// rangeShift u16, затем записи по 6 байт `(left, right, value)`.
fn read_kern_subtable0(data: FontData<'_>, body: usize, end: usize, pairs: &mut KernPairs) {
    let Ok(n_pairs) = data.read_at::<u16>(body) else {
        return;
    };
    let mut at = body + 8;
    for _ in 0..n_pairs {
        if at + 6 > end {
            break;
        }
        let (Ok(left), Ok(right), Ok(value)) = (
            data.read_at::<skrifa::raw::types::GlyphId16>(at),
            data.read_at::<skrifa::raw::types::GlyphId16>(at + 2),
            data.read_at::<i16>(at + 4),
        ) else {
            break;
        };
        if value != 0 {
            pairs.insert((left.to_u16(), right.to_u16()), i32::from(value));
        }
        at += 6;
    }
}

/// GPOS: lookups типа 2 (`PairAdjustment`) форматов 1 и 2; тип 9
/// (ExtensionPos) разворачивается до тех же подтаблиц.
///
/// Читается сырым `FontData` напрямую по офсетам OpenType: типизированный
/// `PositionLookup` из `read-fonts` тянет в бинарник парсеры всех типов GPOS
/// lookup'ов, а в wasm-модули без экспорта GPOS попадает лишний код. Здесь
/// разбираются только `lookupType` 2 и 9, остальные lookup'ы пропускаются до
/// чтения их подтаблиц. Разбирается только `xAdvance` первого глифа: именно он
/// двигает курсор в горизонтальном тексте. Пары суммируются по lookup'ам в
/// порядке lookup list и по подтаблицам внутри lookup'а — так применяет
/// шейпер; совпавшая пара из двух записей складывается, а не затирается.
fn gpos_pair_adjustments(font: &FontRef<'_>, pairs: &mut KernPairs) {
    let Some(raw) = font.table_data(GPOS_TAG) else {
        return;
    };
    let data = FontData::new(raw.as_bytes());
    let Some(ll) = u16_at(data, 8).map(usize::from) else {
        return;
    };
    let Some(count) = u16_at(data, ll) else {
        return;
    };
    for i in 0..usize::from(count) {
        let Some(lookup_off) = u16_at(data, ll + 2 + i * 2).map(usize::from) else {
            break;
        };
        read_lookup_raw(data, ll + lookup_off, pairs);
    }
}

fn read_lookup_raw(data: FontData<'_>, l: usize, pairs: &mut KernPairs) {
    let (Some(lookup_type), Some(sub_count)) = (u16_at(data, l), u16_at(data, l.saturating_add(4)))
    else {
        return;
    };
    if lookup_type != 2 && lookup_type != 9 {
        return;
    }
    for j in 0..usize::from(sub_count) {
        let Some(sub_off) = u16_at(data, l + 6 + j * 2).map(usize::from) else {
            break;
        };
        let pos = if lookup_type == 2 {
            l + sub_off
        } else {
            let e = l + sub_off;
            let (Some(fmt), Some(ext_type)) = (u16_at(data, e), u16_at(data, e.saturating_add(2)))
            else {
                continue;
            };
            if fmt != 1 || ext_type != 2 {
                continue;
            }
            let Ok(ext_off) = data.read_at::<u32>(e.saturating_add(4)) else {
                continue;
            };
            e.saturating_add(usize::try_from(ext_off).unwrap_or(usize::MAX))
        };
        read_pair_pos_raw(data, pos, pairs);
    }
}

fn u16_at(data: FontData<'_>, offset: usize) -> Option<u16> {
    data.read_at::<u16>(offset).ok()
}

/// Длина `ValueRecord` в байтах: каждый установленный бит `ValueFormat` —
/// одно 16-битное поле (биты 0–7 описаны в OpenType, старшие не используются).
fn value_record_len(format: u16) -> usize {
    (format & 0x00ff).count_ones() as usize * 2
}

/// Байтовый сдвиг `xAdvance` внутри `ValueRecord` (бит 2 `ValueFormat`):
/// перед ним идут только `xPlacement` (бит 0) и `yPlacement` (бит 1).
fn x_advance_rel(value_format: u16) -> Option<usize> {
    (value_format & 0x0004 != 0).then(|| (value_format & 0x0003).count_ones() as usize * 2)
}

fn read_pair_pos_raw(data: FontData<'_>, pos: usize, pairs: &mut KernPairs) {
    let (Some(format), Some(cov_off)) = (
        u16_at(data, pos),
        u16_at(data, pos.saturating_add(2)).map(usize::from),
    ) else {
        return;
    };
    if format != 1 && format != 2 {
        return;
    }
    let (Some(fmt1), Some(fmt2)) = (
        u16_at(data, pos.saturating_add(4)),
        u16_at(data, pos.saturating_add(6)),
    ) else {
        return;
    };
    let xa1_rel = x_advance_rel(fmt1);
    let covered = coverage_glyphs_raw(data, pos + cov_off);

    if format == 1 {
        let (Some(pair_set_count), Some(pairs_len)) = (
            u16_at(data, pos.saturating_add(8)).map(usize::from),
            2usize.checked_add(value_record_len(fmt1) + value_record_len(fmt2)),
        ) else {
            return;
        };
        for index in 0..pair_set_count {
            let Some(&first) = covered.get(index) else {
                break;
            };
            let Some(ps_off) = u16_at(data, pos + 10 + index * 2).map(usize::from) else {
                continue;
            };
            let ps = pos + ps_off;
            let Some(record_count) = u16_at(data, ps).map(usize::from) else {
                continue;
            };
            for r in 0..record_count {
                // PairValueRecord: secondGlyph (u16), затем valueRecord1.
                let val1 = ps + 4 + r * pairs_len;
                let Some(second) = u16_at(data, val1 - 2) else {
                    break;
                };
                if let Some(advance) = xa1_rel
                    .and_then(|rel| u16_at(data, val1 + rel))
                    .map(|v| i32::from(v.cast_signed()))
                    .filter(|advance| *advance != 0)
                {
                    add_pair_value(pairs, first, second, advance);
                }
            }
        }
        return;
    }

    let (Some(cd1_off), Some(cd2_off), Some(class1_count), Some(class2_count)) = (
        u16_at(data, pos.saturating_add(8)).map(usize::from),
        u16_at(data, pos.saturating_add(10)).map(usize::from),
        u16_at(data, pos.saturating_add(12)).map(usize::from),
        u16_at(data, pos.saturating_add(14)).map(usize::from),
    ) else {
        return;
    };
    if cd1_off == 0 || cd2_off == 0 {
        return;
    }
    let rec_total = value_record_len(fmt1) + value_record_len(fmt2);
    let class1_buckets = covered_class_buckets(data, pos + cd1_off, &covered, class1_count);
    let class2_buckets = classdef_buckets(data, pos + cd2_off, class2_count);

    for (class1, firsts) in class1_buckets.iter().enumerate() {
        if firsts.is_empty() {
            continue;
        }
        for (class2, seconds) in class2_buckets.iter().enumerate() {
            if seconds.is_empty() {
                continue;
            }
            let rec = pos + 16 + (class1 * class2_count + class2) * rec_total;
            if let Some(advance) = xa1_rel
                .and_then(|rel| u16_at(data, rec + rel))
                .map(|v| i32::from(v.cast_signed()))
                .filter(|advance| *advance != 0)
            {
                for &first in firsts {
                    for &second in seconds {
                        add_pair_value(pairs, first, second, advance);
                    }
                }
            }
        }
    }
}

/// Глифы покрытия в порядке coverage index: формат 1 — массив, формат 2 —
/// диапазоны в порядке записей (валидный OpenType держит их по индексу).
fn coverage_glyphs_raw(data: FontData<'_>, cov: usize) -> Vec<u16> {
    match u16_at(data, cov) {
        Some(1) => {
            let count = u16_at(data, cov + 2).unwrap_or(0);
            (0..usize::from(count))
                .filter_map(|i| u16_at(data, cov + 4 + i * 2))
                .collect()
        }
        Some(2) => {
            let range_count = u16_at(data, cov + 2).unwrap_or(0);
            let mut glyphs = Vec::new();
            for r in 0..usize::from(range_count) {
                let rec = cov + 4 + r * 6;
                let (Some(start), Some(end)) = (u16_at(data, rec), u16_at(data, rec + 2)) else {
                    break;
                };
                glyphs.extend(start..=end);
            }
            glyphs
        }
        _ => Vec::new(),
    }
}

/// Корзины классов для глифов `first_glyphs` покрытия (только классы
/// `0..class_count`): совпадает по составу и порядку с обходом покрытия.
fn covered_class_buckets(
    data: FontData<'_>,
    cd: usize,
    first_glyphs: &[u16],
    class_count: usize,
) -> Vec<Vec<u16>> {
    let mut buckets = vec![Vec::new(); class_count];
    for &glyph in first_glyphs {
        let class = usize::from(class_of_raw(data, cd, glyph));
        if let Some(bucket) = buckets.get_mut(class) {
            bucket.push(glyph);
        }
    }
    buckets
}

/// Развёртка `ClassDef` в корзины глифов по классам `0..class_count`:
/// перечисляются явно указанные в `ClassDef` глифы (класс 0 не разворачивается,
/// пустые классы остаются пустыми).
fn classdef_buckets(data: FontData<'_>, cd: usize, class_count: usize) -> Vec<Vec<u16>> {
    let mut buckets = vec![Vec::new(); class_count];
    match u16_at(data, cd) {
        Some(1) => {
            let start = u16_at(data, cd + 2).unwrap_or(0);
            let count = u16_at(data, cd + 4).unwrap_or(0);
            for i in 0..usize::from(count) {
                let class = usize::from(u16_at(data, cd + 6 + i * 2).unwrap_or(0));
                if let Some(bucket) = buckets.get_mut(class) {
                    bucket.push(start.wrapping_add(u16::try_from(i).unwrap_or(0)));
                }
            }
        }
        Some(2) => {
            let range_count = u16_at(data, cd + 2).unwrap_or(0);
            for r in 0..usize::from(range_count) {
                let rec = cd + 4 + r * 6;
                let (Some(start), Some(end), Some(class)) = (
                    u16_at(data, rec),
                    u16_at(data, rec + 2),
                    u16_at(data, rec + 4),
                ) else {
                    break;
                };
                if let Some(bucket) = buckets.get_mut(usize::from(class)) {
                    bucket.extend(start..=end);
                }
            }
        }
        _ => {}
    }
    buckets
}

/// Класс глифа по `ClassDef` (форматы 1 и 2); непокрытый — класс 0.
fn class_of_raw(data: FontData<'_>, cd: usize, glyph: u16) -> u16 {
    match u16_at(data, cd) {
        Some(1) => {
            let start = u16_at(data, cd + 2).unwrap_or(0);
            let count = u16_at(data, cd + 4).unwrap_or(0);
            match glyph.checked_sub(start) {
                Some(index) if index < count => {
                    u16_at(data, cd + 6 + usize::from(index) * 2).unwrap_or(0)
                }
                _ => 0,
            }
        }
        Some(2) => {
            let range_count = u16_at(data, cd + 2).unwrap_or(0);
            for r in 0..usize::from(range_count) {
                let rec = cd + 4 + r * 6;
                if let (Some(start), Some(end), Some(class)) = (
                    u16_at(data, rec),
                    u16_at(data, rec + 2),
                    u16_at(data, rec + 4),
                ) {
                    if start <= glyph && glyph <= end {
                        return class;
                    }
                }
            }
            0
        }
        _ => 0,
    }
}

/// Сложить поправку пары: шейпер применяет lookups последовательно, поэтому
/// повторная пара суммируется.
fn add_pair_value(pairs: &mut KernPairs, first: u16, second: u16, advance: i32) {
    *pairs.entry((first, second)).or_insert(0) += advance;
}

/// Наименьший положительный порог `w:kern` (в полупунктах) по переданным
/// `RawRPr::unknown` спискам.
///
/// Общий источник порога для PDF-экспорта и canvas/WASM: `w:kern` не разобран в
/// модели `RawRPr`, но парсер сохраняет элемент в `unknown` как
/// `(local_name, xml)`. Без `w:kern` возвращается `None` — Word и LibreOffice
/// тогда кернинг пар не применяют. Неположительные `w:val` пропускаются.
#[must_use]
pub fn w_kern_min_half_points<'a, I>(unknown_lists: I) -> Option<i32>
where
    I: IntoIterator<Item = &'a [(String, String)]>,
{
    let mut best: Option<i32> = None;
    for unknown in unknown_lists {
        for (name, xml) in unknown {
            if name != "kern" {
                continue;
            }
            if let Some(value) = kern_val(xml).filter(|value| *value > 0) {
                best = Some(best.map_or(value, |cur| cur.min(value)));
            }
        }
    }
    best
}

/// `w:val` из сохранённого XML `<w:kern .../>`: двойные или одинарные кавычки.
fn kern_val(xml: &str) -> Option<i32> {
    for key in ["w:val=\"", "w:val='", "val=\"", "val='"] {
        for (at, _) in xml.match_indices(key) {
            // Без префикса `val=` не должен совпадать с хвостом чужого имени (`oval=`).
            if key.starts_with("val") && at > 0 {
                let prev = xml.as_bytes()[at - 1];
                if !prev.is_ascii_whitespace() && prev != b'<' {
                    continue;
                }
            }
            let rest = &xml[at + key.len()..];
            let end = rest.find(['"', '\'']).unwrap_or(rest.len());
            if let Ok(value) = rest[..end].parse::<i32>() {
                return Some(value);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use skrifa::{FontRef, MetadataProvider};

    use super::{kern_pairs, w_kern_min_half_points, KernPairs};

    /// Встроенный Carlito не несёт `kern`, но несёт GPOS `PairAdjustment`:
    /// поправки читаются из него, иначе его знаки расходились бы с `LibreOffice`.
    /// Проверяется источник и содержательность пар, а не их отсутствие.

    #[test]
    fn w_kern_threshold_reads_unknown_and_takes_minimum_positive() {
        let a = vec![
            ("kern".to_owned(), "<w:kern w:val=\"20\"/>".to_owned()),
            ("spacing".to_owned(), "<w:spacing w:val=\"3\"/>".to_owned()),
            ("kern".to_owned(), "<w:kern w:val=\"0\"/>".to_owned()),
        ];
        let b = vec![("kern".to_owned(), "<w:kern w:val='12'/>".to_owned())];
        assert_eq!(
            w_kern_min_half_points([a.as_slice(), b.as_slice()]),
            Some(12)
        );
        assert_eq!(w_kern_min_half_points([b.as_slice()]), Some(12));
        let empty: Vec<(String, String)> = Vec::new();
        assert_eq!(w_kern_min_half_points([empty.as_slice()]), None);
    }

    #[test]
    fn w_kern_threshold_ignores_other_val_attributes_before_w_val() {
        let c = vec![(
            "kern".to_owned(),
            "<w:kern w:oval=\"3\" w:intervalval=\"5\" w:val=\"20\"/>".to_owned(),
        )];
        let d = vec![(
            "kern".to_owned(),
            "<w:kern w:oval='4' w:intervalval='6' w:val='16'/>".to_owned(),
        )];
        assert_eq!(
            w_kern_min_half_points([c.as_slice(), d.as_slice()]),
            Some(16)
        );
        let unprefixed = vec![(
            "kern".to_owned(),
            "<kern oval=\"3\" intervalval=\"5\" val=\"14\"/>".to_owned(),
        )];
        assert_eq!(w_kern_min_half_points([unprefixed.as_slice()]), Some(14));
    }

    #[test]
    fn embedded_carlito_pairs_come_from_gpos() {
        let font = FontRef::new(crate::font::default_font_bytes()).expect("Carlito разбирается");
        assert_eq!(font.table_data(super::KERN_TAG).map(|d| d.len()), None);
        let pairs: KernPairs = kern_pairs(&font);
        assert!(!pairs.is_empty(), "GPOS-пары Carlito прочитаны");
        // `A` + `V` — классическая латинская пара: керн сужает её, поэтому
        // поправка отрицательна в font units.
        let charmap = font.charmap();
        let pair = |a: char, b: char| {
            let gid = |ch: char| {
                u16::try_from(charmap.map(ch).expect("глиф есть").to_u32()).expect("gid в u16")
            };
            (gid(a), gid(b))
        };
        let value = pairs.get(&pair('A', 'V')).copied().unwrap_or(0);
        assert!(value < 0, "пара A,V сужается: {value}");
    }

    /// Золотые контрольные суммы карт пар на разных шрифтах: защищают
    /// сырой разбор GPOS Format 1/2, ExtensionPos, ValueFormat и ClassDef
    /// от регрессий при смене версий шрифтовых таблиц. Значения сняты с
    /// эталонного `read-fonts` парсера до перехода на сырой `FontData`.
    #[test]
    fn kern_pairs_match_golden_maps_across_fonts() {
        for (name, file, expected_count, expected_hash) in [
            ("carlito-reg", None, 14932usize, 0x8dd1e730cbe48459u64),
            ("carlito-bold", None, 14915, 0x3fe6b26a2d3a8551),
            (
                "libserif-reg",
                Some("liberationserif-regular.ttf"),
                867,
                0x2aa76a9c3158411c,
            ),
            (
                "arimo-reg",
                Some("arimo-regular.ttf"),
                597,
                0x8fba7f22e1521024,
            ),
            (
                "tinos-reg",
                Some("tinos-regular.ttf"),
                607,
                0x4805b4027b360d86,
            ),
            (
                "opensym",
                Some("opensymbol-regular.ttf"),
                0,
                0xcbf29ce484222325,
            ),
            (
                "libsans-reg",
                Some("liberationsans-regular.ttf"),
                908,
                0xb5251f375a021f91,
            ),
        ] {
            let bytes = match file {
                Some(file) => std::fs::read(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../packages/fonts/fonts")
                        .join(file),
                )
                .expect("файл шрифта читается"),
                None if name == "carlito-reg" => crate::font::default_font_bytes().to_vec(),
                None => crate::font::bold_font_bytes().to_vec(),
            };
            let font = FontRef::new(&bytes).unwrap();
            let pairs: KernPairs = kern_pairs(&font);
            assert_eq!(pairs.len(), expected_count, "count {name}");
            let mut h: u64 = 0xcbf29ce484222325;
            for ((l, r), v) in &pairs {
                for b in l
                    .to_le_bytes()
                    .iter()
                    .chain(r.to_le_bytes().iter())
                    .chain(v.to_le_bytes().iter())
                {
                    h ^= u64::from(*b);
                    h = h.wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(h, expected_hash, "hash {name}");
        }
    }
}
