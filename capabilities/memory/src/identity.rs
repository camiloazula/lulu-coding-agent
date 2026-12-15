//! The shape of a session id.

use std::path::Path;

use chrono::Utc;
use uuid::Uuid;

/// Mint a fresh `<timestamp>-<slug>-<uuid>` session id from `cwd`'s directory
/// name. The readable prefix makes files recognizable to people while the UUID
/// keeps sessions created in the same project and second distinct, including
/// across processes. This is the single owner of the id shape.
#[must_use]
pub fn mint_session_id(cwd: &Path) -> String {
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    let name = cwd.file_name().map_or_else(
        || "session".to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    format!("{stamp}-{}-{}", slugify(&name, 24), Uuid::new_v4().simple())
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn slugify(text: &str, max_len: usize) -> String {
    let slug: String = text
        .chars()
        .map(|c| {
            // ASCII-only, matching the session-id validator: a directory name
            // such as `café` has to collapse to `-` rather than keep a
            // codepoint the id validator would later reject.
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('-').to_string();
    let mut result = String::new();
    let mut prev_dash = false;
    for c in slug.chars() {
        if c == '-' {
            if !prev_dash {
                result.push(c);
            }
            prev_dash = true;
        } else {
            result.push(c);
            prev_dash = false;
        }
    }
    if result.is_empty() {
        "session".into()
    } else {
        result.chars().take(max_len).collect()
    }
}

#[cfg(test)]
mod tests;
