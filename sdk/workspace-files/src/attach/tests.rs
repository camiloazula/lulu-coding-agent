//! Attachments: paths written and read back, the tilde, image loading and media types.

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
