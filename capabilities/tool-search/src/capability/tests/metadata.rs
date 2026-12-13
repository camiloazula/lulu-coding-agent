//! The tools' metadata, and the short description a tool is named with.

use super::*;

#[test]
fn tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&ToolSearchCapability.tools()).unwrap();
    capabilities_core::check_tool_display(&ToolSearchCapability.tools()).unwrap();
}

#[test]
fn short_desc_takes_first_sentence_and_caps() {
    assert_eq!(short_desc("Fetch a URL. Then more."), "Fetch a URL");
    let long = "x".repeat(150);
    assert!(short_desc(&long).chars().count() <= 101); // 100 + ellipsis

    // A cut falls between words, never inside one.
    let words = "Fetch a URL and return its content as markdown (HTML), a fenced code block (JSON), or text (plain/markdown)";
    let cut = short_desc(words);
    assert!(cut.ends_with('…'), "{cut}");
    assert!(
        words.starts_with(cut.trim_end_matches('…')),
        "a prefix of the text: {cut}"
    );
    let kept = cut.trim_end_matches('…');
    assert!(
        words[kept.len()..].starts_with(' '),
        "ends at a word boundary: {cut}"
    );
}
