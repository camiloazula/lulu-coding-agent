use super::*;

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
    assert_eq!(cap.result_limit.resolve(None, MAX_RESULTS), 13);
    assert_eq!(cap.result_limit.resolve(Some(3), MAX_RESULTS), 3);
}

#[test]
fn setting_metadata_drives_defaults_without_configuring_a_limit() {
    let cap = WebSearchDdgCapability::default();
    assert_eq!(cap.settings()[0].key(), CONFIG_MAX_RESULTS);
    assert_eq!(
        cap.default_config()[CONFIG_MAX_RESULTS],
        serde_json::json!("")
    );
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
