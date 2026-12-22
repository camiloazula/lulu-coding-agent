use super::*;
use std::path::PathBuf;
// `Engine` provides `.encode`; the expand tests verify inlined image bytes.
use base64::Engine as _;

/// Real signatures, because the loader now reads the bytes: a name alone no
/// longer makes a file an image.
const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\n-test-filler";
const JPEG_BYTES: &[u8] = b"\xFF\xD8\xFF\xE0-test-filler";

fn write_tmp(name: &str, bytes: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn bare_image_path_becomes_image_part_with_marker() {
    let path = write_tmp("lulu-atx-bare.png", PNG_BYTES);
    let cwd = std::env::temp_dir();
    let input = format!("look at {} please", path.display());
    let (text, images) = expand_at_refs(&input, &cwd);
    let _ = std::fs::remove_file(&path);

    assert_eq!(images.len(), 1);
    let Part::Image { media_type, data } = &images[0] else {
        panic!("expected an image part");
    };
    assert_eq!(media_type, "image/png");
    assert_eq!(
        data.as_ref(),
        base64::engine::general_purpose::STANDARD
            .encode(PNG_BYTES)
            .as_str()
    );
    // The raw path is replaced by a short breadcrumb; the bytes ride along.
    assert!(text.contains("[image: lulu-atx-bare.png]"), "text: {text}");
    assert!(!text.contains(&path.display().to_string()));
}

#[test]
fn bare_dropped_path_with_escaped_spaces_attaches() {
    // macOS drag-drop delivers a screenshot path with spaces backslash-
    // escaped and NO leading `@`, e.g.
    //   /var/.../Screenshot\ 2026-06-30\ at\ 00.52.28.png describe the image
    let path = write_tmp("lulu atx spaced shot.png", PNG_BYTES);
    let cwd = std::env::temp_dir();
    let escaped = path.display().to_string().replace(' ', "\\ ");
    let input = format!("{escaped} describe the image");
    let (text, images) = expand_at_refs(&input, &cwd);
    let _ = std::fs::remove_file(&path);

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
    let path = write_tmp("lulu atx quoted shot.png", PNG_BYTES);
    let cwd = std::env::temp_dir();

    let (t1, imgs1) = expand_at_refs(&format!("'{}' describe it", path.display()), &cwd);
    let (_t2, imgs2) = expand_at_refs(&format!("\"{}\"", path.display()), &cwd);
    let _ = std::fs::remove_file(&path);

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
    let path = write_tmp("lulu-atx-mention.jpg", JPEG_BYTES);
    let (text, images) = expand_at_refs("see @lulu-atx-mention.jpg", &std::env::temp_dir());
    let _ = std::fs::remove_file(&path);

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
    let path = write_tmp("lulu-atx-abs.png", PNG_BYTES);
    // cwd is irrelevant for an absolute @path; pass a bogus one to prove it.
    let input = format!("what is in @{} ?", path.display());
    let (text, images) = expand_at_refs(&input, Path::new("/nonexistent/cwd"));
    let _ = std::fs::remove_file(&path);

    assert_eq!(images.len(), 1, "absolute @image path must attach");
    assert!(matches!(&images[0], Part::Image { media_type, .. } if media_type == "image/png"));
    assert!(text.contains("[image: lulu-atx-abs.png]"), "text: {text}");
}

#[test]
fn oversized_image_is_a_breadcrumb_not_attached() {
    let mut big = PNG_BYTES.to_vec();
    big.resize(capabilities_core::attach::MAX_IMAGE_BYTES as usize + 16, 0);
    let path = write_tmp("lulu-atx-big.png", &big);
    let cwd = std::env::temp_dir();
    let (text, images) = expand_at_refs(&format!("{} ", path.display()), &cwd);
    let _ = std::fs::remove_file(&path);

    assert!(images.is_empty(), "oversized image must not be inlined");
    assert!(text.contains("too large to attach"), "text: {text}");
}

/// `@folder` lists the folder one level down and names a nested linked
/// worktree's folder, which a walk of the folder would not enter.
#[test]
fn a_folder_listing_names_a_worktree_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let admin = root.join(".git/worktrees/one");
    let copy = root.join("copies/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", copy.join(".git").display()),
    )
    .unwrap();
    std::fs::write(copy.join(".git"), "gitdir: ../../.git/worktrees/one\n").unwrap();

    let (text, _) = expand_at_refs("@copies ", root);
    assert!(text.contains("[folder: copies/]"), "text: {text}");
    assert!(text.contains("- one/"), "text: {text}");
}

#[test]
fn plain_text_yields_no_images_and_is_unchanged() {
    let (text, images) = expand_at_refs("just some text, no refs", &std::env::temp_dir());
    assert_eq!(text, "just some text, no refs");
    assert!(images.is_empty());
}

// `load_dropped_image` (the composer attachment model) and the path/image
// primitives now live in `capabilities_core::attach`, tested there.

/// A `\` separates folders on Windows: a mention that ends at one does not
/// take the words after it, and `\ ` in a name is still a space.
#[cfg(windows)]
#[test]
fn a_windows_mention_ends_at_a_folders_backslash() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("a b.rs"), "fn a() {}").unwrap();

    let (text, _) = expand_at_refs(&format!(r"@{}\ then", sub.display()), dir.path());
    assert!(text.contains("- a b.rs"), "text: {text}");
    assert!(text.ends_with(" then"), "text: {text}");

    let (text, _) = expand_at_refs(r"see @sub\a\ b.rs", dir.path());
    assert!(text.contains("fn a() {}"), "text: {text}");
}
