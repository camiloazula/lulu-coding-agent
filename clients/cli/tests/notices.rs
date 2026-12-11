//! The third-party notices every release ships (`just notices`): one file per
//! binary, at the root next to `LICENSE-MIT` and `LICENSE-APACHE`. `just
//! notices-check` keeps them in step with `Cargo.lock`; this checks what they
//! must say and that the places that point at them name them right.

#![expect(
    clippy::expect_used,
    reason = "test harness: a missing file should fail the test loudly"
)]

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    [env!("CARGO_MANIFEST_DIR"), "..", ".."].iter().collect()
}

fn read(file: &str) -> String {
    std::fs::read_to_string(root().join(file)).expect("a notices or doc file at the root")
}

/// The licence `name` is given: its users and its fenced text.
fn section<'a>(notices: &'a str, name: &str) -> &'a str {
    let head = format!("### {name}\n");
    let start = notices.find(&head).expect("the named licence section");
    let rest = &notices[start + head.len()..];
    let open = rest.find("```text\n").expect("the licence text opens");
    let close = rest[open..]
        .find("\n```\n")
        .expect("the licence text closes");
    &rest[..open + close]
}

/// The app links `option-ext` (via `dirs`), unmodified and under MPL-2.0, so its
/// notice is the crate, the licence name and the licence text.
#[test]
fn the_app_notices_list_option_ext_under_mpl_with_the_licence_text() {
    let notices = read("THIRD-PARTY-NOTICES-lulu-app.md");
    assert!(
        notices.lines().any(|row| {
            let cells: Vec<&str> = row.split('|').map(str::trim).collect();
            cells.get(1) == Some(&"option-ext") && cells.get(3) == Some(&"MPL-2.0")
        }),
        "option-ext, with its MPL-2.0 licence, is in the crate table"
    );
    let mpl = section(&notices, "Mozilla Public License 2.0");
    assert!(
        mpl.contains("- option-ext "),
        "option-ext is a user of the MPL"
    );
    assert!(
        mpl.contains("Mozilla Public License Version 2.0") && mpl.contains("1. Definitions"),
        "the licence text follows"
    );
}

/// Each binary's notices start with their own title and carry the three tables
/// a reader looks for: crates, licences, and each crate under a licence.
#[test]
fn each_binary_has_its_own_notices() {
    for bin in ["lulu", "lulu-app"] {
        let notices = read(&format!("THIRD-PARTY-NOTICES-{bin}.md"));
        assert!(
            notices.starts_with(&format!("# Third-party notices: {bin}\n")),
            "{bin}: the title names the binary"
        );
        assert!(notices.contains("\n## Crates\n"), "{bin}: a crate table");
        assert!(notices.contains("\n## Licences\n"), "{bin}: licence texts");
        assert!(
            notices.contains("| serde | "),
            "{bin}: lists the crates of its graph"
        );
    }
}

/// The app is drawn by GPUI and the terminal client is not: the notices tell
/// the two graphs apart.
#[test]
fn the_two_graphs_differ() {
    let lulu = read("THIRD-PARTY-NOTICES-lulu.md");
    let app = read("THIRD-PARTY-NOTICES-lulu-app.md");
    assert!(app.contains("| gpui-pre | "), "the app ships GPUI");
    assert!(
        !lulu.contains("| gpui-pre | "),
        "the terminal client does not"
    );
    assert!(
        !lulu.contains("| option-ext | "),
        "option-ext is in the app's graph only"
    );
}

/// `lulu --version` names the file, and the file exists at the root.
#[test]
fn version_names_the_notices_file() {
    let out = Command::new(env!("CARGO_BIN_EXE_lulu"))
        .env("LULU_KEYRING", "memory")
        .arg("--version")
        .output()
        .expect("run lulu --version");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}");
    assert!(text.starts_with("lulu "), "{text}");
    assert!(text.contains("THIRD-PARTY-NOTICES-lulu.md"), "{text}");
    assert!(
        root().join("THIRD-PARTY-NOTICES-lulu.md").is_file(),
        "the file --version names exists"
    );
}

/// The release steps and the README name both files.
#[test]
fn the_docs_name_both_files() {
    for doc in ["README.md", "CONTRIBUTING.md"] {
        let text = read(doc);
        for bin in ["lulu", "lulu-app"] {
            assert!(
                text.contains(&format!("THIRD-PARTY-NOTICES-{bin}.md")),
                "{doc} names THIRD-PARTY-NOTICES-{bin}.md"
            );
        }
    }
}
