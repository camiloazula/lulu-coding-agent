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
pub(crate) fn prompt_to_input(blocks: &[ContentBlock]) -> (String, Vec<Part>) {
    let mut text = String::new();
    let mut images = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text(text_block) => push_line(&mut text, &text_block.text),
            ContentBlock::Image(img) => images.push(Part::Image {
                media_type: img.mime_type.clone(),
                data: img.data.clone().into(),
            }),
            ContentBlock::ResourceLink(link) => match file_path_of(&link.uri) {
                Some(path) => push_line(&mut text, &mention(&path)),
                None => push_line(
                    &mut text,
                    &format!("[resource: {} — {}]", link.name, link.uri),
                ),
            },
            ContentBlock::Resource(embedded) => match &embedded.resource {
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
fn file_path_of(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    // `file:///abs/path` and `file://localhost/abs/path` both name a local
    // file; anything else is a remote host lulu cannot read.
    let path = if let Some(path) = rest.strip_prefix('/') {
        format!("/{path}")
    } else {
        rest.strip_prefix("localhost/")
            .map(|path| format!("/{path}"))?
    };
    Some(local_path(percent_decode(&path)))
}

/// A URI's decoded path as the file system reads it: on Windows the `/`
/// before a drive letter is the URI's (`file:///C:/src` names `C:/src`), and
/// some editors encode the drive's colon.
fn local_path(mut path: String) -> String {
    let bytes = path.as_bytes();
    if cfg!(windows)
        && bytes.len() > 2
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        path.remove(0);
    }
    path
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // Two hex digits, which are one byte each, so the slice of `text` is
        // on character boundaries; `from_str_radix` alone would take `+5`.
        let escape = bytes[i] == b'%'
            && (bytes.get(i + 1..i + 3)).is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit));
        if escape {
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

fn push_line(buf: &mut String, line: &str) {
    if line.is_empty() {
        return;
    }
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(line);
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
pub(crate) fn tool_result_summary(result: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(result) {
        if let Some(error) = parsed.get("error").and_then(serde_json::Value::as_str) {
            return error.to_string();
        }
        if let Some(summary) = parsed.get("summary").and_then(serde_json::Value::as_str) {
            return summary.to_string();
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
mod tests;
