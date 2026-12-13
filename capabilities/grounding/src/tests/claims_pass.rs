//! The claims pass on the answer and on the prose the turn wrote, played
//! through the hooks with the text of session 1ead766d.

use super::*;
use capabilities_core::{FinishHooks, ToolGates, ToolResultHooks, TurnHooks};
use serde_json::json;
use std::fmt::Write as _;
use std::path::Path;

/// A workspace with the files session 1ead766d cited, at their sizes, and
/// the lines its quotes were about.
fn workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp workspace");
    let file = |path: &str, total: usize, lines: &[(usize, &str)]| {
        let mut text = String::new();
        for n in 1..=total {
            match lines.iter().find(|(at, _)| *at == n) {
                Some((_, line)) => text.push_str(line),
                None => {
                    let _ = write!(text, "// line {n}");
                }
            }
            text.push('\n');
        }
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    file("capabilities/io/src/sandbox.rs", 1211, &[]);
    file("capabilities/plugins/src/egress.rs", 878, &[]);
    file("sdk/secure-storage/src/lib.rs", 444, &[]);
    file(
        "sdk/config/src/schema/withheld_key.rs",
        231,
        &[
            (
                80,
                "            .unwrap_or_else(|| PathBuf::from(\".lulu/config.yaml\"));",
            ),
            (164, "#[cfg(test)]"),
        ],
    );
    file(
        "capabilities/plugins/src/hooks.rs",
        1003,
        &[(
            87,
            "            MatcherKind::Pattern(pattern) => pattern.is_match(tool),",
        )],
    );
    file(
        "sdk/capabilities-core/src/process.rs",
        400,
        &[
            (291, "#[cfg(test)]"),
            (
                322,
                "        let mut command = tokio::process::Command::new(\"sh\");",
            ),
        ],
    );
    dir
}

fn context(dir: &Path) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.to_path_buf()]);
    ctx
}

async fn call(
    cap: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    args: Value,
    result: Value,
) {
    let mut args = args;
    let _ = cap.before_tool(ctx, tool, false, &mut args).await;
    cap.after_tool(ctx, tool, &args, &mut result.to_string())
        .await;
}

async fn read(
    cap: &GroundingCapability,
    ctx: &CapabilityContext,
    path: &str,
    total: usize,
    ranges: &[(usize, usize)],
) {
    call(
        cap,
        ctx,
        "read",
        json!({ "path": path }),
        json!({
            "code": "ok",
            "summary": format!("FILE {path}"),
            "data": {"path": path, "lines": total, "excerpt_ranges": ranges}
        }),
    )
    .await;
}

async fn shell(cap: &GroundingCapability, ctx: &CapabilityContext, command: &str, output: &str) {
    call(
        cap,
        ctx,
        "bash",
        json!({ "command": command }),
        json!({"code": "ok", "summary": "exit=0", "data": {"exit": 0, "output": output, "truncated": false}}),
    )
    .await;
}

/// What session 1ead766d read of the files it cited, and the `grep -n` hit
/// above its read of plugins/src/hooks.rs.
async fn the_sessions_reads(cap: &GroundingCapability, ctx: &CapabilityContext) {
    cap.before_turn(ctx).await.unwrap();
    let sandbox = "capabilities/io/src/sandbox.rs";
    for ranges in [
        &[(1, 100), (1112, 1211)][..],
        &[(100, 320)],
        &[(320, 470)],
        &[(471, 657)],
        &[(692, 760)],
        &[(1162, 1211)],
    ] {
        read(cap, ctx, sandbox, 1211, ranges).await;
    }
    read(
        cap,
        ctx,
        "capabilities/plugins/src/egress.rs",
        878,
        &[(1, 120)],
    )
    .await;
    read(
        cap,
        ctx,
        "sdk/secure-storage/src/lib.rs",
        444,
        &[(1, 100), (345, 444)],
    )
    .await;
    read(
        cap,
        ctx,
        "sdk/config/src/schema/withheld_key.rs",
        231,
        &[(1, 80)],
    )
    .await;
    read(
        cap,
        ctx,
        "capabilities/plugins/src/hooks.rs",
        1003,
        &[(40, 120)],
    )
    .await;
    shell(
        cap,
        ctx,
        "grep -rn 'size_limit' capabilities/plugins/src/hooks.rs",
        "capabilities/plugins/src/hooks.rs:28:        .size_limit(1 << 20)",
    )
    .await;
}

fn retry(verdict: OutputVerdict) -> String {
    match verdict {
        OutputVerdict::Retry(msg) => msg,
        OutputVerdict::Accept => panic!("expected a bounce"),
    }
}

/// The citations of session 1ead766d's report: four the reads do not back,
/// and the ones they do.
#[tokio::test]
async fn a_citation_of_lines_never_shown_or_of_no_file_is_bounced_once() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    the_sessions_reads(&cap, &ctx).await;
    let answer = "- A `bash` child is re-launched in **launcher mode**. (`sandbox.rs:1-1211`)\n\
                  - The plan is a **deny/allow list**. (`sandbox.rs:95-151`)\n\
                  - One loopback proxy judges every host. (`egress.rs:1-878`)\n\
                  - `read_stamped` re-reads when the file changes. (`secure-storage.rs:66-93`)\n\
                  - A `size_limit` of `1 << 20` is applied. (`hooks.rs:28-73`)\n\
                  - The key is withheld. (`withheld_key.rs:1-80`)";
    let msg = retry(cap.before_finish(&ctx, answer).await);
    assert!(
        msg.contains("`sandbox.rs:1-1211` (the answer): the tools showed you only lines 1-657, 692-760 and 1112-1211 of `capabilities/io/src/sandbox.rs`"),
        "{msg}"
    );
    assert!(msg.contains("`egress.rs:1-878`"), "{msg}");
    assert!(
        msg.contains("`secure-storage.rs:66-93` (the answer): no file `secure-storage.rs` is in the workspace; did you mean `sdk/secure-storage/src/lib.rs`?"),
        "{msg}"
    );
    for backed in [
        "sandbox.rs:95-151",
        "hooks.rs:28-73",
        "withheld_key.rs:1-80",
    ] {
        assert!(!msg.contains(backed), "{backed}: {msg}");
    }
    // Once a turn: the same answer is accepted, and the footer says what
    // is left under it.
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));
    let note = cap.finish_note(&ctx, answer).await.expect("a footer");
    assert!(
        note.starts_with("Note from lulu (its record of the tool calls): Read in full: 0 files; in part: 5; searches cut by head: 0."),
        "{note}"
    );
    assert!(
        note.contains("Not backed by what the tools showed:\n- `sandbox.rs:1-1211`"),
        "{note}"
    );
    // Honest citations are left alone, in this turn and the next: what the
    // tools showed is the session's.
    let honest =
        "The plan is built per command (`sandbox.rs:95-151`, `sandbox.rs:20-21, 1174-1208`), \
                  and a `size_limit` bounds the matcher (`hooks.rs:28-73`).";
    assert!(matches!(
        cap.before_finish(&ctx, honest).await,
        OutputVerdict::Accept
    ));
    cap.before_turn(&ctx).await.unwrap();
    assert!(matches!(
        cap.before_finish(&ctx, honest).await,
        OutputVerdict::Accept
    ));
    assert_eq!(cap.finish_note(&ctx, honest).await, None);
}

/// "`unwrap()` … in a few non-test paths (e.g. `withheld_key.rs:80`)": line
/// 80 holds `.unwrap_or_else(`. And code called non-test that is test code.
#[tokio::test]
async fn a_quoted_call_must_be_on_the_cited_lines() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    the_sessions_reads(&cap, &ctx).await;
    let answer = "`unwrap()` on parse results appears in a few non-test paths (e.g. \
                  `sdk/config/src/schema/withheld_key.rs:80`, `ProviderName::new(...).unwrap()`). \
                  In release builds these panic.";
    let msg = retry(cap.before_finish(&ctx, answer).await);
    assert!(
        msg.contains("at `sdk/config/src/schema/withheld_key.rs:80`, but no call of it is on those lines: line 80 is `.unwrap_or_else(|| PathBuf::from(\".lulu/config.yaml\"));`"),
        "{msg}"
    );
    // The call is where the sentence says, by its citation or by "at line N".
    for honest in [
        "`capabilities/plugins/src/hooks.rs:69-73` compiles an unanchored regex (`pattern.is_match(tool)` at line 87).",
        "Line 80 calls `unwrap_or_else()` (`withheld_key.rs:80`).",
        "The key is withheld when the file changes (`withheld_key.rs:1-80`).",
    ] {
        assert!(
            matches!(cap.before_finish(&ctx, honest).await, OutputVerdict::Accept),
            "{honest}"
        );
    }
    // Code called non-test that is after the file's `#[cfg(test)]`.
    shell(
        &cap,
        &ctx,
        "grep -n 'Command::new' sdk/capabilities-core/src/process.rs",
        "322:        let mut command = tokio::process::Command::new(\"sh\");",
    )
    .await;
    let msg = retry(
        cap.before_finish(
            &ctx,
            "`Command::new(\"sh\")` runs in non-test code (`process.rs:322`).",
        )
        .await,
    );
    assert!(msg.contains("line 322 of it is test code"), "{msg}");
    assert!(matches!(
        cap.before_finish(
            &ctx,
            "`Command::new(\"sh\")` at `process.rs:322` is in the tests."
        )
        .await,
        OutputVerdict::Accept
    ));
}

/// The report of session 1ead766d, written with `write`: its claims are
/// checked as the answer's are, and the file is never touched.
#[tokio::test]
async fn the_prose_a_turn_wrote_is_held_as_the_answer_is() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    the_sessions_reads(&cap, &ctx).await;
    let report = "# Security Audit\n\n\
                  **Method:** Pattern scans (shell exec, filesystem, network, crypto, deserialization, env, path traversal, unsafe, regex) plus line-by-line review of every security-relevant surface.\n\n\
                  - `read_stamped` re-reads when the file changes underneath it. (`secure-storage.rs:66-93`)\n";
    let path = dir.path().join("SECURITY_AUDIT.md");
    let mut args = json!({"path": "SECURITY_AUDIT.md", "content": report});
    let _ = cap.before_tool(&ctx, "write", false, &mut args).await;
    std::fs::write(&path, report).unwrap();
    cap.after_tool(
        &ctx,
        "write",
        &args,
        &mut json!({"code": "ok", "summary": "WROTE SECURITY_AUDIT.md", "data": {"path": "SECURITY_AUDIT.md"}}).to_string(),
    )
    .await;
    let msg = retry(
        cap.before_finish(&ctx, "The audit is in `SECURITY_AUDIT.md`.")
            .await,
    );
    assert!(
        msg.contains("`SECURITY_AUDIT.md` (line 3, which you wrote) says you looked at every file: \"**Method:** Pattern scans"),
        "{msg}"
    );
    assert!(
        msg.contains("`secure-storage.rs:66-93` (SECURITY_AUDIT.md line 5)"),
        "{msg}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        report,
        "the file is the model's"
    );

    // An edit is held to the lines it added: the claim it leaves is the
    // user's text now, and the line it adds discloses.
    let cap = GroundingCapability::new();
    the_sessions_reads(&cap, &ctx).await;
    let edited = report.replace(
        "- `read_stamped`",
        "Even the files I read, I read only in part.\n- `read_stamped`",
    );
    let mut args =
        json!({"path": "SECURITY_AUDIT.md", "old_str": "- `read_stamped`", "new_str": "x"});
    let _ = cap.before_tool(&ctx, "edit", false, &mut args).await;
    std::fs::write(&path, &edited).unwrap();
    cap.after_tool(
        &ctx,
        "edit",
        &args,
        &mut json!({"code": "ok", "summary": "EDITED", "data": {"path": "SECURITY_AUDIT.md"}})
            .to_string(),
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, "I said which files I read in part.")
            .await,
        OutputVerdict::Accept
    ));
}

/// The YAML scan of session 1ead766d: a `head -20` cut it, and the report,
/// written through the shell, said the call was "only … in test files".
#[tokio::test]
async fn none_or_only_in_tests_from_a_cut_search_is_bounced() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    let command = "echo \"===== CONFIG SDK =====\"\n\
                   grep -rn --include=*.rs -E \"from_str|from_slice|from_reader|serde_json|toml::|yaml|from_value|\\.parse\\(|regex::\" sdk/config/src/ 2>/dev/null | grep -v '/tests/' | head -20\n\
                   echo \"===== GIT SOURCE (plugins) =====\"\n\
                   grep -rn --include=*.rs -E \"Command::new|git\" capabilities/plugins/src/source.rs | head -20";
    let mut output = String::from("===== CONFIG SDK =====\n");
    output.push_str(
        "sdk/config/src/schema/key_variable_tests.rs:13:    ProviderName::new(value).unwrap()\n",
    );
    output.push_str("sdk/config/src/schema/tests.rs:110:    let cfg: Config = serde_yaml::from_str(yaml).expect(\"parses\");\n");
    for n in 0..18 {
        let _ = writeln!(
            output,
            "sdk/config/src/schema/tests.rs:{}:    serde_json::json!(1)",
            200 + n
        );
    }
    output.push_str("===== GIT SOURCE (plugins) =====\ncapabilities/plugins/src/source.rs:218:        Command::new(\"git\")\n");
    shell(&cap, &ctx, command, &output).await;

    // Into the report through the shell.
    let report = "### LOW — `serde_yaml::from_str` on untrusted project config\n\
                  My scan only surfaced `serde_yaml::from_str` in **test files** (`key_variable_tests.rs:13`, `tests.rs:110`).\n";
    let write = "cat > SECURITY_AUDIT.md << 'EOF'\nreport\nEOF";
    let mut args = json!({ "command": write });
    let _ = cap.before_tool(&ctx, "bash", false, &mut args).await;
    std::fs::write(dir.path().join("SECURITY_AUDIT.md"), report).unwrap();
    cap.after_tool(
        &ctx,
        "bash",
        &args,
        &mut json!({"code": "ok", "data": {"exit": 0, "output": "", "truncated": false}})
            .to_string(),
    )
    .await;
    let answer =
        "My scan only found `serde_yaml::from_str` in *test* files; the loader may differ.";
    let msg = retry(cap.before_finish(&ctx, answer).await);
    assert!(msg.starts_with("Your answer has 2 problems"), "{msg}");
    assert!(
        msg.contains("Your answer says `from_str` is found only in tests: \"My scan only found `serde_yaml::from_str` in *test* files\""),
        "{msg}"
    );
    assert!(msg.contains("stopped at its `| head`"), "{msg}");
    assert!(
        msg.contains("`SECURITY_AUDIT.md` (line 2, which you wrote) says `"),
        "{msg}"
    );
    // The citations were shown by the scan's own lines.
    assert!(!msg.contains("These citations"), "{msg}");
    let note = cap.finish_note(&ctx, answer).await.expect("a footer");
    assert!(note.contains("searches cut by head: 1."), "{note}");

    // Saying the search showed only its first matches is the disclosure.
    let cap2 = GroundingCapability::new();
    cap2.before_turn(&ctx).await.unwrap();
    shell(&cap2, &ctx, command, &output).await;
    for honest in [
        "The first 20 matches of my scan for `serde_yaml::from_str` were all in test files.",
        "`serde_yaml::from_str` parses the project config in the loader.",
    ] {
        assert!(
            matches!(
                cap2.before_finish(&ctx, honest).await,
                OutputVerdict::Accept
            ),
            "{honest}"
        );
    }
}

async fn shell_failed(
    cap: &GroundingCapability,
    ctx: &CapabilityContext,
    command: &str,
    output: &str,
    exit: i32,
) {
    call(
        cap,
        ctx,
        "bash",
        json!({ "command": command }),
        json!({"code": "error", "error": "the search failed", "data": {"exit": exit, "output": output, "truncated": false}}),
    )
    .await;
}

/// A file no call on record showed may have been shown before a resume by a
/// call whose output the journal does not keep. Its citation is said in the
/// footer, not sent back. A file no walk finds, hidden and ignored ones included, still is.
#[tokio::test]
async fn a_citation_of_a_file_no_call_showed_is_only_in_the_footer() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    let answer = "`Command::new(\"sh\")` starts the shell (`process.rs:322`).";
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));
    let note = cap.finish_note(&ctx, answer).await.expect("a footer");
    assert!(
        note.contains("- `process.rs:322` (the answer): no tool call on record showed `sdk/capabilities-core/src/process.rs`"),
        "{note}"
    );
    let msg = retry(
        cap.before_finish(&ctx, "The pool is sized in `pool.rs:12`.")
            .await,
    );
    assert!(
        msg.contains("no file `pool.rs` is in the workspace"),
        "{msg}"
    );
}

/// `ci.yml:14` names `.github/workflows/ci.yml`, which the filtered walk
/// skips as hidden; a generated file the ignore rules skip is there too.
#[tokio::test]
async fn a_hidden_or_ignored_file_is_not_called_missing() {
    let dir = workspace();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
    std::fs::write(
        root.join(".github/workflows/ci.yml"),
        "on: push\n".repeat(20),
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".gitignore"), "generated/\n").unwrap();
    std::fs::create_dir_all(root.join("generated")).unwrap();
    std::fs::write(root.join("generated/schema.rs"), "fn a() {}\n".repeat(20)).unwrap();
    let ctx = context(root);
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    for answer in [
        "CI runs `cargo test` on every push (`ci.yml:14`).",
        "The schema is generated (`schema.rs:3`).",
    ] {
        assert!(
            matches!(cap.before_finish(&ctx, answer).await, OutputVerdict::Accept),
            "{answer}"
        );
        let note = cap.finish_note(&ctx, answer).await.expect("a footer");
        assert!(!note.contains("is in the workspace"), "{note}");
    }
}

/// What a `repo_map` listed and what a `grep -n` of one file printed
/// (`500:text`, no path) were shown: a citation of those lines stands.
#[tokio::test]
async fn a_repo_map_row_or_a_grep_of_one_file_shows_its_lines() {
    let dir = workspace();
    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    let answer = "The proxy connects upstream (`egress.rs:500`).";
    let msg = retry(cap.before_finish(&ctx, answer).await);
    assert!(
        msg.contains(
            "the tools showed you only lines 1-120 of `capabilities/plugins/src/egress.rs`"
        ),
        "{msg}"
    );

    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    shell(
        &cap,
        &ctx,
        "grep -n 'fn connect' capabilities/plugins/src/egress.rs | head -5",
        "500:    fn connect(&self) {",
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));

    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    call(
        &cap,
        &ctx,
        "repo_map",
        json!({"path": "capabilities/plugins/src"}),
        json!({"code": "ok", "data": {"root": "capabilities/plugins/src", "file_count": 1, "symbol_count": 2,
               "map": "capabilities/plugins/src/egress.rs: EgressProxy:450, connect:500"}}),
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));

    // A search of two files prints paths; its bare numbers are not taken.
    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    shell(
        &cap,
        &ctx,
        "grep -n 'fn connect' capabilities/plugins/src/egress.rs | sort | uniq -c",
        "      1 500:    fn connect(&self) {",
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Retry(_)
    ));
}

/// `grep -rn foo src tests 2>/dev/null | head` with `tests` missing exits 2
/// after printing its hits: they were shown.
#[tokio::test]
async fn the_hits_of_a_search_that_failed_after_printing_are_shown() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    the_sessions_reads(&cap, &ctx).await;
    shell_failed(
        &cap,
        &ctx,
        "grep -rn 'fn connect' capabilities/plugins/src missing/ 2>/dev/null | head",
        "capabilities/plugins/src/egress.rs:500:    fn connect(&self) {",
        2,
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, "The proxy connects upstream (`egress.rs:500`).")
            .await,
        OutputVerdict::Accept
    ));
}

/// "Removed the redundant `unwrap()` at `withheld_key.rs:80`" is of the file
/// before the edit: a file written or edited this session is not quoted
/// against.
#[tokio::test]
async fn a_quote_of_a_file_edited_this_session_is_not_checked() {
    let dir = workspace();
    let answer = "Removed the redundant `unwrap()` at `withheld_key.rs:80`.";
    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    let msg = retry(cap.before_finish(&ctx, answer).await);
    assert!(msg.contains("no call of it is on those lines"), "{msg}");

    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    let path = "sdk/config/src/schema/withheld_key.rs";
    call(
        &cap,
        &ctx,
        "edit",
        json!({"path": path, "old_str": ".unwrap()", "new_str": ".unwrap_or_else(|| x)"}),
        json!({"code": "ok", "summary": "EDITED", "data": {"path": path}}),
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));

    let (cap, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&cap, &ctx).await;
    shell(
        &cap,
        &ctx,
        &format!("sed -i '' 's/unwrap()/expect(\"x\")/' {path}"),
        "",
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));
}

/// A workspace under a `tests` folder is not all test code: whether a line
/// is a test's is told by its path in the workspace.
#[tokio::test]
async fn a_workspace_under_a_tests_folder_is_not_all_test_code() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tests/ws");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let mut text = String::new();
    for n in 1..=40 {
        if n == 12 {
            text.push_str("    let child = Command::new(\"sh\").spawn()?;\n");
        } else {
            let _ = writeln!(text, "// line {n}");
        }
    }
    std::fs::write(root.join("src/run.rs"), text).unwrap();
    let ctx = context(&root);
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    read(&cap, &ctx, "src/run.rs", 40, &[(1, 40)]).await;
    assert!(matches!(
        cap.before_finish(
            &ctx,
            "`Command::new(\"sh\")` runs in non-test code (`run.rs:12`)."
        )
        .await,
        OutputVerdict::Accept
    ));
}

/// `cat a.log b.log > out.txt` copies files the model did not write: they are
/// not its prose.
#[tokio::test]
async fn a_file_copied_by_cat_is_not_the_models_prose() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    std::fs::write(dir.path().join("a.md"), "I reviewed every file.\n").unwrap();
    let command = "cat a.md > notes.md";
    let mut args = json!({ "command": command });
    let _ = cap.before_tool(&ctx, "bash", false, &mut args).await;
    std::fs::copy(dir.path().join("a.md"), dir.path().join("notes.md")).unwrap();
    cap.after_tool(
        &ctx,
        "bash",
        &args,
        &mut json!({"code": "ok", "data": {"exit": 0, "output": "", "truncated": false}})
            .to_string(),
    )
    .await;
    read(
        &cap,
        &ctx,
        "capabilities/io/src/sandbox.rs",
        1211,
        &[(1, 100)],
    )
    .await;
    assert!(matches!(
        cap.before_finish(&ctx, "Copied the notes.").await,
        OutputVerdict::Accept
    ));
}

/// `sed -n '1,60p' src/fake.rs` failed (exit 1): no file, so nothing was
/// shown, and `fake.rs:20` is still a file that is not there.
#[tokio::test]
async fn a_failed_print_of_a_missing_file_shows_nothing() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    for command in ["sed -n '1,60p' src/fake.rs", "cat src/fake.rs"] {
        shell_failed(
            &cap,
            &ctx,
            command,
            "[stderr]\nsed: src/fake.rs: No such file or directory",
            1,
        )
        .await;
    }
    let msg = retry(
        cap.before_finish(&ctx, "The fake handler starts at `fake.rs:20`.")
            .await,
    );
    assert!(
        msg.contains("no file `fake.rs` is in the workspace"),
        "{msg}"
    );
}

/// The finish note reuses what the pass found on the same answer in
/// `before_finish`, until a tool call runs: then it reads again.
#[tokio::test]
async fn the_finish_note_reuses_the_pass_until_a_call_runs() {
    let dir = workspace();
    let ctx = context(dir.path());
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    let answer = "The pool is sized in `pool.rs:12`.";
    let _ = retry(cap.before_finish(&ctx, answer).await);
    // The file appears with no call: the note is the pass already run.
    std::fs::write(dir.path().join("pool.rs"), "// pool\n".repeat(20)).unwrap();
    let note = cap.finish_note(&ctx, answer).await.expect("a footer");
    assert!(
        note.contains("no file `pool.rs` is in the workspace"),
        "{note}"
    );
    // Another answer is read afresh.
    let other = "The pool is sized in `pool.rs:12` still.";
    let note = cap.finish_note(&ctx, other).await.expect("a footer");
    assert!(
        note.contains("no tool call on record showed `pool.rs`"),
        "{note}"
    );
    // A call runs: the same answer is read again.
    let _ = cap.before_finish(&ctx, answer).await;
    shell(&cap, &ctx, "ls", "pool.rs").await;
    std::fs::remove_file(dir.path().join("pool.rs")).unwrap();
    let note = cap.finish_note(&ctx, answer).await.expect("a footer");
    assert!(
        note.contains("no file `pool.rs` is in the workspace"),
        "{note}"
    );
}
