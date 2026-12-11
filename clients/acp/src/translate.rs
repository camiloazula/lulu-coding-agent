//! Pure translation between ACP wire types and lulu's agent types. No I/O,
//! no agent handles — just value mapping, so it is unit-testable in isolation.

use agent::capabilities_core::ToolIdentity;
use agent::Part;
use agent_client_protocol::schema::v1::{ContentBlock, EmbeddedResourceResource, ToolKind};

/// Turn an ACP prompt (a list of content blocks) into lulu's `(text, images)`
/// input for `AgentOp::Chat`. Text blocks concatenate; image blocks become
/// `Part::Image`; a file the editor mentions becomes the `@path` reference
/// lulu expands itself (Zed sends an `@file` mention as a resource block
/// whose text is empty, so the path is all there is to pass on), and a
/// resource that does carry text is passed on under its path, so the model
/// knows which file it is reading. Audio is dropped (lulu has no audio path
/// and does not advertise the `audio` prompt capability).
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn prompt_to_input(blocks: &[ContentBlock]) -> (String, Vec<Part>) {
    let mut text = String::new();
    let mut images = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text(t) => push_line(&mut text, &t.text),
            ContentBlock::Image(img) => images.push(Part::Image {
                media_type: img.mime_type.clone(),
                data: img.data.clone().into(),
            }),
            ContentBlock::ResourceLink(r) => match file_path_of(&r.uri) {
                Some(path) => push_line(&mut text, &mention(&path)),
                None => push_line(&mut text, &format!("[resource: {} — {}]", r.name, r.uri)),
            },
            ContentBlock::Resource(r) => match &r.resource {
                EmbeddedResourceResource::TextResourceContents(tr) => {
                    match (file_path_of(&tr.uri), tr.text.is_empty()) {
                        (Some(path), true) => push_line(&mut text, &mention(&path)),
                        (Some(path), false) => push_line(
                            &mut text,
                            &format!("`{path}`:\n```\n{}\n```", tr.text.trim_end()),
                        ),
                        (None, true) => push_line(&mut text, &format!("[resource: {}]", tr.uri)),
                        (None, false) => push_line(&mut text, &tr.text),
                    }
                }
                EmbeddedResourceResource::BlobResourceContents(br) => {
                    push_line(&mut text, &format!("[resource: {}]", br.uri));
                }
                _ => {}
            },
            _ => {}
        }
    }
    (text, images)
}

/// The local path a `file://` URI names, percent-decoded; `None` for any
/// other scheme.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn file_path_of(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    // `file:///abs/path` and `file://localhost/abs/path` both name a local
    // file; anything else is a remote host lulu cannot read.
    let path = if let Some(path) = rest.strip_prefix('/') {
        format!("/{path}")
    } else {
        rest.strip_prefix("localhost/").map(|p| format!("/{p}"))?
    };
    Some(percent_decode(&path))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&text[i + 1..i + 3], 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `@path` form lulu's own expansion reads: a space in the path is
/// escaped the way a terminal delivers a dragged file.
fn mention(path: &str) -> String {
    format!("@{}", path.replace(' ', "\\ "))
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn push_line(buf: &mut String, s: &str) {
    if s.is_empty() {
        return;
    }
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(s);
}

/// Map a lulu tool name to the ACP `ToolKind` UI hint. Unknown tools fall to
/// `Other`.
#[must_use]
pub(crate) fn tool_kind(name: &str) -> ToolKind {
    match ToolIdentity::parse(name) {
        Some(ToolIdentity::Read) => ToolKind::Read,
        Some(ToolIdentity::Write | ToolIdentity::Edit) => ToolKind::Edit,
        Some(ToolIdentity::Bash) => ToolKind::Execute,
        Some(
            ToolIdentity::TextSearch
            | ToolIdentity::AstSearch
            | ToolIdentity::RepoMap
            | ToolIdentity::DetectLanguages,
        ) => ToolKind::Search,
        Some(ToolIdentity::WebSearch | ToolIdentity::WebFetch) => ToolKind::Fetch,
        None if name == "describe_image" => ToolKind::Read,
        Some(ToolIdentity::UseSkill | ToolIdentity::Wait | ToolIdentity::Stop) | None => {
            ToolKind::Other
        }
    }
}

/// A short human-readable line from a tool result envelope, the content of
/// a settled step that has neither a diff nor a failure's rows
/// (`step::settled`): the `error` on failure, else the `summary`, else a
/// bounded prefix of the raw body. The raw-body fallback is capped, with a trailing `…`
/// when cut so the editor shows the text was truncated rather than a silent wall.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn tool_result_summary(result: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(result) {
        if let Some(e) = v.get("error").and_then(serde_json::Value::as_str) {
            return e.to_string();
        }
        if let Some(s) = v.get("summary").and_then(serde_json::Value::as_str) {
            return s.to_string();
        }
    }
    const MAX: usize = 500;
    let mut chars = result.chars();
    let head: String = chars.by_ref().take(MAX).collect();
    // Same iterator: if a char remains past the cap, the body was truncated.
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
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
        use agent_client_protocol::schema::v1::{
            EmbeddedResource, ResourceLink, TextResourceContents,
        };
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
}
