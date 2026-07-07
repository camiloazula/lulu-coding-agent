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
