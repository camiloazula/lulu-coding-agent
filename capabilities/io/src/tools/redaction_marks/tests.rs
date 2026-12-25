//! `edit` and `write` of text with a redaction mark in it.

use std::sync::Arc;

use capabilities_core::ToolCode;

use crate::changes::ChangeRecord;
use crate::state::Inner;
use crate::tools::edit::run_edit;
use crate::tools::write::run_write;

const MARK: &str = "[redacted:generic_secret]";

struct Workspace {
    dir: tempfile::TempDir,
    inner: Arc<Inner>,
}

impl Workspace {
    fn holding(name: &str, content: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(name), content).unwrap();
        let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
        Self { dir, inner }
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(name)).ok()
    }

    async fn edit(&self, path: &str, old_str: &str, new_str: &str) -> (ToolCode, String) {
        let out = run_edit(
            &self.inner,
            &ChangeRecord::default(),
            path.into(),
            old_str.into(),
            new_str.into(),
        )
        .await;
        (out.code, out.error.unwrap_or_default())
    }

    async fn write(&self, path: &str, content: &str) -> (ToolCode, String) {
        let out = run_write(
            &self.inner,
            &ChangeRecord::default(),
            path.into(),
            content.into(),
        )
        .await;
        (out.code, out.error.unwrap_or_default())
    }
}

fn env_file() -> String {
    format!("USER=deploy\nPASSWORD={}\n", ["hunter", "22"].concat())
}

#[tokio::test]
async fn an_old_str_with_a_mark_the_file_does_not_hold_says_why_it_is_not_found() {
    let workspace = Workspace::holding(".env", &env_file());
    let (code, error) = workspace
        .edit(".env", &format!("PASSWORD={MARK}"), "PASSWORD=x")
        .await;
    assert_eq!(code, ToolCode::Error);
    assert!(
        error.starts_with(&format!("old_str holds {MARK}, a mark for text hidden")),
        "{error}"
    );
    assert!(
        error.contains("Not found in .env; no changes made; nearest lines"),
        "{error}"
    );
    assert_eq!(workspace.read(".env"), Some(env_file()));
}

#[tokio::test]
async fn a_new_str_or_content_with_a_mark_the_file_does_not_hold_is_refused() {
    let workspace = Workspace::holding(".env", &env_file());
    let rewritten = format!("USER=ops\nPASSWORD={MARK}\n");
    for (name, (code, error)) in [
        (
            "new_str",
            workspace.edit(".env", "USER=deploy", &rewritten).await,
        ),
        ("content", workspace.write(".env", &rewritten).await),
        ("content", workspace.write("new.env", &rewritten).await),
    ] {
        assert_eq!(code, ToolCode::Error, "{error}");
        assert!(
            error.starts_with(&format!("{name} holds {MARK}, a mark")),
            "{error}"
        );
        assert!(error.contains("No changes made to "), "cut short: {error}");
        assert!(error.contains("literal mark"), "{error}");
    }
    assert_eq!(workspace.read(".env"), Some(env_file()));
    assert_eq!(workspace.read("new.env"), None);
}

#[tokio::test]
async fn a_mark_the_file_holds_is_rewritten_or_moved() {
    let test = format!("assert_eq!(out, \"{MARK}\");\n// end\n");
    let workspace = Workspace::holding("tests.rs", &test);
    let renamed = test.replace("out", "scrubbed");
    let (code, error) = workspace.edit("tests.rs", &test, &renamed).await;
    assert_eq!(code, ToolCode::Ok, "{error}");
    let moved = format!("// end\nassert_eq!(out, \"{MARK}\");\n");
    let (code, error) = workspace.write("tests.rs", &moved).await;
    assert_eq!(code, ToolCode::Ok, "{error}");
    assert_eq!(workspace.read("tests.rs"), Some(moved));
    // Another rule's mark is not one the file holds.
    let (code, _) = workspace.write("tests.rs", "[redacted:email]\n").await;
    assert_eq!(code, ToolCode::Error);
}

/// One mark in a file does not let another of its kind take a secret's place.
#[tokio::test]
async fn a_file_gets_no_more_of_a_mark_than_it_holds() {
    let held = format!("# shows as {MARK}\n{}", env_file());
    let workspace = Workspace::holding(".env", &held);
    let rewritten = format!("# shows as {MARK}\nUSER=deploy\nPASSWORD={MARK}\n");
    let password = held.lines().last().unwrap();
    for (name, (code, error)) in [
        (
            "new_str",
            workspace
                .edit(".env", password, &format!("PASSWORD={MARK}"))
                .await,
        ),
        ("content", workspace.write(".env", &rewritten).await),
    ] {
        assert_eq!(code, ToolCode::Error, "{error}");
        assert!(
            error.starts_with(&format!("{name} holds {MARK}, a mark")),
            "{error}"
        );
    }
    assert_eq!(workspace.read(".env"), Some(held));
}

/// The text before the path is short enough that a long path is not cut.
#[tokio::test]
async fn a_refusal_says_what_is_true_of_the_file_and_fits_an_error() {
    let long = format!("{}.env", "p".repeat(100));
    let workspace = Workspace::holding(&long, &env_file());
    let rewritten = "PASSWORD=[redacted:connection_string]\n";
    let (_, held) = workspace.write(&long, rewritten).await;
    let new = format!("new-{long}");
    let (_, missing) = workspace.write(&new, rewritten).await;
    assert!(
        held.ends_with(&format!("No changes made to {long}")),
        "{held}"
    );
    assert!(
        missing.contains("the new file would hold the mark"),
        "{missing}"
    );
    assert!(
        missing.ends_with(&format!("No changes made to {new}")),
        "{missing}"
    );
}

/// A file that holds the mark is searched like any other: the lines near are
/// named, and nothing says the mark is hidden text.
#[tokio::test]
async fn an_unfound_old_str_keeps_its_hint() {
    let doc = format!("the mark is {MARK} in logs\n");
    let workspace = Workspace::holding("a.md", &doc);
    let (_, error) = workspace
        .edit("a.md", &format!("mark was {MARK}"), "x")
        .await;
    assert!(error.starts_with("old_str not found in a.md"), "{error}");
    assert!(error.contains("nearest lines containing `mark`"), "{error}");

    let workspace = Workspace::holding("b.md", "a mark of nothing\n");
    let (_, error) = workspace
        .edit("b.md", &format!("mark was {MARK}"), "x")
        .await;
    assert!(error.starts_with("old_str holds "), "{error}");
    assert!(
        error.ends_with("nearest lines containing `mark`: 1: a mark of nothing"),
        "{error}"
    );

    // A hint that does not fit is left out, not cut.
    let workspace = Workspace::holding("c.md", &format!("mark {}\n", "y".repeat(400)));
    let (_, error) = workspace
        .edit("c.md", &format!("mark was {MARK}"), "x")
        .await;
    assert!(error.ends_with("no changes made"), "{error}");
}

#[tokio::test]
async fn a_doc_that_names_the_mark_is_written() {
    let workspace = Workspace::holding("a.md", "text\n");
    let (code, error) = workspace
        .write(
            "a.md",
            "a secret shows as [redacted:<rule>] or [redacted:…]\n",
        )
        .await;
    assert_eq!(code, ToolCode::Ok, "{error}");
}
