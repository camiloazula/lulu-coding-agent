//! The edit gates: writes, test files and checks of their kind, and the reads line.

use super::*;

#[tokio::test]
async fn write_then_edit_is_allowed() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // model writes a new file this turn
    let mut written = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "write", &json!({"path": "src/new.rs"}), &mut written)
        .await;
    // editing it afterwards must NOT be blocked by read-before-edit
    let mut eargs = json!({"path": "src/new.rs", "old_str": "a", "new_str": "b"});
    assert!(matches!(
        capability
            .before_tool(&ctx, "edit", false, &mut eargs)
            .await,
        ToolGate::Proceed
    ));
}

#[tokio::test]
async fn denied_write_does_not_count_as_a_change() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    // a read so the turn "did work", then a DENIED write (the run loop's
    // `{"code":"error","error":...}` refusal) — must not satisfy wrote_anything()
    let mut rd = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
        .await;
    let mut denied = r#"{"code":"error","error":"denied: needs approval"}"#.to_string();
    capability
        .after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut denied)
        .await;
    // claims an edit, but the only write was denied → bounce
    assert!(matches!(
        capability
            .before_finish(&ctx, "I edited the file to fix it.")
            .await,
        OutputVerdict::Retry(_)
    ));
}

#[tokio::test]
async fn test_acl_only_blocks_after_a_failing_test() {
    let capability = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["src/foo_test.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    // read the test file so read-before-edit is satisfied
    let mut rd = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "src/foo_test.rs"}), &mut rd)
        .await;
    let mut eargs = json!({"path": "src/foo_test.rs", "old_str": "a", "new_str": "b"});
    // no failing verify yet → editing the (read) test file is allowed
    assert!(matches!(
        capability
            .before_tool(&ctx, "edit", false, &mut eargs)
            .await,
        ToolGate::Proceed
    ));
    // now a test fails this turn → editing the test file is blocked
    let mut bash = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    capability
        .after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut bash)
        .await;
    assert!(matches!(
        capability
            .before_tool(&ctx, "edit", false, &mut eargs)
            .await,
        ToolGate::Deny { .. }
    ));
}

/// A `bash` call that ran `command` and exited `exit`, heard by `capability`.
async fn bash_exited(capability: &GroundingCapability, command: &str, exit: i32) {
    let ctx = CapabilityContext::detached();
    let mut result = json!({"code": "ok", "data": {"exit": exit, "output": "out"}}).to_string();
    capability
        .after_tool(&ctx, "bash", &json!({ "command": command }), &mut result)
        .await;
}

async fn edit_gate(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    path: &str,
) -> ToolGate {
    let mut args = json!({ "path": path, "old_str": "a", "new_str": "b", "content": "c" });
    capability.before_tool(ctx, tool, false, &mut args).await
}

/// The test-file refusal follows the failed check: it stays until a check of
/// that kind passes (a passing `cargo build` does not answer a failed `cargo
/// test`), and a new failure replaces it.
#[tokio::test]
async fn the_test_file_refusal_lifts_when_a_check_of_its_kind_passes() {
    let capability = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["tests/it.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    let mut rd = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "tests/it.rs"}), &mut rd)
        .await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
    bash_exited(&capability, "cargo test", 101).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // Another kind of check passing does not lift it.
    bash_exited(&capability, "cargo build", 0).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // A check that never ran is no answer either.
    bash_exited(&capability, "just verify", 127).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // The kind that failed, passing, lifts it.
    bash_exited(&capability, "cargo test --workspace", 0).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
    // A build or lint failure sets it too, whatever the command.
    bash_exited(&capability, "cargo clippy", 101).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    // A new failure replaces the old one: only its kind lifts it.
    bash_exited(&capability, "cargo test", 101).await;
    bash_exited(&capability, "cargo clippy", 0).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    bash_exited(&capability, "cargo test", 0).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
}

/// A command that only mentions a runner and exits 1 (`grep -rn pytest src`)
/// is no failed check: the test file stays editable, and a real passing
/// `pytest` afterwards leaves a claim accepted.
#[tokio::test]
async fn a_failing_command_that_mentions_a_runner_does_not_hold_the_test_file() {
    for command in [
        "grep -rn pytest src",
        "cat Makefile.bak",
        "ls cargo test",
        "echo \"just a note\"",
    ] {
        let capability = GroundingCapability::new();
        let (_dir, ctx) = workspace_with(&["tests/it.rs"]);
        capability.before_turn(&ctx).await.unwrap();
        let mut rd = r#"{"code":"ok"}"#.to_string();
        capability
            .after_tool(&ctx, "read", &json!({"path": "tests/it.rs"}), &mut rd)
            .await;
        bash_exited(&capability, command, 1).await;
        assert!(
            matches!(
                edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
                ToolGate::Proceed
            ),
            "{command}"
        );
        bash_exited(&capability, "pytest", 0).await;
        assert!(matches!(
            capability.before_finish(&ctx, "All tests pass.").await,
            OutputVerdict::Accept
        ));
    }
    // A real failure does hold it, and the mention does not lift it.
    let capability = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["tests/it.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    let mut rd = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "tests/it.rs"}), &mut rd)
        .await;
    bash_exited(&capability, "pytest -x", 1).await;
    bash_exited(&capability, "grep -rn pytest src", 0).await;
    bash_exited(&capability, "pip install pytest-mock", 0).await;
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
}

/// `cargo test` fails, the code is edited, and a passing `cargo build` is no
/// answer: the claim is bounced, naming `cargo test`, and an existing test file
/// is still refused, until `cargo test` itself passes.
#[tokio::test]
async fn a_passing_build_leaves_the_failed_test_standing() {
    let capability = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["tests/it.rs", "src/lib.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    let mut rd = r#"{"code":"ok"}"#.to_string();
    for path in ["tests/it.rs", "src/lib.rs"] {
        capability
            .after_tool(&ctx, "read", &json!({ "path": path }), &mut rd)
            .await;
    }
    bash_exited(&capability, "cargo test", 101).await;
    capability
        .after_tool(
            &ctx,
            "edit",
            &json!({"path": "src/lib.rs"}),
            &mut r#"{"code":"ok"}"#.to_string(),
        )
        .await;
    bash_exited(&capability, "cargo build", 0).await;
    let OutputVerdict::Retry(text) = capability.before_finish(&ctx, "All tests pass.").await else {
        panic!("a build is not the test");
    };
    assert!(
        text.contains("`cargo test` failed and has not been run since"),
        "{text}"
    );
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Deny { .. }
    ));
    bash_exited(&capability, "cargo test", 0).await;
    assert!(matches!(
        capability.before_finish(&ctx, "All tests pass.").await,
        OutputVerdict::Accept
    ));
    assert!(matches!(
        edit_gate(&capability, &ctx, "edit", "tests/it.rs").await,
        ToolGate::Proceed
    ));
}

/// A test file this turn created is the model's own: it may fix it after a
/// failing check. One that existed is still refused.
#[tokio::test]
async fn a_test_file_the_turn_created_is_never_refused() {
    let dir = tempfile::tempdir().expect("workspace");
    std::fs::write(dir.path().join("old_test.py"), "x\n").unwrap();
    let capability = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    capability.before_turn(&ctx).await.unwrap();
    let args = json!({ "path": "new_test.py", "content": "c" });
    // The gate sees no file; the write lands.
    assert!(matches!(
        capability
            .before_tool(&ctx, "write", false, &mut args.clone())
            .await,
        ToolGate::Proceed
    ));
    capability
        .after_tool(&ctx, "write", &args, &mut r#"{"code":"ok"}"#.to_string())
        .await;
    std::fs::write(dir.path().join("new_test.py"), "c\n").unwrap();
    // A write the gate let through that never landed creates nothing, and a
    // file that appeared since is not created by a later write.
    let other = json!({ "path": "other_test.py", "content": "c" });
    assert!(matches!(
        capability
            .before_tool(&ctx, "write", false, &mut other.clone())
            .await,
        ToolGate::Proceed
    ));
    std::fs::write(dir.path().join("other_test.py"), "made by bash\n").unwrap();
    bash_exited(&capability, "pytest", 1).await;
    for tool in ["edit", "write"] {
        let mut again =
            json!({ "path": "new_test.py", "old_str": "c", "new_str": "d", "content": "d" });
        assert!(
            matches!(
                capability.before_tool(&ctx, tool, false, &mut again).await,
                ToolGate::Proceed
            ),
            "{tool}"
        );
    }
    // A file that was there before is refused.
    let mut old = json!({ "path": "old_test.py", "old_str": "x", "new_str": "y" });
    assert!(matches!(
        capability.before_tool(&ctx, "edit", false, &mut old).await,
        ToolGate::Deny { .. }
    ));
    let mut rewrite = other.clone();
    assert!(matches!(
        capability
            .before_tool(&ctx, "write", false, &mut rewrite)
            .await,
        ToolGate::Deny { .. }
    ));
}

/// A `write` whose target does not exist creates a test, which cannot weaken
/// an existing one: it is never refused, even with the last check failing, and
/// the file it makes may be edited after. An existing test file still is not.
#[tokio::test]
async fn creating_a_new_test_file_is_never_refused() {
    let dir = tempfile::tempdir().expect("workspace");
    std::fs::create_dir(dir.path().join("tests")).unwrap();
    std::fs::write(dir.path().join("tests/old_test.rs"), "x\n").unwrap();
    let capability = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    capability.before_turn(&ctx).await.unwrap();
    bash_exited(&capability, "cargo test", 101).await;

    let args = json!({ "path": "tests/new_test.rs", "content": "c" });
    assert!(matches!(
        capability
            .before_tool(&ctx, "write", false, &mut args.clone())
            .await,
        ToolGate::Proceed
    ));
    capability
        .after_tool(&ctx, "write", &args, &mut r#"{"code":"ok"}"#.to_string())
        .await;
    std::fs::write(dir.path().join("tests/new_test.rs"), "c\n").unwrap();
    let mut edit = json!({ "path": "tests/new_test.rs", "old_str": "c", "new_str": "d" });
    assert!(matches!(
        capability.before_tool(&ctx, "edit", false, &mut edit).await,
        ToolGate::Proceed
    ));
    // An existing test file is still refused, by edit and by write.
    for tool in ["edit", "write"] {
        let mut old = json!({
            "path": "tests/old_test.rs", "old_str": "x", "new_str": "y", "content": "y"
        });
        assert!(
            matches!(
                capability.before_tool(&ctx, tool, false, &mut old).await,
                ToolGate::Deny { .. }
            ),
            "{tool}"
        );
    }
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
    let rendered = render_reads(&["a.rs".into(), "b.rs".into()]).expect("a list");
    assert_eq!(
        rendered,
        "Files you read this turn, unchanged since: a.rs, b.rs"
    );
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
    let capability = GroundingCapability::new();
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    capability.before_turn(&ctx).await.unwrap();
    for step in steps {
        match step {
            Call(tool, path, result) => {
                let mut result = (*result).to_string();
                capability
                    .after_tool(&ctx, tool, &json!({ "path": path }), &mut result)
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
    capability.before_request(&ctx, &mut edit).await;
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

/// Session 1ead766d: the list named `sandbox.rs` after a head and a tail of
/// it as if it had been read whole. A file read in part is listed with the
/// lines read; one read whole stays a bare name.
#[tokio::test]
async fn the_reads_line_names_the_lines_of_a_file_read_in_part() {
    let head_and_tail = r#"{"code":"truncated","summary":"FILE a.rs (showing 1-100, 1162-1211 of 1211 lines, 50129 bytes)","data":{"path":"a.rs","lines":1211,"excerpt_ranges":[[1,100],[1162,1211]]}}"#;
    let whole = r#"{"code":"ok","summary":"FILE b.rs (lines 1-1 of 1)","data":{"path":"b.rs","lines":1,"excerpt_ranges":[[1,1]]}}"#;
    let tail = tail_after(&[
        Call("read", "a.rs", head_and_tail),
        Call("read", "b.rs", whole),
    ])
    .await;
    assert!(
        tail.contains("unchanged since: a.rs (lines 1-100, 1162-1211 of 1211), b.rs"),
        "{tail}"
    );
    // A later read of the rest makes it whole, and bare again.
    let rest = r#"{"code":"ok","summary":"FILE a.rs (lines 101-1161 of 1211)","data":{"path":"a.rs","lines":1211,"excerpt_ranges":[[101,1161]]}}"#;
    let tail = tail_after(&[
        Call("read", "a.rs", head_and_tail),
        Call("read", "a.rs", rest),
    ])
    .await;
    assert!(tail.contains("unchanged since: a.rs"), "{tail}");
    assert!(!tail.contains("1211"), "{tail}");
    // One line.
    let one = r#"{"code":"ok","summary":"FILE a.rs (lines 7-7 of 90)","data":{"path":"a.rs","lines":90,"excerpt_ranges":[[7,7]]}}"#;
    let tail = tail_after(&[Call("read", "a.rs", one)]).await;
    assert!(
        tail.contains("unchanged since: a.rs (line 7 of 90)"),
        "{tail}"
    );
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

/// Each refusal of grounding's is lulu's own, not the user's: it is held with
/// its kind, so a frontend shows lulu's notice and not a failure. The model's
/// reason is the one the tests above pin.
#[tokio::test]
async fn every_refusal_of_grounding_is_held_with_its_kind() {
    let held_of = |gate: ToolGate| match gate {
        ToolGate::Deny { held, .. } => held,
        other => panic!("refused, not {other:?}"),
    };

    // An edit of a file there is and the model has not read.
    let capability = GroundingCapability::new();
    let (_dir, ctx) = workspace_with(&["src/lib.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    let mut args = json!({"path": "src/lib.rs", "old_str": "a", "new_str": "b"});
    assert_eq!(
        held_of(capability.before_tool(&ctx, "edit", false, &mut args).await),
        Some(Held::ReadFirst)
    );

    // An edit of a test file, read, while a test fails.
    let (_dir, ctx) = workspace_with(&["src/foo_test.rs"]);
    capability.before_turn(&ctx).await.unwrap();
    let mut read = r#"{"code":"ok"}"#.to_string();
    capability
        .after_tool(&ctx, "read", &json!({"path": "src/foo_test.rs"}), &mut read)
        .await;
    let mut failed = r#"{"code":"ok","data":{"exit":1,"output":"FAILED"}}"#.to_string();
    capability
        .after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut failed)
        .await;
    let mut args = json!({"path": "src/foo_test.rs", "old_str": "a", "new_str": "b"});
    assert_eq!(
        held_of(capability.before_tool(&ctx, "edit", false, &mut args).await),
        Some(Held::TestWhileFailing)
    );

    // An install of a package the registry does not have.
    let registry = Registry::new(&["numpyy"]);
    assert_eq!(
        held_of(install_gate(&registry, "pip install numpyy").await),
        Some(Held::UnknownPackage)
    );
}

#[tokio::test]
async fn before_tool_blocks_edit_without_read() {
    let capability = GroundingCapability::new();
    let ctx = CapabilityContext::detached();
    let mut args = json!({"path": "definitely/not/read.rs", "old_str": "a", "new_str": "b"});
    // never read → denied
    assert!(matches!(
        capability.before_tool(&ctx, "edit", false, &mut args).await,
        ToolGate::Deny { .. }
    ));
    // a non-edit tool is never gated here
    let mut bargs = json!({"command": "ls"});
    assert!(matches!(
        capability
            .before_tool(&ctx, "bash", false, &mut bargs)
            .await,
        ToolGate::Proceed
    ));
}

#[tokio::test]
async fn before_tool_blocks_editing_existing_test_file() {
    // Use this very source file's sibling test path shape: a path under a
    // `/tests/` segment that EXISTS would be blocked. We assert the pure
    // heuristic instead (existence is environment-dependent).
    assert!(is_test_path("sdk/foo/tests/it.rs"));
}
