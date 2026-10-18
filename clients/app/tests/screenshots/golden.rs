//! The boards' references (`docs/design/app.md` §11): each board of the
//! design is rendered from a scripted session on a held clock, written to
//! `target/screenshots/`, and compared with the picture committed under
//! `docs/design/app-screens/`. A change to what the app draws changes the
//! reference in the same pull request, so the diff of the PNGs is the design's
//! diff, read in review as the TUI's golden screens are.
//!
//! `cargo test -p lulu-app --test screenshots -- bless` renders the boards
//! again and writes every reference that no longer matches; read the diff
//! before committing it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use image::RgbaImage;

/// The boards that have a reference, each in dark and light: `app.md` §11's
/// eleven (the Light board is Done with its diff inline, `done-diff`), the
/// Approval board's second picture, with two workspaces, the Close ask
/// board (a turn running when `⌘W` is pressed), the sidebar's three (full, the
/// rail under 1180 px, and a search with its words marked), and the three that
/// show the review pane and the inspector's limits, which the Working, Done
/// and Context boards of the design drew.
pub(crate) const BOARDS: [&str; 20] = [
    "app-empty",
    "app-working",
    "app-working-pane",
    "app-done",
    "app-done-diff",
    "app-done-pane",
    "app-approval",
    "app-approval-sessions",
    "app-close-ask",
    "app-model-popover",
    "app-context",
    "app-context-limits",
    "app-states",
    "app-palette",
    "app-settings-providers",
    "app-help",
    "app-files",
    "app-sidebar",
    "app-sidebar-narrow",
    "app-sidebar-search",
];

/// How far a channel may differ from the reference before the pixel counts as
/// different: the renderer's rounding, not a change.
const CHANNEL_TOLERANCE: u8 = 4;

static BLESSING: AtomicBool = AtomicBool::new(false);
static SEEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static FAILED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Write the references that differ instead of failing on them.
pub(crate) fn bless() {
    BLESSING.store(true, Ordering::SeqCst);
}

fn blessing() -> bool {
    BLESSING.load(Ordering::SeqCst)
}

/// Where the references live.
pub(crate) fn directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/design/app-screens")
}

/// The name of `board` in `dark` or light.
pub(crate) fn named(board: &str, dark: bool) -> String {
    format!("{board}-{}", if dark { "dark" } else { "light" })
}

fn is_board(name: &str) -> bool {
    BOARDS
        .iter()
        .any(|board| name == named(board, true) || name == named(board, false))
}

/// What differs between two renders: how many pixels, and where.
struct Difference {
    pixels: usize,
    from: (u32, u32),
    to: (u32, u32),
}

fn differ(actual: &RgbaImage, reference: &RgbaImage) -> Option<Difference> {
    let mut found = Difference {
        pixels: 0,
        from: (u32::MAX, u32::MAX),
        to: (0, 0),
    };
    for (x, y, pixel) in actual.enumerate_pixels() {
        let other = reference.get_pixel(x, y);
        if pixel
            .0
            .iter()
            .zip(other.0)
            .any(|(a, b)| a.abs_diff(b) > CHANNEL_TOLERANCE)
        {
            found.pixels += 1;
            found.from = (found.from.0.min(x), found.from.1.min(y));
            found.to = (found.to.0.max(x), found.to.1.max(y));
        }
    }
    (found.pixels > 0).then_some(found)
}

/// The actual picture with each pixel that differs in red, for a reader.
fn marked(actual: &RgbaImage, reference: &RgbaImage) -> RgbaImage {
    let mut out = actual.clone();
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let other = reference.get_pixel(x, y);
        if pixel
            .0
            .iter()
            .zip(other.0)
            .any(|(a, b)| a.abs_diff(b) > CHANNEL_TOLERANCE)
        {
            *pixel = image::Rgba([255, 0, 0, 255]);
        } else {
            pixel.0[3] = 90;
        }
    }
    out
}

/// One render: written to `out`, and, when `name` is a board's, compared with
/// its reference (or written as the reference when blessing). A difference is
/// kept for [`finish`], so every board is judged in one run.
pub(crate) fn record(image: &RgbaImage, out: &Path, name: &str) {
    let path = out.join(format!("{name}.png"));
    image.save(&path).unwrap();
    eprintln!("wrote {}", path.display());
    if !is_board(name) {
        return;
    }
    SEEN.lock().unwrap().insert(name.to_string());
    let reference = directory().join(format!("{name}.png"));
    let held = image::open(&reference).ok().map(|held| held.to_rgba8());
    let verdict = match &held {
        None => Some(format!("{name}: no reference at {}", reference.display())),
        Some(held) if held.dimensions() != image.dimensions() => Some(format!(
            "{name}: {}x{} where the reference is {}x{}",
            image.width(),
            image.height(),
            held.width(),
            held.height()
        )),
        Some(held) => differ(image, held).map(|found| {
            let diff = out.join(format!("{name}-diff.png"));
            marked(image, held).save(&diff).unwrap();
            format!(
                "{name}: {} pixels differ, within ({}, {})–({}, {}) (see {})",
                found.pixels,
                found.from.0,
                found.from.1,
                found.to.0,
                found.to.1,
                diff.display()
            )
        }),
    };
    let Some(verdict) = verdict else {
        return;
    };
    if blessing() {
        std::fs::create_dir_all(directory()).unwrap();
        image.save(&reference).unwrap();
        eprintln!("blessed {} ({verdict})", reference.display());
    } else {
        FAILED.lock().unwrap().push(verdict);
    }
}

/// The end of a run: no board differs from its reference (unless blessing) and,
/// in a run of every board (`all`), each was rendered in both modes and no
/// reference is left without a board.
pub(crate) fn finish(all: bool) {
    if all {
        every_board_is_there();
    }
    let failed = FAILED.lock().unwrap();
    assert!(
        failed.is_empty(),
        "the boards differ from docs/design/app-screens/ (if the change is meant, run \
         `cargo test -p lulu-app --test screenshots -- bless` and read the diff):\n{}",
        failed.join("\n")
    );
}

fn every_board_is_there() {
    let seen = SEEN.lock().unwrap().clone();
    let expected: BTreeSet<String> = BOARDS
        .iter()
        .flat_map(|board| [named(board, true), named(board, false)])
        .collect();
    let missing: Vec<_> = expected.difference(&seen).collect();
    assert!(missing.is_empty(), "boards not rendered: {missing:?}");
    let on_disk: BTreeSet<String> = std::fs::read_dir(directory())
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter_map(|entry| {
                    let path = entry.path();
                    (path.extension().is_some_and(|ext| ext == "png"))
                        .then(|| {
                            path.file_stem()
                                .map(|stem| stem.to_string_lossy().into_owned())
                        })
                        .flatten()
                })
                .collect()
        })
        .unwrap_or_default();
    let stale: Vec<_> = on_disk.difference(&expected).collect();
    if blessing() {
        for name in stale {
            std::fs::remove_file(directory().join(format!("{name}.png"))).unwrap();
            eprintln!("removed the reference of {name}: it is not a board");
        }
        return;
    }
    assert!(
        stale.is_empty(),
        "references that are no board's: {stale:?}"
    );
}

/// The folder the boards' workspaces are made in. A board can show a
/// workspace's path (a command's `in <dir>`), so it is the same on every
/// machine, not the user's own temporary directory.
pub(crate) fn scratch() -> PathBuf {
    PathBuf::from("/tmp/lulu-boards")
}

/// `dir`, made again and empty. A fixture a board draws is built from nothing
/// each time it is asked for, so what an earlier run, another run's `.git/HEAD`
/// or another fixture of this run left in the folder cannot show in a board.
pub(crate) fn emptied(dir: &Path) -> PathBuf {
    if let Err(error) = std::fs::remove_dir_all(dir) {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::NotFound,
            "empty {}: {error}",
            dir.display()
        );
    }
    std::fs::create_dir_all(dir).unwrap();
    dir.to_path_buf()
}

/// Take turns with any other run of the boards on this machine: the exclusive
/// advisory lock on a file in [`scratch`], held until the returned file is
/// dropped (or the process ends, which releases it even if it was killed).
/// `scratch` is one folder for every run, so two runs would otherwise rebuild
/// each other's fixtures under the boards being drawn.
pub(crate) fn lock() -> std::fs::File {
    std::fs::create_dir_all(scratch()).unwrap();
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(scratch().join(".lock"))
        .unwrap();
    file.try_lock()
        .or_else(|why| match why {
            std::fs::TryLockError::WouldBlock => {
                eprintln!(
                    "screenshots: another run holds {}; waiting for it",
                    scratch().display()
                );
                file.lock()
            }
            std::fs::TryLockError::Error(error) => Err(error),
        })
        .unwrap();
    file
}
