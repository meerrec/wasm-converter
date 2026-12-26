//! Начертания шрифтов PDF и их идентификаторы в ресурсах документа.
//!
//! Байты берутся из `doc-converter-render` — тот же Carlito, которым canvas
//! измеряет текст (`render::font`). Один шрифт на экран и на PDF — залог
//! совпадения переносов (ADR-0007); своей копии TTF в pdf-крейте нет.
//!
//! Встраиваются только те начертания и семейства, что встретились на
//! страницах: каждое подмножество весит около 90 КБ, и возить неиспользованные
//! незачем. Умолчание (Carlito) всегда несёт regular; зарегистрированные
//! вызывающим гарнитуры получают свою программу, а неизвестные раскладка
//! мерила умолчанием — они и рисуются умолчанием. Начертание выбирает и
//! встраиваемый файл, и метрики строки своего лица.
//!
//! Подрезку по использованным символам делает [`crate::pdf::fonts`] (ADR-0022);
//! здесь живут только набор начертаний и их идентификаторы в ресурсах —
//! [`EmbeddedFonts`] строит те же имена («F0», «F1», …), что раздаёт сессия,
//! поэтому зондовый проход painter'а работает ещё до [`crate::pdf::session::Session::begin`].

use std::collections::BTreeMap;

use doc_converter_render::font::{
    bold_font_bytes, bold_italic_font_bytes, default_font_bytes, italic_font_bytes, FontFaceKey,
    DEFAULT_FONT_FAMILY,
};

use crate::pdf::ops::FontId;

/// Недостижимый идентификатор: нужен только ветке `id_for`, где карта пуста,
/// чего конструкторы не допускают. Возврат ссылки требует статического
/// значения.
static EMPTY_FONT_ID: FontId = FontId(String::new());

/// Номер шрифта из имени «F<n>» — порядок, в котором его раздала сессия.
///
/// Имя строит только [`EmbeddedFonts::from_families`], поэтому разбор не может
/// провалиться; неразобранное имя уходит в конец, а не паникует.
fn font_index(id: &FontId) -> usize {
    id.0.strip_prefix('F')
        .and_then(|digits| digits.parse().ok())
        .unwrap_or(usize::MAX)
}

/// Начертание шрифта — то, что записано в `styles.xml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Face {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

impl Face {
    /// Начертание по флагам стиля ячейки.
    #[must_use]
    pub const fn of(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Self::Regular,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (true, true) => Self::BoldItalic,
        }
    }

    /// Место начертания в [`FaceSet`].
    const fn index(self) -> usize {
        match self {
            Self::Regular => 0,
            Self::Bold => 1,
            Self::Italic => 2,
            Self::BoldItalic => 3,
        }
    }

    /// Ключ лица в реестре шрифтов: им выбирается файл начертания.
    #[must_use]
    pub const fn key(self) -> FontFaceKey {
        match self {
            Self::Regular => FontFaceKey::REGULAR,
            Self::Bold => FontFaceKey {
                weight: 700,
                style: doc_converter_render::font::FontStyle::Normal,
            },
            Self::Italic => FontFaceKey {
                weight: 400,
                style: doc_converter_render::font::FontStyle::Italic,
            },
            Self::BoldItalic => FontFaceKey {
                weight: 700,
                style: doc_converter_render::font::FontStyle::Italic,
            },
        }
    }

    /// Байты Carlito этого начертания — аргумент подрезки сессии.
    #[must_use]
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Regular => default_font_bytes(),
            Self::Bold => bold_font_bytes(),
            Self::Italic => italic_font_bytes(),
            Self::BoldItalic => bold_italic_font_bytes(),
        }
    }
}

/// Набор начертаний, встретившихся на страницах листа.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaceSet([bool; 4]);

impl FaceSet {
    /// Добавить начертание в набор.
    pub fn insert(&mut self, face: Face) {
        self.0[face.index()] = true;
    }

    /// Есть ли начертание в наборе.
    #[must_use]
    pub fn contains(self, face: Face) -> bool {
        self.0[face.index()]
    }

    /// Добавить все начертания другого набора.
    ///
    /// Наборы собираются по листам, а шрифты встраиваются один раз на
    /// документ: книге нужен общий набор, а не по листу.
    pub fn merge(&mut self, other: Self) {
        for (slot, present) in self.0.iter_mut().zip(other.0) {
            *slot |= present;
        }
    }
}

/// Идентификаторы начертаний одного семейства в ресурсах документа.
///
/// Regular обязателен: на него заменяются невстроенные начертания, чтобы
/// запись текста не ссылалась на пустой шрифт.
#[derive(Debug)]
pub struct FaceIds {
    regular: FontId,
    bold: Option<FontId>,
    italic: Option<FontId>,
    bold_italic: Option<FontId>,
}

/// Шрифты страниц по семействам: regular всегда, выделенные начертания — как
/// встретились.
///
/// Идентификаторы — наши [`FontId`] в ресурсах документа («F0», «F1», …):
/// семейство по умолчанию получает первые номера, остальные — по имени, внутри
/// семейства действует порядок начертаний. Имена строит
/// [`EmbeddedFonts::from_families`] до начала сессии:
/// [`crate::pdf::session::Session`] раздаёт имена тем же порядком (его задаёт
/// [`EmbeddedFonts::ordered_faces`]), и зондовый проход, идущий раньше
/// [`crate::pdf::session::Session::begin`], может ссылаться на шрифты, которых
/// ещё нет.
#[derive(Debug)]
pub struct EmbeddedFonts {
    families: BTreeMap<String, FaceIds>,
}

impl EmbeddedFonts {
    /// Начертания семейства по умолчанию (Carlito) — путь XLSX/PPTX, где
    /// шрифт один.
    ///
    /// Имена «F0», «F1», … раздаются в фиксированном порядке начертаний
    /// Regular → Bold → Italic → `BoldItalic`; сессия раздаёт имена тем же
    /// счётчиком, поэтому после `add_font` они совпадут по построению.
    #[must_use]
    pub fn from_faces(faces: FaceSet) -> Self {
        Self::from_families(&[(DEFAULT_FONT_FAMILY.to_owned(), faces)])
    }

    /// Начертания каждого семейства — до регистрации в сессии.
    ///
    /// Семейство по умолчанию идёт первым, остальные упорядочиваются по имени;
    /// внутри семейства действует порядок Regular → Bold → Italic →
    /// `BoldItalic`, пропущенные начертания имени не получают. Тем же порядком
    /// обязан регистрировать шрифты вызывающий — его отдаёт
    /// [`EmbeddedFonts::ordered_faces`], — тогда выданные сессией «F0», «F1», …
    /// совпадут с этими по построению.
    /// Семейства без regular в списке нет: его добавляет вызывающий (см.
    /// `docx::export`).
    #[must_use]
    pub fn from_families(families: &[(String, FaceSet)]) -> Self {
        let mut next = 0;
        let mut take = || {
            let font = FontId(format!("F{next}"));
            next += 1;
            font
        };
        let mut sorted: Vec<(&String, &FaceSet)> =
            families.iter().map(|(name, set)| (name, set)).collect();
        sorted.sort_by(|a, b| {
            let a_default = a.0.eq_ignore_ascii_case(DEFAULT_FONT_FAMILY);
            let b_default = b.0.eq_ignore_ascii_case(DEFAULT_FONT_FAMILY);
            b_default.cmp(&a_default).then_with(|| a.0.cmp(b.0))
        });
        let families = sorted
            .into_iter()
            .map(|(family, faces)| {
                let ids = FaceIds {
                    regular: take(),
                    bold: faces.contains(Face::Bold).then(&mut take),
                    italic: faces.contains(Face::Italic).then(&mut take),
                    bold_italic: faces.contains(Face::BoldItalic).then(&mut take),
                };
                (family.clone(), ids)
            })
            .collect();
        Self { families }
    }

    /// Начертания семейства и их байты — в порядке идентификаторов.
    ///
    /// Порядок тот же, что в [`EmbeddedFonts::from_families`]: семейства по
    /// имени, начертания Regular → Bold → Italic → `BoldItalic`, невстроенные
    /// пропущены. По нему вызывающий зовёт `Session::add_font`.
    #[must_use]
    pub fn ordered_faces(&self) -> Vec<(&str, Face)> {
        // Порядок задают идентификаторы, а не карта: `from_families` раздаёт
        // их «умолчание первым, дальше по имени», а `BTreeMap` сортирует по
        // имени — у семейства, которое по алфавиту раньше Carlito, эти порядки
        // расходятся, и сессия выдала бы чужие имена.
        let mut families: Vec<(&str, &FaceIds)> = self
            .families
            .iter()
            .map(|(family, ids)| (family.as_str(), ids))
            .collect();
        families.sort_by_key(|(_, ids)| font_index(&ids.regular));
        let mut ordered = Vec::new();
        for (family, ids) in families {
            ordered.push((family, Face::Regular));
            for (face, id) in [
                (Face::Bold, &ids.bold),
                (Face::Italic, &ids.italic),
                (Face::BoldItalic, &ids.bold_italic),
            ] {
                if id.is_some() {
                    ordered.push((family, face));
                }
            }
        }
        ordered
    }

    /// Шрифт начертания семейства по умолчанию; невстроенное начертание
    /// заменяется regular.
    #[must_use]
    pub fn id(&self, face: Face) -> &FontId {
        self.id_for(Some(DEFAULT_FONT_FAMILY), face)
    }

    /// Шрифт начертания семейства; неизвестное или неназванное семейство —
    /// умолчание, невстроенное начертание — regular своего семейства.
    ///
    /// Замена — страховка на случай, если спрашивают начертание, которого в
    /// наборе не было: пустой записи текста PDF не примет. Фолбэк на умолчание
    /// обязателен: незарегистрированную гарнитуру раскладка мерила ею.
    #[must_use]
    pub fn id_for(&self, family: Option<&str>, face: Face) -> &FontId {
        let ids = family
            .and_then(|name| {
                self.families
                    .iter()
                    .find(|(known, _)| known.eq_ignore_ascii_case(name))
            })
            .or_else(|| {
                self.families
                    .iter()
                    .find(|(known, _)| known.eq_ignore_ascii_case(DEFAULT_FONT_FAMILY))
            });
        let Some((_, ids)) = ids else {
            // Конструкторы всегда создают regular семейства по умолчанию:
            // пустой карты быть не может.
            debug_assert!(false, "EmbeddedFonts без семейства по умолчанию");
            return &EMPTY_FONT_ID;
        };
        let embedded = match face {
            Face::Regular => None,
            Face::Bold => ids.bold.as_ref(),
            Face::Italic => ids.italic.as_ref(),
            Face::BoldItalic => ids.bold_italic.as_ref(),
        };
        embedded.unwrap_or(&ids.regular)
    }

    /// Начертание по идентификатору; неизвестный — regular.
    ///
    /// Идентификаторы отдаёт сам [`EmbeddedFonts::id_for`], поэтому посторонних
    /// значений в операциях не бывает: обратное сопоставление нужно зондовому
    /// проходу, который копит символы по начертаниям.
    #[must_use]
    pub fn face(&self, id: &FontId) -> Face {
        for ids in self.families.values() {
            if ids.bold.as_ref() == Some(id) {
                return Face::Bold;
            }
            if ids.italic.as_ref() == Some(id) {
                return Face::Italic;
            }
            if ids.bold_italic.as_ref() == Some(id) {
                return Face::BoldItalic;
            }
        }
        Face::Regular
    }

    /// Семейство по идентификатору; неизвестный — семейство по умолчанию.
    ///
    /// Нужно зондовым проходам XLSX/DOCX: символы копятся по паре (семейство,
    /// начертание), а не по одному начертанию — иначе подрезка двух гарнитур
    /// смешала бы их знаки.
    #[must_use]
    pub fn family(&self, id: &FontId) -> &str {
        for (family, ids) in &self.families {
            let hit = ids.regular == *id
                || ids.bold.as_ref() == Some(id)
                || ids.italic.as_ref() == Some(id)
                || ids.bold_italic.as_ref() == Some(id);
            if hit {
                return family;
            }
        }
        DEFAULT_FONT_FAMILY
    }
}

#[cfg(test)]
mod tests {
    use doc_converter_render::font::DEFAULT_FONT_FAMILY;

    use super::{EmbeddedFonts, Face, FaceSet};

    fn regular() -> FaceSet {
        let mut faces = FaceSet::default();
        faces.insert(Face::Regular);
        faces
    }

    #[test]
    fn unknown_family_falls_back_to_default_not_first_map_entry() {
        let embedded = EmbeddedFonts::from_families(&[
            (String::from("Aaaa"), regular()),
            (DEFAULT_FONT_FAMILY.to_owned(), regular()),
        ]);

        assert_eq!(
            embedded.id_for(Some("Unknown"), Face::Regular),
            embedded.id_for(Some(DEFAULT_FONT_FAMILY), Face::Regular)
        );
        assert_eq!(
            embedded.family(&embedded.id_for(Some("Unknown"), Face::Regular).clone()),
            DEFAULT_FONT_FAMILY
        );
        let foreign = crate::pdf::ops::FontId(String::from("F999"));
        assert_eq!(embedded.family(&foreign), DEFAULT_FONT_FAMILY);
    }

    #[test]
    fn ordered_faces_match_preassigned_ids_when_family_precedes_default() {
        let embedded = EmbeddedFonts::from_families(&[
            (String::from("Aaaa"), regular()),
            (DEFAULT_FONT_FAMILY.to_owned(), regular()),
        ]);

        let ordered = embedded.ordered_faces();
        assert_eq!(ordered[0].0, DEFAULT_FONT_FAMILY);
        assert_eq!(ordered[1].0, "Aaaa");
        for (family, face) in ordered {
            let index = embedded
                .id_for(Some(family), face)
                .0
                .strip_prefix('F')
                .and_then(|value| value.parse::<usize>().ok())
                .expect("числовой идентификатор");
            let expected = usize::from(family != DEFAULT_FONT_FAMILY);
            assert_eq!(index, expected);
        }
    }
}
