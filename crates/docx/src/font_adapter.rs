//! DOCX → contract-v1 `FontRequest` projection.
//!
//! Face metrics and substitution reuse `layout::cascade`; the small slot
//! projection below only preserves `rFonts` roles that layout does not retain.
//! `DisplayList` and the semantic `Document` stay unchanged.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::layout::cascade::{resolve_paragraph, resolve_run, ResolvedRPr, StyleCache};
use crate::model::inline::{Inline, Paragraph, Run, RunContent};
use crate::model::raw::{RFonts, RawRPr, StyleId};
use crate::model::style::{CharacterStyle, ParagraphStyle, StyleTable, ThemeFonts};
use crate::model::table::Table;
use crate::model::{BlockItem, Document};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FamilySelector {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
}

impl FamilySelector {
    fn named(name: &str) -> Self {
        Self {
            kind: "named".to_owned(),
            name: name.to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextRequirement {
    #[serde(rename = "type")]
    pub kind: String,
    pub ranges: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FontRequestSource {
    pub format: String,
    pub document_part: String,
    pub object_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocxFontRequest {
    pub request_id: String,
    pub selector: FamilySelector,
    pub text: TextRequirement,
    pub source: FontRequestSource,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writing_mode: Option<String>,
    pub weight: u16,
    pub style: String,
    pub stretch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocxFontDiagnostic {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub retryable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocxFontDiscovery {
    pub requests: Vec<DocxFontRequest>,
    pub diagnostics: Vec<DocxFontDiagnostic>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Ascii,
    HAnsi,
    EastAsia,
    Cs,
}

impl Role {
    const ALL: [Self; 4] = [Self::Ascii, Self::HAnsi, Self::EastAsia, Self::Cs];

    const fn as_str(self) -> &'static str {
        match self {
            Self::Ascii => "ascii",
            Self::HAnsi => "hAnsi",
            Self::EastAsia => "eastAsia",
            Self::Cs => "cs",
        }
    }
}

fn script_role(ch: char) -> Role {
    let cp = u32::from(ch);
    match cp {
        0x0000..=0x007f => Role::Ascii,
        0x0590..=0x08ff
        | 0x0900..=0x0dff
        | 0x0e00..=0x0e7f
        | 0x0f00..=0x0fff
        | 0x1000..=0x109f
        | 0x1780..=0x17ff
        | 0xaa60..=0xaa7f => Role::Cs,
        0x2e80..=0x9fff
        | 0xac00..=0xd7af
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe4f
        | 0xff00..=0xffef
        | 0x20000..=0x2fa1f => Role::EastAsia,
        _ => Role::HAnsi,
    }
}

fn compact_ranges(mut code_points: Vec<u32>) -> Vec<(u32, u32)> {
    code_points.sort_unstable();
    code_points.dedup();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for cp in code_points {
        if let Some(last) = ranges.last_mut() {
            if cp <= last.1.saturating_add(1) {
                last.1 = last.1.max(cp);
                continue;
            }
        }
        ranges.push((cp, cp));
    }
    ranges
}

#[derive(Default)]
struct RoleFonts {
    ascii: Option<String>,
    h_ansi: Option<String>,
    east_asia: Option<String>,
    cs: Option<String>,
}

impl RoleFonts {
    fn apply(&mut self, raw: &RawRPr, theme: &ThemeFonts) {
        let Some(fonts) = &raw.r_fonts else {
            return;
        };
        apply_font_slot(&mut self.ascii, fonts, Slot::Ascii, theme);
        apply_font_slot(&mut self.h_ansi, fonts, Slot::HAnsi, theme);
        apply_font_slot(&mut self.east_asia, fonts, Slot::EastAsia, theme);
        apply_font_slot(&mut self.cs, fonts, Slot::Cs, theme);
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Ascii,
    HAnsi,
    EastAsia,
    Cs,
}

fn apply_font_slot(output: &mut Option<String>, fonts: &RFonts, slot: Slot, theme: &ThemeFonts) {
    let (themed, explicit) = match slot {
        Slot::Ascii => (&fonts.ascii_theme, &fonts.ascii),
        Slot::HAnsi => (&fonts.h_ansi_theme, &fonts.h_ansi),
        Slot::EastAsia => (&fonts.east_asia_theme, &fonts.east_asia),
        Slot::Cs => (&fonts.cs_theme, &fonts.cs),
    };
    let resolved = themed
        .as_deref()
        .and_then(|key| theme.resolve(key))
        .or(explicit.as_deref());
    if let Some(name) = resolved {
        *output = Some(name.to_owned());
    }
}

fn paragraph_chain<'a>(styles: &'a StyleTable, start: Option<&StyleId>) -> Vec<&'a ParagraphStyle> {
    let mut chain = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor = start.cloned();
    while let Some(id) = cursor.take() {
        if chain.len() == 32 || !seen.insert(id.clone()) {
            break;
        }
        let Some(style) = styles.paragraph.get(&id) else {
            break;
        };
        chain.push(style);
        cursor.clone_from(&style.based_on);
    }
    chain.reverse();
    chain
}

fn character_chain<'a>(styles: &'a StyleTable, start: Option<&StyleId>) -> Vec<&'a CharacterStyle> {
    let mut chain = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor = start.cloned();
    while let Some(id) = cursor.take() {
        if chain.len() == 32 || !seen.insert(id.clone()) {
            break;
        }
        let Some(style) = styles.character.get(&id) else {
            break;
        };
        chain.push(style);
        cursor.clone_from(&style.based_on);
    }
    chain.reverse();
    chain
}

fn role_fonts(document: &Document, paragraph: &Paragraph, run: &Run) -> RoleFonts {
    let styles = &document.styles;
    let theme = &styles.theme_fonts;
    let mut result = RoleFonts::default();
    result.apply(&styles.doc_defaults.r_pr, theme);
    let paragraph_style = paragraph
        .style_ref
        .as_ref()
        .or(paragraph.ppr.style.as_ref())
        .or(styles.defaults.paragraph.as_ref());
    for style in paragraph_chain(styles, paragraph_style) {
        result.apply(&style.rpr, theme);
    }
    let character_style = run.style_ref.as_ref().or(run.rpr.style.as_ref());
    for style in character_chain(styles, character_style) {
        result.apply(&style.rpr, theme);
    }
    result.apply(&run.rpr, theme);
    result
}

fn role_family<'a>(fonts: &'a RoleFonts, resolved: &'a ResolvedRPr, role: Role) -> Option<&'a str> {
    let specific = match role {
        Role::Ascii => fonts.ascii.as_ref(),
        Role::HAnsi => fonts.h_ansi.as_ref().or(fonts.ascii.as_ref()),
        Role::EastAsia => fonts.east_asia.as_ref(),
        Role::Cs => fonts.cs.as_ref().or(resolved.cs_font_family.as_ref()),
    };
    specific
        .or(resolved.font_family.as_ref())
        .map(String::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

#[derive(Clone)]
struct PartContext {
    part: String,
    object_kind: String,
}

struct Collector<'a> {
    document: &'a Document,
    cache: StyleCache,
    requests: Vec<DocxFontRequest>,
}

impl<'a> Collector<'a> {
    fn new(document: &'a Document) -> Self {
        Self {
            document,
            cache: StyleCache::new(),
            requests: Vec::new(),
        }
    }

    fn blocks(&mut self, blocks: &[BlockItem], context: &PartContext) {
        for block in blocks {
            match block {
                BlockItem::Paragraph(paragraph) => self.paragraph(paragraph, context),
                BlockItem::Table(table) => self.table(table, context),
                BlockItem::SectPr(_) | BlockItem::Unknown { .. } => {}
            }
        }
    }

    fn table(&mut self, table: &Table, context: &PartContext) {
        let cell_context = PartContext {
            part: context.part.clone(),
            object_kind: "table-cell".to_owned(),
        };
        for row in &table.rows {
            for cell in &row.cells {
                self.blocks(&cell.items, &cell_context);
            }
        }
    }

    fn paragraph(&mut self, paragraph: &Paragraph, context: &PartContext) {
        let resolved = resolve_paragraph(self.document, paragraph, &mut self.cache);
        self.inlines(&paragraph.runs, paragraph, &resolved, context);
    }

    fn inlines(
        &mut self,
        inlines: &[Inline],
        paragraph: &Paragraph,
        resolved_paragraph: &crate::layout::cascade::ResolvedParagraph,
        context: &PartContext,
    ) {
        for inline in inlines {
            match inline {
                Inline::Run(run) => {
                    let resolved =
                        resolve_run(self.document, resolved_paragraph, run, &mut self.cache);
                    self.run(run, paragraph, &resolved, context);
                }
                Inline::Hyperlink(link) => {
                    self.inlines(&link.runs, paragraph, resolved_paragraph, context);
                }
                Inline::Field(field) => {
                    self.inlines(&field.result, paragraph, resolved_paragraph, context);
                }
                Inline::Symbol { font, char } => self.symbol(
                    font,
                    *char,
                    &resolved_paragraph.rpr,
                    paragraph.id.to_string(),
                    paragraph.style_ref.as_ref().map(ToString::to_string),
                    context,
                ),
                Inline::Bookmark(_)
                | Inline::Break(_)
                | Inline::Tab
                | Inline::Drawing(_)
                | Inline::Unknown { .. } => {}
            }
        }
    }

    fn run(
        &mut self,
        run: &Run,
        paragraph: &Paragraph,
        resolved: &ResolvedRPr,
        context: &PartContext,
    ) {
        let mut by_role: BTreeMap<Role, Vec<u32>> = BTreeMap::new();
        for content in &run.content {
            match content {
                RunContent::Text(text) => {
                    for ch in text.chars() {
                        by_role
                            .entry(script_role(ch))
                            .or_default()
                            .push(u32::from(ch));
                    }
                }
                RunContent::Symbol { font, char } => self.symbol(
                    font,
                    *char,
                    resolved,
                    run.id.to_string(),
                    run.style_ref
                        .as_ref()
                        .or(paragraph.style_ref.as_ref())
                        .map(ToString::to_string),
                    context,
                ),
                RunContent::Tab
                | RunContent::Break(_)
                | RunContent::Drawing(_)
                | RunContent::Unknown { .. } => {}
            }
        }
        let style_id = run
            .style_ref
            .as_ref()
            .or(paragraph.style_ref.as_ref())
            .map(ToString::to_string);
        let roles = role_fonts(self.document, paragraph, run);
        for role in Role::ALL {
            let Some(code_points) = by_role.remove(&role) else {
                continue;
            };
            let family = role_family(&roles, resolved, role).unwrap_or("Calibri");
            self.requests.push(request(
                format!("docx:run:{}:{}", run.id, role.as_str()),
                family,
                compact_ranges(code_points),
                Some(role.as_str()),
                resolved,
                source(context, run.id.to_string(), style_id.clone()),
            ));
        }
    }

    fn symbol(
        &mut self,
        family: &str,
        ch: char,
        resolved: &ResolvedRPr,
        object_id: String,
        style_id: Option<String>,
        context: &PartContext,
    ) {
        self.requests.push(request(
            format!("docx:symbol:{object_id}:{:04X}", u32::from(ch)),
            family,
            vec![(u32::from(ch), u32::from(ch))],
            None,
            resolved,
            source(context, object_id, style_id),
        ));
    }

    fn numbering(&mut self) {
        let paragraph = Paragraph::default();
        let resolved_paragraph = resolve_paragraph(self.document, &paragraph, &mut self.cache);
        let context = PartContext {
            part: "word/numbering.xml".to_owned(),
            object_kind: "numbering".to_owned(),
        };
        for scheme in self.document.numbering.abstract_nums.values() {
            for level in scheme.levels.values() {
                self.numbering_level(
                    &level.rpr,
                    &format!("abstract:{}:level:{}", scheme.id.value(), level.ilvl),
                    &level.lvl_text,
                    &resolved_paragraph,
                    &context,
                );
            }
        }
        for num in self.document.numbering.nums.values() {
            for (ilvl, over) in &num.overrides {
                if let Some(level) = &over.lvl {
                    self.numbering_level(
                        &level.rpr,
                        &format!("num:{}:level:{ilvl}", num.id.value()),
                        &level.lvl_text,
                        &resolved_paragraph,
                        &context,
                    );
                }
            }
        }
    }

    fn numbering_level(
        &mut self,
        raw: &RawRPr,
        object_id: &str,
        label: &str,
        resolved_paragraph: &crate::layout::cascade::ResolvedParagraph,
        context: &PartContext,
    ) {
        let run = Run {
            rpr: Box::new(raw.clone()),
            ..Run::default()
        };
        let resolved = resolve_run(self.document, resolved_paragraph, &run, &mut self.cache);
        let mut by_role: BTreeMap<Role, Vec<u32>> = BTreeMap::new();
        // Decimal labels need digits even when lvlText contains only `%1`.
        for ch in label.chars().chain("0123456789".chars()) {
            by_role
                .entry(script_role(ch))
                .or_default()
                .push(u32::from(ch));
        }
        let roles = role_fonts(self.document, &Paragraph::default(), &run);
        for role in Role::ALL {
            let Some(code_points) = by_role.remove(&role) else {
                continue;
            };
            let family = role_family(&roles, &resolved, role).unwrap_or("Calibri");
            self.requests.push(request(
                format!("docx:numbering:{object_id}:{}", role.as_str()),
                family,
                compact_ranges(code_points),
                Some(role.as_str()),
                &resolved,
                source(context, object_id.to_owned(), None),
            ));
        }
    }
}

fn source(context: &PartContext, object_id: String, style_id: Option<String>) -> FontRequestSource {
    FontRequestSource {
        format: "docx".to_owned(),
        document_part: context.part.clone(),
        object_kind: context.object_kind.clone(),
        object_id: Some(object_id),
        style_id,
        theme_id: None,
    }
}

fn request(
    request_id: String,
    family: &str,
    ranges: Vec<(u32, u32)>,
    role: Option<&str>,
    resolved: &ResolvedRPr,
    source: FontRequestSource,
) -> DocxFontRequest {
    DocxFontRequest {
        request_id,
        selector: FamilySelector::named(family),
        text: TextRequirement {
            kind: "unicode".to_owned(),
            ranges,
        },
        source,
        role: role.map(str::to_owned),
        language: None,
        writing_mode: None,
        weight: if resolved.bold { 700 } else { 400 },
        style: if resolved.italic { "italic" } else { "normal" }.to_owned(),
        stretch: "normal".to_owned(),
    }
}

/// Build deterministic, contract-shaped requests from the existing DOCX model.
#[must_use]
pub fn discover_docx_fonts(document: &Document) -> DocxFontDiscovery {
    let mut collector = Collector::new(document);
    let body = PartContext {
        part: "word/document.xml".to_owned(),
        object_kind: "paragraph".to_owned(),
    };
    collector.blocks(&document.body.items, &body);
    for header in document.headers.values() {
        let context = PartContext {
            part: header.part.clone(),
            object_kind: "header-footer".to_owned(),
        };
        collector.blocks(&header.body.items, &context);
    }
    for footer in document.footers.values() {
        let context = PartContext {
            part: footer.part.clone(),
            object_kind: "header-footer".to_owned(),
        };
        collector.blocks(&footer.body.items, &context);
    }
    for (part, notes) in [
        ("word/footnotes.xml", &document.footnotes),
        ("word/endnotes.xml", &document.endnotes),
    ] {
        for note in notes {
            let context = PartContext {
                part: part.to_owned(),
                object_kind: "note".to_owned(),
            };
            collector.blocks(&note.body, &context);
        }
    }
    for comment in &document.comments {
        let context = PartContext {
            part: "word/comments.xml".to_owned(),
            object_kind: "comment".to_owned(),
        };
        collector.blocks(&comment.body, &context);
    }
    collector.numbering();
    collector
        .requests
        .sort_by(|left, right| left.request_id.cmp(&right.request_id));
    DocxFontDiscovery {
        requests: collector.requests,
        diagnostics: Vec::new(),
    }
}
