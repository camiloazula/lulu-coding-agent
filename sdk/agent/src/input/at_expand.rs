use capabilities_core::attach::{load_image_part, resolve_image_path, unescape, IMAGE_EXTS};
use model::Part;
use regex::Regex;
use std::cell::RefCell;
use std::path::Path;
use std::sync::OnceLock;

const DIR_LISTING_LIMIT: usize = 200;
/// Per-`@file` inclusion ceiling. A single mention shouldn't be able to
/// pour an arbitrarily large file into the prompt (memory + token blowup),
/// so we read at most this many bytes and flag truncation.
const MAX_FILE_BYTES: usize = 256 * 1024;
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "__pycache__",
    ".venv",
    "target",
    ".mypy_cache",
    ".pytest_cache",
    "dist",
    "build",
    ".next",
    ".nuxt",
];

fn list_dir(full_path: &Path) -> String {
    let options = capabilities_core::workspace_fs::WalkOptions {
        max_depth: Some(1),
        max_entries: Some(DIR_LISTING_LIMIT + 1),
        standard_filters: false,
        include_hidden: false,
        skip_names: SKIP_DIRS.iter().map(|name| (*name).to_string()).collect(),
        enter_worktrees: true,
        ..capabilities_core::workspace_fs::WalkOptions::default()
    };
    let Ok(entries) = capabilities_core::workspace_fs::walk_nofollow(full_path, &options) else {
        return "(unreadable)".into();
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        if entry.relative.as_os_str().is_empty() {
            continue;
        }
        let name = entry
            .path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let is_dir = entry.kind == capabilities_core::workspace_fs::WalkEntryKind::Directory;
        names.push(if is_dir {
            format!("- {name}/")
        } else {
            format!("- {name}")
        });
        if names.len() >= DIR_LISTING_LIMIT {
            names.push(format!("- … ({DIR_LISTING_LIMIT}+ entries truncated)"));
            break;
        }
    }
    names.sort();
    if names.is_empty() {
        "(empty)".into()
    } else {
        names.join("\n")
    }
}

/// Read at most [`MAX_FILE_BYTES`] of `path` as UTF-8. Returns the text and
/// whether it was truncated. Non-UTF-8 (binary) files yield `None` so the
/// caller leaves the mention untouched, matching the old `read_to_string`
/// behavior; a UTF-8 file cut mid-character at the cap is trimmed back to
/// the last valid boundary rather than dropped.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn read_capped(path: &Path) -> Option<(String, bool)> {
    use std::io::Read;

    let file =
        capabilities_core::workspace_fs::open_nofollow(path, true, false, false, false).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    let truncated = buf.len() > MAX_FILE_BYTES;
    if truncated {
        buf.truncate(MAX_FILE_BYTES);
    }
    match String::from_utf8(buf) {
        Ok(s) => Some((s, truncated)),
        Err(e) => {
            let valid = e.utf8_error().valid_up_to();
            // Genuinely binary content (nothing valid from the start) — skip.
            if valid == 0 {
                return None;
            }
            let mut bytes = e.into_bytes();
            bytes.truncate(valid);
            // `bytes` is now exactly the valid-UTF-8 prefix.
            Some((String::from_utf8(bytes).unwrap_or_default(), true))
        }
    }
}

/// Short, human-readable breadcrumb left in the prompt text where an image was
/// inlined, so the model has a textual handle ("the screenshot.png you sent")
/// for the [`Part::Image`] carried alongside.
fn image_marker(path: &Path) -> String {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    format!(" [image: {name}] ")
}

/// Expand `@file`/`@dir` mentions and bare absolute image paths in `text`.
/// Returns the expanded text plus any images that were inlined as
/// [`Part::Image`] (base64). Image references are replaced in the text by a
/// short [`image_marker`] breadcrumb and the real bytes are returned out-of-band
/// so a vision-capable model receives the pixels, not a useless path string.
/// `@file`/`@dir` mention pattern. Compiled once per process — this runs on
/// every user message, so rebuilding the (compile-time-constant) regex per call
/// is pure waste. Mirrors the `OnceLock` caching in `stream_filter`.
fn at_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(r"@((?:[^\s\\]|\\.)+)").unwrap()
    })
}

/// Bare absolute image path. A path char is a backslash-escaped space (`\ `,
/// how terminals deliver a dragged file whose name has spaces — e.g. macOS
/// screenshots) or any non-space/non-quote char. The escape alternative is
/// listed first so `\ ` is consumed as a unit instead of the `\` being eaten by
/// the char class. `resolve_image_path` un-escapes before resolving.
fn bare_img_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(r#"(^|\s)((?:file://)?(~?/(?:\\ |[^\s'"])+\.(?:png|jpg|jpeg|gif|webp)))(\s|$)"#)
            .unwrap()
    })
}

/// A quote-wrapped image path, how some terminals deliver a dragged file whose
/// name has spaces (instead of backslash-escaping). Spaces are allowed inside
/// the quotes (`[^'"]`); the captured group is the inner path without the
/// quotes. Doesn't overlap `bare_img_re` (a quote isn't a `\s` boundary).
fn quoted_img_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(r#"['"]((?:file://)?~?/[^'"]+\.(?:png|jpg|jpeg|gif|webp))['"]"#).unwrap()
    })
}

/// [`expand_at_refs`] off the async runtime. The expansion does synchronous
/// disk I/O (and may read a few hundred KiB per mention), so it runs on a
/// blocking task and a slow or large file cannot stall the caller's loop. On
/// a join failure the raw text is returned unexpanded.
pub async fn expand_input(text: &str, cwd: &Path) -> (String, Vec<Part>) {
    let text = text.to_string();
    let cwd = cwd.to_path_buf();
    let fallback = text.clone();
    tokio::task::spawn_blocking(move || expand_at_refs(&text, &cwd))
        .await
        .unwrap_or((fallback, Vec::new()))
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn expand_at_refs(text: &str, cwd: &Path) -> (String, Vec<Part>) {
    // Interior mutability so the replace_all closures (run sequentially) can
    // collect into one image list without threading a &mut through `Replacer`.
    let images = RefCell::new(Vec::new());

    let mut result = text.to_string();

    // Replace quote-wrapped image paths first (their inner spaces would defeat
    // the whitespace-bounded `bare_img_re`).
    result = quoted_img_re()
        .replace_all(&result, |captures: &regex::Captures| {
            let raw = captures.get(1).map_or("", |m| m.as_str());
            if let Some(p) = resolve_image_path(raw, cwd) {
                if let Some(part) = load_image_part(&p) {
                    images.borrow_mut().push(part);
                    return image_marker(&p);
                }
                return format!("[image too large to attach: {}]", p.display());
            }
            captures[0].to_string()
        })
        .to_string();

    // Replace bare absolute image paths
    result = bare_img_re()
        .replace_all(&result, |captures: &regex::Captures| {
            let raw = captures.get(3).map_or("", |m| m.as_str());
            let lead = captures.get(1).map_or("", |m| m.as_str());
            let trail = captures.get(4).map_or("", |m| m.as_str());
            if let Some(p) = resolve_image_path(raw, cwd) {
                if let Some(part) = load_image_part(&p) {
                    images.borrow_mut().push(part);
                    return format!("{lead}{}{trail}", image_marker(&p));
                }
                return format!(
                    "{lead} [image too large to attach: {}] {trail}",
                    p.display()
                );
            }
            captures[0].to_string()
        })
        .to_string();

    // Replace @refs
    result = at_re()
        .replace_all(&result, |captures: &regex::Captures| {
            let raw = &captures[1];
            let unescaped = unescape(raw);
            let mention = Path::new(&unescaped);
            let full = if mention.is_absolute() {
                mention.to_path_buf()
            } else {
                let Ok(resolved) = capabilities_core::workspace_fs::resolve_existing(
                    &[cwd.to_path_buf()],
                    Some(mention),
                ) else {
                    return captures[0].to_string();
                };
                resolved.path
            };
            let Ok(metadata) =
                capabilities_core::workspace_fs::metadata_nofollow(&full, "@ mention")
            else {
                return captures[0].to_string();
            };

            if metadata.is_file() {
                let ext = full
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if IMAGE_EXTS.contains(&ext.as_str()) {
                    if let Some(part) = load_image_part(&full) {
                        images.borrow_mut().push(part);
                        return image_marker(&full);
                    }
                    return format!("[image too large to attach: {}]", full.display());
                }
                match read_capped(&full) {
                    Some((content, truncated)) => {
                        let lang = if ext.is_empty() {
                            "text".to_string()
                        } else {
                            ext
                        };
                        let note = if truncated {
                            format!("\n… (truncated at {} KiB)", MAX_FILE_BYTES / 1024)
                        } else {
                            String::new()
                        };
                        format!("\n[file: {unescaped}]\n```{lang}\n{content}{note}\n```")
                    }
                    None => captures[0].to_string(),
                }
            } else if metadata.is_dir() {
                let listing = list_dir(&full);
                format!("\n[folder: {unescaped}/]\n{listing}")
            } else {
                captures[0].to_string()
            }
        })
        .to_string();

    (result, images.into_inner())
}

#[cfg(test)]
mod tests;
