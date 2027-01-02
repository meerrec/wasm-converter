//! Внутренний contract v1 (ADR-0074). Публичный API не экспортируется до A05.
//! Сериализация ручная, чтобы A02 не добавлял зависимости в render.
#![allow(dead_code)] // Полный контракт подключается к раскладке в A05/A07.

use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SourceFormat {
    Docx,
    Xlsx,
    Pptx,
    Odt,
    Ods,
    Odp,
    Xlsb,
}

impl SourceFormat {
    pub(crate) const ALL: [Self; 7] = [
        Self::Docx,
        Self::Xlsx,
        Self::Pptx,
        Self::Odt,
        Self::Ods,
        Self::Odp,
        Self::Xlsb,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Docx => "docx",
            Self::Xlsx => "xlsx",
            Self::Pptx => "pptx",
            Self::Odt => "odt",
            Self::Ods => "ods",
            Self::Odp => "odp",
            Self::Xlsb => "xlsb",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CodePointRange {
    pub(crate) start: u32,
    pub(crate) end: u32,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum FontContractError {
    #[error("invalid code point range {start}-{end}")]
    InvalidRange { start: u32, end: u32 },
    #[error("invalid SHA-256")]
    InvalidHash,
    #[error("non-finite layout number")]
    NonFiniteNumber,
}

pub(crate) fn normalize_ranges(
    ranges: &[CodePointRange],
) -> Result<Vec<CodePointRange>, FontContractError> {
    let mut sorted = ranges.to_vec();
    for range in &sorted {
        if range.start > range.end || range.end > 0x10ffff {
            return Err(FontContractError::InvalidRange {
                start: range.start,
                end: range.end,
            });
        }
    }
    sorted.sort_unstable();
    let mut result: Vec<CodePointRange> = Vec::with_capacity(sorted.len());
    for range in sorted {
        if let Some(previous) = result.last_mut() {
            if range.start <= previous.end.saturating_add(1) {
                previous.end = previous.end.max(range.end);
                continue;
            }
        }
        result.push(range);
    }
    Ok(result)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FamilySelector {
    pub(crate) name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontDiagnostic {
    pub(crate) code: String,
    pub(crate) message: String,
    pub(crate) request_id: Option<String>,
    pub(crate) retryable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontFacePlan {
    pub(crate) asset_id: String,
    pub(crate) weight: u16,
    pub(crate) style: String,
    pub(crate) stretch: String,
    pub(crate) sha256: String,
    pub(crate) format: String,
    pub(crate) status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontPlanEntry {
    pub(crate) request_id: String,
    pub(crate) selector: FamilySelector,
    pub(crate) resolved_family: Option<String>,
    pub(crate) internal_family: Option<String>,
    pub(crate) fallback_chain: Vec<String>,
    pub(crate) faces: Vec<FontFacePlan>,
    pub(crate) encoding_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontPlan {
    pub(crate) manifest_hash: String,
    pub(crate) entries: Vec<FontPlanEntry>,
    pub(crate) missing: Vec<FontDiagnostic>,
    pub(crate) warnings: Vec<FontDiagnostic>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayoutEvidenceRun {
    pub(crate) run_id: String,
    pub(crate) request_id: Option<String>,
    pub(crate) text: String,
    pub(crate) glyph_ids: Vec<u32>,
    pub(crate) resolved_family: String,
    pub(crate) asset_id: Option<String>,
    pub(crate) weight: u16,
    pub(crate) style: String,
    pub(crate) advance: f64,
    pub(crate) offset_x: f64,
    pub(crate) offset_y: f64,
    pub(crate) bounds: [f64; 4],
    pub(crate) diagnostics: Vec<FontDiagnostic>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayoutEvidenceUnit {
    pub(crate) unit_id: String,
    pub(crate) kind: String,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) runs: Vec<LayoutEvidenceRun>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayoutEvidence {
    pub(crate) engine_version: String,
    pub(crate) manifest_hash: String,
    pub(crate) document_hash: String,
    pub(crate) font_plan_hash: String,
    pub(crate) source_format: SourceFormat,
    pub(crate) units: Vec<LayoutEvidenceUnit>,
}

fn json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if ch <= '\u{1f}' => {
                write!(out, "\\u{:04x}", u32::from(ch)).expect("String write");
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn optional_string(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => json_string(out, value),
        None => out.push_str("null"),
    }
}

fn json_number(out: &mut String, value: f64) -> Result<(), FontContractError> {
    if !value.is_finite() {
        return Err(FontContractError::NonFiniteNumber);
    }
    if value == 0.0 {
        out.push('0');
    } else {
        write!(out, "{value}").expect("String write");
    }
    Ok(())
}

fn validate_hash(value: &str) -> Result<(), FontContractError> {
    if value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        Ok(())
    } else {
        Err(FontContractError::InvalidHash)
    }
}

fn canonical_diagnostic(diagnostic: &FontDiagnostic) -> String {
    let mut out = String::new();
    out.push_str("{\"code\":");
    json_string(&mut out, &diagnostic.code);
    out.push_str(",\"message\":");
    json_string(&mut out, &diagnostic.message);
    if let Some(request_id) = &diagnostic.request_id {
        out.push_str(",\"requestId\":");
        json_string(&mut out, request_id);
    }
    out.push_str(",\"retryable\":");
    out.push_str(if diagnostic.retryable {
        "true"
    } else {
        "false"
    });
    out.push('}');
    out
}

fn canonical_face(face: &FontFacePlan) -> Result<String, FontContractError> {
    validate_hash(&face.sha256)?;
    let mut out = String::new();
    out.push_str("{\"assetId\":");
    json_string(&mut out, &face.asset_id);
    out.push_str(",\"format\":");
    json_string(&mut out, &face.format);
    out.push_str(",\"sha256\":");
    json_string(&mut out, &face.sha256);
    out.push_str(",\"status\":");
    json_string(&mut out, &face.status);
    out.push_str(",\"stretch\":");
    json_string(&mut out, &face.stretch);
    out.push_str(",\"style\":");
    json_string(&mut out, &face.style);
    write!(out, ",\"weight\":{}}}", face.weight).expect("String write");
    Ok(out)
}

pub(crate) fn canonical_font_plan(plan: &FontPlan) -> Result<String, FontContractError> {
    validate_hash(&plan.manifest_hash)?;
    let mut entries: Vec<_> = plan.entries.iter().collect();
    entries.sort_unstable_by(|left, right| left.request_id.cmp(&right.request_id));
    let mut out = String::from("{\"contractVersion\":1,\"entries\":[");
    for (index, entry) in entries.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        out.push_str("{\"encodingStatus\":");
        json_string(&mut out, &entry.encoding_status);
        out.push_str(",\"faces\":[");
        let mut faces: Vec<_> = entry.faces.iter().collect();
        faces.sort_unstable_by(|left, right| {
            left.asset_id
                .cmp(&right.asset_id)
                .then(left.weight.cmp(&right.weight))
                .then(left.style.cmp(&right.style))
                .then(left.stretch.cmp(&right.stretch))
        });
        for (face_index, face) in faces.iter().enumerate() {
            if face_index != 0 {
                out.push(',');
            }
            out.push_str(&canonical_face(face)?);
        }
        out.push_str("],\"fallbackChain\":[");
        for (family_index, family) in entry.fallback_chain.iter().enumerate() {
            if family_index != 0 {
                out.push(',');
            }
            json_string(&mut out, family);
        }
        out.push(']');
        if let Some(internal) = &entry.internal_family {
            out.push_str(",\"internalFamily\":");
            json_string(&mut out, internal);
        }
        out.push_str(",\"requestId\":");
        json_string(&mut out, &entry.request_id);
        if let Some(resolved) = &entry.resolved_family {
            out.push_str(",\"resolvedFamily\":");
            json_string(&mut out, resolved);
        }
        out.push_str(",\"selector\":{\"name\":");
        json_string(&mut out, &entry.selector.name);
        out.push_str(",\"type\":\"named\"}}");
    }
    out.push_str("],\"manifestHash\":");
    json_string(&mut out, &plan.manifest_hash);
    for (name, diagnostics) in [("missing", &plan.missing), ("warnings", &plan.warnings)] {
        out.push_str(",\"");
        out.push_str(name);
        out.push_str("\":[");
        let mut values: Vec<_> = diagnostics.iter().map(canonical_diagnostic).collect();
        values.sort_unstable();
        for (index, value) in values.iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            out.push_str(value);
        }
        out.push(']');
    }
    out.push('}');
    Ok(out)
}

pub(crate) fn canonical_layout_evidence(
    evidence: &LayoutEvidence,
) -> Result<String, FontContractError> {
    for hash in [
        &evidence.manifest_hash,
        &evidence.document_hash,
        &evidence.font_plan_hash,
    ] {
        validate_hash(hash)?;
    }
    let mut out = String::from("{\"contractVersion\":1,\"documentHash\":");
    json_string(&mut out, &evidence.document_hash);
    out.push_str(",\"engineVersion\":");
    json_string(&mut out, &evidence.engine_version);
    out.push_str(",\"fontPlanHash\":");
    json_string(&mut out, &evidence.font_plan_hash);
    out.push_str(",\"manifestHash\":");
    json_string(&mut out, &evidence.manifest_hash);
    out.push_str(",\"sourceFormat\":");
    json_string(&mut out, evidence.source_format.as_str());
    out.push_str(",\"units\":[");
    for (unit_index, unit) in evidence.units.iter().enumerate() {
        if unit_index != 0 {
            out.push(',');
        }
        out.push_str("{\"height\":");
        json_number(&mut out, unit.height)?;
        out.push_str(",\"kind\":");
        json_string(&mut out, &unit.kind);
        out.push_str(",\"runs\":[");
        for (run_index, run) in unit.runs.iter().enumerate() {
            if run_index != 0 {
                out.push(',');
            }
            out.push_str("{\"advance\":");
            json_number(&mut out, run.advance)?;
            if let Some(asset_id) = &run.asset_id {
                out.push_str(",\"assetId\":");
                json_string(&mut out, asset_id);
            }
            out.push_str(",\"bounds\":[");
            for (index, value) in run.bounds.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                json_number(&mut out, *value)?;
            }
            out.push_str("],\"diagnostics\":[");
            let mut diagnostics: Vec<_> =
                run.diagnostics.iter().map(canonical_diagnostic).collect();
            diagnostics.sort_unstable();
            for (index, diagnostic) in diagnostics.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                out.push_str(diagnostic);
            }
            out.push_str("],\"glyphIds\":[");
            for (index, glyph) in run.glyph_ids.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                write!(out, "{glyph}").expect("String write");
            }
            out.push_str("],\"offsetX\":");
            json_number(&mut out, run.offset_x)?;
            out.push_str(",\"offsetY\":");
            json_number(&mut out, run.offset_y)?;
            if let Some(request_id) = &run.request_id {
                out.push_str(",\"requestId\":");
                json_string(&mut out, request_id);
            }
            out.push_str(",\"resolvedFamily\":");
            json_string(&mut out, &run.resolved_family);
            out.push_str(",\"runId\":");
            json_string(&mut out, &run.run_id);
            out.push_str(",\"style\":");
            json_string(&mut out, &run.style);
            out.push_str(",\"text\":");
            json_string(&mut out, &run.text);
            write!(out, ",\"weight\":{}}}", run.weight).expect("String write");
        }
        out.push_str("],\"unitId\":");
        json_string(&mut out, &unit.unit_id);
        out.push_str(",\"width\":");
        json_number(&mut out, unit.width)?;
        out.push('}');
    }
    out.push_str("]}");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(asset_id: &str, weight: u16) -> FontFacePlan {
        FontFacePlan {
            asset_id: asset_id.to_owned(),
            weight,
            style: "normal".to_owned(),
            stretch: "normal".to_owned(),
            sha256: "b".repeat(64),
            format: "ttf".to_owned(),
            status: "loaded".to_owned(),
        }
    }

    fn plan() -> FontPlan {
        FontPlan {
            manifest_hash: "a".repeat(64),
            entries: vec![FontPlanEntry {
                request_id: "run-1".to_owned(),
                selector: FamilySelector {
                    name: "Calibri".to_owned(),
                },
                resolved_family: Some("Carlito".to_owned()),
                internal_family: Some("__meerrec_carlito_regular".to_owned()),
                fallback_chain: vec!["Carlito".to_owned()],
                faces: vec![face("carlito-bold", 700), face("carlito-regular", 400)],
                encoding_status: "unicode".to_owned(),
            }],
            missing: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn source_formats_match_doc_format_contract() {
        assert_eq!(
            SourceFormat::ALL.map(SourceFormat::as_str),
            ["docx", "xlsx", "pptx", "odt", "ods", "odp", "xlsb"]
        );
    }

    #[test]
    fn ranges_are_normalized() {
        let ranges = [
            CodePointRange {
                start: 0x41,
                end: 0x5a,
            },
            CodePointRange {
                start: 0x30,
                end: 0x39,
            },
            CodePointRange {
                start: 0x41,
                end: 0x41,
            },
            CodePointRange {
                start: 0x5b,
                end: 0x5f,
            },
        ];
        assert_eq!(
            normalize_ranges(&ranges).expect("ranges"),
            [
                CodePointRange {
                    start: 0x30,
                    end: 0x39
                },
                CodePointRange {
                    start: 0x41,
                    end: 0x5f
                },
            ]
        );
        assert!(normalize_ranges(&[CodePointRange { start: 2, end: 1 }]).is_err());
    }

    #[test]
    fn plan_canonicalization_sorts_faces_and_matches_ts_shape() {
        let json = canonical_font_plan(&plan()).expect("canonical plan");
        assert!(
            json.starts_with("{\"contractVersion\":1,\"entries\":[{\"encodingStatus\":\"unicode\"")
        );
        assert!(
            json.find("carlito-bold").expect("bold")
                < json.find("carlito-regular").expect("regular")
        );
        assert!(json.contains("\"selector\":{\"name\":\"Calibri\",\"type\":\"named\"}"));
        assert!(json.ends_with("\"warnings\":[]}"));
    }

    #[test]
    fn invalid_hashes_and_non_finite_layout_are_rejected() {
        let mut invalid = plan();
        invalid.manifest_hash = "not-a-hash".to_owned();
        assert_eq!(
            canonical_font_plan(&invalid),
            Err(FontContractError::InvalidHash)
        );
        let evidence = LayoutEvidence {
            engine_version: "2.4.4".to_owned(),
            manifest_hash: "a".repeat(64),
            document_hash: "c".repeat(64),
            font_plan_hash: "d".repeat(64),
            source_format: SourceFormat::Docx,
            units: vec![LayoutEvidenceUnit {
                unit_id: "page-1".to_owned(),
                kind: "page".to_owned(),
                width: 800.0,
                height: f64::NAN,
                runs: vec![],
            }],
        };
        assert_eq!(
            canonical_layout_evidence(&evidence),
            Err(FontContractError::NonFiniteNumber)
        );
    }
}
