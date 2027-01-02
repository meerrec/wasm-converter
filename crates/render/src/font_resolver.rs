//! Построение внутреннего FontPlan из named requests и versioned catalog records.
#![allow(dead_code)] // Внутренний A05 контур подключается к adapters в A07.

use std::collections::BTreeSet;

use crate::font_contract::{
    canonical_font_plan, FamilySelector, FontContractError, FontDiagnostic, FontFacePlan, FontPlan,
    FontPlanEntry,
};
use crate::font_sha256;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NamedFontRequest {
    pub(crate) request_id: String,
    pub(crate) family: String,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontFaceAsset {
    pub(crate) asset_id: String,
    pub(crate) weight: u16,
    pub(crate) italic: bool,
    pub(crate) sha256: String,
    pub(crate) format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontFamilyAsset {
    pub(crate) requested_family: String,
    pub(crate) substitute: String,
    pub(crate) faces: Vec<FontFaceAsset>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub(crate) enum ResolverError {
    #[error("duplicate font request id: {0}")]
    DuplicateRequestId(String),
    #[error("duplicate font family: {0}")]
    DuplicateFamily(String),
    #[error(transparent)]
    Contract(#[from] FontContractError),
}

fn diagnostic(code: &str, message: String, request_id: &str) -> FontDiagnostic {
    FontDiagnostic {
        code: code.to_owned(),
        message,
        request_id: Some(request_id.to_owned()),
        retryable: false,
    }
}

pub(crate) fn build_named_plan(
    manifest_hash: &str,
    requests: &[NamedFontRequest],
    catalog: &[FontFamilyAsset],
) -> Result<FontPlan, ResolverError> {
    let mut request_ids = BTreeSet::new();
    for request in requests {
        if !request_ids.insert(request.request_id.as_str()) {
            return Err(ResolverError::DuplicateRequestId(
                request.request_id.clone(),
            ));
        }
    }
    let mut families = BTreeSet::new();
    for family in catalog {
        if !families.insert(family.requested_family.to_lowercase()) {
            return Err(ResolverError::DuplicateFamily(
                family.requested_family.clone(),
            ));
        }
    }
    let mut entries = Vec::with_capacity(requests.len());
    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    for request in requests {
        let family = catalog.iter().find(|candidate| {
            candidate
                .requested_family
                .eq_ignore_ascii_case(&request.family)
        });
        let Some(family) = family else {
            missing.push(diagnostic(
                "unknown-family",
                format!("No cataloged replacement for {}", request.family),
                &request.request_id,
            ));
            entries.push(FontPlanEntry {
                request_id: request.request_id.clone(),
                selector: FamilySelector {
                    name: request.family.clone(),
                },
                resolved_family: None,
                internal_family: None,
                fallback_chain: vec![],
                faces: vec![],
                encoding_status: "unsupported".to_owned(),
            });
            continue;
        };
        let exact = family
            .faces
            .iter()
            .find(|face| face.weight == request.weight && face.italic == request.italic);
        let selected = exact.or_else(|| {
            family
                .faces
                .iter()
                .find(|face| face.weight == 400 && !face.italic)
        });
        if exact.is_none() {
            warnings.push(diagnostic(
                "missing-face",
                format!(
                    "{} {}/{} has no exact face; regular fallback is explicit",
                    request.family, request.weight, request.italic
                ),
                &request.request_id,
            ));
        }
        let faces = selected
            .into_iter()
            .map(|face| FontFacePlan {
                asset_id: face.asset_id.clone(),
                weight: face.weight,
                style: if face.italic { "italic" } else { "normal" }.to_owned(),
                stretch: "normal".to_owned(),
                sha256: face.sha256.clone(),
                format: face.format.clone(),
                status: "pending".to_owned(),
            })
            .collect::<Vec<_>>();
        let internal_family = selected.map(|face| format!("__meerrec_{}", face.asset_id));
        entries.push(FontPlanEntry {
            request_id: request.request_id.clone(),
            selector: FamilySelector {
                name: request.family.clone(),
            },
            resolved_family: Some(family.substitute.clone()),
            internal_family,
            fallback_chain: vec![family.substitute.clone()],
            faces,
            encoding_status: "unicode".to_owned(),
        });
    }
    let plan = FontPlan {
        manifest_hash: manifest_hash.to_owned(),
        entries,
        missing,
        warnings,
    };
    // Канонизация также валидирует manifest/face hashes до возврата плана.
    let _ = canonical_font_plan(&plan)?;
    Ok(plan)
}

pub(crate) fn named_font_plan_hash(plan: &FontPlan) -> Result<String, ResolverError> {
    Ok(font_sha256::font_plan_hash(&canonical_font_plan(plan)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<FontFamilyAsset> {
        vec![FontFamilyAsset {
            requested_family: "Calibri".to_owned(),
            substitute: "Carlito".to_owned(),
            faces: vec![FontFaceAsset {
                asset_id: "carlito-regular".to_owned(),
                weight: 400,
                italic: false,
                sha256: "b".repeat(64),
                format: "ttf".to_owned(),
            }],
        }]
    }

    fn request(id: &str, family: &str, weight: u16) -> NamedFontRequest {
        NamedFontRequest {
            request_id: id.to_owned(),
            family: family.to_owned(),
            weight,
            italic: false,
        }
    }

    #[test]
    fn resolves_catalog_family_and_internal_asset_name() {
        let plan = build_named_plan(
            &"a".repeat(64),
            &[request("r1", "calibri", 400)],
            &catalog(),
        )
        .expect("plan");
        assert!(plan.missing.is_empty());
        assert!(plan.warnings.is_empty());
        assert_eq!(plan.entries[0].resolved_family.as_deref(), Some("Carlito"));
        assert_eq!(
            plan.entries[0].internal_family.as_deref(),
            Some("__meerrec_carlito-regular")
        );
        assert_eq!(plan.entries[0].faces[0].weight, 400);
    }

    #[test]
    fn missing_face_and_unknown_family_are_distinct_diagnostics() {
        let plan = build_named_plan(
            &"a".repeat(64),
            &[
                request("bold", "Calibri", 700),
                request("unknown", "Nirmala UI", 400),
            ],
            &catalog(),
        )
        .expect("plan");
        assert_eq!(plan.warnings[0].code, "missing-face");
        assert_eq!(plan.entries[0].faces[0].weight, 400);
        assert_eq!(plan.missing[0].code, "unknown-family");
        assert!(plan.entries[1].faces.is_empty());
        assert_eq!(plan.entries[1].encoding_status, "unsupported");
    }

    #[test]
    fn duplicate_request_ids_are_rejected() {
        let error = build_named_plan(
            &"a".repeat(64),
            &[
                request("same", "Calibri", 400),
                request("same", "Calibri", 700),
            ],
            &catalog(),
        )
        .expect_err("duplicate");
        assert_eq!(error, ResolverError::DuplicateRequestId("same".to_owned()));
    }

    #[test]
    fn plan_hash_is_independent_of_request_order() {
        let first = build_named_plan(
            &"a".repeat(64),
            &[
                request("r1", "Calibri", 400),
                request("r2", "Nirmala UI", 400),
            ],
            &catalog(),
        )
        .expect("first");
        let second = build_named_plan(
            &"a".repeat(64),
            &[
                request("r2", "Nirmala UI", 400),
                request("r1", "Calibri", 400),
            ],
            &catalog(),
        )
        .expect("second");
        assert_eq!(named_font_plan_hash(&first), named_font_plan_hash(&second));
    }
}
