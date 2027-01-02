//! DOCX: разбор OOXML-пакета в нормализованную модель документа.
//!
//! Модель (`model`) повторяет `WordprocessingML` как есть: каскад стилей на
//! разборе не разрешается, и сырые свойства абзаца и знака лежат в модели
//! такими, какими были в XML, — сводит их раскладка ([`layout::cascade`],
//! ADR-0013). Сборка документа — [`open`]: части пакета разбираются по
//! отдельности, а нарушения, не мешающие читать документ, копятся в
//! [`Document::warnings()`]. Постраничную раскладку ведёт [`layout`]:
//! единая точка входа — [`layout::layout_document`], постранично — [`layout::Paginator`].
#![forbid(unsafe_code)]
#![deny(clippy::pedantic)]
// Имена типов повторяют имена модулей модели (`model::table::Table`, `model::style::StyleTable`).
#![allow(clippy::module_name_repetitions)]
// Свойства OOXML — это буквально наборы bool-атрибутов (`TableLook`, `CompatSettings`).
#![allow(clippy::struct_excessive_bools)]

pub mod error;
pub mod export;
pub mod font_adapter;
pub mod fonts;
pub mod layout;
pub mod model;
pub mod plugin;
pub mod render;
pub mod text_layer;

// Парсеры частей пакета и общий контекст разбора.
mod comments;
mod context;
mod document;
mod footnotes;
mod list_label;
mod metadata;
mod numbering;
mod parse;
mod rels;
mod settings;
mod styles;
mod theme;
mod xml;

pub use error::{Error, Result};
pub use fonts::{font_families, missing_fonts};
// Поимённо, а не `pub use model::*`: `model` реэкспортирует свои модули, и
// глоб затенял бы `model::numbering`/`model::settings` приватными модулями
// парсеров с теми же именами (`hidden_glob_reexports`). Типы наружу при этом
// попадают все — как в `doc-converter-xlsx`.
pub use layout::{
    FloatElement, FloatKind, FloatLayoutContext, LayoutError, LayoutOptions, LayoutState,
    LineBreaker, Page, PageLayout, Paginator, Rect, VAlign,
};
pub use model::annotation::{Comment, Footnote, NoteKind};
pub use model::drawing::{
    AlignH, AlignV, Anchor, Extent, InlineImage, InlineOrAnchor, MediaPart, PositionH, PositionV,
    RelFromH, RelFromV, WrapKind,
};
pub use model::inline::{
    Bookmark, BreakKind, Field, FieldKind, Hyperlink, Inline, Paragraph, Run, RunContent,
};
pub use model::numbering::{
    AbstractNum, AbstractNumId, LevelSuffix, Lvl, LvlOverride, MultiLevelType, Num, NumFmt, NumId,
    NumberingTable,
};
pub use model::raw::{
    Border, BorderStyle, CellVAlign, CharacterSpacing, Color, FontHint, HalfPoint, Highlight, Ind,
    Justification, LineSpacing, LineSpacingRule, NumPr, ParagraphBorders, ParagraphSpacing, RFonts,
    RawPPr, RawRPr, Shading, ShadingPattern, StyleId, TabLeader, TabStop, TabStopKind, Toggle,
    Twips, Underline, VertAlign,
};
pub use model::section::{
    ColumnDef, Columns, HeaderFooter, Margins, Orientation, PageSize, PartRef, Section,
    SectionProperties, SectionType,
};
pub use model::settings::{
    CharacterSpacingControl, CompatSettings, EndnotePos, EndnotePr, FootnotePos, FootnotePr,
    NumRestart, Settings,
};
pub use model::style::{
    CharacterStyle, ConditionalFormat, DefaultStyleIds, DocDefaults, NumberingStyle,
    ParagraphStyle, StyleTable, TableStyle, TableStyleCondition, ThemeFonts,
};
pub use model::table::{
    Cell, CellBorders, CellMargins, CellWidth, GridCol, HeightRule, Row, RowHeight, Table,
    TableBorders, TableHorizontalAnchor, TableLayout, TableLook, TablePosition,
    TableVerticalAnchor, TableWidth, VMerge,
};
pub use model::{BlockItem, Body, Document, Metadata, Relationships, RunEditError, RunEdits};
pub use parse::{parse_docx, parse_docx_owned, parse_docx_segmented};

use doc_converter_core::zip_limits::ZipLimits;

/// Открыть DOCX из сырых байт.
///
/// Владение буфером берётся, чтобы отдать его разбору без копии: вызывающий
/// и так расстаётся с байтами (файл или `fetch`), а пакет целиком живёт в
/// памяти весь разбор — копия входа стоила бы пика размером с сам файл
/// (на 50-МБ DOCX — это ~57 МБ лишнего пика, ROADMAP §9). Срезовый
/// [`parse_docx`] остаётся для вызывающих, у которых есть только срез.
///
/// # Errors
/// Если байты не OOXML-пакет, в нём нет `word/document.xml` или разбор упёрся в фатальное нарушение
/// (см. [`Error`]); восстановимые нарушения попадают в [`Document::warnings()`].
pub fn open(bytes: Vec<u8>) -> Result<Document> {
    parse::parse_docx_owned(bytes, ZipLimits::default())
}
