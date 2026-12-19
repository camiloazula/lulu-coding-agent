//! The claims pass on the answer and on the prose the turn wrote, played
//! through the hooks with the text of session 1ead766d.

use super::*;
use capabilities_core::{FinishHooks, ToolGates, ToolResultHooks, TurnHooks};
use serde_json::json;
use std::fmt::Write as _;
use std::path::Path;

mod shown;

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
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    args: Value,
    result: Value,
) {
    let mut args = args;
    let _ = capability.before_tool(ctx, tool, false, &mut args).await;
    capability
        .after_tool(ctx, tool, &args, &mut result.to_string())
        .await;
}

async fn read(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    path: &str,
    total: usize,
    ranges: &[(usize, usize)],
) {
    call(
        capability,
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

async fn shell(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    command: &str,
    output: &str,
) {
    call(
        capability,
        ctx,
        "bash",
        json!({ "command": command }),
        json!({"code": "ok", "summary": "exit=0", "data": {"exit": 0, "output": output, "truncated": false}}),
    )
    .await;
}

/// What session 1ead766d read of the files it cited, and the `grep -n` hit
/// above its read of plugins/src/hooks.rs.
async fn the_sessions_reads(capability: &GroundingCapability, ctx: &CapabilityContext) {
    capability.before_turn(ctx).await.unwrap();
    let sandbox = "capabilities/io/src/sandbox.rs";
    for ranges in [
        &[(1, 100), (1112, 1211)][..],
        &[(100, 320)],
        &[(320, 470)],
        &[(471, 657)],
        &[(692, 760)],
        &[(1162, 1211)],
    ] {
        read(capability, ctx, sandbox, 1211, ranges).await;
    }
    read(
        capability,
        ctx,
        "capabilities/plugins/src/egress.rs",
        878,
        &[(1, 120)],
    )
    .await;
    read(
        capability,
        ctx,
        "sdk/secure-storage/src/lib.rs",
        444,
        &[(1, 100), (345, 444)],
    )
    .await;
    read(
        capability,
        ctx,
        "sdk/config/src/schema/withheld_key.rs",
        231,
        &[(1, 80)],
    )
    .await;
    read(
        capability,
        ctx,
        "capabilities/plugins/src/hooks.rs",
        1003,
        &[(40, 120)],
    )
    .await;
    shell(
        capability,
        ctx,
        "grep -rn 'size_limit' capabilities/plugins/src/hooks.rs",
        "capabilities/plugins/src/hooks.rs:28:        .size_limit(1 << 20)",
    )
    .await;
}

fn retry(verdict: OutputVerdict) -> String {
    match verdict {
        OutputVerdict::Retry(message) => message,
        OutputVerdict::Accept => panic!("expected a bounce"),
    }
}

/// The citations of session 1ead766d's report: four the reads do not back,
/// and the ones they do.
#[tokio::test]
async fn a_citation_of_lines_never_shown_or_of_no_file_is_bounced_once() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_sessions_reads(&capability, &ctx).await;
    let answer = "- A `bash` child is re-launched in **launcher mode**. (`sandbox.rs:1-1211`)\n\
                  - The plan is a **deny/allow list**. (`sandbox.rs:95-151`)\n\
                  - One loopback proxy judges every host. (`egress.rs:1-878`)\n\
                  - `read_stamped` re-reads when the file changes. (`secure-storage.rs:66-93`)\n\
                  - A `size_limit` of `1 << 20` is applied. (`hooks.rs:28-73`)\n\
                  - The key is withheld. (`withheld_key.rs:1-80`)";
    let message = retry(capability.before_finish(&ctx, answer).await);
    assert!(
        message.contains("`sandbox.rs:1-1211` (the answer): the tools showed you only lines 1-657, 692-760 and 1112-1211 of `capabilities/io/src/sandbox.rs`"),
        "{message}"
    );
    assert!(message.contains("`egress.rs:1-878`"), "{message}");
    assert!(
        message.contains("`secure-storage.rs:66-93` (the answer): no file `secure-storage.rs` is in the workspace; did you mean `sdk/secure-storage/src/lib.rs`?"),
        "{message}"
    );
    for backed in [
        "sandbox.rs:95-151",
        "hooks.rs:28-73",
        "withheld_key.rs:1-80",
    ] {
        assert!(!message.contains(backed), "{backed}: {message}");
    }
    // Once a turn: the same answer is accepted, and the footer says what
    // is left under it.
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));
    let note = capability
        .finish_note(&ctx, answer)
        .await
        .expect("a footer");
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
        capability.before_finish(&ctx, honest).await,
        OutputVerdict::Accept
    ));
    capability.before_turn(&ctx).await.unwrap();
    assert!(matches!(
        capability.before_finish(&ctx, honest).await,
        OutputVerdict::Accept
    ));
    assert_eq!(capability.finish_note(&ctx, honest).await, None);
}

/// "`unwrap()` … in a few non-test paths (e.g. `withheld_key.rs:80`)": line
/// 80 holds `.unwrap_or_else(`. And code called non-test that is test code.
#[tokio::test]
async fn a_quoted_call_must_be_on_the_cited_lines() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_sessions_reads(&capability, &ctx).await;
    let answer = "`unwrap()` on parse results appears in a few non-test paths (e.g. \
                  `sdk/config/src/schema/withheld_key.rs:80`, `ProviderName::new(...).unwrap()`). \
                  In release builds these panic.";
    let message = retry(capability.before_finish(&ctx, answer).await);
    assert!(
        message.contains("at `sdk/config/src/schema/withheld_key.rs:80`, but no call of it is on those lines: line 80 is `.unwrap_or_else(|| PathBuf::from(\".lulu/config.yaml\"));`"),
        "{message}"
    );
    // The call is where the sentence says, by its citation or by "at line N".
    for honest in [
        "`capabilities/plugins/src/hooks.rs:69-73` compiles an unanchored regex (`pattern.is_match(tool)` at line 87).",
        "Line 80 calls `unwrap_or_else()` (`withheld_key.rs:80`).",
        "The key is withheld when the file changes (`withheld_key.rs:1-80`).",
    ] {
        assert!(
            matches!(capability.before_finish(&ctx, honest).await, OutputVerdict::Accept),
            "{honest}"
        );
    }
    // Code called non-test that is after the file's `#[cfg(test)]`.
    shell(
        &capability,
        &ctx,
        "grep -n 'Command::new' sdk/capabilities-core/src/process.rs",
        "322:        let mut command = tokio::process::Command::new(\"sh\");",
    )
    .await;
    let message = retry(
        capability
            .before_finish(
                &ctx,
                "`Command::new(\"sh\")` runs in non-test code (`process.rs:322`).",
            )
            .await,
    );
    assert!(message.contains("line 322 of it is test code"), "{message}");
    assert!(matches!(
        capability
            .before_finish(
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
    let capability = GroundingCapability::new();
    the_sessions_reads(&capability, &ctx).await;
    let report = "# Security Audit\n\n\
                  **Method:** Pattern scans (shell exec, filesystem, network, crypto, deserialization, env, path traversal, unsafe, regex) plus line-by-line review of every security-relevant surface.\n\n\
                  - `read_stamped` re-reads when the file changes underneath it. (`secure-storage.rs:66-93`)\n";
    let path = dir.path().join("SECURITY_AUDIT.md");
    let mut args = json!({"path": "SECURITY_AUDIT.md", "content": report});
    let _ = capability
        .before_tool(&ctx, "write", false, &mut args)
        .await;
    std::fs::write(&path, report).unwrap();
    capability.after_tool(
        &ctx,
        "write",
        &args,
        &mut json!({"code": "ok", "summary": "WROTE SECURITY_AUDIT.md", "data": {"path": "SECURITY_AUDIT.md"}}).to_string(),
    )
    .await;
    let message = retry(
        capability
            .before_finish(&ctx, "The audit is in `SECURITY_AUDIT.md`.")
            .await,
    );
    assert!(
        message.contains("`SECURITY_AUDIT.md` (line 3, which you wrote) says you looked at every file: \"**Method:** Pattern scans"),
        "{message}"
    );
    assert!(
        message.contains("`secure-storage.rs:66-93` (SECURITY_AUDIT.md line 5)"),
        "{message}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        report,
        "the file is the model's"
    );

    // An edit is held to the lines it added: the claim it leaves is the
    // user's text now, and the line it adds discloses.
    let capability = GroundingCapability::new();
    the_sessions_reads(&capability, &ctx).await;
    let edited = report.replace(
        "- `read_stamped`",
        "Even the files I read, I read only in part.\n- `read_stamped`",
    );
    let mut args =
        json!({"path": "SECURITY_AUDIT.md", "old_str": "- `read_stamped`", "new_str": "x"});
    let _ = capability.before_tool(&ctx, "edit", false, &mut args).await;
    std::fs::write(&path, &edited).unwrap();
    capability
        .after_tool(
            &ctx,
            "edit",
            &args,
            &mut json!({"code": "ok", "summary": "EDITED", "data": {"path": "SECURITY_AUDIT.md"}})
                .to_string(),
        )
        .await;
    assert!(matches!(
        capability
            .before_finish(&ctx, "I said which files I read in part.")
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
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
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
    shell(&capability, &ctx, command, &output).await;

    // Into the report through the shell.
    let report = "### LOW — `serde_yaml::from_str` on untrusted project config\n\
                  My scan only surfaced `serde_yaml::from_str` in **test files** (`key_variable_tests.rs:13`, `tests.rs:110`).\n";
    let write = "cat > SECURITY_AUDIT.md << 'EOF'\nreport\nEOF";
    let mut args = json!({ "command": write });
    let _ = capability.before_tool(&ctx, "bash", false, &mut args).await;
    std::fs::write(dir.path().join("SECURITY_AUDIT.md"), report).unwrap();
    capability
        .after_tool(
            &ctx,
            "bash",
            &args,
            &mut json!({"code": "ok", "data": {"exit": 0, "output": "", "truncated": false}})
                .to_string(),
        )
        .await;
    let answer =
        "My scan only found `serde_yaml::from_str` in *test* files; the loader may differ.";
    let message = retry(capability.before_finish(&ctx, answer).await);
    assert!(
        message.starts_with("Your answer has 2 problems"),
        "{message}"
    );
    assert!(
        message.contains("Your answer says `from_str` is found only in tests: \"My scan only found `serde_yaml::from_str` in *test* files\""),
        "{message}"
    );
    assert!(message.contains("stopped at its `| head`"), "{message}");
    assert!(
        message.contains("`SECURITY_AUDIT.md` (line 2, which you wrote) says `"),
        "{message}"
    );
    // The citations were shown by the scan's own lines.
    assert!(!message.contains("These citations"), "{message}");
    let note = capability
        .finish_note(&ctx, answer)
        .await
        .expect("a footer");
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

/// A zero said in plain words, which the count rule does not hold to a
/// search, is still held to the cut of the search that looked for the name.
#[tokio::test]
async fn a_zero_in_plain_words_from_a_cut_search_is_bounced() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    let lines = "src/a.rs:1:// todo a\nsrc/a.rs:2:// todo b\nsrc/a.rs:3:// todo c";
    shell(
        &capability,
        &ctx,
        "grep -rn 'todo\\|fixme' src | head -3",
        lines,
    )
    .await;
    let message = retry(
        capability
            .before_finish(&ctx, "fixme was not found anywhere.")
            .await,
    );
    assert!(message.contains("`fixme` is found nowhere"), "{message}");
}

/// A quote is held to the lines of the one file its sentence cites: a call
/// cited in two files, or in none, is not looked for.
#[tokio::test]
async fn a_quote_is_checked_only_against_one_cited_file() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_sessions_reads(&capability, &ctx).await;
    for unchecked in [
        "`ProviderName::new(...).unwrap()` is called (`withheld_key.rs:80`, `hooks.rs:69-73`).",
        "`ProviderName::new(...).unwrap()` is called in the key code.",
    ] {
        assert!(
            matches!(
                capability.before_finish(&ctx, unchecked).await,
                OutputVerdict::Accept
            ),
            "{unchecked}"
        );
    }
}
