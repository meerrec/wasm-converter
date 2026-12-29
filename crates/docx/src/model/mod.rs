//! Нормализованная модель документа DOCX.
//!
//! Типы повторяют `WordprocessingML` (`w:p`, `w:tbl`, `w:sectPr`), но каскад
//! стилей на разборе не разрешается: сырые свойства абзаца и знака достаются
//! потребителю ровно в том виде, в каком были в XML (ADR-0013). Наполняют
//! модель по частям парсеры слайсов S6–S12.

pub mod annotation;
pub mod drawing;
pub mod inline;
pub mod numbering;
pub mod raw;
pub mod section;
pub mod settings;
pub mod style;
pub mod table;
pub mod validate;

pub use annotation::{Comment, Footnote, NoteKind};
pub use drawing::{
    AlignH, AlignV, Anchor, Extent, InlineImage, InlineOrAnchor, MediaPart, PositionH, PositionV,
    RelFromH, RelFromV, WrapKind,
};
pub use inline::{
    Bookmark, BreakKind, Field, FieldKind, Hyperlink, Inline, Paragraph, Run, RunContent,
};
pub use numbering::{
    AbstractNum, AbstractNumId, LevelSuffix, Lvl, LvlOverride, MultiLevelType, Num, NumFmt, NumId,
    NumberingTable,
};
pub use raw::{
    Border, BorderStyle, CellVAlign, CharacterSpacing, Color, FontHint, HalfPoint, Highlight, Ind,
    Justification, LineSpacing, LineSpacingRule, NumPr, ParagraphBorders, ParagraphSpacing, RFonts,
    RawPPr, RawRPr, Shading, ShadingPattern, StyleId, TabLeader, TabStop, TabStopKind, Toggle,
    Twips, Underline, VertAlign,
};
pub use section::{
    ColumnDef, Columns, HeaderFooter, Margins, Orientation, PageSize, PartRef, Section,
    SectionProperties, SectionType,
};
pub use settings::{
    CharacterSpacingControl, CompatSettings, EndnotePos, EndnotePr, FootnotePos, FootnotePr,
    NumRestart, Settings,
};
pub use style::{
    CharacterStyle, ConditionalFormat, DefaultStyleIds, DocDefaults, NumberingStyle,
    ParagraphStyle, StyleTable, TableStyle, TableStyleCondition, ThemeFonts,
};
pub use table::{
    Cell, CellBorders, CellMargins, CellWidth, GridCol, HeightRule, Row, RowHeight, Table,
    TableBorders, TableHorizontalAnchor, TableLayout, TableLook, TablePosition,
    TableVerticalAnchor, TableWidth, VMerge,
};

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use doc_converter_core::rels::{RelMap, Relationship};
use doc_converter_core::{NodeId, ParseWarning, WarningKind, Warnings};
use serde::{Deserialize, Serialize};

/// Разобранный документ DOCX.
///
/// Собирается один раз и дальше только читается; ссылки между частями (стили,
/// нумерация, колонтитулы) разрешены на разборе, а восстановимые нарушения
/// собраны в `warnings`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Document {
    /// Идентификатор корневого узла документа.
    pub id: NodeId,
    /// Тело документа: блоки и секции.
    pub body: Body,
    /// Таблица стилей из `word/styles.xml`.
    pub styles: StyleTable,
    /// Абстрактные нумерации и их экземпляры из `word/numbering.xml`.
    pub numbering: NumberingTable,
    /// Параметры документа из `word/settings.xml`.
    pub settings: Settings,
    /// Свойства пакета из `docProps/core.xml` и `docProps/app.xml`.
    pub metadata: Metadata,
    /// Relationships главной части (`word/_rels/document.xml.rels`).
    pub rels: Relationships,
    /// Сноски из `word/footnotes.xml`.
    pub footnotes: Vec<Footnote>,
    /// Концевые сноски из `word/endnotes.xml`.
    pub endnotes: Vec<Footnote>,
    /// Комментарии из `word/comments.xml`.
    pub comments: Vec<Comment>,
    /// Колонтитулы по имени части (`word/header1.xml`) — так на них ссылается `w:headerReference`.
    pub headers: BTreeMap<String, HeaderFooter>,
    /// Нижние колонтитулы по имени части (`word/footer1.xml`).
    pub footers: BTreeMap<String, HeaderFooter>,
    /// Восстановимые нарушения разбора в порядке появления.
    pub warnings: Vec<ParseWarning>,
    /// Байты медиачастей, на которые ссылаются рисунки (inline и плавающие).
    ///
    /// Части, на которые не ссылается ни один рисунок, сюда не читаются: архив
    /// (`Archive`) живёт только внутри разбора и байты нужны лишь рисующему.
    /// Идентификатор записи несут элементы кадра ([`MediaPart::id`]).
    pub media: Vec<MediaPart>,
    /// Правки текста run'ов интерфейсом: адрес `(абзац, run)` и новый текст.
    ///
    /// Слой живёт отдельно от модели файла: раскладка подставляет правку при
    /// чтении run'а, а PDF-экспортёр, разбирающий байты заново, получает её
    /// снимком ([`Document::run_edits`]). `Mutex` нужен потому, что документ
    /// живёт за общей ссылкой; в сериализацию и [`PartialEq`] правки не входят.
    #[serde(skip, default)]
    pub edits: RunEdits,
}

/// Слой правок текста run'ов, введённых интерфейсом.
///
/// Ключ — модельный адрес `(индекс абзаца, индекс run'а)`, значение — новый
/// текст вместо содержимого `w:t`. Замок — `std::sync::Mutex`: документ
/// отдаётся потребителям за общей ссылкой, а правки приходят уже после
/// открытия. Новый разбор начинает с пустой карты.
#[derive(Debug, Default)]
pub struct RunEdits(Mutex<HashMap<(u32, u32), String>>);

impl RunEdits {
    /// Запомнить правку run'а.
    pub fn set(&self, paragraph: u32, run: u32, text: String) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert((paragraph, run), text);
    }

    /// Текст правки run'а; `None` — run не правили.
    ///
    /// Возвращается копия: замок не выпускает заём наружу.
    #[must_use]
    pub fn text(&self, paragraph: u32, run: u32) -> Option<String> {
        let edits = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        edits.get(&(paragraph, run)).cloned()
    }

    /// Правок нет — раскладка читает модель как есть.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Все правки по возрастанию адреса — детерминированный снимок.
    #[must_use]
    pub fn entries(&self) -> Vec<(u32, u32, String)> {
        let edits = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut list: Vec<(u32, u32, String)> = edits
            .iter()
            .map(|(&(paragraph, run), text)| (paragraph, run, text.clone()))
            .collect();
        list.sort_by_key(|&(paragraph, run, _)| (paragraph, run));
        list
    }
}

impl Clone for RunEdits {
    fn clone(&self) -> Self {
        let edits = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        Self(Mutex::new(edits))
    }
}

impl PartialEq for RunEdits {
    fn eq(&self, _other: &Self) -> bool {
        // Правки — рантайм-состояние интерфейса, а не модель файла: две
        // документные модели из одних байтов равны, сколько бы правок в них ни
        // внесли (так же устроено сравнение `Workbook` в XLSX).
        true
    }
}

/// Ошибка правки run'а: адрес не нашёлся в модели.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEditError {
    /// В теле документа нет абзаца с таким индексом.
    ParagraphOutOfRange(u32),
    /// В абзаце нет run'а с таким индексом.
    RunOutOfRange {
        /// Индекс абзаца, в котором искали run.
        paragraph: u32,
        /// Запрошенный индекс run'а.
        run: u32,
    },
}

impl std::fmt::Display for RunEditError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ParagraphOutOfRange(paragraph) => {
                write!(formatter, "paragraph {paragraph} out of range")
            }
            Self::RunOutOfRange { run, .. } => {
                write!(formatter, "run {run} out of range")
            }
        }
    }
}

impl std::error::Error for RunEditError {}

impl Document {
    /// Предупреждения разбора в порядке появления.
    #[must_use]
    pub fn warnings(&self) -> &[ParseWarning] {
        &self.warnings
    }

    /// Медиачасти документа: `id` → байты. Одна запись на часть пакета.
    #[must_use]
    pub fn media(&self) -> &[MediaPart] {
        &self.media
    }

    /// Медиачасть по идентификатору из кадра; `None` — рисовать нечем.
    #[must_use]
    pub fn media_part(&self, id: u32) -> Option<&MediaPart> {
        self.media.iter().find(|part| part.id == id)
    }

    /// Идентификатор байтов части; `None` — части нет среди прочитанных.
    #[must_use]
    pub fn media_id(&self, part: &str) -> Option<u32> {
        self.media.iter().find(|m| m.part == part).map(|m| m.id)
    }

    /// Предупреждения одного вида — выборка для отчёта или диагностики.
    #[must_use]
    pub fn warnings_by_kind(&self, kind: WarningKind) -> Vec<&ParseWarning> {
        self.warnings.iter().filter(|w| w.kind == kind).collect()
    }

    /// Предупреждений больше `Warnings::UI_ALERT_THRESHOLD` — пора показать их
    /// пользователю (ADR-0016 §6), документ при этом разобран.
    #[must_use]
    pub fn has_fatal_warnings(&self) -> bool {
        self.warnings.len() > Warnings::UI_ALERT_THRESHOLD
    }

    /// Заменить текст run'а по модельному адресу `(абзац, run)`.
    ///
    /// `paragraph` — индекс [`BlockItem::Paragraph`] в [`Body::items`] (0-based;
    /// абзацы внутри таблиц и колонтитулов в нумерацию не входят), `run` —
    /// индекс run'а в потоке абзаца: прямые [`Inline::Run`] и runs гиперссылок
    /// в порядке текста. Тот же адрес несёт текстовый слой
    /// (`TextRunWire::paragraph_index`/`run_index`), поэтому клик по тексту
    /// адресуется сюда напрямую. Пустая строка — тоже правка: она гасит текст
    /// run'а.
    ///
    /// # Errors
    /// [`RunEditError::ParagraphOutOfRange`], если абзаца с таким индексом нет;
    /// [`RunEditError::RunOutOfRange`], если в абзаце нет run'а с таким
    /// индексом.
    pub fn set_run_text(&self, paragraph: u32, run: u32, text: String) -> Result<(), RunEditError> {
        let target = self
            .body
            .items
            .iter()
            .filter_map(|item| match item {
                BlockItem::Paragraph(paragraph) => Some(paragraph),
                _ => None,
            })
            .nth(usize::try_from(paragraph).unwrap_or(usize::MAX))
            .ok_or(RunEditError::ParagraphOutOfRange(paragraph))?;
        let mut next = 0u32;
        if !run_at(&target.runs, run, &mut next) {
            return Err(RunEditError::RunOutOfRange { paragraph, run });
        }
        self.edits.set(paragraph, run, text);
        Ok(())
    }

    /// Все правки документа по возрастанию адреса — снимок для экспортёра PDF.
    #[must_use]
    pub fn run_edits(&self) -> Vec<(u32, u32, String)> {
        self.edits.entries()
    }
}

/// Есть ли в потоке inline-элементов run с индексом `target` (прямые runs и
/// runs гиперссылок); `next` — счётчик пройденных runs.
fn run_at(inlines: &[Inline], target: u32, next: &mut u32) -> bool {
    for inline in inlines {
        match inline {
            Inline::Run(_) => {
                if *next == target {
                    return true;
                }
                *next += 1;
            }
            Inline::Hyperlink(link) if run_at(&link.runs, target, next) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Тело документа (`w:body`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Body {
    /// Идентификатор узла тела.
    pub id: NodeId,
    /// Абзацы и таблицы в порядке следования.
    pub items: Vec<BlockItem>,
    /// Секции документа: концы секций из абзацев и завершающий `w:sectPr` тела.
    pub sections: Vec<Section>,
}

/// Блок тела документа.
// Модель — замороженный контракт: `Box` изменил бы вид варианта у всех потребителей,
// а `Paragraph` заведомо тяжелее `SectPr` и `Table`.
#[allow(clippy::large_enum_variant)]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum BlockItem {
    /// Абзац.
    Paragraph(Paragraph),
    /// Таблица.
    Table(Table),
    /// Конец секции на уровне тела (`w:sectPr`).
    SectPr(SectionProperties),
    /// Неподдержанный блок: (id, XML) — сохраняется для отладки (ADR-0014 §3).
    Unknown {
        /// Идентификатор узла.
        id: NodeId,
        /// XML элемента целиком.
        xml: String,
    },
}

/// Свойства пакета (`docProps/core.xml` и `docProps/app.xml`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    /// Заголовок (`dc:title`).
    pub title: Option<String>,
    /// Тема (`dc:subject`).
    pub subject: Option<String>,
    /// Автор (`dc:creator`).
    pub creator: Option<String>,
    /// Ключевые слова (`cp:keywords`).
    pub keywords: Option<String>,
    /// Описание (`dc:description`).
    pub description: Option<String>,
    /// Кто изменял последним (`cp:lastModifiedBy`).
    pub last_modified_by: Option<String>,
    /// Категория (`cp:category`).
    pub category: Option<String>,
    /// Создавшее приложение (`Application` из `docProps/app.xml`).
    pub application: Option<String>,
    /// Время создания — строка ISO-8601 как в XML (`dcterms:created`).
    pub created: Option<String>,
    /// Время изменения — строка ISO-8601 как в XML (`dcterms:modified`).
    pub modified: Option<String>,
    /// Номер ревизии (`cp:revision`).
    pub revision: Option<u32>,
}

/// Relationships части, ключ — `rId`.
///
/// `core::rels::Relationship` не реализует `PartialEq`, а модель обязана:
/// сравнение написано вручную (см. `impl PartialEq` ниже).
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Relationships {
    /// Отношения по идентификатору `rId`.
    pub items: BTreeMap<String, Relationship>,
}

impl Relationships {
    /// Отношение по идентификатору `rId`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Relationship> {
        self.items.get(id)
    }

    /// Отношения, тип которых оканчивается на `suffix` (например, `/image`).
    ///
    /// Сравнение по суффиксу, а не по полному URI: полный тип версионно-зависим
    /// (`http://schemas.openxmlformats.org/officeDocument/2006/relationships/image`).
    /// Порядок обхода — порядок `BTreeMap`, то есть детерминированный.
    ///
    /// `#[must_use]` не ставится: `impl Iterator` и без него уже помечен
    /// `#[must_use]`, и атрибут ловит `clippy::double_must_use`.
    pub fn by_type(&self, suffix: &str) -> impl Iterator<Item = (&str, &Relationship)> + '_ {
        // Суффикс копируется в `String`: замыкание живёт внутри возвращаемого
        // итератора, и заимствованный суффикс связал бы его время жизни со
        // временем жизни результата — тогда `by_type("…")` не позвать с
        // временной строкой.
        let suffix = suffix.to_owned();
        self.items
            .iter()
            .filter(move |(_, rel)| rel.rel_type.ends_with(&suffix))
            .map(|(id, rel)| (id.as_str(), rel))
    }

    /// Собирает карту связей из разобранной `_rels`-части.
    #[must_use]
    pub fn from_map(map: RelMap) -> Self {
        Self {
            items: map.items.into_iter().collect(),
        }
    }
}

impl PartialEq for Relationships {
    fn eq(&self, other: &Self) -> bool {
        // `Relationship` приходит из чужого крейта и `PartialEq` не выводит,
        // поэтому сравниваем значимые поля вручную; ключ `rId` уникален в
        // каждой карте, так что равенства по ключам достаточно.
        self.items.len() == other.items.len()
            && self.items.iter().all(|(id, rel)| {
                other.items.get(id).is_some_and(|other| {
                    (
                        rel.id.as_str(),
                        rel.rel_type.as_str(),
                        rel.target.as_str(),
                        rel.target_mode.as_deref(),
                    ) == (
                        other.id.as_str(),
                        other.rel_type.as_str(),
                        other.target.as_str(),
                        other.target_mode.as_deref(),
                    )
                })
            })
    }
}
