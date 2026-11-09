use super::*;
use capabilities_core::WebSearchArgs;
use web_search_core::DEFAULT_RESULTS;

#[test]
fn tool_metadata_is_complete() {
    use capabilities_core::Capability;
    capabilities_core::check_tool_metadata(&WebSearchDdgCapability::default().tools()).unwrap();
    capabilities_core::check_tool_display(&WebSearchDdgCapability::default().tools()).unwrap();
}

#[test]
fn configure_seeds_result_limit_from_capability_config() {
    let cap = WebSearchDdgCapability::default();
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "13");

    cap.configure(&cfg);

    assert_eq!(cap.result_limit.configured(), Some(13));
    assert_eq!(cap.result_limit.resolve(None, MAX_RESULTS), Ok(13));
    assert_eq!(cap.result_limit.resolve(Some(3), MAX_RESULTS), Ok(3));
}

#[test]
fn setting_metadata_drives_defaults_without_configuring_a_limit() {
    let cap = WebSearchDdgCapability::default();
    assert_eq!(cap.settings()[0].key(), CONFIG_MAX_RESULTS);
    assert_eq!(
        cap.default_config()[CONFIG_MAX_RESULTS],
        serde_json::json!("")
    );
    assert_eq!(cap.settings()[0].max(), Some(MAX_RESULTS));
}

fn max_results_property(defs: &[model::ToolDef]) -> serde_json::Value {
    let def = defs.iter().find(|def| def.name == "web_search").unwrap();
    def.parameters["properties"]["max_results"].clone()
}

#[test]
fn the_tool_schema_publishes_the_range_and_default() {
    use capabilities_core::Capability;
    let defs: Vec<_> = WebSearchDdgCapability::default()
        .tools()
        .into_iter()
        .map(|tool| tool.def)
        .collect();
    let property = max_results_property(&defs);
    assert_eq!(property["minimum"], 1);
    assert_eq!(property["maximum"], MAX_RESULTS);
    assert_eq!(property["default"], DEFAULT_RESULTS);
    assert_eq!(
        property["description"],
        "Results to return, within the schema's range; a count outside it is an error."
    );
}

#[tokio::test]
async fn each_request_advertises_the_configured_default() {
    use capabilities_core::{CapabilityContext, RequestEdit};
    let cap = WebSearchDdgCapability::default();
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "13");
    cap.configure(&cfg);

    let mut defs: Vec<_> = cap.tools().into_iter().map(|tool| tool.def).collect();
    let (mut messages, mut suffix) = (Vec::new(), String::new());
    cap.before_request(
        &CapabilityContext::detached(),
        &mut RequestEdit {
            messages: &mut messages,
            system_suffix: &mut suffix,
            tool_defs: &mut defs,
        },
    )
    .await;

    let property = max_results_property(&defs);
    assert_eq!(property["default"], 13, "the configured default");
    assert_eq!(property["maximum"], MAX_RESULTS);
}

#[tokio::test]
async fn a_count_outside_the_range_is_a_tool_error_not_a_search() {
    let cap = WebSearchDdgCapability::default();
    for bad in [0, MAX_RESULTS + 1] {
        let response = cap
            .web_search(WebSearchArgs {
                query: "rust".into(),
                max_results: Some(bad),
            })
            .await
            .unwrap();
        assert!(response.data.is_none(), "no search ran for {bad}");
        assert_eq!(
            response.error.as_deref(),
            Some(format!("max_results must be between 1 and {MAX_RESULTS} (got {bad})").as_str())
        );
    }
}

#[tokio::test]
async fn a_configured_count_above_the_limit_is_reported_when_none_is_passed() {
    let cap = WebSearchDdgCapability::default();
    let mut cfg = config::Config::default();
    cfg.set_capability_config_str(CAPABILITY_NAME, CONFIG_MAX_RESULTS, "500");
    cap.configure(&cfg);

    let response = cap
        .web_search(WebSearchArgs {
            query: "rust".into(),
            max_results: None,
        })
        .await
        .unwrap();
    let error = response.error.unwrap();
    assert!(error.contains("configured max_results (500)"), "{error}");
}

#[test]
fn instant_answer_prefers_direct_answer() {
    // A direct `Answer` (e.g. a calculation) wins over everything and carries
    // no source attribution.
    let raw = DdgInstant {
        answer: "3".to_string(),
        abstract_text: "ignored".to_string(),
        ..Default::default()
    };
    let d = map_instant("1+2".to_string(), raw);
    assert_eq!(d.kind, InstantAnswerKind::Answer);
    assert_eq!(d.answer, "3");
    assert!(d.source.is_empty());
}

#[test]
fn instant_answer_maps_abstract_with_source() {
    let raw = DdgInstant {
        heading: "Rust (programming language)".to_string(),
        abstract_text: "Rust is a general-purpose programming language.".to_string(),
        abstract_source: "Wikipedia".to_string(),
        abstract_url: "https://en.wikipedia.org/wiki/Rust_(programming_language)".to_string(),
        ..Default::default()
    };
    let d = map_instant("rust language".to_string(), raw);
    assert_eq!(d.kind, InstantAnswerKind::Abstract);
    assert_eq!(d.answer, "Rust is a general-purpose programming language.");
    assert_eq!(d.source, "Wikipedia");
    assert_eq!(d.heading, "Rust (programming language)");
}

#[test]
fn instant_answer_empty_yields_none_for_fallback() {
    // The common case (people / niche queries): DDG returns nothing →
    // kind=None so the model falls back to web_search.
    let d = map_instant("jane doe".to_string(), DdgInstant::default());
    assert_eq!(d.kind, InstantAnswerKind::None);
    assert!(d.answer.is_empty());
}

#[test]
fn instant_answer_parses_real_api_shape() {
    // End-to-end through serde from a representative API body, then map.
    let json = r#"{"Heading":"Python","AbstractText":"Python is a programming language.","AbstractSource":"Wikipedia","AbstractURL":"https://en.wikipedia.org/wiki/Python","Answer":"","Definition":"","Type":"A"}"#;
    let raw: DdgInstant = serde_json::from_str(json).unwrap();
    let d = map_instant("python".to_string(), raw);
    assert_eq!(d.kind, InstantAnswerKind::Abstract);
    assert_eq!(d.answer, "Python is a programming language.");
    assert_eq!(d.source_url, "https://en.wikipedia.org/wiki/Python");
}

#[test]
fn decodes_decimal_and_hex_numeric_entities() {
    assert_eq!(strip_tags("Tom&#39;s caf&#xe9;"), "Tom's café");
}

#[test]
fn snippets_align_to_titles_by_href_when_one_is_missing() {
    // First result has no snippet block. A positional zip would shove
    // result two's snippet onto result one; matching by href keeps them
    // straight.
    let html = r#"
            <a class="result__a" href="https://a.example/">Alpha</a>
            <a class="result__a" href="https://b.example/">Beta</a>
            <a class="result__snippet" href="https://b.example/">beta snippet</a>
        "#;
    let results = parse_ddg_html(html, 5);
    assert_eq!(
        results,
        vec![
            (
                "Alpha".to_string(),
                String::new(),
                "https://a.example/".to_string()
            ),
            (
                "Beta".to_string(),
                "beta snippet".to_string(),
                "https://b.example/".to_string()
            ),
        ]
    );
}

#[test]
fn empty_parse_yields_typed_parsed_zero_results_note() {
    // The empty-result path runs only after a successful fetch. It must
    // surface the TYPED `ParsedZeroResults` note (suspected scraper
    // breakage, not proof of absence) inside an `ok` envelope — no prose
    // string. Build the data the way the closure does for an empty parse.
    let data = WebSearchData {
        query: "rust async runtime".to_string(),
        results: Vec::new(),
        note: Some(WebSearchNote::ParsedZeroResults),
    };
    let env = ToolResponse::ok("0 result(s)", data);
    let json = env.to_json();
    // Round-trips through the shared envelope and keeps the typed note.
    let back: ToolResponse<WebSearchData> = serde_json::from_str(&json).unwrap();
    let d = back.data.expect("ok envelope carries data");
    assert_eq!(d.query, "rust async runtime");
    assert!(d.results.is_empty());
    assert!(matches!(d.note, Some(WebSearchNote::ParsedZeroResults)));
    // The typed note serializes to a stable snake_case discriminant.
    assert!(json.contains("parsed_zero_results"), "json={json}");
}

#[test]
fn filters_sponsored_results_and_keeps_url() {
    let html = r#"
            <a class="result__a" href="https://duckduckgo.com/y.js?ad_provider=x">Ad</a>
            <a class="result__a" href="https://real.example/">Real</a>
            <a class="result__snippet" href="https://real.example/">real snippet</a>
        "#;
    let results = parse_ddg_html(html, 5);
    assert_eq!(
        results,
        vec![(
            "Real".to_string(),
            "real snippet".to_string(),
            "https://real.example/".to_string()
        )]
    );
}

/// The in-tree `web_search` is the contract a plugin's alias is published
/// from: the same name, description, schema, range and flags, so the model
/// sees no difference between them.
#[test]
fn the_tool_is_the_web_search_contract() {
    use capabilities_core::{CanonicalTool, Capability};
    let tools = WebSearchDdgCapability::default().tools();
    let search = tools
        .iter()
        .find(|tool| tool.def.name == "web_search")
        .unwrap();
    let contract = CanonicalTool::WebSearch.tool_def();
    assert_eq!(search.def.description, contract.description);
    assert_eq!(search.def.parameters, contract.parameters);
    assert_eq!(search.def.deferred, contract.deferred);
    assert_eq!(search.def.display, contract.display);
    assert!(search.read_only && search.external_content);
}
