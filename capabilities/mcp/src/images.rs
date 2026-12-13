//! An MCP `image` content block becomes a file and a path.
//!
//! A tool result is text, so a picture cannot ride in it. The one rule, for
//! every server: the block is decoded and written under the session's folder
//! (the path `capability-memory` names, `SessionLayout::images`), and the
//! result carries the path, which the model passes to `describe_image`. No
//! client handles image content itself.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use capabilities_core::{workspace_fs, CapabilityContext};
use rmcp::model::{CallToolResult, ContentBlock};

pub(crate) const CONFIG_MAX_IMAGE_BYTES: &str = "max_image_bytes";

/// The most a single image may weigh once decoded, unless
/// `capabilities.mcp.configurations.max_image_bytes` says otherwise.
pub(super) const DEFAULT_MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
/// The most the setting may be raised to: a decoded image is held in memory.
pub(super) const CEILING_MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

/// The cap on one image: `max_image_bytes` under `capabilities.mcp`, kept
/// between 1 byte and the ceiling; the default when it is absent or not a
/// number.
pub(super) fn max_image_bytes(cfg: &config::Config) -> u64 {
    cfg.capabilities
        .get(crate::ID)
        .and_then(|entry| entry.configurations.get(CONFIG_MAX_IMAGE_BYTES))
        .and_then(serde_json::Value::as_u64)
        .map_or(DEFAULT_MAX_IMAGE_BYTES, |bytes| {
            bytes.clamp(1, CEILING_MAX_IMAGE_BYTES)
        })
}

/// What became of one image block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ImageOutcome {
    /// Written to `path` (absolute), `bytes` long.
    Saved { path: PathBuf, bytes: usize },
    /// Not written, for this reason (one line).
    Refused(String),
}

/// The file extension an image media type is stored under; `None` for a type
/// that is not one of png, jpeg, gif and webp.
fn extension_of(mime_type: &str) -> Option<&'static str> {
    let essence = mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match essence.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

/// A tool name as one safe file-name stem: ASCII letters, digits, `-` and
/// `_`, whatever else the server named it. No `.`, `/` or `\` survives, so the
/// name can never walk out of the images folder.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn stem_of(tool: &str) -> String {
    let stem: String = tool
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    if stem.is_empty() {
        "image".to_string()
    } else {
        stem
    }
}

/// Write the image blocks of `result`, in order. One outcome for each image
/// block and none for any other block; no folder is made unless an image is
/// written.
pub(super) async fn save_images(
    ctx: &CapabilityContext,
    tool: &str,
    result: &CallToolResult,
    max_bytes: u64,
) -> Vec<ImageOutcome> {
    let images: Vec<(&str, &str)> = result
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Image(image) => Some((image.mime_type.as_str(), image.data.as_str())),
            _ => None,
        })
        .collect();
    if images.is_empty() {
        return Vec::new();
    }
    let place = ctx
        .session_layout()
        .zip(ctx.session.workspace_dirs.first().cloned());
    let Some((layout, workspace)) = place else {
        return images
            .iter()
            .map(|_| ImageOutcome::Refused("no session folder to save the image in".to_string()))
            .collect();
    };
    // The type and the size are judged here, before anything is copied: only
    // a block that may be written is handed to the blocking task, so a block
    // far over the cap is never held twice.
    // The cap is per image; a result with many images is also bounded as a
    // whole, since each block judged ready is copied for the blocking task.
    let blocks = judge_all(images, max_bytes, MAX_RESULT_BASE64);
    let stem = stem_of(tool);
    let count = blocks.len();
    tokio::task::spawn_blocking(move || store(&workspace, &layout.images, &stem, blocks, max_bytes))
        .await
        .unwrap_or_else(|error| {
            (0..count)
                .map(|_| ImageOutcome::Refused(format!("the image could not be saved: {error}")))
                .collect()
        })
}

/// The most base64 text, over all its image blocks, one result may hand to
/// the writer: 96 MiB, about 72 MiB of images.
const MAX_RESULT_BASE64: u64 = 96 * 1024 * 1024;

/// One image block once its type and length are judged.
enum Block {
    /// May be decoded and written under this extension.
    Ready {
        extension: &'static str,
        data: String,
    },
    /// Refused before it is decoded.
    Refused(ImageOutcome),
}

/// Judge every image block of one result: each against `max_bytes`, and
/// all the ready ones together against `max_total` base64 characters.
fn judge_all(images: Vec<(&str, &str)>, max_bytes: u64, max_total: u64) -> Vec<Block> {
    let mut copied: u64 = 0;
    images
        .into_iter()
        .map(|(mime_type, data)| match judge(mime_type, data, max_bytes) {
            Block::Ready { .. } if copied + data.len() as u64 > max_total => {
                Block::Refused(ImageOutcome::Refused(format!(
                    "the images of one result are over {max_total} base64 characters together; not saved"
                )))
            }
            ready @ Block::Ready { .. } => {
                copied += data.len() as u64;
                ready
            }
            refused => refused,
        })
        .collect()
}

fn judge(mime_type: &str, data: &str, max_bytes: u64) -> Block {
    let Some(extension) = extension_of(mime_type) else {
        return Block::Refused(ImageOutcome::Refused(format!(
            "image type `{mime_type}` is not png, jpeg, gif or webp; not saved"
        )));
    };
    // Four base64 characters hold three bytes, so a block longer than this
    // decodes to more than the cap and is refused before it is decoded.
    let encoded_cap = max_bytes.div_ceil(3).saturating_mul(4).saturating_add(4);
    if data.len() as u64 > encoded_cap {
        return Block::Refused(too_big(max_bytes));
    }
    Block::Ready {
        extension,
        data: data.to_string(),
    }
}

/// Decode and write each ready block under `workspace/relative`.
fn store(
    workspace: &Path,
    relative: &Path,
    stem: &str,
    blocks: Vec<Block>,
    max_bytes: u64,
) -> Vec<ImageOutcome> {
    let mut dir: Option<PathBuf> = None;
    blocks
        .into_iter()
        .map(|block| {
            let (extension, data) = match block {
                Block::Ready { extension, data } => (extension, data),
                Block::Refused(outcome) => return outcome,
            };
            let bytes = match base64::engine::general_purpose::STANDARD.decode(data) {
                Ok(bytes) => bytes,
                Err(error) => {
                    return ImageOutcome::Refused(format!(
                        "image data is not valid base64 ({error}); not saved"
                    ));
                }
            };
            if bytes.len() as u64 > max_bytes {
                return too_big(max_bytes);
            }
            if dir.is_none() {
                match workspace_fs::ensure_dir_nofollow(workspace, relative, "session image") {
                    Ok(path) => dir = Some(path),
                    Err(error) => {
                        return ImageOutcome::Refused(format!(
                            "the session's image folder is not usable ({error}); not saved"
                        ));
                    }
                }
            }
            let Some(dir) = dir.as_deref() else {
                return ImageOutcome::Refused("no image folder; not saved".to_string());
            };
            match create_next(dir, stem, extension, &bytes) {
                Ok(path) => ImageOutcome::Saved {
                    path,
                    bytes: bytes.len(),
                },
                Err(error) => {
                    ImageOutcome::Refused(format!("the image could not be saved: {error}"))
                }
            }
        })
        .collect()
}

fn too_big(max_bytes: u64) -> ImageOutcome {
    ImageOutcome::Refused(format!(
        "image is larger than the {max_bytes}-byte limit (`capabilities.mcp.configurations.max_image_bytes`); not saved"
    ))
}

/// Write `bytes` to the first `<stem>-<n>.<extension>` in `dir` whose `n` no
/// image of the tool has. The file is created new, owner-only, and never through a symlink.
fn create_next(dir: &Path, stem: &str, extension: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    for n in 1..=u32::MAX {
        // `n` counts the tool's images whatever their type, so `echo-1.png`
        // and `echo-2.jpg` can sit side by side but `echo-1.jpg` cannot.
        let taken = ["png", "jpg", "gif", "webp"].iter().any(|other| {
            dir.join(format!("{stem}-{n}.{other}"))
                .symlink_metadata()
                .is_ok()
        });
        if taken {
            continue;
        }
        let path = dir.join(format!("{stem}-{n}.{extension}"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        workspace_fs::set_nofollow(&mut options);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(bytes) {
                    // A half-written picture is not left behind under a
                    // name the next image would skip.
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::other("no free file name"))
}

#[cfg(test)]
mod tests {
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
        folder.canonicalize().unwrap()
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
}
