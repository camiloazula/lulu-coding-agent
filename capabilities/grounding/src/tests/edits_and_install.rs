use super::*;
use crate::hooks::render_reads;
use capabilities_core::RequestEdit;
use serde_json::json;

#[tokio::test]
async fn write_then_edit_is_allowed() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // model writes a new file this turn
    let mut w = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "src/new.rs"}), &mut w)
        .await;
    // editing it afterwards must NOT be blocked by read-before-edit
    let mut eargs = json!({"path": "src/new.rs", "old_str": "a", "new_str": "b"});
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Proceed
    ));
}

#[tokio::test]
async fn denied_write_does_not_count_as_a_change() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // a read so the turn "did work", then a DENIED write (agent-level
    // `{"error":...}` envelope) — must not satisfy wrote_anything()
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
        .await;
    let mut denied = r#"{"error":"denied: needs approval"}"#.to_string();
    cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut denied)
        .await;
    // claims an edit, but the only write was denied → bounce
    assert!(matches!(
        cap.before_finish(&ctx, "I edited the file to fix it.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn test_acl_only_blocks_after_a_failing_test() {
    let cap = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // read the test file so read-before-edit is satisfied
    let mut rd = r#"{"code":"ok"}"#.to_string();
    cap.after_tool(&ctx, "read", &json!({"path": "src/foo_test.rs"}), &mut rd)
        .await;
    let mut eargs = json!({"path": "src/foo_test.rs", "old_str": "a", "new_str": "b"});
    // no failing verify yet → editing the (read) test file is allowed
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Proceed
    ));
    // now a test fails this turn → editing the test file is blocked
    let mut bash = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut bash)
        .await;
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut eargs).await,
        ToolGate::Deny(_)
    ));
}

#[test]
fn ecosystem_urls() {
    assert_eq!(
        Ecosystem::Pypi.url("flask"),
        "https://pypi.org/pypi/flask/json"
    );
    assert_eq!(
        Ecosystem::Npm.url("@types/node"),
        "https://registry.npmjs.org/@types/node"
    );
    assert_eq!(
        Ecosystem::Crates.url("serde"),
        "https://crates.io/api/v1/crates/serde"
    );
}

#[test]
fn parse_install_handles_each_ecosystem() {
    assert_eq!(
        parse_install_packages("pip install flask requests"),
        vec![
            (Ecosystem::Pypi, "flask".into()),
            (Ecosystem::Pypi, "requests".into())
        ]
    );
    assert_eq!(
        parse_install_packages("npm i react"),
        vec![(Ecosystem::Npm, "react".into())]
    );
    assert_eq!(
        parse_install_packages("yarn add @types/node@18"),
        vec![(Ecosystem::Npm, "@types/node".into())]
    );
    assert_eq!(
        parse_install_packages("cargo add serde"),
        vec![(Ecosystem::Crates, "serde".into())]
    );
    assert_eq!(
        parse_install_packages("uv pip install httpx"),
        vec![(Ecosystem::Pypi, "httpx".into())]
    );
    assert_eq!(
        parse_install_packages("python -m pip install numpy==1.26"),
        vec![(Ecosystem::Pypi, "numpy".into())]
    );
}

#[test]
fn parse_install_strips_versions_and_skips_non_packages() {
    // version/extra specs are stripped to the base name
    assert_eq!(
        parse_install_packages("pip install 'flask>=2' rich[jupyter]"),
        vec![
            (Ecosystem::Pypi, "flask".into()),
            (Ecosystem::Pypi, "rich".into())
        ]
    );
    // -r <file>, paths, urls, git sources are not packages
    assert!(parse_install_packages("pip install -r requirements.txt").is_empty());
    assert!(parse_install_packages("pip install -e .").is_empty());
    assert!(parse_install_packages("npm install ./local-pkg").is_empty());
    assert!(parse_install_packages("pip install git+https://github.com/x/y").is_empty());
    // bare `npm install` (from package.json) names nothing
    assert!(parse_install_packages("npm install").is_empty());
}

#[test]
fn parse_install_stops_at_trailing_flags() {
    // `--features derive` must NOT be read as a package named "derive"
    assert_eq!(
        parse_install_packages("cargo add serde --features derive"),
        vec![(Ecosystem::Crates, "serde".into())]
    );
    // leading upgrade/quiet flags are skipped, the package is still found
    assert_eq!(
        parse_install_packages("pip install -U -q black"),
        vec![(Ecosystem::Pypi, "black".into())]
    );
}

#[test]
fn parse_install_handles_chained_commands() {
    let pkgs = parse_install_packages("cd /tmp && pip install flask && echo done");
    assert_eq!(pkgs, vec![(Ecosystem::Pypi, "flask".into())]);
}

#[test]
fn test_path_heuristics() {
    assert!(is_test_path("sdk/agent/src/runtime/tests.rs"));
    assert!(is_test_path("foo/bar_test.go"));
    assert!(is_test_path("src/app.test.ts"));
    assert!(is_test_path("tests/integration.rs"));
    assert!(is_test_path("pkg/conftest.py"));
    assert!(!is_test_path("src/lib.rs"));
    assert!(!is_test_path("src/contest_results.rs")); // not a test file
}

#[test]
fn the_reads_are_listed_only_when_there_are_some() {
    assert_eq!(render_reads(&[]), None);
    let r = render_reads(&["a.rs".into(), "b.rs".into()]).expect("a list");
    assert_eq!(r, "Files you read this turn, unchanged since: a.rs, b.rs");
}

/// One step of a turn the reads-line tests play: a tool call the capability
/// hears about (the files are not touched by it), or something that happens
/// to the workspace behind the capability's back, as a `bash` call would.
#[derive(Clone, Copy)]
enum Step<'a> {
    Call(&'a str, &'a str, &'a str),
    Disk(fn(&Path)),
}
use Step::{Call, Disk};

/// The tail as `before_request` adds it, after the given calls. The
/// workspace holds `a.rs` and `b.rs`.
async fn tail_after(steps: &[Step<'_>]) -> String {
    let dir = tempfile::tempdir().expect("temp workspace");
    for name in ["a.rs", "b.rs"] {
        std::fs::write(dir.path().join(name), "fn main() {}\n").expect("fixture");
    }
    let cap = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    cap.before_turn(&ctx).await.unwrap();
    for step in steps {
        match step {
            Call(tool, path, result) => {
                let mut result = (*result).to_string();
                cap.after_tool(&ctx, tool, &json!({ "path": path }), &mut result)
                    .await;
            }
            Disk(change) => change(dir.path()),
        }
    }
    let mut messages = vec![model::Message::user("go")];
    let (mut suffix, mut tool_defs) = (String::new(), Vec::new());
    let mut edit = RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tool_defs,
    };
    cap.before_request(&ctx, &mut edit).await;
    messages
        .iter()
        .map(model::Message::text_content)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn the_reads_line_drops_a_file_the_model_changed_and_returns_it_on_a_read() {
    let ok = r#"{"code":"ok"}"#;
    let err = r#"{"code":"error"}"#;
    let tail = tail_after(&[Call("read", "a.rs", ok), Call("read", "b.rs", ok)]).await;
    assert!(
        tail.contains("Files you read this turn, unchanged since: a.rs, b.rs"),
        "{tail}"
    );
    let tail = tail_after(&[
        Call("read", "a.rs", ok),
        Call("read", "b.rs", ok),
        Call("edit", "a.rs", ok),
    ])
    .await;
    assert!(tail.contains("unchanged since: b.rs"), "{tail}");
    assert!(!tail.contains("a.rs"), "{tail}");
    let tail = tail_after(&[
        Call("read", "a.rs", ok),
        Call("edit", "a.rs", ok),
        Call("read", "a.rs", ok),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    // A failed edit changed nothing.
    let tail = tail_after(&[Call("read", "a.rs", ok), Call("edit", "a.rs", err)]).await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    // With nothing to list the line is not sent.
    let tail = tail_after(&[Call("read", "a.rs", ok), Call("write", "a.rs", ok)]).await;
    assert!(!tail.contains("unchanged since"), "{tail}");
    let tail = tail_after(&[Call("write", "new.rs", ok)]).await;
    assert!(!tail.contains("new.rs"), "{tail}");
}

#[tokio::test]
async fn a_file_changed_behind_the_ledgers_back_leaves_the_reads_line() {
    let ok = r#"{"code":"ok"}"#;
    let reads = [Call("read", "a.rs", ok), Call("read", "b.rs", ok)];
    // Untouched files stay.
    let tail = tail_after(&reads).await;
    assert!(tail.contains("unchanged since: a.rs, b.rs"), "{tail}");
    // A rewrite through the shell (`echo … >> a.rs`) takes the file out.
    let tail = tail_after(&[
        reads[0],
        reads[1],
        Disk(|dir| {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(dir.join("a.rs"))
                .unwrap();
            writeln!(file, "// added by sed").unwrap();
        }),
    ])
    .await;
    assert!(tail.contains("unchanged since: b.rs"), "{tail}");
    assert!(!tail.contains("a.rs"), "{tail}");
    // So does a rewrite of the same length, by its modification time.
    let tail = tail_after(&[
        reads[0],
        reads[1],
        Disk(|dir| {
            let path = dir.join("b.rs");
            let before = std::fs::metadata(&path).unwrap().modified().unwrap();
            std::fs::write(&path, "fn main() {}\n").unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(before + Duration::from_secs(5)).unwrap();
        }),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    assert!(!tail.contains("b.rs"), "{tail}");
    // A deleted file is not listed.
    let tail = tail_after(&[
        reads[0],
        reads[1],
        Disk(|dir| std::fs::remove_file(dir.join("a.rs")).unwrap()),
    ])
    .await;
    assert!(tail.contains("unchanged since: b.rs"), "{tail}");
    assert!(!tail.contains("a.rs"), "{tail}");
    // Read again after the change, it is listed again.
    let tail = tail_after(&[
        reads[0],
        Disk(|dir| std::fs::write(dir.join("a.rs"), "fn other() {}\n// longer\n").unwrap()),
        Call("read", "a.rs", ok),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
}

#[tokio::test]
async fn a_file_that_cannot_be_examined_is_never_listed() {
    let ok = r#"{"code":"ok"}"#;
    // Read, though the file is not there (a tool result for a path the
    // capability cannot see): there is no fingerprint to compare.
    let tail = tail_after(&[Call("read", "ghost.rs", ok)]).await;
    assert!(!tail.contains("ghost.rs"), "{tail}");
    // A symlink is never followed.
    let tail = tail_after(&[
        Disk(|dir| {
            #[cfg(unix)]
            std::os::unix::fs::symlink(dir.join("a.rs"), dir.join("link.rs")).unwrap();
            #[cfg(not(unix))]
            let _ = dir;
        }),
        Call("read", "link.rs", ok),
    ])
    .await;
    assert!(!tail.contains("link.rs"), "{tail}");
}
