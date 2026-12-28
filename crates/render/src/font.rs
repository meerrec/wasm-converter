//! Реестр TTF/OTF-шрифтов и метрик глифов на `skrifa`.
//!
//! Источник ширин — таблицы шрифта, а не оценка: advance берётся из `hmtx`,
//! ascent/descent/line gap — из `OS/2`/`hhea` (ADR-0002, ADR-0005). Метрика
//! одного глифа кэшируется в LRU по `(font_id, glyph_id, size)`, ширина строки
//! собирается суммой кэшированных advance'ов.
//!
//! У семейства до четырёх лиц — regular, bold, italic, bold-italic
//! ([`FontFaceKey`]): документ называет семейство, а файл выбирается по
//! `w:b`/`w:i` знака. LibreOffice берёт полужирный и курсив из отдельных
//! файлов, поэтому метрики и глифы обязаны приходить из настоящего лица.
//! В бинарник в `FontRegistry::new` вшито только regular-лицо Carlito: остальные
//! начертания (и другие семейства) приходят в рантайме через `register_face`,
//! а до их регистрации лицо без файла меряется и рисуется regular — прежнее
//! поведение без дублирования TTF в wasm-бюджете.
//!
//! Политика подстановки (решение Спринта 5.5): id без зарегистрированного
//! шрифта измеряется шрифтом по умолчанию, это не ошибка — у реестра всегда
//! есть хотя бы один рабочий шрифт, и измерение не может «не выйти».
//!
//! Шрифт ищется не только по [`FontId`], но и по имени семейства
//! ([`FontRegistry::resolve_family`]): так `w:rFonts` документа попадает в
//! измерение, а [`FontRegistry::drawable_family`] отдаёт раскладке ровно то имя,
//! которое уезжает в кадр. Имя в кадре и имя, по которому реестр нашёл лицо, —
//! одно и то же, поэтому точки переноса не разъезжаются с картинкой.

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::Arc;

use lru::LruCache;
use skrifa::instance::{Location, Size};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, MetadataProvider};

use crate::kern::{kern_pairs, KernPairs};

/// Размер LRU-кэша метрик по умолчанию.
///
/// Раскладка меряет текст шрифтом по умолчанию на нескольких кеглях и со
/// сотнями различных символов на страницу: 4096 записей — это уже «больше, чем
/// символов в документе», и кэш перестаёт промахиваться на повторяющихся
/// буквах, не вырастая вместе с документом.
pub const DEFAULT_FONT_CACHE: usize = 4096;

/// Идентификатор шрифта в реестре.
pub type FontId = u32;

/// Шрифт по умолчанию: метрический запас для вызовов с незарегистрированным id.
pub const DEFAULT_FONT_ID: FontId = 0;

/// Имя семейства шрифта по умолчанию.
///
/// Им меряется и рисуется всё, чью гарнитуру документ не назвал или назвал
/// незарегистрированным: у реестра всегда есть хотя бы это лицо, и строка кадра
/// несёт ровно это имя — painter ставит его canvas'у.
pub const DEFAULT_FONT_FAMILY: &str = "Carlito";

/// Синонимы имени по умолчанию: `Calibri` — метрический оригинал Carlito.
///
/// Документ, набранный Calibri (умолчание Word), меряется тем же лицом — ширины
/// совпадают до квантования, — а строка кадра остаётся названа `Calibri`: так
/// подстановка не выдаёт себя за другую гарнитуру и на системе с настоящим
/// Calibri рисуется им же.
const DEFAULT_FONT_ALIASES: &[&str] = &["Calibri"];

/// Код глифа в Unicode-cmap для символьной гарнитуры `Symbol`.
///
/// Символьные TTF (OpenSymbol, системный Symbol.ttf) не имеют в Unicode-cmap
/// Latin-1 кодов символьной кодировки: ячейка `Symbol` хранит `¾` (U+00BE),
/// которое в кодировке Adobe Symbol — байт `0xBE` (`minus`). LibreOffice
/// подставляет на нём OpenSymbol `minussign` (U+2212, advance 794‰ em).
/// Обычные коды с собственным глифом в cmap вызывающий не трогает.
#[must_use]
pub fn symbol_glyph_char(ch: char) -> char {
    match ch {
        '\u{00BE}' => '\u{2212}',
        other => other,
    }
}

/// Имя гарнитуры — устаревшая символьная `Symbol` (не `OpenSymbol`).
#[must_use]
pub fn is_symbol_font_family(family: &str) -> bool {
    family.trim().eq_ignore_ascii_case("Symbol")
}

/// Carlito, подрезанный до ASCII + Latin-1 + кириллицы и знаков пунктуации.
///
/// Carlito метрически совместим с Calibri — на ней построена система ширин
/// колонок Excel («0» в 11 pt = 7 px), поэтому оценка `#####` остаётся
/// согласованной с шириной колонок. Лицензия SIL OFL 1.1 — `fonts/OFL.txt`.
/// `static`, а не `const`: иначе каждый контекст использования получает
/// собственную копию ~90 КБ массива в бинарнике.
static DEFAULT_FONT: &[u8] = include_bytes!("fonts/carlito-subset.ttf");

/// Carlito Bold: тот же набор кодпоинтов, что у regular.
static BOLD_FONT: &[u8] = include_bytes!("fonts/carlito-bold-subset.ttf");

/// Carlito Italic: тот же набор кодпоинтов, что у regular.
static ITALIC_FONT: &[u8] = include_bytes!("fonts/carlito-italic-subset.ttf");

/// Carlito Bold Italic: тот же набор кодпоинтов, что у regular.
static BOLD_ITALIC_FONT: &[u8] = include_bytes!("fonts/carlito-bolditalic-subset.ttf");

/// Разбираются ли байты как TTF/OTF.
///
/// Тот же разбор, что у [`FontRegistry::register_family`], но без реестра:
/// вызывающему (загрузчику шрифтов в JS-слое) нужно отличить «файл не шрифт»
/// до того, как он попадёт в документ, и получить `false`, а не ошибку.
#[must_use]
pub fn is_valid_font(bytes: &[u8]) -> bool {
    FontRef::new(bytes).is_ok()
}

/// Байты шрифта по умолчанию (regular).
///
/// Нужен потребителям, которые встраивают тот же шрифт в свой формат вывода
/// (PDF-экспорт, `crates/pdf`): держать вторую копию `include_bytes!` они не
/// должны, иначе шрифты экрана и экспорта разъедутся.
#[must_use]
pub fn default_font_bytes() -> &'static [u8] {
    DEFAULT_FONT
}

/// Байты Carlito Bold.
///
/// Аддитивно к [`default_font_bytes`]: начертание выбирается по флагу стиля,
/// метрики и перенос при этом остаются на regular (одна система ширин на
/// экран и PDF, ADR-0007).
#[must_use]
pub fn bold_font_bytes() -> &'static [u8] {
    BOLD_FONT
}

/// Байты Carlito Italic.
///
/// См. [`bold_font_bytes`]: аддитивный аксессор для PDF-экспорта.
#[must_use]
pub fn italic_font_bytes() -> &'static [u8] {
    ITALIC_FONT
}

/// Байты Carlito Bold Italic.
///
/// См. [`bold_font_bytes`]: аддитивный аксессор для PDF-экспорта.
#[must_use]
pub fn bold_italic_font_bytes() -> &'static [u8] {
    BOLD_ITALIC_FONT
}

/// Начертание лица: то, что документ пишет в `w:b`/`w:i` (или `styles.xml`
/// XLSX).
///
/// Реестр хранит по одному файлу на каждое начертание семейства: LibreOffice
/// берёт полужирный и курсив из отдельных файлов, а не синтезирует их из
/// regular, поэтому и метрики, и глифы обязаны приходить из настоящего лица.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum FontStyle {
    /// Прямое начертание.
    #[default]
    Normal,
    /// Курсив.
    Italic,
}

impl FontStyle {
    /// Начертание по флагу `w:i`.
    #[must_use]
    pub const fn of(italic: bool) -> Self {
        if italic {
            Self::Italic
        } else {
            Self::Normal
        }
    }

    /// Имя начертания в протоколе и CLI: `normal` или `italic`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Italic => "italic",
        }
    }

    /// Разбор имени начертания без учёта регистра; `None` — неизвестное имя.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "normal" | "regular" | "roman" | "upright" => Some(Self::Normal),
            "italic" | "oblique" => Some(Self::Italic),
            _ => None,
        }
    }
}

/// Ключ лица в реестре: вес и начертание.
///
/// Вес — только 400 и 700: OOXML знает лишь «полужирный/нет», а промежуточные
/// веса документ не выражает. Любой другой вес при регистрации сводится к
/// ближайшему из двух ([`FontFaceKey::new`]), чтобы реестр не заводил лиц,
/// которых раскладка никогда не спросит.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FontFaceKey {
    /// Вес: 400 (обычный) или 700 (полужирный).
    pub weight: u16,
    /// Начертание.
    pub style: FontStyle,
}

impl FontFaceKey {
    /// Обычное начертание — то, что регистрирует `register_font_family`.
    pub const REGULAR: Self = Self {
        weight: 400,
        style: FontStyle::Normal,
    };

    /// Ключ по флагам стиля знака: `w:b`/`w:i`.
    #[must_use]
    pub const fn of(bold: bool, italic: bool) -> Self {
        Self {
            weight: if bold { 700 } else { 400 },
            style: FontStyle::of(italic),
        }
    }

    /// Ключ из веса и начертания; вес сводится к 400 или 700.
    #[must_use]
    pub const fn new(weight: u16, style: FontStyle) -> Self {
        Self {
            weight: if weight >= 550 { 700 } else { 400 },
            style,
        }
    }

    /// Полужирное ли лицо.
    #[must_use]
    pub const fn is_bold(self) -> bool {
        self.weight >= 700
    }

    /// Курсивное ли лицо.
    #[must_use]
    pub const fn is_italic(self) -> bool {
        matches!(self.style, FontStyle::Italic)
    }

    /// Порядок начертаний, которым их перечисляет реестр и PDF:
    /// regular → bold → italic → bold-italic.
    const fn order(self) -> u8 {
        match (self.is_bold(), self.is_italic()) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
        }
    }
}

/// Ключ LRU-кэша: метрика зависит от шрифта, лица, глифа и кегля.
///
/// Лицо в ключе обязательно: у семейства до четырёх файлов, и advance
/// полужирного, попавший в запись regular, отравил бы все остальные
/// начертания того же кегля.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: FontId,
    face: FontFaceKey,
    /// Ключ по символу, а не по id глифа: без shaping символ → глиф
    /// детерминирован, а `cmap`-поиск на горячем пути не нужен. Кэшируется
    /// при этом метрика одного глифа — по ADR-0005.
    ch: u32,
    size_bits: u32,
}

/// Метрика одного глифа, все величины — в пикселях при `size_px`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphMetrics {
    pub advance: f32,
    /// Расстояние от базовой линии до верха строки (положительное).
    pub ascender: f32,
    /// Расстояние от базовой линии до низа строки (отрицательное).
    pub descender: f32,
    /// Рекомендуемый зазор между строками.
    pub line_gap: f32,
}

/// Линейные метрики строки LibreOffice на reference device MSO1 (8640 DPI,
/// `MapTwip`): все величины — целые twips.
///
/// Формула взята из исходников LO 26.8.3.1 (`FontMetricData::ImplCalcLineSpacing`,
/// `OutputDevice::GetTextHeight`, `SwFntObj::GetFontHeight`): метрики сначала
/// округляются в целые пиксели устройства 8640 DPI, затем раздельно переводятся
/// в twips (`llround`, half away from zero). Поэтому 10 pt Liberation Serif даёт
/// `height_twips = 231`, а не 230: `(a+d)/6 = 221.5 → 222` и `g/6 = 8.5 → 9`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mso1LineMetrics {
    /// Подъём базовой линии от верха строки, twips (`llround(a_px / 6)`).
    pub ascent_twips: i32,
    /// Высота текста без внешнего зазора, twips (`llround((a_px + d_px) / 6)`).
    pub text_height_twips: i32,
    /// Внешний межстрочный зазор (`hhea.lineGap`), twips (`llround(g_px / 6)`).
    pub line_gap_twips: i32,
    /// Полная высота одинарной строки: `text_height_twips + line_gap_twips`.
    pub height_twips: i32,
}

/// Метрика строки текста: сумма advance'ов глифов + линейные метрики шрифта.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub line_height: f32,
}

/// Ошибка регистрации шрифта.
#[derive(Debug, thiserror::Error)]
pub enum FontError {
    #[error("invalid font data: {0}")]
    InvalidFont(String),
}

/// Лицо семейства: байты файла и ключ начертания.
#[derive(Debug, Clone)]
struct Face {
    key: FontFaceKey,
    bytes: Vec<u8>,
}

/// Реестр шрифтов: байты по [`FontId`], имена семейств и LRU-кэши метрик.
pub struct FontRegistry {
    /// Лица по [`FontId`]: у зарегистрированного семейства их до четырёх
    /// (regular, bold, italic, bold-italic). Изначально встроенное умолчание
    /// несёт только regular; остальные лица добавляются через `register_face`.
    faces: HashMap<FontId, Vec<Face>>,
    /// Имена семейств в нижнем регистре → шрифт: по ним `w:rFonts` документа
    /// находит лицо. Синонимы указывают на то же лицо, что и каноническое имя.
    families: HashMap<String, FontId>,
    /// Каноническое имя лица: им строка рисуется, когда документ назвал
    /// незарегистрированное семейство. При регистрации нескольких синонимов
    /// одного id каноническим становится имя последней регистрации.
    canonical: HashMap<FontId, String>,
    glyph_cache: LruCache<GlyphKey, f32>,
    /// `(font_id, face, size_bits) -> (ascent, descent, line_gap)`; линейные
    /// метрики у лица одни на кегль, отдельный HashMap их дешевле LRU по глифам.
    line_cache: HashMap<(FontId, FontFaceKey, u32), (f32, f32, f32)>,
    /// Парные поправки лица (`kern`/GPOS) в единицах шрифта: читаются один раз
    /// на лицо и живут в `Arc`, чтобы строка не копировала карту. Ключ — то же
    /// лицо, что у метрик; замена байтов чистит кэш.
    kern_cache: HashMap<(FontId, FontFaceKey), Arc<KernPairs>>,
    /// Наименьший кегль в пикселях, при котором применяется кернинг пар
    /// (`None` — выключен). По умолчанию выключен: в OOXML `w:kern` задаёт
    /// порог включения кернинга, и без него Word и LibreOffice расставляют
    /// знаки без парных поправок. Когда кернинг включён, по одним и тем же
    /// парам считаются и [`Self::measure_face`], и PDF-`TJ`.
    pair_kerning_min_px: Option<f32>,
    /// Заменено ли лицо по умолчанию вызывающим.
    ///
    /// Вшитый Carlito — не то, чем документ набран, если хост подставил
    /// системный шрифт (Calibri, Aptos, …): тогда экспортёр обязан получить
    /// байты замены, иначе PDF соберётся вшитым сабсетом и разойдётся с экраном.
    default_replaced: bool,
    /// Поколение реестра шрифтов: растёт при каждой успешной регистрации или
    /// замене лица. Внешние кэши раскладки (авто-высоты строк в viewer) включают
    /// его в ключ, чтобы регистрация шрифта в рантайме пересчитывала высоты.
    generation: u64,
}

impl FontRegistry {
    /// Создаёт реестр с уже зарегистрированным шрифтом по умолчанию (только
    /// regular Carlito; остальные начертания добавляются через
    /// [`Self::register_face`] в рантайме, чтобы не дублировать TTF в бинарнике).
    ///
    /// `cache_size == 0` трактуется как минимальный ненулевой размер LRU.
    #[must_use]
    pub fn new(cache_size: usize) -> Self {
        let mut registry = Self {
            faces: HashMap::new(),
            families: HashMap::new(),
            canonical: HashMap::new(),
            glyph_cache: LruCache::new(NonZeroUsize::new(cache_size).unwrap_or(NonZeroUsize::MIN)),
            line_cache: HashMap::new(),
            kern_cache: HashMap::new(),
            pair_kerning_min_px: None,
            default_replaced: false,
            generation: 0,
        };
        registry.faces.insert(
            DEFAULT_FONT_ID,
            vec![Face {
                key: FontFaceKey::REGULAR,
                bytes: DEFAULT_FONT.to_vec(),
            }],
        );
        registry
            .canonical
            .insert(DEFAULT_FONT_ID, DEFAULT_FONT_FAMILY.to_owned());
        registry
            .families
            .insert(name_key(DEFAULT_FONT_FAMILY), DEFAULT_FONT_ID);
        for alias in DEFAULT_FONT_ALIASES {
            registry.families.insert(name_key(alias), DEFAULT_FONT_ID);
        }
        registry
    }

    /// Регистрирует (или заменяет) шрифт под `id`.
    ///
    /// Байты разбираются сразу: повреждённый файл в реестр не попадает, и уже
    /// зарегистрированный под этим id шрифт остаётся на месте. Замена чистит
    /// кэши метрик — старые advance'ы к новому шрифту отношения не имеют, а
    /// выборочно выселять LRU по id дороже полной очистки при редкой замене.
    ///
    /// Имени семейства у такого шрифта нет: документ его не найдёт
    /// ([`Self::register_family`] — то, чем регистрируют шрифт для `w:rFonts`).
    ///
    /// # Errors
    /// [`FontError::InvalidFont`], если байты — не TTF/OTF.
    pub fn register(&mut self, id: FontId, bytes: Vec<u8>) -> Result<(), FontError> {
        if FontRef::new(&bytes).is_err() {
            return Err(FontError::InvalidFont("not a TTF/OTF font".to_owned()));
        }
        self.faces.insert(
            id,
            vec![Face {
                key: FontFaceKey::REGULAR,
                bytes,
            }],
        );
        self.glyph_cache.clear();
        self.line_cache.clear();
        self.kern_cache.clear();
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// Регистрирует шрифт под именем семейства и возвращает его [`FontId`].
    ///
    /// Имя — ключ, которым документ называет шрифт (`w:rFonts`) и которым
    /// строка потом рисуется: одно и то же имя разрешается в одно и то же лицо,
    /// поэтому измерение и картинка не разъезжаются. Повторная регистрация
    /// имени заменяет байты, сохраняя id; новое имя получает свободный id.
    /// Каноническим для этого id становится имя последней регистрации: после
    /// `Calibri` → `Carlito` экспортируется `Carlito`.
    ///
    /// Это обычное начертание (400/normal): остальные лица семейства
    /// добавляет [`Self::register_face`], а без них полужирный и курсив
    /// меряются и рисуются этим же файлом — прежнее поведение.
    ///
    /// # Errors
    /// [`FontError::InvalidFont`], если байты — не TTF/OTF.
    pub fn register_family(&mut self, family: &str, bytes: Vec<u8>) -> Result<FontId, FontError> {
        self.register_face(family, FontFaceKey::REGULAR, bytes)
    }

    /// Регистрирует лицо семейства: файл конкретного веса и начертания.
    ///
    /// Лица одного семейства живут под одним [`FontId`]: раскладка находит
    /// семейство по имени, а файл выбирает по `w:b`/`w:i` знака
    /// ([`Self::face_bytes`]). Повторная регистрация того же ключа заменяет
    /// байты, не трогая остальные лица. Первое лицо семейства задаёт его id и
    /// каноническое имя; последующие только добавляют файл.
    ///
    /// # Errors
    /// [`FontError::InvalidFont`], если байты — не TTF/OTF.
    pub fn register_face(
        &mut self,
        family: &str,
        key: FontFaceKey,
        bytes: Vec<u8>,
    ) -> Result<FontId, FontError> {
        if FontRef::new(&bytes).is_err() {
            return Err(FontError::InvalidFont("not a TTF/OTF font".to_owned()));
        }
        let key = FontFaceKey::new(key.weight, key.style);
        let name = name_key(family);
        let id = match self.families.get(&name) {
            Some(id) => *id,
            None => self.free_id(),
        };
        // Синоним дефолтного имени (`Calibri`) перенаправляется на новое лицо:
        // явно зарегистрированный Calibri — уже не Carlito.
        self.families.insert(name, id);
        self.canonical.insert(id, family.to_owned());
        let faces = self.faces.entry(id).or_default();
        match faces.iter_mut().find(|face| face.key == key) {
            Some(face) => face.bytes = bytes,
            None => faces.push(Face { key, bytes }),
        }
        if id == DEFAULT_FONT_ID {
            self.default_replaced = true;
        }
        self.glyph_cache.clear();
        self.line_cache.clear();
        self.kern_cache.clear();
        self.generation = self.generation.wrapping_add(1);
        Ok(id)
    }

    /// Есть ли шрифт под `id`.
    #[must_use]
    pub fn has(&self, id: FontId) -> bool {
        self.faces.contains_key(&id)
    }

    /// Знает ли реестр такое имя семейства (без учёта регистра).
    #[must_use]
    pub fn has_family(&self, family: &str) -> bool {
        self.families.contains_key(&name_key(family))
    }

    /// Шрифт по умолчанию заменён вызывающим (`register_family` под
    /// `Carlito` или алиасом `Calibri`): PDF тогда берёт его байты из
    /// реестра, а не из встроенных файлов Carlito.
    #[must_use]
    pub fn default_replaced(&self) -> bool {
        self.default_replaced
    }

    /// Поколение реестра для инвалидации внешних кэшей раскладки: увеличивается
    /// при успешном `register`/`register_face` (и значит `register_family`).
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Байты лица, зарегистрированного под именем семейства (без учёта
    /// регистра); `None` — такого имени нет.
    ///
    /// Нужен PDF-экспорту: встроить гарнитуру и прочитать её typo-метрики
    /// (`sTypoAscender`) можно только по байтам, а второй копии TTF у
    /// вызывающего быть не должно — иначе шрифты экрана и PDF разъедутся.
    /// Синонимы (`Calibri` → Carlito) разрешаются тем же поиском, что
    /// [`Self::has_family`]. Возвращается файл обычного начертания: у
    /// семейства без явных лиц он один на все начертания.
    #[must_use]
    pub fn family_bytes(&self, family: &str) -> Option<&[u8]> {
        let id = *self.families.get(&name_key(family))?;
        self.face_bytes(id, FontFaceKey::REGULAR)
    }

    /// Байты лица `id` для ключа начертания с фолбэком на обычное.
    ///
    /// Фолбэк — не синтетика: если файла полужирного нет, документ меряется и
    /// рисуется тем же regular, что и раньше (одна система ширин на экран и
    /// PDF). Настоящее лицо, когда оно зарегистрировано, всегда сильнее.
    #[must_use]
    pub fn face_bytes(&self, id: FontId, key: FontFaceKey) -> Option<&[u8]> {
        let faces = self.faces.get(&id)?;
        faces
            .iter()
            .find(|face| face.key == key)
            .or_else(|| faces.iter().find(|face| face.key == FontFaceKey::REGULAR))
            .or_else(|| faces.first())
            .map(|face| face.bytes.as_slice())
    }

    /// Байты лица семейства для ключа начертания; неизвестное имя — `None`.
    #[must_use]
    pub fn family_face_bytes(&self, family: &str, key: FontFaceKey) -> Option<&[u8]> {
        let id = *self.families.get(&name_key(family))?;
        self.face_bytes(id, key)
    }

    /// Есть ли у семейства собственный файл этого начертания (без фолбэка).
    #[must_use]
    pub fn has_face(&self, family: &str, key: FontFaceKey) -> bool {
        self.families
            .get(&name_key(family))
            .and_then(|id| self.faces.get(id))
            .is_some_and(|faces| faces.iter().any(|face| face.key == key))
    }

    /// Имена и байты шрифтов, зарегистрированных вызывающим; нетронутого
    /// умолчания в списке нет.
    ///
    /// Нужен экспорту PDF: он разбирает документ заново в своём модуле и
    /// реестра просмотрщика не видит, поэтому шрифты передаются ему списком.
    /// Вшитый Carlito не передаётся — у экспортёра он свой, и вторая копия
    /// только удвоила бы память. Но если вызывающий заменил умолчание
    /// (системной подстановкой), его байты входят в список одной записью под
    /// каноническим именем: иначе PDF собрал бы документ другим шрифтом, чем
    /// экран. Порядок — по имени, чтобы список не зависел от порядка регистрации.
    ///
    /// Возвращается только обычное начертание: это форма совместимости для
    /// вызывающих, которые знают одно лицо на семейство. Полный список лиц —
    /// [`Self::extra_faces`].
    #[must_use]
    pub fn extra_families(&self) -> Vec<(&str, &[u8])> {
        self.extra_faces()
            .into_iter()
            .filter(|(_, key, _)| *key == FontFaceKey::REGULAR)
            .map(|(name, _, bytes)| (name, bytes))
            .collect()
    }

    /// Все лица шрифтов, зарегистрированных вызывающим: `(семейство, ключ,
    /// байты)`, семейства по имени, внутри — regular → bold → italic →
    /// bold-italic.
    ///
    /// Нетронутого умолчания в списке нет; заменённое умолчание входит всеми
    /// своими лицами под каноническим именем. Это то, что PDF-экспортёр
    /// встраивает вместо вшитых файлов Carlito.
    #[must_use]
    pub fn extra_faces(&self) -> Vec<(&str, FontFaceKey, &[u8])> {
        let mut faces: Vec<(&str, FontFaceKey, &[u8])> = self
            .canonical
            .iter()
            .filter(|(id, _)| **id != DEFAULT_FONT_ID || self.default_replaced)
            .filter_map(|(id, name)| {
                self.faces.get(id).map(|faces| {
                    faces
                        .iter()
                        .map(move |face| (name.as_str(), face.key, face.bytes.as_slice()))
                })
            })
            .flatten()
            .collect();
        // Ключи `(семейство, лицо)` в списке уникальны (одно лицо одного ключа
        // на семейство), поэтому нестабильная сортировка даёт тот же порядок и
        // не тянет в wasm тяжёлый код stable sort (~несколько КБ gzip).
        faces.sort_unstable_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.order().cmp(&b.1.order())));
        faces
    }

    /// Шрифт по имени семейства; `None` и неизвестное имя — шрифт по умолчанию.
    ///
    /// Фолбэк детерминирован: у реестра всегда есть лицо по умолчанию, поэтому
    /// строка не может остаться без метрик из-за чужой гарнитуры.
    #[must_use]
    pub fn resolve_family(&self, family: Option<&str>) -> FontId {
        family
            .and_then(|name| self.families.get(&name_key(name)).copied())
            .unwrap_or(DEFAULT_FONT_ID)
    }

    /// Имя, под которым лицо `id` рисуется.
    ///
    /// У шрифта, зарегистрированного по id ([`Self::register`]), имени нет —
    /// он и меряется, и рисуется как шрифт по умолчанию.
    #[must_use]
    pub fn family_name(&self, id: FontId) -> &str {
        self.canonical
            .get(&id)
            .map_or(DEFAULT_FONT_FAMILY, String::as_str)
    }

    /// Имя, которым шрифт семейства `family` уходит в кадр.
    ///
    /// Известное имя остаётся собой; неизвестное заменяется каноническим именем
    /// запасного лица — того самого, которым такая строка измерена. `None`
    /// (документ гарнитуры не называл) остаётся `None`: обе стороны берут
    /// умолчание реестра.
    #[must_use]
    pub fn drawable_family<'a>(&'a self, family: Option<&'a str>) -> Option<&'a str> {
        let family = family?;
        Some(if self.has_family(family) {
            family
        } else {
            self.family_name(self.resolve_family(Some(family)))
        })
    }

    /// Свободный id: следующий за наибольшим занятым.
    fn free_id(&self) -> FontId {
        self.faces
            .keys()
            .max()
            .map_or(DEFAULT_FONT_ID + 1, |id| id + 1)
    }

    /// Метрика одного глифа: advance из `hmtx`, линейные — из таблиц шрифта.
    ///
    /// Незарегистрированный id измеряется шрифтом по умолчанию. Символ без
    /// глифа в шрифте получает консервативную ширину `0.55 em` — глифа нет,
    /// значит, и настоящего advance нет, а падать из-за эмодзи измерение не
    /// должно.
    #[must_use]
    pub fn glyph_metrics(&mut self, id: FontId, size_px: f32, ch: char) -> GlyphMetrics {
        self.glyph_metrics_face(id, FontFaceKey::REGULAR, size_px, ch)
    }

    /// [`Self::glyph_metrics`] для конкретного начертания.
    #[must_use]
    pub fn glyph_metrics_face(
        &mut self,
        id: FontId,
        key: FontFaceKey,
        size_px: f32,
        ch: char,
    ) -> GlyphMetrics {
        let (ascender, descender, line_gap) = self.line_metrics_face(id, key, size_px);
        let advance = self.glyph_advance_face(id, key, size_px, ch);
        GlyphMetrics {
            advance,
            ascender,
            descender,
            line_gap,
        }
    }

    /// Ширина строки и линейные метрики шрифта.
    ///
    /// `FontRef` разбирается один раз на строку, а не на символ: разбор таблиц
    /// шрифта на каждый глиф съел бы выигрыш LRU-кэша.
    #[must_use]
    pub fn measure(&mut self, id: FontId, size_px: f32, text: &str) -> TextMetrics {
        self.measure_face(id, FontFaceKey::REGULAR, size_px, text)
    }

    /// [`Self::measure`] лицом конкретного начертания.
    ///
    /// Начертание выбирает файл, а не систему ширин: полужирный Liberation
    /// Serif шире regular, и LibreOffice переносит строку по своему файлу.
    /// Лицо без собственного файла меряется regular — прежнее поведение.
    #[must_use]
    pub fn measure_face(
        &mut self,
        id: FontId,
        key: FontFaceKey,
        size_px: f32,
        text: &str,
    ) -> TextMetrics {
        if size_px <= 0.0 {
            return TextMetrics::default();
        }
        let id = if self.has(id) { id } else { DEFAULT_FONT_ID };
        let (ascender, descender, line_gap) = self.line_metrics_face(id, key, size_px);
        let apply_kern = self.pair_kerning_applies(size_px);
        // Быстрый путь без кернинга: если все символы уже в кэше advance,
        // таблицы шрифта (`FontRef`, `cmap`, `hmtx`) заново не разбираются.
        if !apply_kern {
            let symbol_font = is_symbol_font_family(self.family_name(id));
            let mut cached_width = 0.0;
            let mut all_cached = true;
            for ch in text.chars() {
                let glyph_key = GlyphKey {
                    font: id,
                    face: key,
                    ch: u32::from(if symbol_font {
                        symbol_glyph_char(ch)
                    } else {
                        ch
                    }),
                    size_bits: size_px.to_bits(),
                };
                match self.glyph_cache.peek(&glyph_key) {
                    Some(advance) => cached_width += *advance,
                    None => {
                        all_cached = false;
                        break;
                    }
                }
            }
            if all_cached {
                return TextMetrics {
                    width: cached_width,
                    ascent: ascender,
                    descent: descender,
                    line_height: ascender - descender + line_gap,
                };
            }
        }
        // Пары берутся до `FontRef`: кэш требует изменяемого `self`, а байты
        // лица заимствуются ниже. `Arc` не копирует карту на строку.
        let pairs = if apply_kern {
            Some(self.kern_pairs_face(id, key))
        } else {
            None
        };

        // Байты лица не копируются: `FontRef` живёт в коротком блоке, а кэш
        // метрик берётся изменяемо уже после того, как заимствование кончилось.
        // Промахи копятся в `misses` и пишутся в LRU после блока: `put` внутри
        // блока потребовал бы изменяемого `self` при живом `FontRef`.
        let mut width = 0.0;
        let mut misses: Vec<(GlyphKey, f32)> = Vec::new();
        match self.face_bytes(id, key) {
            Some(bytes) => match FontRef::new(bytes) {
                Ok(font) => {
                    let charmap = font.charmap();
                    let location = Location::default();
                    // `Size::new(size_px)` в skrifa считает масштаб в 26.6 fixed
                    // point через `(ppem * 64.) as i32`: для 13,3333 px кегль
                    // обрезается до 853/64 px, а advance округляется до 1/64 px.
                    // Для ширин строки нужен точный hmtx advance в font units,
                    // умноженный линейно на `size_px / upem` (без twips/pixel
                    // округления глифов).
                    let upem = font
                        .head()
                        .map_or(0.0, |head| f32::from(head.units_per_em()));
                    let advance_scale = if upem > 0.0 { size_px / upem } else { 0.0 };
                    let glyph_metrics =
                        skrifa::metrics::GlyphMetrics::new(&font, Size::unscaled(), &location);
                    let symbol_font = is_symbol_font_family(self.family_name(id));
                    // Кернинг — в font units, кегль — в пикселях: поправка
                    // пары масштабируется тем же `size_px / upem`, что и
                    // advance'ы, поэтому ширина строки и числа `TJ` в PDF
                    // считаются по одной шкале (внутри блока `pairs` — Some).
                    let mut previous: Option<skrifa::GlyphId> = None;
                    let mut chars = text.chars();
                    let mut next = chars.next();
                    while let Some(ch) = next {
                        next = chars.next();
                        let glyph_key = GlyphKey {
                            font: id,
                            face: key,
                            ch: u32::from(if symbol_font {
                                symbol_glyph_char(ch)
                            } else {
                                ch
                            }),
                            size_bits: size_px.to_bits(),
                        };
                        // `peek`, а не `get`: на горячем пути промахов почти
                        // нет, а продвижение элемента в начало LRU — лишняя
                        // работа на каждый глиф. Поиск в `cmap` — только при
                        // промахе или для пары кернинга, не на каждом символе.
                        let cached = self.glyph_cache.peek(&glyph_key).copied();
                        let glyph = if cached.is_none() || apply_kern {
                            charmap.map(ch).or_else(|| {
                                if symbol_font {
                                    charmap.map(symbol_glyph_char(ch))
                                } else {
                                    None
                                }
                            })
                        } else {
                            None
                        };
                        let advance = match cached {
                            Some(advance) => advance,
                            None => {
                                let advance = glyph
                                    .and_then(|glyph| glyph_metrics.advance_width(glyph))
                                    .map(|units| units * advance_scale)
                                    .unwrap_or(FALLBACK_ADVANCE_EM * size_px);
                                misses.push((glyph_key, advance));
                                advance
                            }
                        };
                        width += advance;
                        // gid нужен как `left` следующей паре и как `right`
                        // уже накопленной: первый знак одиночной строки и без
                        // кернинга gid не ищется вовсе.
                        let glyph = if apply_kern && (previous.is_some() || next.is_some()) {
                            glyph
                        } else {
                            None
                        };
                        if let (Some(left), Some(right), Some(pairs)) =
                            (previous, glyph, pairs.as_deref())
                        {
                            // Пары записаны 16-битными gid: шрифты с большим
                            // числом глифов в TrueType-подмножествах не
                            // встречаются, а `kern`/GPOS-пары адресуют u16.
                            let pair = (
                                u16::try_from(left.to_u32()).unwrap_or(u16::MAX),
                                u16::try_from(right.to_u32()).unwrap_or(u16::MAX),
                            );
                            if let Some(value) = pairs.get(&pair) {
                                width += *value as f32 * advance_scale;
                            }
                        }
                        previous = glyph;
                    }
                }
                // Зарегистрированные шрифты валидны, встроенный — тоже: сюда
                // код попасть не может, но измерение обязано быть тотальным.
                Err(_) => width = estimate(text, size_px).width,
            },
            None => width = estimate(text, size_px).width,
        }
        for (glyph_key, advance) in misses {
            self.glyph_cache.put(glyph_key, advance);
        }

        TextMetrics {
            width,
            ascent: ascender,
            descent: descender,
            line_height: ascender - descender + line_gap,
        }
    }

    /// Включает или выключает применение парных поправок в
    /// [`Self::measure_face`] для всех кеглей.
    pub fn set_pair_kerning(&mut self, enabled: bool) {
        self.pair_kerning_min_px = enabled.then_some(0.0);
    }

    /// Включает кернинг пар для кеглей не меньше `min_size_px` — порог
    /// `w:kern` OOXML (полупункты документа переводятся в пиксели вызывающим).
    pub fn set_pair_kerning_min_size(&mut self, min_size_px: f32) {
        self.pair_kerning_min_px = Some(min_size_px.max(0.0));
    }

    /// Применяется ли кернинг пар при кегле `size_px`. PDF-экспорт спрашивает
    /// ту же проверку перед записью `TJ`, чтобы ширина в раскладке и сдвиг в
    /// потоке не разошлись.
    #[must_use]
    pub fn pair_kerning_applies(&self, size_px: f32) -> bool {
        self.pair_kerning_min_px
            .is_some_and(|min| size_px >= min && size_px.is_finite())
    }

    /// Парные поправки лица в единицах шрифта (`kern`/GPOS), прочитанные один
    /// раз на лицо.
    ///
    /// Это общий источник для ширин раскладки ([`Self::measure_face`]) и для
    /// чисел `TJ` в PDF: обе стороны обязаны видеть одни и те же пары, иначе
    /// перенос строки разойдётся с картинкой. Применяются ли пары при данном
    /// кегле, решает порог кернинга ([`Self::pair_kerning_applies`]). Лицо без файла меряется regular,
    /// поэтому и пары берутся у regular; неизвестный id — у шрифта по
    /// умолчанию. Пустая карта — пар нет, ширины считаются без поправок.
    #[must_use]
    pub fn kern_pairs_face(&mut self, id: FontId, key: FontFaceKey) -> Arc<KernPairs> {
        let id = if self.has(id) { id } else { DEFAULT_FONT_ID };
        if let Some(pairs) = self.kern_cache.get(&(id, key)) {
            return Arc::clone(pairs);
        }
        let pairs = match self
            .face_bytes(id, key)
            .and_then(|bytes| FontRef::new(bytes).ok())
        {
            Some(font) => kern_pairs(&font),
            None => KernPairs::new(),
        };
        let pairs = Arc::new(pairs);
        self.kern_cache.insert((id, key), Arc::clone(&pairs));
        pairs
    }

    fn glyph_advance_face(&mut self, id: FontId, key: FontFaceKey, size_px: f32, ch: char) -> f32 {
        if size_px <= 0.0 {
            return 0.0;
        }
        let id = if self.has(id) { id } else { DEFAULT_FONT_ID };
        let glyph_key = GlyphKey {
            font: id,
            face: key,
            ch: u32::from(ch),
            size_bits: size_px.to_bits(),
        };
        if let Some(advance) = self.glyph_cache.get(&glyph_key) {
            return *advance;
        }
        // Байты не копируются: `FontRef` живёт в блоке, кэш пишется после.
        let advance = match self.face_bytes(id, key) {
            Some(bytes) => match FontRef::new(bytes) {
                Ok(font) => {
                    let location = Location::default();
                    let upem = font
                        .head()
                        .map_or(0.0, |head| f32::from(head.units_per_em()));
                    let advance_scale = if upem > 0.0 { size_px / upem } else { 0.0 };
                    let glyph_metrics =
                        skrifa::metrics::GlyphMetrics::new(&font, Size::unscaled(), &location);
                    let chmap = font.charmap();
                    let glyph = chmap.map(ch).or_else(|| {
                        if is_symbol_font_family(self.family_name(id)) {
                            chmap.map(symbol_glyph_char(ch))
                        } else {
                            None
                        }
                    });
                    glyph
                        .and_then(|glyph| glyph_metrics.advance_width(glyph))
                        .map(|units| units * advance_scale)
                        .unwrap_or(FALLBACK_ADVANCE_EM * size_px)
                }
                Err(_) => FALLBACK_ADVANCE_EM * size_px,
            },
            None => FALLBACK_ADVANCE_EM * size_px,
        };
        self.glyph_cache.put(glyph_key, advance);
        advance
    }

    /// Линейные метрики строки по reference device LibreOffice MSO1 (8640 DPI,
    /// `MapTwip`) — общий источник для раскладки DOCX и PDF baseline.
    ///
    /// `size_twips` — кегль в twips (`w:sz` в полупунктах × 10; 10 pt = 200).
    /// Метрики лица выбираются тем же `skrifa::metrics::Metrics`, что и
    /// `line_metrics_face`: `OS/2.fsSelection` бит `USE_TYPO_METRICS`
    /// отдаёт Typo-метрики, иначе `hhea` (у Liberation Serif бит сброшен).
    /// Все округления — half away from zero (`llround`), без f32/floor ошибок.
    #[must_use]
    pub fn mso1_line_metrics(
        &self,
        id: FontId,
        key: FontFaceKey,
        size_twips: i32,
    ) -> Mso1LineMetrics {
        let id = if self.has(id) { id } else { DEFAULT_FONT_ID };
        let Some(bytes) = self.face_bytes(id, key) else {
            return Mso1LineMetrics::default();
        };
        let Ok(font) = FontRef::new(bytes) else {
            return Mso1LineMetrics::default();
        };
        let metrics = skrifa::metrics::Metrics::new(&font, Size::unscaled(), &Location::default());
        #[allow(clippy::cast_possible_truncation)]
        let (asc_u, desc_u, gap_u) = (
            metrics.ascent.round() as i32,
            metrics.descent.round() as i32,
            metrics.leading.round() as i32,
        );
        mso1_line_metrics_from_units(asc_u, desc_u, gap_u, metrics.units_per_em, size_twips)
    }

    /// Типографические метрики OS/2 (`sTypoAscender`/`sTypoDescender`, fallback
    /// на `hhea`) в пикселях размера `size_px`. Колонтитулы Calc в `LibreOffice`
    /// размещают базовую линию по этим метрикам, а не по hhea/win метрикам из
    /// `measure_face`.
    #[must_use]
    pub fn typo_line_metrics_face(&self, id: FontId, key: FontFaceKey, size_px: f32) -> (f32, f32) {
        let fallback = (size_px * 0.8, -size_px * 0.2);
        if size_px <= 0.0 {
            return (0.0, 0.0);
        }
        let id = if self.has(id) { id } else { DEFAULT_FONT_ID };
        let Some(bytes) = self.face_bytes(id, key) else {
            return fallback;
        };
        let Ok(font) = FontRef::new(bytes) else {
            return fallback;
        };
        let Ok(head) = font.head() else {
            return fallback;
        };
        let scale = size_px / f32::from(head.units_per_em());
        if let Ok(os2) = font.os2() {
            (
                f32::from(os2.s_typo_ascender()) * scale,
                f32::from(os2.s_typo_descender()) * scale,
            )
        } else if let Ok(hhea) = font.hhea() {
            (
                f32::from(hhea.ascender().to_i16()) * scale,
                f32::from(hhea.descender().to_i16()) * scale,
            )
        } else {
            fallback
        }
    }

    fn line_metrics_face(&mut self, id: FontId, key: FontFaceKey, size_px: f32) -> (f32, f32, f32) {
        if size_px <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let id = if self.has(id) { id } else { DEFAULT_FONT_ID };
        let cache_key = (id, key, size_px.to_bits());
        if let Some(metrics) = self.line_cache.get(&cache_key) {
            return *metrics;
        }
        let Some(bytes) = self.face_bytes(id, key) else {
            return estimate_line(size_px);
        };
        let metrics = match FontRef::new(bytes) {
            Ok(font) => {
                let location = Location::default();
                let metrics = skrifa::metrics::Metrics::new(&font, Size::new(size_px), &location);
                (metrics.ascent, metrics.descent, metrics.leading)
            }
            // Битый шрифт в реестр не попадает, но измерение тотально.
            Err(_) => return estimate_line(size_px),
        };
        let metrics = if metrics.0 > 0.0 {
            metrics
        } else {
            estimate_line(size_px)
        };
        self.line_cache.insert(cache_key, metrics);
        metrics
    }
}

/// Ключ имени семейства: поиск не зависит от регистра, как в Windows.
fn name_key(family: &str) -> String {
    family.to_lowercase()
}

/// DPI reference device `RefDevMode::MSO1` в Writer: `6 * 1440`.
const MSO1_DPI: f64 = 8640.0;
/// Масштаб `MapUnit::MapTwip` (`ImplMapRes`): один twip = 1/1440 дюйма.
const MAP_TWIP_SCALE: f64 = 1.0 / 1440.0;

/// Формула LO `ImplCalcLineSpacing` + `GetTextHeight` + `GetFontHeight` на
/// reference device MSO1. `desc_u` — descender шрифта (обычно отрицательный),
/// в расчёт идёт модуль. Порядок операций повторяет C++: целая пиксельная
/// высота кегля, округление каждой метрики в пиксели 8640 DPI, затем раздельный
/// перевод `(a+d)` и `g` в twips (иначе 10 pt дал бы 230 вместо 231).
fn mso1_line_metrics_from_units(
    asc_u: i32,
    desc_u: i32,
    gap_u: i32,
    upem: u16,
    size_twips: i32,
) -> Mso1LineMetrics {
    if upem == 0 || size_twips <= 0 {
        return Mso1LineMetrics::default();
    }
    // `LogicHeightToDevicePixel` + `LogicalFontInstance::GetScale`: для целого
    // size_twips это ровно size_twips * 6 пикселей (8640/1440 = 6).
    let height_px = (f64::from(size_twips) * MAP_TWIP_SCALE * MSO1_DPI).round();
    let scale = height_px / f64::from(upem);
    // `std::round` в C++ — half away from zero; `f64::round` совпадает.
    let a_px = (f64::from(asc_u) * scale).round();
    let d_px = (f64::from(desc_u.abs()) * scale).round();
    let g_px = (f64::from(gap_u) * scale).round();
    // `DevicePixelToLogicHeight` (`map.cxx`): llround(n / fMap / dpi).
    #[allow(clippy::cast_possible_truncation)]
    let to_twips = |n_px: f64| ((n_px / MAP_TWIP_SCALE) / MSO1_DPI).round() as i32;
    let text_height_twips = to_twips(a_px + d_px);
    let line_gap_twips = to_twips(g_px);
    Mso1LineMetrics {
        ascent_twips: to_twips(a_px),
        text_height_twips,
        line_gap_twips,
        height_twips: text_height_twips + line_gap_twips,
    }
}

/// Консервативная ширина символа, глифа для которого в шрифте нет.
const FALLBACK_ADVANCE_EM: f32 = 0.55;

/// Консервативные линейные метрики: доли em, как в старых оценках.
fn estimate_line(size_px: f32) -> (f32, f32, f32) {
    (size_px * 0.8, -size_px * 0.2, size_px * 0.2)
}

/// Оценка строки целиком — последний рубеж, если шрифт вдруг не разобрался.
fn estimate(text: &str, size_px: f32) -> TextMetrics {
    let (ascent, descent, line_gap) = estimate_line(size_px);
    #[allow(clippy::cast_precision_loss)]
    let chars = text.chars().count() as f32;
    TextMetrics {
        width: chars * size_px * FALLBACK_ADVANCE_EM,
        ascent,
        descent,
        line_height: ascent - descent + line_gap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PX_11PT: f32 = 11.0 * 96.0 / 72.0;
    /// Advance «0» в Carlito: 1038/2048 em (эталон снят `hb-shape`).
    const ZERO_11PT: f32 = 1038.0 / 2048.0 * 11.0 * 96.0 / 72.0;

    #[test]
    fn face_bytes_are_distinct_ttf_subsets() {
        let faces = [
            default_font_bytes(),
            bold_font_bytes(),
            italic_font_bytes(),
            bold_italic_font_bytes(),
        ];
        for (i, bytes) in faces.iter().enumerate() {
            assert!(bytes.len() > 1000, "подмножество {i} подозрительно мало");
            assert_eq!(bytes[..4], [0, 1, 0, 0], "подмножество {i} — не TTF");
            for (j, other) in faces.iter().enumerate() {
                assert!(i == j || bytes != other, "начертания {i} и {j} совпали");
            }
        }
    }

    #[test]
    fn default_font_is_registered() {
        let registry = FontRegistry::new(64);
        assert!(registry.has(DEFAULT_FONT_ID));
    }

    #[test]
    fn default_registry_embeds_only_regular_face_and_falls_back_to_it() {
        let mut registry = FontRegistry::new(64);
        assert!(!registry.default_replaced());
        assert!(!registry.has_face(DEFAULT_FONT_FAMILY, FontFaceKey::of(true, false)));
        assert!(!registry.has_face(DEFAULT_FONT_FAMILY, FontFaceKey::of(false, true)));
        assert!(!registry.has_face(DEFAULT_FONT_FAMILY, FontFaceKey::of(true, true)));
        for key in [
            FontFaceKey::of(true, false),
            FontFaceKey::of(false, true),
            FontFaceKey::of(true, true),
        ] {
            assert_eq!(
                registry.face_bytes(DEFAULT_FONT_ID, key),
                Some(DEFAULT_FONT)
            );
            let regular =
                registry.measure_face(DEFAULT_FONT_ID, FontFaceKey::REGULAR, PX_11PT, "АВ");
            assert_eq!(
                registry.measure_face(DEFAULT_FONT_ID, key, PX_11PT, "АВ"),
                regular
            );
        }
        assert!(registry.extra_faces().is_empty());
    }

    #[test]
    fn extra_families_omits_pristine_default() {
        let registry = FontRegistry::new(64);
        assert!(registry.extra_families().is_empty());
    }

    #[test]
    fn extra_families_lists_replaced_default_once() {
        let mut registry = FontRegistry::new(64);
        // Другой TTF, чтобы байты замены отличались от вшитого сабсета.
        registry
            .register_family("Calibri", BOLD_FONT.to_vec())
            .expect("валидный TTF");
        let extra = registry.extra_families();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].0, "Calibri");
        assert_eq!(extra[0].1, BOLD_FONT);

        // Повторная регистрация того же имени не плодит вторую запись.
        registry
            .register_family("Calibri", ITALIC_FONT.to_vec())
            .expect("валидный TTF");
        let extra = registry.extra_families();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].1, ITALIC_FONT);

        // Каноническим становится имя последней регистрации того же id.
        registry
            .register_family("Carlito", BOLD_FONT.to_vec())
            .expect("валидный TTF");
        let extra = registry.extra_families();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].0, "Carlito");
        assert_eq!(extra[0].1, BOLD_FONT);
    }

    #[test]
    fn extra_families_keeps_other_families_alongside_default() {
        let mut registry = FontRegistry::new(64);
        registry
            .register_family("Calibri", BOLD_FONT.to_vec())
            .expect("валидный TTF");
        registry
            .register_family("Arial", ITALIC_FONT.to_vec())
            .expect("валидный TTF");
        let names: Vec<&str> = registry
            .extra_families()
            .iter()
            .map(|(name, _)| *name)
            .collect();
        assert_eq!(names, ["Arial", "Calibri"]);
    }

    #[test]
    fn register_accepts_font_and_rejects_garbage() {
        let mut registry = FontRegistry::new(64);
        assert!(registry.register(7, DEFAULT_FONT.to_vec()).is_ok());
        assert!(registry.has(7));

        let result = registry.register(8, vec![0u8; 64]);
        assert!(matches!(result, Err(FontError::InvalidFont(_))));
        assert!(!registry.has(8));
    }

    #[test]
    fn digit_advance_matches_carlito_tables() {
        let mut registry = FontRegistry::new(64);
        let advance = registry
            .glyph_metrics(DEFAULT_FONT_ID, PX_11PT, '0')
            .advance;
        // Допуск покрывает квантование 16.16-фиксированной точки внутри skrifa.
        assert!((advance - ZERO_11PT).abs() < 2e-2, "{advance}");

        let text = registry.measure(DEFAULT_FONT_ID, PX_11PT, "0123456789");
        assert!((text.width - ZERO_11PT * 10.0).abs() < 0.2);
    }

    /// Пара из `kern`/GPOS сужает ширину строки: `measure_face` обязан
    /// применить ту же поправку, что уходит в `TJ` PDF, иначе перенос строки
    /// разойдётся с картинкой.
    #[test]
    fn kern_pair_narrows_measured_width() {
        let mut registry = FontRegistry::new(64);
        registry.set_pair_kerning(true);
        let pairs = registry.kern_pairs_face(DEFAULT_FONT_ID, FontFaceKey::REGULAR);
        let bytes = DEFAULT_FONT.to_vec();
        let font = FontRef::new(&bytes).expect("Carlito разбирается");
        let charmap = font.charmap();
        let upem = f32::from(font.head().expect("head есть").units_per_em());
        // Пара `A,V` — классическая: керн отрицателен, ширина пары меньше
        // суммы advance'ов.
        let pair = (charmap.map('A').expect("A"), charmap.map('V').expect("V"));
        let value = pairs
            .get(&(pair.0.to_u32() as u16, pair.1.to_u32() as u16))
            .copied()
            .expect("у Carlito есть пара A,V");
        assert!(value < 0, "пара A,V сужается: {value}");

        let kerned = registry.measure(DEFAULT_FONT_ID, PX_11PT, "AV").width;
        let separate = registry.measure(DEFAULT_FONT_ID, PX_11PT, "A").width
            + registry.measure(DEFAULT_FONT_ID, PX_11PT, "V").width;
        let expected = value as f32 * PX_11PT / upem;
        assert!(
            (kerned - separate - expected).abs() < 1e-3,
            "керн {expected}, разница {}",
            kerned - separate
        );
        // Повторное измерение — то же число: кэш пар не меняет результат.
        assert_eq!(
            registry.measure(DEFAULT_FONT_ID, PX_11PT, "AV").width,
            kerned
        );
    }

    /// Формула reference device LO MSO1: ряд кеглей 7–12 pt для Liberation
    /// Serif (hhea 1825/-443/87, upem 2048) воспроизводит измеренные LO single
    /// height и baseline ascent, включая 231 twips на 10 pt.
    #[test]
    fn mso1_line_metrics_matches_libreoffice_liberation_series() {
        for (size_twips, height, ascent) in [
            (140, 161, 125),
            (160, 184, 143),
            (180, 207, 160),
            (200, 231, 178),
            (220, 253, 196),
            (240, 276, 214),
        ] {
            let m = mso1_line_metrics_from_units(1825, -443, 87, 2048, size_twips);
            assert_eq!(m.height_twips, height, "height при {size_twips} twips");
            assert_eq!(m.ascent_twips, ascent, "ascent при {size_twips} twips");
            assert_eq!(m.height_twips, m.text_height_twips + m.line_gap_twips);
        }
        let ten_pt = mso1_line_metrics_from_units(1825, -443, 87, 2048, 200);
        assert_eq!(ten_pt.ascent_twips, 178);
        assert_eq!(ten_pt.text_height_twips, 222);
        assert_eq!(ten_pt.line_gap_twips, 9);
        assert_eq!(ten_pt.height_twips, 231);
    }

    /// Публичный API использует выбранные метрики лица (hhea/Typo по
    /// `fsSelection`) и передаёт их в ту же формулу reference device — на
    /// встроенном Carlito, без внешних файлов.
    #[test]
    fn mso1_line_metrics_api_uses_selected_face_metrics() {
        let registry = FontRegistry::new(64);
        let size_twips = 200;
        let actual = registry.mso1_line_metrics(DEFAULT_FONT_ID, FontFaceKey::REGULAR, size_twips);

        let font = FontRef::new(default_font_bytes()).expect("Carlito разбирается");
        let hhea = font.hhea().expect("hhea есть");
        let os2 = font.os2().expect("OS/2 есть");
        // USE_TYPO_METRICS = бит 7 fsSelection: тот же выбор, что у skrifa и LO.
        let use_typo = os2
            .fs_selection()
            .contains(skrifa::raw::tables::os2::SelectionFlags::USE_TYPO_METRICS);
        let (asc, desc, gap) = if use_typo {
            (
                i32::from(os2.s_typo_ascender()),
                i32::from(os2.s_typo_descender()),
                i32::from(os2.s_typo_line_gap()),
            )
        } else {
            (
                i32::from(hhea.ascender().to_i16()),
                i32::from(hhea.descender().to_i16()),
                i32::from(hhea.line_gap().to_i16()),
            )
        };
        let upem = font.head().expect("head есть").units_per_em();
        let expected = mso1_line_metrics_from_units(asc, desc, gap, upem, size_twips);
        assert_eq!(actual, expected);
        assert!(actual.height_twips > 0);
        assert!(actual.ascent_twips > 0);
        assert_eq!(
            registry.mso1_line_metrics(DEFAULT_FONT_ID, FontFaceKey::REGULAR, 0),
            Mso1LineMetrics::default()
        );
    }

    /// Регрессия `БИК`: advance должен быть точным линейным hmtx-значением, а
    /// не FreeType 26.6 fixed-point из `GlyphMetrics` при пиксельном `Size`
    /// (тот обрезал кегль 13,3333 px до 853/64 px и занижал ширину строки).
    /// Тест изолирован: встроенный Carlito, дробный ppem*64 ловит старое
    /// квантование без внешних файлов.
    #[test]
    fn measure_face_matches_raw_hmtx_without_fixed_point_quantization() {
        let text = "AV Фё 0123456789";
        // 13,3333 px: ppem*64 = 853,333… — старый FixedScaleFactor обрезал это
        // до 853/64 px и давал систематически меньшую ширину.
        let size_px = 10.0 * 96.0 / 72.0;

        let bytes = default_font_bytes();
        let font = FontRef::new(bytes).expect("Carlito разбирается");
        let upem = f32::from(font.head().expect("head есть").units_per_em());
        let hmtx = font.hmtx().expect("hmtx есть");
        let long_metrics = hmtx.h_metrics();
        let mut expected_px = 0.0f32;
        for ch in text.chars() {
            let glyph = font.charmap().map(ch).expect("глиф есть в Carlito");
            let index = usize::try_from(glyph.to_u32()).expect("gid в usize");
            let units = long_metrics.get(index).map_or_else(
                || long_metrics.last().map_or(0, |m| m.advance.get()),
                |m| m.advance.get(),
            );
            expected_px += f32::from(units) * size_px / upem;
        }
        let mut registry = FontRegistry::new(64);
        let measured_px = registry.measure(DEFAULT_FONT_ID, size_px, text).width;
        assert!(
            (measured_px - expected_px).abs() < 1e-4,
            "measure={measured_px} px против raw hmtx {expected_px} px"
        );
        assert!(!registry.pair_kerning_applies(size_px));
    }

    /// Без `w:kern` Word и LibreOffice кернинг не применяют, поэтому по
    /// умолчанию ширина пары — сумма advance'ов. Порог `w:kern` включает пары
    /// только для кеглей не меньше порога.
    #[test]
    fn pair_kerning_is_off_by_default_and_gated_by_size() {
        let mut registry = FontRegistry::new(64);
        let separate = registry.measure(DEFAULT_FONT_ID, PX_11PT, "A").width
            + registry.measure(DEFAULT_FONT_ID, PX_11PT, "V").width;
        assert!(
            (registry.measure(DEFAULT_FONT_ID, PX_11PT, "AV").width - separate).abs() < 1e-4,
            "без w:kern поправок нет"
        );
        // Порог выше кегля: кернинг включён, но к этому размеру не применяется.
        registry.set_pair_kerning_min_size(PX_11PT * 2.0);
        assert!((registry.measure(DEFAULT_FONT_ID, PX_11PT, "AV").width - separate).abs() < 1e-4);
        registry.set_pair_kerning_min_size(PX_11PT);
        assert!(registry.measure(DEFAULT_FONT_ID, PX_11PT, "AV").width < separate);
    }

    /// Замена лица чистит кэш пар: новые байты не должны мериться старыми
    /// поправками.
    #[test]
    fn register_face_invalidates_kern_cache() {
        let mut registry = FontRegistry::new(64);
        let before = registry.kern_pairs_face(DEFAULT_FONT_ID, FontFaceKey::REGULAR);
        assert!(!before.is_empty(), "у Carlito есть GPOS-пары");
        registry
            .register_face(
                DEFAULT_FONT_FAMILY,
                FontFaceKey::REGULAR,
                BOLD_FONT.to_vec(),
            )
            .expect("полужирный Carlito — валидный TTF");
        let after = registry.kern_pairs_face(DEFAULT_FONT_ID, FontFaceKey::REGULAR);
        assert!(
            !Arc::ptr_eq(&before, &after),
            "после замены лица пары перечитаны"
        );
    }

    #[test]
    fn cyrillic_measures_without_panic() {
        let mut registry = FontRegistry::new(64);
        for ch in ['Ф', 'ё'] {
            assert!(registry.glyph_metrics(DEFAULT_FONT_ID, PX_11PT, ch).advance > 0.0);
        }
    }

    #[test]
    fn missing_glyph_falls_back_without_panic() {
        let mut registry = FontRegistry::new(64);
        let advance = registry
            .glyph_metrics(DEFAULT_FONT_ID, PX_11PT, '\u{1F600}')
            .advance;
        assert!((advance - FALLBACK_ADVANCE_EM * PX_11PT).abs() < 1e-4);
    }

    #[test]
    fn line_metrics_are_sane() {
        let mut registry = FontRegistry::new(64);
        let glyph = registry.glyph_metrics(DEFAULT_FONT_ID, PX_11PT, 'a');
        let metrics = registry.measure(DEFAULT_FONT_ID, PX_11PT, "");
        assert_eq!(metrics.width, 0.0);
        assert!(metrics.ascent > 0.0);
        assert!(metrics.descent < 0.0);
        let expected = glyph.ascender - glyph.descender + glyph.line_gap;
        assert!((metrics.line_height - expected).abs() < 1e-4);
    }

    #[test]
    fn zero_and_negative_sizes_measure_zero() {
        let mut registry = FontRegistry::new(64);
        assert_eq!(
            registry.measure(DEFAULT_FONT_ID, 0.0, "123"),
            TextMetrics::default()
        );
        assert_eq!(
            registry.measure(DEFAULT_FONT_ID, -1.0, "123"),
            TextMetrics::default()
        );
    }

    #[test]
    fn face_key_snaps_weight_and_parses_style() {
        assert_eq!(
            FontFaceKey::new(400, FontStyle::Normal),
            FontFaceKey::REGULAR
        );
        assert_eq!(FontFaceKey::new(700, FontStyle::Italic).weight, 700);
        assert_eq!(FontFaceKey::new(600, FontStyle::Normal).weight, 700);
        assert_eq!(FontFaceKey::new(300, FontStyle::Normal).weight, 400);
        assert_eq!(
            FontFaceKey::of(true, true),
            FontFaceKey::new(700, FontStyle::Italic)
        );
        assert_eq!(FontStyle::parse("Italic"), Some(FontStyle::Italic));
        assert_eq!(FontStyle::parse("regular"), Some(FontStyle::Normal));
        assert_eq!(FontStyle::parse("black"), None);
    }

    #[test]
    fn four_faces_of_a_family_share_one_id_and_resolve_by_style() {
        let mut registry = FontRegistry::new(64);
        let regular = registry
            .register_face(
                "Liberation Serif",
                FontFaceKey::REGULAR,
                DEFAULT_FONT.to_vec(),
            )
            .expect("валидный TTF");
        let bold = registry
            .register_face(
                "Liberation Serif",
                FontFaceKey::of(true, false),
                BOLD_FONT.to_vec(),
            )
            .expect("валидный TTF");
        let italic = registry
            .register_face(
                "Liberation Serif",
                FontFaceKey::of(false, true),
                ITALIC_FONT.to_vec(),
            )
            .expect("валидный TTF");
        let bold_italic = registry
            .register_face(
                "liberation serif",
                FontFaceKey::of(true, true),
                BOLD_ITALIC_FONT.to_vec(),
            )
            .expect("валидный TTF");
        assert_eq!([bold, italic, bold_italic], [regular; 3]);
        assert_eq!(registry.resolve_family(Some("Liberation Serif")), regular);

        for (key, bytes) in [
            (FontFaceKey::of(false, false), DEFAULT_FONT),
            (FontFaceKey::of(true, false), BOLD_FONT),
            (FontFaceKey::of(false, true), ITALIC_FONT),
            (FontFaceKey::of(true, true), BOLD_ITALIC_FONT),
        ] {
            assert_eq!(registry.face_bytes(regular, key), Some(bytes));
            assert!(registry.has_face("Liberation Serif", key));
        }

        // Файл лица действительно другой: байты различаются.
        assert_ne!(
            registry.face_bytes(regular, FontFaceKey::REGULAR),
            registry.face_bytes(regular, FontFaceKey::of(false, true))
        );
    }

    #[test]
    fn face_metrics_do_not_share_cache_entries() {
        // У сабсетов Carlito часть глифов (Ж, цифры) имеет одинаковый advance
        // во всех лицах, поэтому лицо проверяется на глифе, который в курсиве
        // шире: без лица в ключе кэша первый замер отравил бы второй.
        let mut registry = FontRegistry::new(64);
        let id = registry
            .register_face(
                "Liberation Serif",
                FontFaceKey::REGULAR,
                DEFAULT_FONT.to_vec(),
            )
            .expect("валидный TTF");
        registry
            .register_face(
                "Liberation Serif",
                FontFaceKey::of(false, true),
                ITALIC_FONT.to_vec(),
            )
            .expect("валидный TTF");

        let regular_glyph = registry
            .glyph_metrics_face(id, FontFaceKey::REGULAR, PX_11PT, 'a')
            .advance;
        let italic_glyph = registry
            .glyph_metrics_face(id, FontFaceKey::of(false, true), PX_11PT, 'a')
            .advance;
        assert_ne!(
            italic_glyph, regular_glyph,
            "курсив взял advance из записи regular"
        );
        // Ключ кэша различает лицо: запись regular не видна курсиву.
        let key = GlyphKey {
            font: id,
            face: FontFaceKey::REGULAR,
            ch: u32::from('a'),
            size_bits: PX_11PT.to_bits(),
        };
        assert_eq!(registry.glyph_cache.peek(&key), Some(&regular_glyph));
        let italic_key = GlyphKey {
            face: FontFaceKey::of(false, true),
            ..key
        };
        assert_eq!(registry.glyph_cache.peek(&italic_key), Some(&italic_glyph));
        // Линейные метрики тоже ключуются лицом: запись regular не видна курсиву.
        let regular_metrics = registry.measure_face(id, FontFaceKey::REGULAR, PX_11PT, "");
        let italic_metrics = registry.measure_face(id, FontFaceKey::of(false, true), PX_11PT, "");
        let line_key = (id, FontFaceKey::REGULAR, PX_11PT.to_bits());
        assert_eq!(
            registry.line_cache.get(&line_key),
            Some(&(regular_metrics.ascent, regular_metrics.descent, 0.0))
        );
        let italic_line_key = (id, FontFaceKey::of(false, true), PX_11PT.to_bits());
        assert_eq!(
            registry.line_cache.get(&italic_line_key),
            Some(&(italic_metrics.ascent, italic_metrics.descent, 0.0))
        );
        // Строковый замер идёт через тот же кэш: ширина строки из глифа,
        // которого нет в regular, не должна подхватить запись regular.
        let regular_line = registry
            .measure_face(id, FontFaceKey::REGULAR, PX_11PT, "a")
            .width;
        let italic_line = registry
            .measure_face(id, FontFaceKey::of(false, true), PX_11PT, "a")
            .width;
        assert_eq!(regular_line, regular_glyph);
        assert_eq!(italic_line, italic_glyph);
    }

    #[test]
    fn missing_face_falls_back_to_regular_file() {
        let mut registry = FontRegistry::new(64);
        let id = registry
            .register_family("Arial", DEFAULT_FONT.to_vec())
            .expect("валидный TTF");
        assert!(!registry.has_face("Arial", FontFaceKey::of(true, false)));
        assert_eq!(
            registry.face_bytes(id, FontFaceKey::of(true, false)),
            Some(DEFAULT_FONT)
        );
        let regular = registry.measure_face(id, FontFaceKey::REGULAR, PX_11PT, "abc");
        let bold = registry.measure_face(id, FontFaceKey::of(true, false), PX_11PT, "abc");
        assert_eq!(regular, bold);
    }

    #[test]
    fn extra_faces_of_replaced_default_lists_registered_faces() {
        let mut registry = FontRegistry::new(64);
        registry
            .register_face("Calibri", FontFaceKey::REGULAR, DEFAULT_FONT.to_vec())
            .expect("валидный TTF");
        registry
            .register_face("Calibri", FontFaceKey::of(true, false), BOLD_FONT.to_vec())
            .expect("валидный TTF");
        // Замена умолчания отдаёт только явно зарегистрированные линейки: невшитых
        // в реестр non-regular файлов умолчания больше не подмешивается.
        let faces = registry.extra_faces();
        assert_eq!(faces.len(), 2);
        assert!(faces.iter().all(|(name, _, _)| *name == "Calibri"));
        assert_eq!(faces[0].1, FontFaceKey::REGULAR);
        assert_eq!(faces[0].2, DEFAULT_FONT);
        assert_eq!(faces[1].1, FontFaceKey::of(true, false));
        assert_eq!(faces[1].2, BOLD_FONT);
        assert_eq!(registry.extra_families().len(), 1);
        assert!(registry.default_replaced());

        // Полный набор из четырёх лиц приходит после явной регистрации каждого.
        registry
            .register_face(
                "Calibri",
                FontFaceKey::of(false, true),
                ITALIC_FONT.to_vec(),
            )
            .expect("валидный TTF");
        registry
            .register_face(
                "Calibri",
                FontFaceKey::of(true, true),
                BOLD_ITALIC_FONT.to_vec(),
            )
            .expect("валидный TTF");
        let faces = registry.extra_faces();
        assert_eq!(faces.len(), 4);
        for (face, (expected_key, expected_bytes)) in faces.iter().zip([
            (FontFaceKey::REGULAR, DEFAULT_FONT),
            (FontFaceKey::of(true, false), BOLD_FONT),
            (FontFaceKey::of(false, true), ITALIC_FONT),
            (FontFaceKey::of(true, true), BOLD_ITALIC_FONT),
        ]) {
            assert_eq!(face.0, "Calibri");
            assert_eq!(face.1, expected_key);
            assert_eq!(face.2, expected_bytes);
        }
        assert_eq!(registry.extra_families().len(), 1);
    }

    #[test]
    fn lru_repeat_is_stable_and_min_size_works() {
        let mut registry = FontRegistry::new(0);
        let first = registry.measure(DEFAULT_FONT_ID, PX_11PT, "Calibri");
        let second = registry.measure(DEFAULT_FONT_ID, PX_11PT, "Calibri");
        assert_eq!(first, second);
    }

    #[test]
    fn font_generation_bumps_on_successful_registration_only() {
        let mut fonts = FontRegistry::new(64);
        let g0 = fonts.generation();
        assert!(fonts.register(DEFAULT_FONT_ID, vec![1, 2, 3]).is_err());
        assert_eq!(
            fonts.generation(),
            g0,
            "неудачная регистрация не меняет поколение"
        );
        let bytes = default_font_bytes().to_vec();
        fonts
            .register_family("TestFace", bytes.clone())
            .expect("валидный шрифт");
        let g1 = fonts.generation();
        assert!(g1 > g0);
        fonts
            .register_face("TestFace", FontFaceKey::of(true, false), bytes)
            .expect("валидный шрифт");
        assert!(fonts.generation() > g1);
    }

    #[test]
    fn cached_measure_matches_cold_measure_on_full_and_partial_hits() {
        // Маленький LRU вытесняет часть глифов: второй замер идёт то по
        // быстрому пути (все попадания), то через смешанный промах/попадание.
        for kerning in [false, true] {
            let mut warm = FontRegistry::new(16);
            warm.set_pair_kerning(kerning);
            let italic = FontFaceKey::of(false, true);
            warm.register_face("Liberation Serif", italic, ITALIC_FONT.to_vec())
                .expect("валидный TTF");
            let id = warm.resolve_family(Some("Liberation Serif"));
            for text in ["AVATAR", "Фё", "0123", "aЖb"] {
                let _ = warm.measure_face(id, FontFaceKey::REGULAR, PX_11PT, text);
            }

            let mut cold = FontRegistry::new(4096);
            cold.set_pair_kerning(kerning);
            cold.register_face("Liberation Serif", italic, ITALIC_FONT.to_vec())
                .expect("валидный TTF");
            let cold_id = cold.resolve_family(Some("Liberation Serif"));
            assert_eq!(id, cold_id);

            for (face, size, text) in [
                (FontFaceKey::REGULAR, PX_11PT, ""),
                (FontFaceKey::REGULAR, PX_11PT, "AVATAR To"),
                (FontFaceKey::REGULAR, PX_11PT, "Фёд"),
                (FontFaceKey::REGULAR, PX_11PT, "aЖbВ"),
                (FontFaceKey::REGULAR, PX_11PT, "🦀AV"),
                (FontFaceKey::REGULAR, 13.5, "AVATAR"),
                (italic, PX_11PT, "ФёAV"),
            ] {
                let expected = cold.measure_face(cold_id, face, size, text);
                let mixed = warm.measure_face(id, face, size, text);
                let cached = warm.measure_face(id, face, size, text);
                assert_eq!(
                    mixed, expected,
                    "смешанные попадания: {text:?}, kern={kerning}"
                );
                assert_eq!(
                    cached, expected,
                    "полные попадания: {text:?}, kern={kerning}"
                );
            }
        }
    }

    #[test]
    fn symbol_fallback_advance_is_cached_under_mapped_char_key() {
        let symbol_bytes =
            include_bytes!("../../../packages/fonts/fonts/opensymbol-regular.ttf").to_vec();
        let mut warm = FontRegistry::new(64);
        warm.register_family("Symbol", symbol_bytes.clone())
            .expect("валидный OpenSymbol");
        let mut cold = FontRegistry::new(64);
        cold.register_family("Symbol", symbol_bytes)
            .expect("валидный OpenSymbol");

        let symbol_id = warm.resolve_family(Some("Symbol"));
        let first = warm.measure_face(symbol_id, FontFaceKey::REGULAR, PX_11PT, "¾");
        let cached = warm.measure_face(symbol_id, FontFaceKey::REGULAR, PX_11PT, "¾");
        let expected = cold.measure_face(symbol_id, FontFaceKey::REGULAR, PX_11PT, "¾");
        assert_eq!(first, expected);
        assert_eq!(cached, expected);

        // `¾` в Symbol-кодировке заменяется на минус U+2212: advance кэшируется
        // под ключом этого кода, поэтому сам `−` попадает в ту же запись.
        let mapped = u32::from(symbol_glyph_char('¾'));
        assert_eq!(mapped, u32::from('−'));
        let mapped_key = GlyphKey {
            font: symbol_id,
            face: FontFaceKey::REGULAR,
            ch: mapped,
            size_bits: PX_11PT.to_bits(),
        };
        assert_eq!(warm.glyph_cache.peek(&mapped_key), Some(&expected.width));
        assert!(warm
            .glyph_cache
            .peek(&GlyphKey {
                ch: u32::from('¾'),
                ..mapped_key
            })
            .is_none());
        let minus_width = warm
            .measure_face(symbol_id, FontFaceKey::REGULAR, PX_11PT, "−")
            .width;
        assert_eq!(minus_width, expected.width);
        assert_eq!(
            warm.measure_face(symbol_id, FontFaceKey::REGULAR, PX_11PT, "¾−")
                .width,
            cold.measure_face(symbol_id, FontFaceKey::REGULAR, PX_11PT, "¾−")
                .width,
        );
    }
}
