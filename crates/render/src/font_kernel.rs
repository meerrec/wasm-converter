//! A07 synthetic Pages/Sheets/Slides kernel: FontPlan + real Carlito layout evidence.
#![allow(dead_code)] // Форматные adapters подключают kernel в A08-A13.

use crate::font::{self, FontFaceKey, FontRegistry};
use crate::font_contract::{
    canonical_font_plan, canonical_layout_evidence, FontContractError, FontDiagnostic, FontPlan,
    LayoutEvidence, LayoutEvidenceRun, LayoutEvidenceUnit, SourceFormat,
};
use crate::font_resolver::{
    build_named_plan, named_font_plan_hash, FontFaceAsset, FontFamilyAsset, NamedFontRequest,
    ResolverError,
};
use crate::font_sha256;
use skrifa::{FontRef, GlyphId, MetadataProvider};

mod generated_manifest {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packages/fonts/assets/generated/manifest.rs"
    ));
}

pub(crate) const PLAN_GOLDEN: [&str; 3] = [
    "85ec34ed4557c76877b6403bc31ebdd12c5053a701ffd3e2f64bb2b44967bb5e",
    "eb96d628ffb42fbbc1bdfceb7185e3529bdc4a95f586a84c978ae8cb9949542e",
    "8bf62469590b8e4a7f6c9a58d82290a2160070730c93f6d973ed2c14f10e384d",
];
const LAYOUT_GOLDEN: [&str; 3] = [
    "ff5d1e8da688c5fb04ba27f3322eeefe03c3ec4d063f661c24631f97efe7b310",
    "6d2b5d5bbf1c55f3a7ba9b7491e57813b54c1ba9f9b5e7f113080a52ff5fa7e4",
    "f80a43ee340734ab8df9c103b8f305d1e4247fd510f4c4b1f4604608da4941f2",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KernelFamily {
    Pages,
    Sheets,
    Slides,
}

impl KernelFamily {
    pub(crate) const ALL: [Self; 3] = [Self::Pages, Self::Sheets, Self::Slides];
    const fn source_format(self) -> SourceFormat {
        match self {
            Self::Pages => SourceFormat::Docx,
            Self::Sheets => SourceFormat::Xlsx,
            Self::Slides => SourceFormat::Pptx,
        }
    }
    const fn unit_kind(self) -> &'static str {
        match self {
            Self::Pages => "page",
            Self::Sheets => "sheet",
            Self::Slides => "slide",
        }
    }
    const fn unit_id(self) -> &'static str {
        match self {
            Self::Pages => "page-1",
            Self::Sheets => "sheet-1",
            Self::Slides => "slide-1",
        }
    }
    const fn text(self) -> &'static str {
        match self {
            Self::Pages => "Paragraph A Ж",
            Self::Sheets => "Cell 0123 №",
            Self::Slides => "Slide ±",
        }
    }
    const fn weight(self) -> u16 {
        match self {
            Self::Sheets => 700,
            Self::Pages | Self::Slides => 400,
        }
    }
    const fn italic(self) -> bool {
        matches!(self, Self::Slides)
    }
    const fn request_id(self) -> &'static str {
        match self {
            Self::Pages => "request-page",
            Self::Sheets => "request-sheet",
            Self::Slides => "request-slide",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum KernelError {
    #[error(transparent)]
    Resolver(#[from] ResolverError),
    #[error(transparent)]
    Contract(#[from] FontContractError),
    #[error(transparent)]
    Font(#[from] font::FontError),
    #[error("invalid embedded Carlito: {0}")]
    InvalidFont(String),
}

fn face_bytes(weight: u16, italic: bool) -> &'static [u8] {
    match (weight >= 550, italic) {
        (false, false) => font::default_font_bytes(),
        (true, false) => font::bold_font_bytes(),
        (false, true) => font::italic_font_bytes(),
        (true, true) => font::bold_italic_font_bytes(),
    }
}

fn face_asset(asset_id: &str, weight: u16, italic: bool, sha256: &str) -> FontFaceAsset {
    FontFaceAsset {
        asset_id: asset_id.to_owned(),
        weight,
        italic,
        sha256: sha256.to_owned(),
        format: "ttf".to_owned(),
    }
}

pub(crate) fn kernel_catalog() -> Vec<FontFamilyAsset> {
    vec![FontFamilyAsset {
        requested_family: "Calibri".to_owned(),
        substitute: "Carlito".to_owned(),
        faces: vec![
            face_asset(
                "carlito-regular",
                400,
                false,
                "fab04db7d49ce4ae1eb55fae98a09e8d0690c860e2c05454dbd1c0951e1bfac2",
            ),
            face_asset(
                "carlito-bold",
                700,
                false,
                "f339451ca469d156af7898ea484218157ed02d5b669f01db80a8202414eef6d5",
            ),
            face_asset(
                "carlito-italic",
                400,
                true,
                "ad8db570b73fc8f3486ad6125c541d88faeadd89107c2f62a4db71293c33f0ef",
            ),
            face_asset(
                "carlito-bold-italic",
                700,
                true,
                "c3da8b7ba6246c3cd976b106e7f96dd53be5a5639e615cf96d653b98687fdeb1",
            ),
        ],
    }]
}

pub(crate) fn kernel_manifest_hash() -> &'static str {
    generated_manifest::FONT_MANIFEST_HASH
}

pub(crate) fn kernel_plan(family: KernelFamily) -> Result<FontPlan, KernelError> {
    let request = NamedFontRequest {
        request_id: family.request_id().to_owned(),
        family: "Calibri".to_owned(),
        weight: family.weight(),
        italic: family.italic(),
    };
    Ok(build_named_plan(
        kernel_manifest_hash(),
        &[request],
        &kernel_catalog(),
    )?)
}

pub(crate) fn kernel_plan_json(family: KernelFamily) -> Result<String, KernelError> {
    Ok(canonical_font_plan(&kernel_plan(family)?)?)
}

pub(crate) fn kernel_plan_hash(family: KernelFamily) -> Result<String, KernelError> {
    Ok(named_font_plan_hash(&kernel_plan(family)?)?)
}

pub(crate) fn kernel_evidence(family: KernelFamily) -> Result<LayoutEvidence, KernelError> {
    let plan = kernel_plan(family)?;
    let plan_hash = named_font_plan_hash(&plan)?;
    let key = FontFaceKey::new(
        family.weight(),
        if family.italic() {
            font::FontStyle::Italic
        } else {
            font::FontStyle::Normal
        },
    );
    let mut registry = FontRegistry::new(font::DEFAULT_FONT_CACHE);
    for (weight, italic) in [(400, false), (700, false), (400, true), (700, true)] {
        registry.register_face(
            "Carlito",
            FontFaceKey::new(
                weight,
                if italic {
                    font::FontStyle::Italic
                } else {
                    font::FontStyle::Normal
                },
            ),
            face_bytes(weight, italic).to_vec(),
        )?;
    }
    let font_id = registry.resolve_family(Some("Carlito"));
    let metrics = registry.measure_face(font_id, key, 16.0, family.text());
    let selected = plan.entries[0].faces[0].clone();
    let font_ref = FontRef::new(face_bytes(family.weight(), family.italic()))
        .map_err(|error| KernelError::InvalidFont(error.to_string()))?;
    let charmap = font_ref.charmap();
    let mut glyph_ids = Vec::new();
    let mut diagnostics = Vec::new();
    for ch in family.text().chars() {
        match charmap.map(ch) {
            Some(glyph) if glyph != GlyphId::NOTDEF => glyph_ids.push(glyph.to_u32()),
            _ => {
                glyph_ids.push(0);
                diagnostics.push(FontDiagnostic {
                    code: "missing-glyph".to_owned(),
                    message: format!("U+{:04X} has no glyph", u32::from(ch)),
                    request_id: Some(family.request_id().to_owned()),
                    retryable: false,
                });
            }
        }
    }
    Ok(LayoutEvidence {
        engine_version: env!("CARGO_PKG_VERSION").to_owned(),
        manifest_hash: kernel_manifest_hash().to_owned(),
        document_hash: font_sha256::sha256_hex(family.text().as_bytes()),
        font_plan_hash: plan_hash,
        source_format: family.source_format(),
        units: vec![LayoutEvidenceUnit {
            unit_id: family.unit_id().to_owned(),
            kind: family.unit_kind().to_owned(),
            width: 640.0,
            height: 480.0,
            runs: vec![LayoutEvidenceRun {
                run_id: family.request_id().to_owned(),
                request_id: Some(family.request_id().to_owned()),
                text: family.text().to_owned(),
                glyph_ids,
                resolved_family: "Carlito".to_owned(),
                asset_id: Some(selected.asset_id),
                weight: selected.weight,
                style: selected.style,
                advance: f64::from(metrics.width),
                offset_x: 0.0,
                offset_y: f64::from(metrics.line_height),
                bounds: [
                    0.0,
                    0.0,
                    f64::from(metrics.width),
                    f64::from(metrics.line_height),
                ],
                diagnostics,
            }],
        }],
    })
}

pub(crate) fn kernel_layout_json(family: KernelFamily) -> Result<String, KernelError> {
    Ok(canonical_layout_evidence(&kernel_evidence(family)?)?)
}

pub(crate) fn kernel_layout_hash(family: KernelFamily) -> Result<String, KernelError> {
    Ok(font_sha256::domain_hash(
        "meerrec-layout-evidence-v1",
        &kernel_layout_json(family)?,
    ))
}

pub(crate) fn kernel_hashes() -> Result<[String; 3], KernelError> {
    Ok([
        kernel_layout_hash(KernelFamily::Pages)?,
        kernel_layout_hash(KernelFamily::Sheets)?,
        kernel_layout_hash(KernelFamily::Slides)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_comes_from_a04_generated_source() {
        assert_eq!(
            kernel_manifest_hash(),
            "15769776b07248ca5f15aa6b17e6a01c14a621b9735da068010c0be195034dfc"
        );
        assert!(generated_manifest::FONT_ASSETS_JSON.contains("carlito-regular"));
    }

    #[test]
    fn three_family_plans_use_real_faces_and_have_stable_hashes() {
        for (index, family) in KernelFamily::ALL.into_iter().enumerate() {
            let plan = kernel_plan(family).expect("plan");
            assert!(plan.missing.is_empty());
            assert!(plan.warnings.is_empty());
            assert_eq!(plan.entries[0].faces.len(), 1);
            assert_eq!(plan.entries[0].faces[0].status, "pending");
            assert_eq!(
                kernel_plan_hash(family).expect("hash"),
                named_font_plan_hash(&plan).expect("plan hash")
            );
            assert_eq!(
                kernel_plan_hash(family).expect("golden plan hash"),
                PLAN_GOLDEN[index]
            );
            println!(
                "{:?} plan {}",
                family,
                kernel_plan_hash(family).expect("hash")
            );
        }
    }

    #[test]
    fn native_layout_evidence_is_deterministic_for_all_families() {
        let first = kernel_hashes().expect("hashes");
        let second = kernel_hashes().expect("hashes");
        assert_eq!(first, second);
        assert_eq!(first, LAYOUT_GOLDEN.map(str::to_owned));
        for family in KernelFamily::ALL {
            let evidence = kernel_evidence(family).expect("evidence");
            assert_eq!(evidence.units[0].kind, family.unit_kind());
            assert!(evidence.units[0].runs[0].diagnostics.is_empty());
            assert!(evidence.units[0].runs[0].advance > 0.0);
            println!(
                "{:?} layout {}",
                family,
                kernel_layout_hash(family).expect("hash")
            );
        }
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod wasm_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test;

    #[wasm_bindgen_test]
    fn wasm_layout_hashes_match_native_execution() {
        let wasm = kernel_hashes().expect("wasm hashes");
        assert_eq!(wasm, LAYOUT_GOLDEN.map(str::to_owned));
        for (index, family) in KernelFamily::ALL.into_iter().enumerate() {
            assert_eq!(
                kernel_plan_hash(family).expect("wasm plan hash"),
                PLAN_GOLDEN[index]
            );
        }
    }
}
