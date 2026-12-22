//! An image block as a file: its name and extension, the byte cap, and refusals.

use super::*;

#[test]
fn a_tool_name_is_one_safe_stem() {
    assert_eq!(stem_of("take_screenshot"), "take_screenshot");
    assert_eq!(stem_of("../../etc/passwd"), "______etc_passwd");
    assert_eq!(stem_of("a.b\\c"), "a_b_c");
    assert_eq!(stem_of(""), "image");
    assert_eq!(stem_of(&"x".repeat(200)).len(), 48);
}

fn encoded(len: usize) -> String {
    base64::engine::general_purpose::STANDARD.encode(vec![9u8; len])
}

/// A picture of exactly the cap is written, one byte more is not, for
/// every remainder of three (the base64 padding).
#[test]
fn the_cap_holds_to_the_byte() {
    let folder = tempdir("cap");
    for max in [1u64, 2, 3, 4, 5, 6, 100, 101, 102] {
        let max_len = usize::try_from(max).unwrap();
        let blocks = vec![
            judge("image/png", &encoded(max_len), max),
            judge("image/png", &encoded(max_len + 1), max),
        ];
        let outcomes = store(&folder, Path::new("images"), "cap", blocks, max);
        assert!(
            matches!(&outcomes[0], ImageOutcome::Saved { bytes, .. } if *bytes == max_len),
            "{max}: {outcomes:?}"
        );
        assert!(
            matches!(&outcomes[1], ImageOutcome::Refused(reason) if reason.contains("-byte limit")),
            "{max}: {outcomes:?}"
        );
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A block too long to fit is refused by its length alone: it is never
/// decoded, so even data that is not base64 at all reads as too big.
#[test]
fn the_images_of_one_result_are_bounded_together() {
    // Three blocks each under the cap; the third passes the total.
    let data = "AAAA".repeat(4);
    let blocks = judge_all(
        vec![
            ("image/png", &data),
            ("image/png", &data),
            ("image/png", &data),
        ],
        1024,
        40,
    );
    assert!(matches!(blocks[0], Block::Ready { .. }));
    assert!(matches!(blocks[1], Block::Ready { .. }));
    assert!(
        matches!(&blocks[2], Block::Refused(ImageOutcome::Refused(reason)) if reason.contains("together")),
        "the third is over the total"
    );
    // A refused block does not count toward the total.
    let blocks = judge_all(
        vec![
            ("image/svg+xml", &data),
            ("image/png", &data),
            ("image/png", &data),
        ],
        1024,
        40,
    );
    assert!(matches!(blocks[1], Block::Ready { .. }));
    assert!(matches!(blocks[2], Block::Ready { .. }));
}

#[test]
fn a_block_too_long_is_refused_before_it_is_decoded() {
    let refused = judge("image/png", &"!".repeat(10_000), 1024);
    assert!(
        matches!(&refused, Block::Refused(ImageOutcome::Refused(reason)) if reason.contains("1024-byte limit")),
        "not decoded first"
    );
    assert!(matches!(
        judge("image/png", &encoded(1024), 1024),
        Block::Ready {
            extension: "png",
            ..
        }
    ));
}

/// The count goes on from the files already there (a restarted lulu, a
/// resumed session), and a name taken by a link is skipped, never written
/// through.
#[test]
fn the_next_name_skips_what_is_already_there() {
    let folder = tempdir("next");
    std::fs::write(folder.join("shot-1.png"), b"earlier").unwrap();
    std::fs::write(folder.join("shot-2.jpg"), b"earlier").unwrap();
    #[cfg(unix)]
    {
        let target = folder.join("target");
        std::fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, folder.join("shot-3.webp")).unwrap();
    }
    let path = create_next(&folder, "shot", "png", b"new").unwrap();
    let expected = if cfg!(unix) {
        "shot-4.png"
    } else {
        "shot-3.png"
    };
    assert_eq!(path, folder.join(expected));
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert_eq!(
        std::fs::read(folder.join("shot-1.png")).unwrap(),
        b"earlier"
    );
    #[cfg(unix)]
    assert_eq!(std::fs::read(folder.join("target")).unwrap(), b"keep");
    std::fs::remove_dir_all(&folder).unwrap();
}

fn tempdir(name: &str) -> PathBuf {
    let folder =
        std::env::temp_dir().join(format!("lulu-mcp-images-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    dunce::canonicalize(&folder).unwrap()
}

#[test]
fn the_extension_follows_the_media_type() {
    assert_eq!(extension_of("image/png"), Some("png"));
    assert_eq!(extension_of("IMAGE/JPEG; q=1"), Some("jpg"));
    assert_eq!(extension_of("image/gif"), Some("gif"));
    assert_eq!(extension_of("image/webp"), Some("webp"));
    assert_eq!(extension_of("image/svg+xml"), None);
    assert_eq!(extension_of("application/pdf"), None);
}
