//! `just bundle`'s assembly (CONTRIBUTING.md, "The app bundle"): the recipe
//! that wraps the binary in `Lulu.app` is run here on the debug binary this
//! test was built with, into a throwaway folder, and the bundle is read back
//! the way the system reads it. It compiles nothing and posts nothing; that a
//! notification from the bundle reaches the person and answers a question
//! needs the system's own permission, so it is the manual script's.
//!
//! macOS only: `sips`, `iconutil`, `plutil` and `codesign` are the platform's.

#![cfg(target_os = "macos")]
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "a test fails by panicking, and the helpers here say what failed"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// The repository root: the recipe's working directory.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Run `program` with `args` in the repository root; its output if it
/// succeeded, a failure naming what it said if not.
fn run(program: &str, args: &[&str]) -> String {
    let output = Command::new(program)
        .args(args)
        .current_dir(root())
        .output()
        .unwrap_or_else(|error| panic!("{program} did not start: {error}"));
    assert!(
        output.status.success(),
        "{program} {args:?} failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `Lulu.app` as `just _assemble` writes it around this build's binary.
fn assemble(out: &Path) -> PathBuf {
    run(
        "just",
        &[
            "_assemble",
            env!("CARGO_BIN_EXE_lulu-app"),
            env!("CARGO_PKG_VERSION"),
            out.to_str().expect("a temporary path is UTF-8"),
        ],
    );
    out.join("Lulu.app")
}

fn info_plist(app: &Path) -> Value {
    let plist = app.join("Contents/Info.plist");
    let json = run(
        "plutil",
        &[
            "-convert",
            "json",
            "-o",
            "-",
            plist.to_str().expect("a temporary path is UTF-8"),
        ],
    );
    serde_json::from_str(&json).expect("plutil writes JSON")
}

fn text<'a>(plist: &'a Value, key: &str) -> &'a str {
    plist[key]
        .as_str()
        .unwrap_or_else(|| panic!("Info.plist has no string {key}"))
}

#[test]
fn the_bundle_is_a_runnable_app_with_its_icon_licences_and_notices() {
    let out = tempfile::tempdir().expect("a temporary folder");
    let app = assemble(out.path());
    let plist = info_plist(&app);

    // Sealed as it comes out of the recipe: the Info.plist is bound to the
    // binary, which the system needs of a bundle it lets post notifications.
    run(
        "codesign",
        &[
            "--verify",
            "--strict",
            app.to_str().expect("a temporary path is UTF-8"),
        ],
    );

    // The id is what gpui's notification guard reads (no id, no
    // notifications) and what the system keeps the person's choice under.
    assert_eq!(
        text(&plist, "CFBundleIdentifier"),
        "io.github.camiloazula.lulu"
    );
    assert_eq!(
        text(&plist, "CFBundleShortVersionString"),
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(text(&plist, "CFBundleVersion"), env!("CARGO_PKG_VERSION"));
    assert_eq!(text(&plist, "CFBundlePackageType"), "APPL");
    let minimum = text(&plist, "LSMinimumSystemVersion");
    assert!(
        minimum.chars().all(|c| c.is_ascii_digit() || c == '.') && minimum.contains('.'),
        "a system version, not a placeholder: {minimum}"
    );

    let executable = app
        .join("Contents/MacOS")
        .join(text(&plist, "CFBundleExecutable"));
    // The binary the recipe was given, sealed (so its signature, and its size,
    // are no longer the build's): a 64-bit Mach-O that can be run.
    let bytes = std::fs::read(&executable).expect("the binary is in the bundle");
    assert_eq!(&bytes[..4], [0xcf, 0xfa, 0xed, 0xfe], "a 64-bit Mach-O");
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&executable)
            .expect("the binary")
            .permissions()
            .mode();
        assert!(mode & 0o111 != 0, "executable");
    }

    let resources = app.join("Contents/Resources");
    let icon = std::fs::read(resources.join(format!("{}.icns", text(&plist, "CFBundleIconFile"))))
        .expect("the icon the plist names is in Resources");
    assert_eq!(&icon[..4], b"icns", "an .icns file");

    // The licences travel with the binary (CONTRIBUTING.md): the notices
    // file is the one `just notices` wrote, not a copy that can drift.
    for file in [
        "LICENSE-MIT",
        "LICENSE-APACHE",
        "NOTICE",
        "THIRD-PARTY-NOTICES-lulu-app.md",
    ] {
        assert_eq!(
            std::fs::read(resources.join(file))
                .unwrap_or_else(|_| panic!("{file} is in Resources")),
            std::fs::read(root().join(file)).expect("the repository's own file"),
            "{file}"
        );
    }
}

#[test]
fn the_bundle_takes_the_release_signature_and_the_seal_covers_it() {
    let out = tempfile::tempdir().expect("a temporary folder");
    let app = assemble(out.path());
    let app = app.to_str().expect("a temporary path is UTF-8");

    // Ad hoc ("-") with the hardened runtime: `bundle-sign -`, which signs again
    // what the recipe sealed, with no developer identity.
    run(
        "codesign",
        &["--force", "--options", "runtime", "--sign", "-", app],
    );
    run("codesign", &["--verify", "--strict", "--verbose=2", app]);
}

#[test]
fn the_icon_is_one_square_png_with_the_corners_left_clear() {
    let icon = image::open(root().join("clients/app/assets/icon.png"))
        .expect("the icon the bundle is made from")
        .to_rgba8();
    assert_eq!(
        icon.dimensions(),
        (1024, 1024),
        "the largest size an .icns holds"
    );
    assert_eq!(icon.get_pixel(0, 0)[3], 0, "the canvas corner is clear");
    assert_eq!(icon.get_pixel(512, 512)[3], 255, "the middle is drawn");
}
