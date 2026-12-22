//! Translating ACP blocks: text and images, mentioned files, tool kinds, raw bodies.

use super::*;
use agent_client_protocol::schema::v1::{ImageContent, TextContent};

#[test]
fn text_and_image_blocks_split_into_input() {
    let blocks = vec![
        ContentBlock::Text(TextContent::new("hello".to_string())),
        ContentBlock::Image(ImageContent::new(
            "BASE64".to_string(),
            "image/png".to_string(),
        )),
        ContentBlock::Text(TextContent::new("world".to_string())),
    ];
    let (text, images) = prompt_to_input(&blocks);
    assert_eq!(text, "hello\nworld");
    assert_eq!(images.len(), 1);
    let Part::Image { media_type, data } = &images[0] else {
        panic!("expected an image part");
    };
    assert_eq!(media_type, "image/png");
    assert_eq!(data.as_ref(), "BASE64");
}

/// Zed sends an `@file` mention as a resource block with an empty text
/// and a `file://` URI; the model must get the path, not nothing.
#[test]
fn a_mentioned_file_becomes_an_at_reference() {
    use agent_client_protocol::schema::v1::{EmbeddedResource, ResourceLink, TextResourceContents};
    let blocks = vec![
        ContentBlock::Resource(EmbeddedResource::new(
            EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
                String::new(),
                "file:///Users/me/proj/src/lib%20two.rs".to_string(),
            )),
        )),
        ContentBlock::Text(TextContent::new(" explain".to_string())),
    ];
    let (text, _) = prompt_to_input(&blocks);
    assert_eq!(text, "@/Users/me/proj/src/lib\\ two.rs\n explain");

    let with_text = vec![ContentBlock::Resource(EmbeddedResource::new(
        EmbeddedResourceResource::TextResourceContents(TextResourceContents::new(
            "fn main() {}\n".to_string(),
            "file:///proj/main.rs".to_string(),
        )),
    ))];
    let (text, _) = prompt_to_input(&with_text);
    assert_eq!(text, "`/proj/main.rs`:\n```\nfn main() {}\n```");

    let link = vec![ContentBlock::ResourceLink(ResourceLink::new(
        "notes".to_string(),
        "https://example.com/notes".to_string(),
    ))];
    let (text, _) = prompt_to_input(&link);
    assert_eq!(text, "[resource: notes — https://example.com/notes]");
    assert_eq!(
        file_path_of("file://localhost/a/b.rs").as_deref(),
        Some("/a/b.rs")
    );
    assert_eq!(file_path_of("https://x/y"), None);
}

#[test]
fn a_drive_letters_uri_names_the_drive_on_windows() {
    // Elsewhere `/C:` is a folder of that name.
    let wanted = if cfg!(windows) {
        "C:/src/a b.rs"
    } else {
        "/C:/src/a b.rs"
    };
    for uri in [
        "file:///C:/src/a%20b.rs",
        "file:///C%3A/src/a%20b.rs",
        "file://localhost/C:/src/a%20b.rs",
    ] {
        assert_eq!(file_path_of(uri).as_deref(), Some(wanted), "{uri}");
    }
}

/// A `%` that two hex digits do not follow is kept: before a character of
/// more than one byte, before a sign, and at the end.
#[test]
fn a_percent_that_is_no_escape_is_kept() {
    for path in ["/a/100%é.rs", "/a/%€", "/a/%+5", "/a/%4", "/a/%"] {
        assert_eq!(
            file_path_of(&format!("file://{path}")).as_deref(),
            Some(path)
        );
    }
}

#[test]
fn tool_kinds_map() {
    assert!(matches!(tool_kind("read"), ToolKind::Read));
    assert!(matches!(tool_kind("bash"), ToolKind::Execute));
    assert!(matches!(tool_kind("web_search"), ToolKind::Fetch));
    assert!(matches!(tool_kind("detect_languages"), ToolKind::Search));
    assert!(matches!(tool_kind("mystery"), ToolKind::Other));
    // The job's two tools are no command of their own to an editor.
    assert!(matches!(tool_kind("wait"), ToolKind::Other));
    assert!(matches!(tool_kind("stop"), ToolKind::Other));
}

#[test]
fn summary_prefers_error_then_summary_over_raw() {
    assert_eq!(
        tool_result_summary(r#"{"code":"error","error":"boom"}"#),
        "boom"
    );
    assert_eq!(tool_result_summary(r#"{"summary":"3 hits"}"#), "3 hits");
    // Non-JSON body falls back to the raw text, returned verbatim when short.
    assert_eq!(tool_result_summary("plain text"), "plain text");
}

#[test]
fn oversized_raw_body_is_marked_truncated() {
    // Not JSON → raw-body fallback; longer than the cap → trailing ellipsis.
    let long = "x".repeat(600);
    let out = tool_result_summary(&long);
    assert!(out.ends_with('…'), "truncated body must be marked");
    assert_eq!(out.chars().count(), 501, "500 chars capped + one ellipsis");
    // Exactly at the cap is NOT marked (nothing was dropped).
    let exact = "y".repeat(500);
    assert_eq!(tool_result_summary(&exact), exact);
}
