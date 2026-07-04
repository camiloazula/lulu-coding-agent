use base64::Engine as _;
use model::Part;
use regex::Regex;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// Hard ceiling on a single attached image's on-disk size. Larger files are
/// left as a text breadcrumb rather than base64-inlined — multi-MB base64
/// blows the prompt budget and providers reject oversized images anyway.
/// (Downscaling/recompression to fit a pixel budget is a deliberate follow-up.)
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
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

fn unescape(raw: &str) -> String {
    let s = raw.replace("\\ ", " ");
    if let Some(stripped) = s.strip_prefix('~') {
        let home = dirs_next::home_dir().unwrap_or_else(|| PathBuf::from("."));
        format!("{}{}", home.display(), stripped)
    } else {
        s
    }
}

fn list_dir(full_path: &Path) -> String {
    let Ok(mut entries) = std::fs::read_dir(full_path) else {
        return "(unreadable)".into();
    };
    let mut names: Vec<String> = Vec::new();
    while let Some(Ok(e)) = entries.next() {
        let name = e.file_name().to_string_lossy().to_string();
        if SKIP_DIRS.contains(&name.as_str()) || name.starts_with('.') {
            continue;
        }
        let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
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

    let file = std::fs::File::open(path).ok()?;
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

fn resolve_image_path(raw: &str, cwd: &Path) -> Option<PathBuf> {
    for candidate in [unescape(raw), raw.to_string()] {
        let p: PathBuf = if candidate.starts_with('/') || candidate.starts_with('~') {
            PathBuf::from(&candidate)
        } else {
            cwd.join(&candidate)
        };
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Map a (lowercased) image extension to its MIME media type. `None` for
/// anything not in [`IMAGE_EXTS`].
fn image_media_type(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Read an image file and encode it as a [`Part::Image`] (base64), ready for a
/// vision-capable provider. Returns `None` (so the caller leaves a text
/// breadcrumb instead) when the extension isn't a known image type, the file is
/// over [`MAX_IMAGE_BYTES`], or it can't be read.
fn load_image_part(path: &Path) -> Option<Part> {
    let ext = path.extension().and_then(|e| e.to_str())?.to_lowercase();
    let media_type = image_media_type(&ext)?;
    let len = std::fs::metadata(path).ok()?.len();
    if len > MAX_IMAGE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    // Re-check post-read: metadata can lie (races, special files).
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return None;
    }
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Some(Part::Image {
        media_type: media_type.to_string(),
        data: data.into(),
    })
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
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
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
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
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
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(r#"['"]((?:file://)?~?/[^'"]+\.(?:png|jpg|jpeg|gif|webp))['"]"#).unwrap()
    })
}

pub fn expand_at_refs(text: &str, cwd: &Path) -> (String, Vec<Part>) {
    // Interior mutability so the replace_all closures (run sequentially) can
    // collect into one image list without threading a &mut through `Replacer`.
    let images = RefCell::new(Vec::new());

    let mut result = text.to_string();

    // Replace quote-wrapped image paths first (their inner spaces would defeat
    // the whitespace-bounded `bare_img_re`).
    result = quoted_img_re()
        .replace_all(&result, |caps: &regex::Captures| {
            let raw = caps.get(1).map_or("", |m| m.as_str());
            if let Some(p) = resolve_image_path(raw, cwd) {
                if let Some(part) = load_image_part(&p) {
                    images.borrow_mut().push(part);
                    return image_marker(&p);
                }
                return format!("[image too large to attach: {}]", p.display());
            }
            caps[0].to_string()
        })
        .to_string();

    // Replace bare absolute image paths
    result = bare_img_re()
        .replace_all(&result, |caps: &regex::Captures| {
            let raw = caps.get(3).map_or("", |m| m.as_str());
            let lead = caps.get(1).map_or("", |m| m.as_str());
            let trail = caps.get(4).map_or("", |m| m.as_str());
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
            caps[0].to_string()
        })
        .to_string();

    // Replace @refs
    result = at_re()
        .replace_all(&result, |caps: &regex::Captures| {
            let raw = &caps[1];
            let unescaped = unescape(raw);
            let full: PathBuf = if unescaped.starts_with('/') {
                PathBuf::from(&unescaped)
            } else {
                cwd.join(&unescaped)
            };

            if !full.exists() {
                return caps[0].to_string();
            }

            if full.is_file() {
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
                    None => caps[0].to_string(),
                }
            } else if full.is_dir() {
                let listing = list_dir(&full);
                format!("\n[folder: {unescaped}/]\n{listing}")
            } else {
                caps[0].to_string()
            }
        })
        .to_string();

    (result, images.into_inner())
}

/// If `s` is a single dropped/pasted image-file path, load it as a
/// [`Part::Image`] for the composer's attachment model. Returns
/// `(display_name, part)`; `None` when `s` is not a lone existing image file
/// (so the caller treats the paste as ordinary text).
///
/// Unlike [`expand_at_refs`], this treats the WHOLE trimmed input as one path,
/// so it accepts every form a terminal uses to deliver a dragged file — bare,
/// backslash-escaped (`My\ Shot.png`), quote-wrapped (`'My Shot.png'`),
/// `file://`-prefixed, or even literal spaces — without any regex tokenizing.
/// A paste that mixes text and a path resolves to a non-file and returns
/// `None`, falling back to the in-text `@path`/bare-path detection.
pub fn load_dropped_image(s: &str, cwd: &Path) -> Option<(String, Part)> {
    let t = s.trim();
    // Strip one layer of matching surrounding quotes (some terminals quote a
    // dragged path whose name has spaces instead of backslash-escaping it).
    let t = match (t.chars().next(), t.chars().last()) {
        (Some('\''), Some('\'')) | (Some('"'), Some('"')) if t.len() >= 2 => &t[1..t.len() - 1],
        _ => t,
    };
    // `resolve_image_path` handles `\ ` un-escaping, `~`, and cwd-join, but not
    // a `file://` scheme — strip it here.
    let t = t.strip_prefix("file://").unwrap_or(t);
    let p = resolve_image_path(t, cwd)?;
    let part = load_image_part(&p)?;
    let name = p
        .file_name()
        .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into());
    Some((name, part))
}

#[cfg(test)]
mod tests {
    // `Engine` (for `.encode`) comes in via the glob.
    use super::*;

    fn write_tmp(name: &str, bytes: &[u8]) -> PathBuf {
        let p = std::env::temp_dir().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn bare_image_path_becomes_image_part_with_marker() {
        let p = write_tmp("lulu-atx-bare.png", b"\x89PNG-fake-bytes");
        let cwd = std::env::temp_dir();
        let input = format!("look at {} please", p.display());
        let (text, images) = expand_at_refs(&input, &cwd);
        let _ = std::fs::remove_file(&p);

        assert_eq!(images.len(), 1);
        let Part::Image { media_type, data } = &images[0] else {
            panic!("expected an image part");
        };
        assert_eq!(media_type, "image/png");
        assert_eq!(
            data.as_ref(),
            base64::engine::general_purpose::STANDARD
                .encode(b"\x89PNG-fake-bytes")
                .as_str()
        );
        // The raw path is replaced by a short breadcrumb; the bytes ride along.
        assert!(text.contains("[image: lulu-atx-bare.png]"), "text: {text}");
        assert!(!text.contains(&p.display().to_string()));
    }

    #[test]
    fn bare_dropped_path_with_escaped_spaces_attaches() {
        // macOS drag-drop delivers a screenshot path with spaces backslash-
        // escaped and NO leading `@`, e.g.
        //   /var/.../Screenshot\ 2026-06-30\ at\ 00.52.28.png describe the image
        let p = write_tmp("lulu atx spaced shot.png", b"shot-bytes");
        let cwd = std::env::temp_dir();
        let escaped = p.display().to_string().replace(' ', "\\ ");
        let input = format!("{escaped} describe the image");
        let (text, images) = expand_at_refs(&input, &cwd);
        let _ = std::fs::remove_file(&p);

        assert_eq!(
            images.len(),
            1,
            "escaped-space bare path must attach; text: {text}"
        );
        assert!(matches!(&images[0], Part::Image { media_type, .. } if media_type == "image/png"));
        // The trailing prompt text survives.
        assert!(text.contains("describe the image"), "text: {text}");
    }

    #[test]
    fn quoted_path_with_spaces_attaches() {
        // Some terminals wrap a dragged path in quotes instead of escaping
        // spaces. Both single- and double-quoted forms must attach.
        let p = write_tmp("lulu atx quoted shot.png", b"shot-bytes");
        let cwd = std::env::temp_dir();

        let (t1, imgs1) = expand_at_refs(&format!("'{}' describe it", p.display()), &cwd);
        let (_t2, imgs2) = expand_at_refs(&format!("\"{}\"", p.display()), &cwd);
        let _ = std::fs::remove_file(&p);

        assert_eq!(
            imgs1.len(),
            1,
            "single-quoted path should attach; text: {t1}"
        );
        assert_eq!(imgs2.len(), 1, "double-quoted path should attach");
        assert!(matches!(&imgs1[0], Part::Image { media_type, .. } if media_type == "image/png"));
        assert!(t1.contains("describe it"), "trailing text survives: {t1}");
    }

    #[test]
    fn at_mention_image_becomes_image_part() {
        let p = write_tmp("lulu-atx-mention.jpg", b"jpeg-bytes");
        let (text, images) = expand_at_refs("see @lulu-atx-mention.jpg", &std::env::temp_dir());
        let _ = std::fs::remove_file(&p);

        assert_eq!(images.len(), 1);
        assert!(matches!(&images[0], Part::Image { media_type, .. } if media_type == "image/jpeg"));
        assert!(
            text.contains("[image: lulu-atx-mention.jpg]"),
            "text: {text}"
        );
    }

    #[test]
    fn absolute_at_path_image_is_attached() {
        // The user's exact flow: `@/abs/path/screenshot.png` typed in the TUI.
        let p = write_tmp("lulu-atx-abs.png", b"shot-bytes");
        // cwd is irrelevant for an absolute @path; pass a bogus one to prove it.
        let input = format!("what is in @{} ?", p.display());
        let (text, images) = expand_at_refs(&input, Path::new("/nonexistent/cwd"));
        let _ = std::fs::remove_file(&p);

        assert_eq!(images.len(), 1, "absolute @image path must attach");
        assert!(matches!(&images[0], Part::Image { media_type, .. } if media_type == "image/png"));
        assert!(text.contains("[image: lulu-atx-abs.png]"), "text: {text}");
    }

    #[test]
    fn oversized_image_is_a_breadcrumb_not_attached() {
        let big = vec![0u8; MAX_IMAGE_BYTES as usize + 16];
        let p = write_tmp("lulu-atx-big.png", &big);
        let cwd = std::env::temp_dir();
        let (text, images) = expand_at_refs(&format!("{} ", p.display()), &cwd);
        let _ = std::fs::remove_file(&p);

        assert!(images.is_empty(), "oversized image must not be inlined");
        assert!(text.contains("too large to attach"), "text: {text}");
    }

    #[test]
    fn plain_text_yields_no_images_and_is_unchanged() {
        let (text, images) = expand_at_refs("just some text, no refs", &std::env::temp_dir());
        assert_eq!(text, "just some text, no refs");
        assert!(images.is_empty());
    }

    // ── load_dropped_image (composer attachment model) ──────────────────────

    fn is_png_named(out: Option<(String, Part)>, expect_name: &str) -> bool {
        matches!(out, Some((name, Part::Image { media_type, .. }))
            if name == expect_name && media_type == "image/png")
    }

    #[test]
    fn load_dropped_image_accepts_every_terminal_form() {
        // One file whose name has spaces, referenced the many ways terminals
        // deliver a dragged path.
        let p = write_tmp("lulu dropped shot.png", b"png-bytes");
        let abs = p.display().to_string(); // literal spaces
        let cwd = std::env::temp_dir();

        // literal spaces (whole paste is the path)
        assert!(is_png_named(
            load_dropped_image(&abs, &cwd),
            "lulu dropped shot.png"
        ));
        // backslash-escaped spaces
        let escaped = abs.replace(' ', "\\ ");
        assert!(is_png_named(
            load_dropped_image(&escaped, &cwd),
            "lulu dropped shot.png"
        ));
        // single- and double-quoted
        assert!(is_png_named(
            load_dropped_image(&format!("'{abs}'"), &cwd),
            "lulu dropped shot.png"
        ));
        assert!(is_png_named(
            load_dropped_image(&format!("\"{abs}\""), &cwd),
            "lulu dropped shot.png"
        ));
        // file:// scheme
        assert!(is_png_named(
            load_dropped_image(&format!("file://{abs}"), &cwd),
            "lulu dropped shot.png"
        ));
        // trailing whitespace (terminals often append a space on drop)
        assert!(is_png_named(
            load_dropped_image(&format!("{escaped} "), &cwd),
            "lulu dropped shot.png"
        ));

        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn load_dropped_image_rejects_non_lone_paths() {
        let p = write_tmp("lulu-drop-reject.png", b"png-bytes");
        let cwd = std::env::temp_dir();
        let abs = p.display().to_string();

        // text + path is not a lone file → None (falls back to in-text regex)
        assert!(load_dropped_image(&format!("describe {abs}"), &cwd).is_none());
        // nonexistent file → None
        assert!(load_dropped_image("/definitely/not/here-xyz.png", &cwd).is_none());
        // non-image extension → None
        let txt = write_tmp("lulu-drop-reject.txt", b"hi");
        assert!(load_dropped_image(&txt.display().to_string(), &cwd).is_none());

        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&txt);
    }
}
