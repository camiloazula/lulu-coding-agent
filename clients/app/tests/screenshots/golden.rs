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
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use image::RgbaImage;

/// The boards that have a reference, each in dark and light: `app.md` §11's
/// eleven (the Light board is Done with its diff inline, `done-diff`), the
/// Approval board's second picture, with two workspaces, the Close ask
/// board (a turn running when `⌘W` is pressed), the sidebar's nine (full, the
/// rail under 1180 px, a search with its words marked, the Archived view, By
/// time, a header with its menu, a selection, the Pinned section, and the
/// strip's menu), and the two that
/// show the review pane, which the Working and Done boards of the design
/// drew, the Terminal tab on a fixed fixture of colours and styles
/// (`app-terminal`, §14), the two of a `wait` on a background job (`app-job-wait`,
/// `app-job-wait-pane`, §9.6, §14), the Markdown board (§9.8), the
/// File viewer and the same expanded (`app-file-viewer`, `app-file-viewer-expanded`, §14), the Working board with its first turn unfolded, and the image lightbox of the
/// composer's first attachment (`app-composer-image`, §9.1, §9.12): a panel
/// that fits its image, the project dialog (`app-project-dialog`, §9.20) and Open project's before a folder is chosen (`app-project-open`), and
/// Settings › Context (`app-settings-context`, §10), Settings › Security's three (`app-settings-security`, `app-settings-security-guards`, §10, and the page with Sandbox off, `app-settings-security-sandbox-off`), and Settings › Appearance's four (`app-settings-appearance` with the Theme
/// menu open, and the page under Tokyo Night, Catppuccin and Flexoki), the
/// two boards at the largest text size: the Appearance page
/// (`app-appearance-large`) and the Done board (`app-done-large`), and the
/// Accent colour picker open on Tokyo Night (`app-appearance-picker`), and the
/// tray's provider menu (`app-provider-popover`, §9.12), the tray with a
/// model id wider than its fact (`app-tray-long-model`, §7), and the context
/// meter's card (`app-context-card`, §9.19), and the Trace view's twenty-one (§16):
/// a short finished turn under a saved one, a fan of three with a wait, a
/// crowded turn, a running turn, the strip's switch on the chat, a turn at
/// Mid (and at Mid at the largest text size), a session at Far, the `Follow`
/// chip, a call chosen with its step and its facts in the pane, a request's
/// page, the end's page, the caption on a request, on a call and on a
/// chip at Mid, a request walked to with next, a thought's stop, and the
/// facts block in a 320 px pane at the largest text size, the first Prompt
/// node's page, a later one's Diff and its Tools, the timeline (`app-trace-timeline`) and a span marked on it (`app-trace-span`), the turn rail's three (`app-rail-caption`, `-chat`,
/// `-long`, §7): five turns on the plane, the same under the pointer with a
/// caption, on the conversation, and a long session's window of dots, and
/// the running line's three
/// (`app-line-running`, `-waiting`, `-failed`, §7): a turn running on a held
/// clock, a question with the pane open beside, a failure under Trace, and
/// Settings › Skills at its Folders (`app-skills`, `app-skills-crowded`, §10):
/// folders on and off, two the user added, and the same in a crowd of long
/// paths.
pub(crate) const BOARDS: [&str; 95] = [
    "app-empty",
    "app-workspace-menu",
    "app-working",
    "app-working-unfolded",
    "app-working-pane",
    "app-job-wait",
    "app-job-wait-pane",
    "app-done",
    "app-done-diff",
    "app-done-pane",
    "app-terminal",
    "app-done-large",
    "app-approval",
    "app-approval-risky",
    "app-approval-sessions",
    "app-close-ask",
    "app-project-dialog",
    "app-project-open",
    "app-model-popover",
    "app-effort-popover",
    "app-provider-popover",
    "app-tray-long-model",
    "app-context-card",
    "app-add-menu",
    "app-states",
    "app-composer-image",
    "app-palette",
    "app-settings-providers",
    "app-settings-defaults-problem",
    "app-settings-editor",
    "app-settings-context",
    "app-settings-appearance",
    "app-settings-security",
    "app-settings-security-guards",
    "app-settings-security-sandbox-off",
    "app-appearance-tokyo-night",
    "app-appearance-catppuccin",
    "app-appearance-flexoki",
    "app-appearance-large",
    "app-appearance-picker",
    "app-plugins",
    "app-plugins-empty",
    "app-plugins-keys",
    "app-skills",
    "app-skills-crowded",
    "app-help",
    "app-help-search",
    "app-files",
    "app-markdown",
    "app-file-viewer",
    "app-file-viewer-expanded",
    "app-sidebar",
    "app-sidebar-narrow",
    "app-sidebar-search",
    "app-sidebar-archived",
    "app-sidebar-time",
    "app-sidebar-workspace",
    "app-sidebar-selection",
    "app-sidebar-pinned",
    "app-strip",
    "app-trace-done",
    "app-trace-fan",
    "app-trace-crowded",
    "app-trace-running",
    "app-trace-switch",
    "app-trace-mid",
    "app-trace-far",
    "app-trace-follow",
    "app-trace-mid-large",
    "app-trace-call",
    "app-trace-request",
    "app-trace-end",
    "app-trace-caption-request",
    "app-trace-caption-call",
    "app-trace-caption-mid",
    "app-trace-walk",
    "app-trace-thought",
    "app-trace-facts-narrow",
    "app-trace-prompt",
    "app-trace-prompt-diff",
    "app-trace-prompt-tools",
    "app-trace-nudge",
    "app-trace-settings",
    "app-trace-tools-added",
    "app-trace-shed",
    "app-trace-recorded",
    "app-chat-recorded",
    "app-trace-timeline",
    "app-trace-span",
    "app-rail-caption",
    "app-rail-chat",
    "app-rail-long",
    "app-line-running",
    "app-line-waiting",
    "app-line-failed",
];

/// How far a channel may differ from the reference before the pixel counts as
/// different, on the machine the references come from (CI's macOS runner):
/// the renderer's rounding, not a change.
const CHANNEL_TOLERANCE: u8 = 4;

/// The same on any other Mac, whose macOS smooths a glyph's edges its own way
/// (up to 49 of 255 between macOS 26 and 27): a changed word or colour still
/// differs by more.
const OTHER_MAC_TOLERANCE: u8 = 64;

/// The tolerance for this run: CI's (`CI` is set) or another Mac's.
fn tolerance() -> u8 {
    if std::env::var_os("CI").is_some() {
        CHANNEL_TOLERANCE
    } else {
        OTHER_MAC_TOLERANCE
    }
}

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

/// Where a run writes what it renders: `target/screenshots/`.
pub(crate) fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/screenshots");
    std::fs::create_dir_all(&dir).unwrap();
    dir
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
    let tolerance = tolerance();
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
            .any(|(a, b)| a.abs_diff(b) > tolerance)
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
    let tolerance = tolerance();
    let mut out = actual.clone();
    for (x, y, pixel) in out.enumerate_pixels_mut() {
        let other = reference.get_pixel(x, y);
        if pixel
            .0
            .iter()
            .zip(other.0)
            .any(|(a, b)| a.abs_diff(b) > tolerance)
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

/// The user's home for this run: an empty folder of the scratch, which
/// `HOME` names from here on, so that what the app reads under `~`
/// (`~/.claude/skills` and the other conventions' global folders) is the
/// fixture's and never the developer's own. Set once, before any board, by the
/// run's own thread; a fresh folder like [`super::live::process_home`].
pub(crate) fn user_home() -> &'static Path {
    static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let home = scratch().join("user");
        std::fs::remove_dir_all(&home).ok();
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("HOME", &home);
        home
    })
}

/// The Lulu home's folder in [`user_home`], where a user's is: a board that
/// spells a folder of the Lulu home from the home shows `~/.lulu/…`.
pub(crate) const LULU_HOME: &str = ".lulu";

/// [`user_home`] with nothing in it but the Lulu home ([`LULU_HOME`], which
/// the whole run shares): what a board or flow writes under `~` is its own,
/// whatever another left.
pub(crate) fn clean_user_home() -> &'static Path {
    let home = user_home();
    for entry in std::fs::read_dir(home).unwrap().filter_map(Result::ok) {
        if entry.file_name() == LULU_HOME {
            continue;
        }
        let path = entry.path();
        let gone = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        gone.unwrap();
    }
    home
}

/// What a folder under `root` may be named: one plain name, so that `""`,
/// `"."`, `".."` and a path with a slash cannot reach `root` or past it.
fn is_a_name(name: &std::ffi::OsStr) -> bool {
    let mut parts = Path::new(name).components();
    matches!(parts.next(), Some(std::path::Component::Normal(_))) && parts.next().is_none()
}

/// Fail unless `root` is a real directory. `/tmp` is writable by everyone, so
/// `root` can be a link someone else made; `remove_dir_all` follows a link in
/// a parent folder, and a link to a checkout would have the checkout emptied.
fn real_directory(root: &Path) -> std::io::Result<()> {
    let kind = std::fs::symlink_metadata(root)?.file_type();
    if kind.is_dir() {
        return Ok(());
    }
    Err(std::io::Error::other(format!(
        "{} is not a real directory (a link, or a file); not touching it",
        root.display()
    )))
}

/// `dir`, a folder directly under `root`, made again and empty; the same
/// folder in a real `root` only.
fn empty_in(root: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    real_directory(root)?;
    if dir.parent() != Some(root) || !dir.file_name().is_some_and(is_a_name) {
        return Err(std::io::Error::other(format!(
            "{} is not a folder directly under {}",
            dir.display(),
            root.display()
        )));
    }
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    std::fs::create_dir_all(dir)?;
    Ok(dir.to_path_buf())
}

/// `dir`, a folder directly under [`scratch`], made again and empty. A
/// fixture a board draws is built from nothing each time it is asked for, so
/// what an earlier run, another run's `.git/HEAD` or another fixture of this
/// run left in the folder cannot show in a board.
pub(crate) fn emptied(dir: &Path) -> PathBuf {
    empty_in(&scratch(), dir).unwrap()
}

/// The name of the lock file in the folder.
const LOCK: &str = ".lock";

/// The longest a run holds the lock, and the longest a run waits for it. A
/// whole run takes a few minutes, under coverage too, so a run that holds it
/// longer is hung, and a run that waits longer waits on a hung one: the first
/// ends itself and the second gives up, each saying so, rather than one hung
/// run holding up every worktree's.
const LOCK_LIMIT: Duration = Duration::from_mins(30);

/// How often a run waiting for the lock tries it again, and says so.
const LOCK_TRY: Duration = Duration::from_millis(200);
const LOCK_SAY: Duration = Duration::from_mins(1);

/// Whether `file` is still the file at `path`: not removed, not replaced by
/// another one that a second run could lock at once.
fn holds(file: &std::fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;

    match (file.metadata(), std::fs::metadata(path)) {
        (Ok(held), Ok(there)) => held.dev() == there.dev() && held.ino() == there.ino(),
        _ => false,
    }
}

/// Who the lock file says holds it.
fn holder(path: &Path) -> String {
    match std::fs::read_to_string(path) {
        Ok(text) if !text.trim().is_empty() => format!("pid {}", text.trim()),
        _ => "a process that has not said who it is".to_string(),
    }
}

/// The exclusive advisory lock on the lock file in `root`, with the holder's
/// pid written into it, waited for for at most `limit`. The lock is of the
/// file, so it is taken, then checked that the file is still the one at the
/// path (a run that removed the folder and made it again would otherwise be
/// locking a file nobody else holds), and taken again on the new file if it
/// is not.
fn lock_at(root: &Path, limit: Duration) -> std::io::Result<std::fs::File> {
    use std::io::Write as _;

    let path = root.join(LOCK);
    // The limit is for one holder: a run that waits behind two healthy ones
    // starts counting again when the first hands over to the second.
    let mut start = Instant::now();
    let mut held_by: Option<String> = None;
    let mut said: Option<Instant> = None;
    loop {
        std::fs::create_dir_all(root)?;
        real_directory(root)?;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                let who = holder(&path);
                if held_by.as_ref() != Some(&who) {
                    start = Instant::now();
                    held_by = Some(who);
                }
                let waited = start.elapsed();
                if waited >= limit {
                    return Err(std::io::Error::other(format!(
                        "{} is still held by {} after {} s; a run that holds it this long \
                         is hung (`sample <pid>` shows where, `kill <pid>` frees it)",
                        root.display(),
                        holder(&path),
                        waited.as_secs()
                    )));
                }
                if said.is_none_or(|at| at.elapsed() >= LOCK_SAY) {
                    eprintln!(
                        "screenshots: {} is held by {}; waited {} s, giving up at {} s",
                        root.display(),
                        holder(&path),
                        waited.as_secs(),
                        limit.as_secs()
                    );
                    said = Some(Instant::now());
                }
                std::thread::sleep(LOCK_TRY);
                continue;
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        if holds(&file, &path) {
            file.set_len(0)?;
            write!(file, "{}", std::process::id())?;
            file.flush()?;
            return Ok(file);
        }
    }
}

/// Take turns with any other run of the boards on this machine: the lock on
/// a file in [`scratch`], held until the returned file is dropped (or the
/// process ends, which releases it even if it was killed). `scratch` is one
/// folder for every run, so two runs would otherwise rebuild each other's
/// fixtures under the boards being drawn. A run still going at
/// [`LOCK_LIMIT`] is hung, and ends, failing, which frees the lock.
pub(crate) fn lock() -> std::fs::File {
    let held = lock_at(&scratch(), LOCK_LIMIT).unwrap();
    std::thread::Builder::new()
        .name("boards-watchdog".to_string())
        .spawn(|| {
            std::thread::sleep(LOCK_LIMIT);
            end_hung_run();
        })
        .unwrap();
    held
}

/// End a run that is still going at [`LOCK_LIMIT`], from the watchdog's
/// thread: the run's own thread is the one that hangs.
#[expect(
    clippy::exit,
    reason = "a hung run cannot unwind; exiting fails it and frees the lock"
)]
fn end_hung_run() -> ! {
    eprintln!(
        "screenshots: still running after {} s, so hung; ending the run (pid {}) to free {}",
        LOCK_LIMIT.as_secs(),
        std::process::id(),
        scratch().join(LOCK).display()
    );
    std::process::exit(1);
}

/// What the run checks of its own guards before it draws anything, so that
/// a change that loosens one fails here and not as a flaky board: the lock
/// is held (a second handle finds it busy), the fixture is emptied (a planted
/// `.git/HEAD` is gone after `repo()`), a link as the folder is refused with
/// what is behind it left alone, and a replaced lock file is noticed.
pub(crate) fn guards() {
    let second = std::fs::File::open(scratch().join(LOCK)).unwrap();
    assert!(
        matches!(second.try_lock(), Err(std::fs::TryLockError::WouldBlock)),
        "this run does not hold the lock on {}",
        scratch().join(LOCK).display()
    );

    let planted = super::boards::repo_dir().join(".git");
    std::fs::create_dir_all(&planted).unwrap();
    std::fs::write(planted.join("HEAD"), "ref: refs/heads/left-behind\n").unwrap();
    let repo = super::boards::repo();
    let left: Vec<_> = walk(&repo);
    assert_eq!(
        left,
        vec![repo.join("clients/cli/src/tui/mod.rs")],
        "repo() leaves only the file the answer names"
    );

    let temp = tempfile::tempdir().unwrap();
    let behind = temp.path().join("behind");
    std::fs::create_dir_all(behind.join("victim")).unwrap();
    std::fs::write(behind.join("victim/file"), "kept").unwrap();
    let linked = temp.path().join("linked");
    std::os::unix::fs::symlink(&behind, &linked).unwrap();
    assert!(
        empty_in(&linked, &linked.join("victim")).is_err(),
        "a link as the folder is refused"
    );
    assert!(
        lock_at(&linked, LOCK_LIMIT).is_err(),
        "a link as the folder is not locked in"
    );
    assert_eq!(
        std::fs::read_to_string(behind.join("victim/file")).unwrap(),
        "kept",
        "what is behind the link is untouched"
    );
    let real = temp.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    for outside in [
        real.clone(),
        real.join("a/b"),
        real.join(".."),
        PathBuf::new(),
    ] {
        assert!(
            empty_in(&real, &outside).is_err(),
            "{} is not a folder directly under the root",
            outside.display()
        );
    }

    let first = lock_at(&real, LOCK_LIMIT).unwrap();
    let lock = real.join(LOCK);
    assert!(holds(&first, &lock), "the file locked is the file there");
    let waited = Instant::now();
    assert!(
        lock_at(&real, Duration::from_millis(300)).is_err(),
        "a run waits for a held lock only as long as its limit"
    );
    assert!(waited.elapsed() >= Duration::from_millis(300), "it waited");
    std::fs::remove_file(&lock).unwrap();
    assert!(!holds(&first, &lock), "a removed lock file is noticed");
    std::fs::write(&lock, "").unwrap();
    assert!(!holds(&first, &lock), "a replaced lock file is noticed");
}

/// Every file under `dir`, sorted.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}
