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
fn read_capped(path: &Path) -> Option<(String, bool)> {
    use std::io::Read;

    let file = capabilities_core::workspace_fs::open_read_nofollow(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    let truncated = buf.len() > MAX_FILE_BYTES;
    if truncated {
        buf.truncate(MAX_FILE_BYTES);
    }
    match String::from_utf8(buf) {
        Ok(text) => Some((text, truncated)),
        Err(error) => {
            let valid = error.utf8_error().valid_up_to();
            // Genuinely binary content (nothing valid from the start) — skip.
            if valid == 0 {
                return None;
            }
            let mut bytes = error.into_bytes();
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
        // On Windows `\` separates folders: only `\ ` is taken as one unit.
        let pattern = if cfg!(windows) {
            r"@((?:\\ |[^\s])+)"
        } else {
            r"@((?:[^\s\\]|\\.)+)"
        };
        #[expect(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(pattern).unwrap()
    })
}

/// How an absolute or home path starts in a dropped image path: `/` or `~/`,
/// and on Windows a drive (`C:\`, `C:/`) or `\` too.
const PATH_START: &str = if cfg!(windows) {
    r"(?:~?[\\/]|[A-Za-z]:[\\/])"
} else {
    r"~?/"
};

/// The scheme a dropped path may carry. A Windows one has a `/` of its own
/// before the drive (`file:///C:/…`).
const FILE_SCHEME: &str = if cfg!(windows) {
    r"(?:file:///?)?"
} else {
    r"(?:file://)?"
};

/// Bare absolute image path. A path char is a backslash-escaped space (`\ `,
/// how terminals deliver a dragged file whose name has spaces — e.g. macOS
/// screenshots) or any non-space/non-quote char. The escape alternative is
/// listed first so `\ ` is consumed as a unit instead of the `\` being eaten by
/// the char class. `resolve_image_path` un-escapes before resolving.
fn bare_img_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let pattern = format!(
            r#"(^|\s)({FILE_SCHEME}({PATH_START}(?:\\ |[^\s'"])+\.(?:png|jpg|jpeg|gif|webp)))(\s|$)"#
        );
        #[expect(clippy::unwrap_used, reason = "the pattern is made of constants")]
        Regex::new(&pattern).unwrap()
    })
}

/// A quote-wrapped image path, how some terminals deliver a dragged file whose
/// name has spaces (instead of backslash-escaping). Spaces are allowed inside
/// the quotes (`[^'"]`); the captured group is the inner path without the
/// quotes. Doesn't overlap `bare_img_re` (a quote isn't a `\s` boundary).
fn quoted_img_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let pattern =
            format!(r#"['"]({FILE_SCHEME}{PATH_START}[^'"]+\.(?:png|jpg|jpeg|gif|webp))['"]"#);
        #[expect(clippy::unwrap_used, reason = "the pattern is made of constants")]
        Regex::new(&pattern).unwrap()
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

pub fn expand_at_refs(text: &str, cwd: &Path) -> (String, Vec<Part>) {
    // Interior mutability so the replace_all closures (run sequentially) can
    // collect into one image list without threading a &mut through `Replacer`.
    let images = RefCell::new(Vec::new());

    let mut result = text.to_string();

    // Replace quote-wrapped image paths first (their inner spaces would defeat
    // the whitespace-bounded `bare_img_re`).
    result = quoted_img_re()
        .replace_all(&result, |captures: &regex::Captures| {
            let raw = captures.get(1).map_or("", |found| found.as_str());
            if let Some(image_path) = resolve_image_path(raw, cwd) {
                if let Some(part) = load_image_part(&image_path) {
                    images.borrow_mut().push(part);
                    return image_marker(&image_path);
                }
                return format!("[image too large to attach: {}]", image_path.display());
            }
            captures[0].to_string()
        })
        .to_string();

    // Replace bare absolute image paths
    result = bare_img_re()
        .replace_all(&result, |captures: &regex::Captures| {
            let raw = captures.get(3).map_or("", |found| found.as_str());
            let lead = captures.get(1).map_or("", |found| found.as_str());
            let trail = captures.get(4).map_or("", |found| found.as_str());
            if let Some(image_path) = resolve_image_path(raw, cwd) {
                if let Some(part) = load_image_part(&image_path) {
                    images.borrow_mut().push(part);
                    return format!("{lead}{}{trail}", image_marker(&image_path));
                }
                return format!(
                    "{lead} [image too large to attach: {}] {trail}",
                    image_path.display()
                );
            }
            captures[0].to_string()
        })
        .to_string();

    // Replace @refs
    result = expand_mentions(&result, cwd, &images);

    (result, images.into_inner())
}

/// `text` with each `@file` and `@dir` mention that names one replaced by
/// what it holds.
fn expand_mentions(text: &str, cwd: &Path, images: &RefCell<Vec<Part>>) -> String {
    at_re()
        .replace_all(text, |captures: &regex::Captures| {
            readings(&captures[1])
                .into_iter()
                .find_map(|(name, rest)| {
                    let expanded = expand_mention(&name, cwd, images)?;
                    Some(expanded + &expand_mentions(rest, cwd, images))
                })
                .unwrap_or_else(|| captures[0].to_string())
        })
        .into_owned()
}

/// What the text of a mention, `raw`, can name, in the order to try: each a
/// path, and the text after it that is no part of it. It is read as a mention
/// writes it (`\ ` a space). On Windows `\` separates folders before it escapes
/// anything, so the text is also read as written (`\\server\share`), and a
/// mention that ends at a folder's `\` leaves the words after the space.
fn readings(raw: &str) -> Vec<(String, &str)> {
    let mut readings = vec![(unescape(raw), "")];
    if cfg!(windows) {
        readings.push((raw.to_string(), ""));
        readings.extend(raw.rmatch_indices("\\ ").map(|(at, _)| {
            let (named, rest) = raw.split_at(at + 1);
            (unescape(named), rest)
        }));
    }
    readings
}

/// What the mention of `name` puts in the prompt: the file, the folder's
/// listing or the image's marker (the image going to `images`). `None` when it
/// names nothing that can be read.
fn expand_mention(name: &str, cwd: &Path, images: &RefCell<Vec<Part>>) -> Option<String> {
    let mention = Path::new(name);
    let full = if mention.is_absolute() {
        mention.to_path_buf()
    } else {
        capabilities_core::workspace_fs::resolve_existing(&[cwd.to_path_buf()], Some(mention))
            .ok()?
            .path
    };
    let metadata = capabilities_core::workspace_fs::metadata_nofollow(&full, "@ mention").ok()?;

    if metadata.is_dir() {
        // A Windows folder may be named with its `\`.
        let name = name.trim_end_matches(|ch| cfg!(windows) && ch == '\\');
        return Some(format!("\n[folder: {name}/]\n{}", list_dir(&full)));
    }
    if !metadata.is_file() {
        return None;
    }
    let ext = full
        .extension()
        .and_then(|error| error.to_str())
        .unwrap_or("")
        .to_lowercase();
    if IMAGE_EXTS.contains(&ext.as_str()) {
        if let Some(part) = load_image_part(&full) {
            images.borrow_mut().push(part);
            return Some(image_marker(&full));
        }
        return Some(format!("[image too large to attach: {}]", full.display()));
    }
    let (content, truncated) = read_capped(&full)?;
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
    Some(format!("\n[file: {name}]\n```{lang}\n{content}{note}\n```"))
}

#[cfg(test)]
mod tests;
