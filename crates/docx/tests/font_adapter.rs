use doc_converter_docx::font_adapter::discover_docx_fonts;
use doc_converter_docx::{font_families, open};

const ARABIC_NOTO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../test-fixtures/docx/rtl/arabic_noto.docx"
));

#[test]
fn requests_are_deterministic_contract_shaped_and_script_scoped() {
    let document = open(ARABIC_NOTO.to_vec()).expect("DOCX fixture opens");
    let first = discover_docx_fonts(&document);
    let second = discover_docx_fonts(&document);
    assert_eq!(first, second);
    assert!(!first.requests.is_empty());
    assert!(first.diagnostics.is_empty());
    assert!(first
        .requests
        .windows(2)
        .all(|pair| pair[0].request_id < pair[1].request_id));

    let arabic = first
        .requests
        .iter()
        .find(|request| {
            request.selector.name == "Noto Naskh Arabic" && request.role.as_deref() == Some("cs")
        })
        .expect("Arabic run has a cs request");
    assert_eq!(arabic.weight, 400);
    assert_eq!(arabic.style, "normal");
    assert_eq!(arabic.stretch, "normal");
    assert_eq!(arabic.source.format, "docx");
    assert!(arabic
        .text
        .ranges
        .iter()
        .any(|(start, end)| *start <= 0x627 && 0x627 <= *end));

    // SimSun is declared in docDefaults, but this fixture has no CJK text.
    // Family census stays conservative while FontRequests remain lazy.
    assert!(font_families(&document).iter().any(|name| name == "SimSun"));
    assert!(!first
        .requests
        .iter()
        .any(|request| request.selector.name == "SimSun"));

    let value = serde_json::to_value(&first).expect("discovery JSON");
    let request = value["requests"]
        .as_array()
        .expect("requests array")
        .iter()
        .find(|request| request["selector"]["name"] == "Noto Naskh Arabic")
        .expect("Noto request JSON");
    assert_eq!(request["selector"]["type"], "named");
    assert_eq!(request["text"]["type"], "unicode");
    assert!(request["requestId"].is_string());
    assert!(request["source"]["documentPart"].is_string());
    assert!(request["source"]["objectKind"].is_string());
}

#[test]
fn repeated_discovery_does_not_mutate_document_or_generate_duplicate_ids() {
    let document = open(ARABIC_NOTO.to_vec()).expect("DOCX fixture opens");
    let before = format!("{:?}", document);
    let discovery = discover_docx_fonts(&document);
    let after = format!("{:?}", document);
    assert_eq!(before, after);

    let mut ids: Vec<_> = discovery
        .requests
        .iter()
        .map(|request| request.request_id.as_str())
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count, "request IDs must be unique");
}
