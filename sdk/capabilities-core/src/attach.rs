//! Prompt/composer input attachments: turning user-supplied paths (typed
//! `@mentions`, dragged/pasted files) into image [`Part`]s, plus the shared
//! path-input handling (`~` expansion, `\ ` un-escaping, cwd-join) both the
//! agent's `@`-expansion and the CLI composer need.
//!
//! Kept here — the shared runtime substrate both frontends and the agent
//! already depend on (beside [`crate::spill`] / [`crate::workspace_fs`]) —
//! rather than in the orchestrator, so a frontend never reaches into the
//! `agent` crate for what is a pure path → [`Part::Image`] conversion.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use model::Part;

/// Image extensions recognized in `@mentions` and dropped files.
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// Hard ceiling on a single attached image's on-disk size. Larger files are
/// left as a text breadcrumb rather than base64-inlined — multi-MB base64
/// blows the prompt budget and providers reject oversized images anyway.
pub const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;

/// Write `path` the way a mention carries it, so [`unescape`] reads it back
/// whole: a space ends a mention unless it is written `\ `, a backslash is
/// written `\\`, and a leading `~` (a file named `~$plan.docx`) is the home
/// folder unless it is written `\~`.
#[must_use]
pub fn escape(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for (at, ch) in path.chars().enumerate() {
        match ch {
            ' ' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            '~' if at == 0 => out.push_str("\\~"),
            _ => out.push(ch),
        }
    }
    out
}

/// A mention's path with its escapes undone and nothing expanded: `\ ` is a
/// space, `\\` a backslash, `\~` a tilde. Any other backslash stays as it is
/// (a path dragged in from a terminal escapes more than the loader needs).
#[must_use]
pub fn unescape_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        match (ch, chars.peek()) {
            ('\\', Some(' ' | '\\' | '~')) => out.extend(chars.next()),
            _ => out.push(ch),
        }
    }
    out
}

/// Un-escape a user-supplied path fragment ([`unescape_name`]) and expand a
/// leading `~` to the home directory, unless it was written `\~`. Shared by
/// image and text path resolution.
#[must_use]
pub fn unescape(raw: &str) -> String {
    let name = unescape_name(raw);
    match (raw.starts_with('~'), name.strip_prefix('~')) {
        (true, Some(rest)) => {
            let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
            format!("{}{}", home.display(), rest)
        }
        _ => name,
    }
}

/// Resolve `raw` (possibly `\ `-escaped or `~`-prefixed) to an existing file,
/// trying the un-escaped form first, then the literal, and joining `cwd` for a
/// relative path. `None` when no candidate is an existing file.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn resolve_image_path(raw: &str, cwd: &Path) -> Option<PathBuf> {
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

/// The media type an image's leading bytes declare, or `None` when they are
/// not one of the supported formats' signatures.
///
/// Content decides the type, never the extension. Encoded images leave the
/// machine — every caller ships the bytes to a model provider — so a file that
/// merely *claims* to be an image (`credentials` copied to `shot.png`, or a
/// symlink named so) must fail here rather than pass on its name. The
/// signatures are the canonical, unambiguous ones: nothing that is a
/// credentials file, a key, or source text begins with any of them.
pub fn sniff_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Why a file could not be encoded as a [`Part::Image`].
///
/// The composer paths only need "did it load?" and use [`load_image_part`],
/// which discards this. A caller that reports the failure back to the model —
/// the `describe_image` tool — has to say *which* of the three it was, and
/// cannot re-derive it from a `None` without repeating the stat/extension
/// checks (and racing the ones done here).
#[derive(Debug)]
pub enum ImageLoadError {
    /// No extension, a non-UTF-8 one, or one outside [`IMAGE_EXTS`].
    UnsupportedType {
        /// The lowercased extension, when the path had a readable one.
        ext: Option<String>,
    },
    /// Named like an image, but the bytes carry none of the supported
    /// formats' signatures — see [`sniff_media_type`].
    NotAnImage {
        /// The lowercased extension the name claimed.
        ext: String,
    },
    /// Bytes handed over directly (a pasted clipboard image) that carry none of
    /// the supported formats' signatures.
    NotImageData,
    /// Larger than [`MAX_IMAGE_BYTES`], measured before or after the read.
    TooLarge {
        /// The observed size, in bytes.
        bytes: u64,
    },
    /// `stat` or `read` failed.
    Unreadable(std::io::Error),
}

impl std::fmt::Display for ImageLoadError {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedType { ext: Some(ext) } => write!(
                f,
                "unsupported image type `.{ext}` (supported: {})",
                IMAGE_EXTS.join(", ")
            ),
            Self::UnsupportedType { ext: None } => write!(
                f,
                "no file extension, so the image type is unknown (supported: {})",
                IMAGE_EXTS.join(", ")
            ),
            Self::NotAnImage { ext } => write!(
                f,
                "named `.{ext}` but the content is not a png, jpeg, gif, or webp image"
            ),
            Self::NotImageData => write!(f, "the data is not a png, jpeg, gif, or webp image"),
            Self::TooLarge { bytes } => write!(
                f,
                "image is {bytes} bytes, over the {MAX_IMAGE_BYTES}-byte limit"
            ),
            Self::Unreadable(e) => write!(f, "cannot read file: {e}"),
        }
    }
}

impl std::error::Error for ImageLoadError {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Unreadable(e) => Some(e),
            _ => None,
        }
    }
}

/// An image file, encoded and ready for a vision-capable provider.
#[derive(Debug, Clone)]
pub struct LoadedImage {
    /// The [`Part::Image`] to attach.
    pub part: Part,
    /// What the bytes turned out to be — the same value carried inside
    /// `part`, surfaced so a caller can report it without matching on the
    /// enum for a variant this loader never produces.
    pub media_type: &'static str,
}

/// Read an image file and encode it as a [`Part::Image`] (base64), ready for a
/// vision-capable provider, reporting *why* on failure.
///
/// The extension is only a cheap pre-read gate ("is this even claiming to be
/// an image?"); the media type comes from the bytes, so a `.jpg` that is
/// really a PNG is sent as one, and a `.png` that is really a credentials
/// file is refused.
pub fn try_load_image_part(path: &Path) -> Result<LoadedImage, ImageLoadError> {
    try_read_image(path).map(|(_, loaded)| loaded)
}

/// [`try_load_image_part`], and the bytes it read as well: a frontend that
/// draws the image (a thumbnail) reads the file once, through the same gates.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn try_read_image(path: &Path) -> Result<(Vec<u8>, LoadedImage), ImageLoadError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase);
    let ext = match ext {
        Some(ext) if IMAGE_EXTS.contains(&ext.as_str()) => ext,
        other => return Err(ImageLoadError::UnsupportedType { ext: other }),
    };
    let len = std::fs::metadata(path)
        .map_err(ImageLoadError::Unreadable)?
        .len();
    if len > MAX_IMAGE_BYTES {
        return Err(ImageLoadError::TooLarge { bytes: len });
    }
    let bytes = std::fs::read(path).map_err(ImageLoadError::Unreadable)?;
    // Re-check post-read: metadata can lie (races, special files).
    let read_len = bytes.len() as u64;
    if read_len > MAX_IMAGE_BYTES {
        return Err(ImageLoadError::TooLarge { bytes: read_len });
    }
    let Some(media_type) = sniff_media_type(&bytes) else {
        return Err(ImageLoadError::NotAnImage { ext });
    };
    let loaded = encode(&bytes, media_type);
    Ok((bytes, loaded))
}

/// `bytes`, whose signature says `media_type`, as the image part a provider takes.
fn encode(bytes: &[u8], media_type: &'static str) -> LoadedImage {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    LoadedImage {
        part: Part::Image {
            media_type: media_type.to_string(),
            data: data.into(),
        },
        media_type,
    }
}

/// Encode image bytes already in memory (a clipboard image) as a
/// [`Part::Image`], under the same size limit and signature check as a file.
pub fn try_load_image_bytes(bytes: &[u8]) -> Result<LoadedImage, ImageLoadError> {
    let len = bytes.len() as u64;
    if len > MAX_IMAGE_BYTES {
        return Err(ImageLoadError::TooLarge { bytes: len });
    }
    let Some(media_type) = sniff_media_type(bytes) else {
        return Err(ImageLoadError::NotImageData);
    };
    Ok(encode(bytes, media_type))
}

/// [`try_load_image_part`] for callers that only branch on success — the
/// composer and `@`-expansion, which leave a text breadcrumb either way.
#[must_use]
pub fn load_image_part(path: &Path) -> Option<Part> {
    try_load_image_part(path).ok().map(|loaded| loaded.part)
}

/// If `s` is a single dropped/pasted image-file path, load it as a
/// [`Part::Image`] for the composer's attachment model. Returns
/// `(display_name, part)`; `None` when `s` is not a lone existing image file
/// (so the caller treats the paste as ordinary text).
///
/// Treats the WHOLE trimmed input as one path, so it accepts every form a
/// terminal uses to deliver a dragged file — bare, backslash-escaped
/// (`My\ Shot.png`), quote-wrapped (`'My Shot.png'`), `file://`-prefixed, or
/// even literal spaces — without any regex tokenizing. A paste that mixes text
/// and a path resolves to a non-file and returns `None`, falling back to the
/// in-text `@path`/bare-path detection.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn load_dropped_image(s: &str, cwd: &Path) -> Option<(String, Part)> {
    let p = dropped_file(s, cwd)?;
    let part = load_image_part(&p)?;
    let name = p
        .file_name()
        .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into());
    Some((name, part))
}

/// The existing file a dropped/pasted string names, in every form a terminal
/// delivers one (see [`load_dropped_image`]); `None` when `s` is not a lone
/// existing file. Whether it is an image is the loader's to say.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn dropped_file(s: &str, cwd: &Path) -> Option<PathBuf> {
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
    resolve_image_path(t, cwd)
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    /// A file the loader accepts as a PNG: the real signature, then filler.
    /// Every test image carries one, because the loader now reads the bytes.
    pub(crate) const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\n-test-filler";

    /// Writes `name` into `dir`, a directory private to the calling test, so
    /// concurrent `cargo test` runs (say, in two worktrees) never share a file.
    fn write_tmp(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn is_png_named(out: Option<(String, Part)>, expect_name: &str) -> bool {
        matches!(out, Some((name, Part::Image { media_type, .. }))
                if name == expect_name && media_type == "image/png")
    }

    #[test]
    fn a_path_is_written_so_unescape_reads_it_back_whole() {
        for path in [
            "my notes/a b.md",
            "~$plan.docx",
            "~",
            "a~b",
            "dir/~tmp file",
            "back\\slash.txt",
            "back\\ slash",
            "trailing\\",
            "\\~tilde",
            "plain.rs",
        ] {
            let written = escape(path);
            assert_eq!(unescape(&written), path, "{path} written as {written}");
            assert_eq!(unescape_name(&written), path, "{path} as a name");
            assert!(
                !written.contains(|ch: char| ch.is_whitespace()) || written.contains("\\ "),
                "a bare space would end the mention: {written}"
            );
        }
        assert_eq!(escape("~$plan.docx"), "\\~$plan.docx");
    }

    #[test]
    fn a_leading_tilde_is_the_home_folder_only_when_it_is_not_escaped() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(unescape("~/notes"), format!("{}/notes", home.display()));
        assert_eq!(unescape("\\~/notes"), "~/notes");
        assert_eq!(unescape("dir/~/notes"), "dir/~/notes");
    }

    #[test]
    fn a_backslash_the_loader_does_not_need_stays() {
        assert_eq!(unescape_name("a\\(b\\)"), "a\\(b\\)");
    }

    #[test]
    fn image_bytes_load_like_a_file_and_are_refused_like_one() {
        let loaded = try_load_image_bytes(PNG_BYTES).unwrap();
        assert_eq!(loaded.media_type, "image/png");
        assert!(matches!(
            loaded.part,
            Part::Image { ref media_type, .. } if media_type == "image/png"
        ));
        assert!(matches!(
            try_load_image_bytes(b"not an image at all"),
            Err(ImageLoadError::NotImageData)
        ));
        let big = vec![0u8; (MAX_IMAGE_BYTES + 1) as usize];
        assert!(matches!(
            try_load_image_bytes(&big),
            Err(ImageLoadError::TooLarge { .. })
        ));
    }

    #[test]
    fn load_dropped_image_accepts_every_terminal_form() {
        let dir = tempfile::tempdir().unwrap();
        // One file whose name has spaces, referenced the many ways terminals
        // deliver a dragged path.
        let p = write_tmp(&dir, "lulu dropped shot.png", PNG_BYTES);
        let abs = p.display().to_string(); // literal spaces
        let cwd = dir.path();

        // literal spaces (whole paste is the path)
        assert!(is_png_named(
            load_dropped_image(&abs, cwd),
            "lulu dropped shot.png"
        ));
        // backslash-escaped spaces
        let escaped = abs.replace(' ', "\\ ");
        assert!(is_png_named(
            load_dropped_image(&escaped, cwd),
            "lulu dropped shot.png"
        ));
        // single- and double-quoted
        assert!(is_png_named(
            load_dropped_image(&format!("'{abs}'"), cwd),
            "lulu dropped shot.png"
        ));
        assert!(is_png_named(
            load_dropped_image(&format!("\"{abs}\""), cwd),
            "lulu dropped shot.png"
        ));
        // file:// scheme
        assert!(is_png_named(
            load_dropped_image(&format!("file://{abs}"), cwd),
            "lulu dropped shot.png"
        ));
        // trailing whitespace (terminals often append a space on drop)
        assert!(is_png_named(
            load_dropped_image(&format!("{escaped} "), cwd),
            "lulu dropped shot.png"
        ));
    }

    /// The ways a load can fail are distinguishable, because the
    /// `describe_image` tool reports each one differently to the model.
    #[test]
    fn try_load_image_part_names_the_failure() {
        let dir = tempfile::tempdir().unwrap();
        let txt = write_tmp(&dir, "lulu-attach-reason.txt", b"hi");
        assert!(matches!(
            try_load_image_part(&txt),
            Err(ImageLoadError::UnsupportedType { ext: Some(e) }) if e == "txt"
        ));

        let bare = write_tmp(&dir, "lulu-attach-reason-noext", b"hi");
        assert!(matches!(
            try_load_image_part(&bare),
            Err(ImageLoadError::UnsupportedType { ext: None })
        ));

        let mut big_bytes = PNG_BYTES.to_vec();
        big_bytes.resize(MAX_IMAGE_BYTES as usize + 1, 0);
        let big = write_tmp(&dir, "lulu-attach-reason-big.png", &big_bytes);
        assert!(matches!(
            try_load_image_part(&big),
            Err(ImageLoadError::TooLarge { bytes }) if bytes == MAX_IMAGE_BYTES + 1
        ));

        assert!(matches!(
            try_load_image_part(Path::new("/definitely/not/here-xyz.png")),
            Err(ImageLoadError::Unreadable(_))
        ));
    }

    /// The exfiltration case this loader exists to stop: a file that is an
    /// image by NAME only. A credentials file copied to `shot.png` (or a
    /// symlink named so) must be refused before its bytes reach a request.
    #[test]
    fn a_non_image_named_like_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(
            &dir,
            "lulu-attach-fake.png",
            b"[default]\naws_access_key_id = AKIAIOSFODNN7EXAMPLE\n",
        );
        assert!(matches!(
            try_load_image_part(&p),
            Err(ImageLoadError::NotAnImage { ext }) if ext == "png"
        ));
        assert!(load_image_part(&p).is_none());

        // An empty file has no signature either.
        let empty = write_tmp(&dir, "lulu-attach-empty.png", b"");
        assert!(matches!(
            try_load_image_part(&empty),
            Err(ImageLoadError::NotAnImage { .. })
        ));
    }

    /// The bytes decide the media type, not the name: a `.jpg` that is really
    /// a PNG (common for web downloads) is sent as the PNG it is.
    #[test]
    fn the_content_decides_the_media_type() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(&dir, "lulu-attach-mislabelled.jpg", PNG_BYTES);
        assert!(matches!(
            try_load_image_part(&p),
            Ok(LoadedImage { media_type: "image/png", part: Part::Image { media_type, .. } })
                if media_type == "image/png"
        ));
    }

    /// Each supported format's signature is recognised, and near-misses are
    /// not: the check is the full canonical signature, not a loose prefix.
    #[test]
    fn sniff_media_type_knows_exactly_the_supported_signatures() {
        assert_eq!(sniff_media_type(PNG_BYTES), Some("image/png"));
        assert_eq!(
            sniff_media_type(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]),
            Some("image/jpeg")
        );
        assert_eq!(sniff_media_type(b"GIF89a......"), Some("image/gif"));
        assert_eq!(sniff_media_type(b"GIF87a......"), Some("image/gif"));
        assert_eq!(
            sniff_media_type(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            Some("image/webp")
        );

        // A PNG signature missing its tail (what an older test fixture used).
        assert_eq!(sniff_media_type(b"\x89PNG-fake-bytes"), None);
        // RIFF that is not WEBP (a .wav) is not an image.
        assert_eq!(sniff_media_type(b"RIFF\x00\x00\x00\x00WAVEfmt "), None);
        // Too short to carry a WEBP signature.
        assert_eq!(sniff_media_type(b"RIFF"), None);
        assert_eq!(sniff_media_type(b""), None);
        assert_eq!(sniff_media_type(b"<svg xmlns="), None);
    }

    /// An uppercase extension is still a `.PNG`, and the media type it maps to
    /// is the one the provider is given.
    #[test]
    fn try_load_image_part_encodes_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(&dir, "lulu-attach-case.PNG", PNG_BYTES);
        assert!(matches!(
            try_load_image_part(&p),
            Ok(LoadedImage {
                media_type: "image/png",
                ..
            })
        ));
    }

    /// `load_image_part` stays the `Option` face of the same check, so the
    /// composer paths are unaffected by the split.
    #[test]
    fn load_image_part_agrees_with_try_load_image_part() {
        let dir = tempfile::tempdir().unwrap();
        let ok = write_tmp(&dir, "lulu-attach-agree.png", PNG_BYTES);
        let bad = write_tmp(&dir, "lulu-attach-agree.txt", b"hi");
        assert_eq!(
            load_image_part(&ok).is_some(),
            try_load_image_part(&ok).is_ok()
        );
        assert_eq!(
            load_image_part(&bad).is_some(),
            try_load_image_part(&bad).is_ok()
        );
    }

    #[test]
    fn load_dropped_image_rejects_non_lone_paths() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_tmp(&dir, "lulu-drop-reject.png", PNG_BYTES);
        let cwd = dir.path();
        let abs = p.display().to_string();

        // text + path is not a lone file → None (falls back to in-text regex)
        assert!(load_dropped_image(&format!("describe {abs}"), cwd).is_none());
        // nonexistent file → None
        assert!(load_dropped_image("/definitely/not/here-xyz.png", cwd).is_none());
        // non-image extension → None
        let txt = write_tmp(&dir, "lulu-drop-reject.txt", b"hi");
        assert!(load_dropped_image(&txt.display().to_string(), cwd).is_none());
    }
}
