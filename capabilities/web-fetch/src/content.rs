use std::sync::OnceLock;

use regex::Regex;

use super::fetch::{FetchError, DEFAULT_MAX_CHARS};

/// Dispatch on content-type, format the body, and cap it. Returns the
/// formatted content and a `truncated` flag (true when the cap fired). The flag
/// is what the typed envelope surfaces — the body itself is no longer suffixed
/// with a prose truncation marker.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn dispatch(content_type: &str, bytes: &[u8]) -> Result<(String, bool), FetchError> {
    let raw_text = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            return Err(FetchError::UnsupportedContentType(format!(
                "{content_type} (non-utf8 body)"
            )))
        }
    };

    let formatted = if content_type.contains("html") {
        html_to_markdown(&raw_text)
    } else if content_type.contains("json") {
        format!("```json\n{}\n```", raw_text.trim())
    } else if content_type.contains("markdown") || content_type.starts_with("text/") {
        raw_text
    } else {
        return Err(FetchError::UnsupportedContentType(content_type.to_string()));
    };

    Ok(cap_and_clean(&formatted))
}

fn html_to_markdown(html: &str) -> String {
    // htmd handles the HTML-to-markdown conversion; we layer a pre-pass
    // to drop <script>/<style> blocks because their contents are model noise.
    let cleaned = strip_blocks(html);
    htmd::convert(&cleaned).unwrap_or(cleaned)
}

/// Drop `<script>`/`<style>` blocks before markdown conversion. Both regexes
/// are compiled once per process (`OnceLock`) rather than rebuilt on every
/// fetch — greedy `(?is)<tag …>…</tag>` matches across newlines. Conservative:
/// won't handle nested same-tag, but those don't exist in real HTML for
/// script/style.
pub(super) fn strip_blocks(html: &str) -> String {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static STYLE: OnceLock<Regex> = OnceLock::new();
    #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
    let script = SCRIPT.get_or_init(|| Regex::new(r"(?is)<script[^>]*>.*?</script>").unwrap());
    #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
    let style = STYLE.get_or_init(|| Regex::new(r"(?is)<style[^>]*>.*?</style>").unwrap());
    let out = script.replace_all(html, "");
    style.replace_all(&out, "").into_owned()
}

/// Collapse excess newlines and cap the content at [`DEFAULT_MAX_CHARS`].
/// Returns `(content, truncated)` — truncation is now reported via the typed
/// flag in the envelope, so the body carries no prose suffix.
pub(super) fn cap_and_clean(text: &str) -> (String, bool) {
    // Collapse runs of 3+ newlines down to 2 (markdown paragraph break).
    static WS: OnceLock<Regex> = OnceLock::new();
    let re = WS.get_or_init(|| {
        #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(r"\n{3,}").unwrap()
    });
    let collapsed = re.replace_all(text, "\n\n").into_owned();

    if collapsed.chars().count() <= DEFAULT_MAX_CHARS {
        return (collapsed, false);
    }
    let head: String = collapsed.chars().take(DEFAULT_MAX_CHARS).collect();
    (head, true)
}
