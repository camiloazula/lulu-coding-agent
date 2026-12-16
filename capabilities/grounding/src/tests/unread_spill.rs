use super::*;
use crate::rules::unread_spill::norm_at;

// ── The unread-spill rule ──────────────────────────────────────────

pub(super) const SPILL_SESSION: &str = "session-r11";

pub(super) fn spill_layout() -> capabilities_core::SessionLayout {
    capabilities_core::SessionLayout::under(Path::new(".lulu/sessions"), SPILL_SESSION).unwrap()
}

async fn unread_spill_feedback(
    output: &str,
    baseline: &std::collections::HashSet<String>,
    read_norm: &std::collections::HashSet<String>,
    read_excerpts: &std::collections::HashMap<String, Vec<String>>,
    run_id: &str,
    workspace: &Path,
) -> Option<String> {
    let evidence = rules::unread_spill::TurnEvidence {
        baseline,
        read_norm,
        read_excerpts,
        shell_views: &[],
    };
    super::unread_spill_feedback(output, &evidence, &spill_layout(), run_id, workspace).await
}

/// [`unread_spill_feedback`] for a turn whose only evidence is `shell_views`.
async fn unread_spill_feedback_with_shell(
    output: &str,
    shell_views: &[ledger::reads::ShellView],
    workspace: &Path,
) -> Option<String> {
    let evidence = rules::unread_spill::TurnEvidence {
        baseline: &std::collections::HashSet::new(),
        read_norm: &std::collections::HashSet::new(),
        read_excerpts: &no_read_evidence(),
        shell_views,
    };
    super::unread_spill_feedback(output, &evidence, &spill_layout(), "run-r11", workspace).await
}

/// A workspace with one spilled file and its manifest entry. Returns the
/// tempdir guard and the workspace-relative spill path.
pub(super) fn spill_workspace(
    content: &str,
    head: usize,
    tail: usize,
) -> (tempfile::TempDir, String) {
    let dir = tempfile::TempDir::new().unwrap();
    let rel = ".lulu/sessions/session-r11/tool-cache/call-r11.txt".to_string();
    std::fs::create_dir_all(dir.path().join(spill_layout().tool_cache)).unwrap();
    std::fs::write(dir.path().join(&rel), content).unwrap();
    let entry = spill::SpillEntry {
        version: 1,
        record_id: "record-r11".into(),
        session_id: "session-r11".into(),
        run_id: "run-r11".into(),
        call_id: "call-r11".into(),
        tool: "bash".into(),
        path: rel.clone(),
        total_chars: content.chars().count(),
        head_chars: head,
        tail_chars: tail,
        first_line: spill::first_line(content, 120),
        provenance: None,
    };
    std::fs::write(
        dir.path().join(spill_layout().manifest),
        format!("{}\n", entry.to_line().unwrap()),
    )
    .unwrap();
    (dir, rel)
}

fn no_read_evidence() -> std::collections::HashMap<String, Vec<String>> {
    std::collections::HashMap::new()
}

#[tokio::test]
async fn unread_spill_bounces_citing_an_unread_spill_path() {
    let (workspace, rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let out = format!("The full log is in {rel}; it shows the build passed.");
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    let feedback = unread_spill_feedback(
        &out,
        &baseline,
        &reads,
        &no_read_evidence(),
        "run-r11",
        workspace.path(),
    )
    .await;
    assert!(feedback.is_some(), "unread spill citation must bounce");
    assert!(feedback.unwrap().contains(&rel));
}

#[tokio::test]
async fn unread_spill_accepts_when_the_spill_was_read() {
    let (workspace, rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let out = format!("The full log is in {rel}.");
    let read: std::collections::HashSet<String> =
        [norm_at(&rel, workspace.path())].into_iter().collect();
    let baseline = std::collections::HashSet::new();
    assert!(unread_spill_feedback(
        &out,
        &baseline,
        &read,
        &no_read_evidence(),
        "run-r11",
        workspace.path(),
    )
    .await
    .is_none());
}

#[tokio::test]
async fn unread_spill_ignores_entries_before_the_turn_baseline() {
    let (workspace, rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let out = format!("See {rel} from an earlier turn.");
    let empty = std::collections::HashSet::new();
    let baseline = manifest_entry_keys(workspace.path(), &spill_layout()).await;
    assert!(unread_spill_feedback(
        &out,
        &baseline,
        &empty,
        &no_read_evidence(),
        "run-r11",
        workspace.path(),
    )
    .await
    .is_none());
}

#[tokio::test]
async fn unread_spill_still_checks_new_entries_after_manifest_pruning() {
    let (workspace, rel) = spill_workspace(&"x".repeat(500), 100, 50);
    // Simulate a turn-start manifest larger than the post-prune manifest.
    // Stable identities must still recognize the surviving entry as new.
    let baseline: std::collections::HashSet<String> =
        (0..300).map(|i| format!("old-record-{i}")).collect();
    let empty = std::collections::HashSet::new();
    let out = format!("The full log is in {rel}.");
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &empty,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_some(),
        "manifest pruning must not hide a spill created this turn"
    );
}

#[tokio::test]
async fn unread_spill_ignores_spills_from_an_overlapping_run() {
    let (workspace, rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let manifest = spill_layout().manifest;
    let raw = std::fs::read_to_string(workspace.path().join(&manifest)).unwrap();
    let mut entry = spill::parse_manifest(&raw).pop().unwrap();
    entry.run_id = "other-run".into();
    std::fs::write(
        workspace.path().join(&manifest),
        format!("{}\n", entry.to_line().unwrap()),
    )
    .unwrap();

    let output = format!("The full log is in {rel}.");
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    assert!(
        unread_spill_feedback(
            &output,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_none(),
        "one run must not claim another concurrent run's spill"
    );
}

#[tokio::test]
async fn unread_spill_prioritizes_the_newest_spills_when_capped() {
    let secret = "NEWEST_SPILL_middle_quote_that_must_be_checked_0123456789";
    let (workspace, _) = spill_workspace(&"old".repeat(200), 20, 10);
    use std::io::Write as _;
    let manifest_path = workspace.path().join(spill_layout().manifest);
    for i in 1..=5 {
        let rel = format!(".lulu/sessions/session-r11/tool-cache/call-r11-{i}.txt");
        let content = if i == 5 {
            format!("{}\n{secret}\n{}", "h".repeat(20), "t".repeat(10))
        } else {
            format!("{}\nordinary-{i}\n{}", "h".repeat(20), "t".repeat(10))
        };
        std::fs::write(workspace.path().join(&rel), &content).unwrap();
        let entry = spill::SpillEntry {
            version: 1,
            record_id: format!("record-r11-{i}"),
            session_id: "session-r11".into(),
            run_id: "run-r11".into(),
            call_id: format!("call-r11-{i}"),
            tool: "bash".into(),
            path: rel,
            total_chars: content.chars().count(),
            head_chars: 20,
            tail_chars: 10,
            first_line: spill::first_line(&content, 120),
            provenance: None,
        };
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(&manifest_path)
                .unwrap(),
            "{}",
            entry.to_line().unwrap()
        )
        .unwrap();
    }

    let output = format!("The newest output contains `{secret}`.");
    assert!(
        unread_spill_feedback(
            &output,
            &std::collections::HashSet::new(),
            &std::collections::HashSet::new(),
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_some(),
        "the newest spill must remain covered when the scan is capped"
    );
}

#[tokio::test]
async fn unread_spill_bounces_a_quote_from_the_unseen_middle() {
    // head(100) + unseen middle carrying a distinctive line + tail(50).
    let secret = "MIDDLE_ONLY_marker_line_the_model_never_saw_0123456789";
    let content = format!("{}\n{}\n{}", "h".repeat(100), secret, "t".repeat(50));
    let (workspace, _rel) = spill_workspace(&content, 100, 50);
    let out = format!("The output includes `{secret}` so we are fine.");
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    let feedback = unread_spill_feedback(
        &out,
        &baseline,
        &reads,
        &no_read_evidence(),
        "run-r11",
        workspace.path(),
    )
    .await;
    let feedback = feedback.expect("unseen-middle quote must bounce");
    assert!(feedback.contains("that you were not shown"), "{feedback}");
    // The model is told what it quoted and where, so it can fix that span.
    assert!(feedback.contains(&format!("`{secret}`")), "{feedback}");
    assert!(feedback.contains("(line 2)"), "{feedback}");
    assert!(feedback.contains("around line 2"), "{feedback}");
}

#[test]
fn unread_spill_feedback_previews_a_long_span() {
    let long = "x".repeat(200);
    let cut = rules::unread_spill::preview(&long, 80);
    assert_eq!(cut.chars().count(), 81);
    assert!(cut.ends_with('…'));
    assert_eq!(rules::unread_spill::preview("short span", 80), "short span");
    assert_eq!(rules::unread_spill::preview("first\nsecond", 80), "first…");
}

#[tokio::test]
async fn unread_spill_accepts_quotes_from_the_visible_excerpts() {
    let head_line = "VISIBLE_HEAD_line_the_model_did_see_abcdefghij";
    let content = format!("{head_line}\n{}\n{}", "m".repeat(500), "t".repeat(50));
    let head_chars = head_line.len() + 10;
    let (workspace, _rel) = spill_workspace(&content, head_chars, 50);
    let out = format!("The output starts with `{head_line}`.");
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_none(),
        "a quote the model actually saw must not bounce"
    );
}

#[tokio::test]
async fn unread_spill_accepts_a_span_visible_in_any_spill_excerpt() {
    let span = "VISIBLE_ELSEWHERE_line_the_model_did_see_0123456789";
    let hidden_content = format!("{}\n{span}\n{}", "h".repeat(100), "t".repeat(50));
    let (workspace, _rel) = spill_workspace(&hidden_content, 100, 50);

    let visible_rel = ".lulu/sessions/session-r11/tool-cache/call-visible.txt";
    let visible_content = format!("{span}\n{}", "x".repeat(500));
    std::fs::write(workspace.path().join(visible_rel), &visible_content).unwrap();
    let visible = spill::SpillEntry {
        version: 1,
        record_id: "record-visible".into(),
        session_id: "session-r11".into(),
        run_id: "run-r11".into(),
        call_id: "call-visible".into(),
        tool: "bash".into(),
        path: visible_rel.into(),
        total_chars: visible_content.chars().count(),
        head_chars: span.chars().count() + 1,
        tail_chars: 50,
        first_line: span.into(),
        provenance: None,
    };
    use std::io::Write as _;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(workspace.path().join(spill_layout().manifest),)
            .unwrap(),
        "{}",
        visible.to_line().unwrap()
    )
    .unwrap();

    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    let out = format!("The output includes `{span}`.");
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_none(),
        "visibility in one spill must win over a duplicate in another's middle"
    );
}

#[tokio::test]
async fn unread_spill_partial_read_does_not_exempt_the_whole_spill() {
    let secret = "UNREAD_RANGE_marker_the_model_still_never_saw_0123456789";
    let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
    let (workspace, rel) = spill_workspace(&content, 100, 50);
    let normalized = norm_at(&rel, workspace.path());
    let reads = [normalized.clone()].into_iter().collect();
    let evidence = [(normalized, vec!["only the first requested line".into()])]
        .into_iter()
        .collect();
    let baseline = std::collections::HashSet::new();
    let out = format!("The output contains `{secret}`.");

    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &evidence,
            "run-r11",
            workspace.path()
        )
        .await
        .is_some(),
        "reading an unrelated range must not expose the whole spill"
    );
}

#[tokio::test]
async fn unread_spill_accepts_a_span_present_in_a_read_excerpt() {
    let secret = "READ_RANGE_marker_the_model_actually_saw_0123456789";
    let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
    let (workspace, rel) = spill_workspace(&content, 100, 50);
    let normalized = norm_at(&rel, workspace.path());
    let reads = [normalized.clone()].into_iter().collect();
    let evidence = [(normalized, vec![secret.into()])].into_iter().collect();
    let baseline = std::collections::HashSet::new();
    let out = format!("The output contains `{secret}`.");

    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &evidence,
            "run-r11",
            workspace.path()
        )
        .await
        .is_none(),
        "a quote returned by read is grounded"
    );
}

#[tokio::test]
async fn unread_spill_abstains_on_unmatched_quotes_and_no_manifest() {
    // Quote matches nothing on disk → abstain (can't prove fabrication).
    let (workspace, _rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let out = format!(
        "It logs `{}` at startup.",
        "a_quote_from_somewhere_else_entirely_1234567890"
    );
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    assert!(unread_spill_feedback(
        &out,
        &baseline,
        &reads,
        &no_read_evidence(),
        "run-r11",
        workspace.path(),
    )
    .await
    .is_none());
    // No manifest at all → abstain.
    let bare = tempfile::TempDir::new().unwrap();
    assert!(unread_spill_feedback(
        &out,
        &baseline,
        &reads,
        &no_read_evidence(),
        "run-r11",
        bare.path(),
    )
    .await
    .is_none());
}

/// A repo_map-shaped spill: the unseen middle lists `path` as a `"file":`
/// entry, the way the session that found this bug did.
fn repo_map_spill(path: &str) -> (tempfile::TempDir, String) {
    let content = format!(
        "{}\n    {{\n        \"file\": \"{path}\",\n        \"language\": \"rust\"\n    }},\n{}",
        "h".repeat(100),
        "t".repeat(50)
    );
    spill_workspace(&content, 100, 50)
}

#[tokio::test]
async fn unread_spill_accepts_a_workspace_path_listed_in_the_unseen_middle() {
    let path = "sdk/capabilities-core/src/session_state.rs";
    let (workspace, _rel) = repo_map_spill(path);
    std::fs::create_dir_all(workspace.path().join("sdk/capabilities-core/src")).unwrap();
    std::fs::write(workspace.path().join(path), "pub struct SessionState;\n").unwrap();
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    let out = format!("Capability state lives in `{path}`.");
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_none(),
        "a path that exists in the workspace is a name, not a quote"
    );
}

#[tokio::test]
async fn unread_spill_accepts_a_read_path_with_a_line_suffix() {
    let path = "sdk/capabilities-core/src/session_state.rs";
    let (workspace, _rel) = repo_map_spill(path);
    let reads = [norm_at(path, workspace.path())].into_iter().collect();
    let baseline = std::collections::HashSet::new();
    let out = format!("See `{path}:42` and `{path}:42:7`.");
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_none(),
        "a path read this turn is known, whatever its line suffix"
    );
}

#[tokio::test]
async fn unread_spill_still_bounces_a_path_that_does_not_exist() {
    let path = "sdk/made-up-crate/src/never_listed_anywhere.rs";
    let (workspace, _rel) = repo_map_spill(path);
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    let out = format!("It is defined in `{path}`.");
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_some(),
        "a path known only from the unseen middle is still a reconstruction"
    );
}

#[tokio::test]
async fn unread_spill_does_not_treat_a_path_outside_the_workspace_as_a_name() {
    // The file exists, but outside the workspace: it is not the workspace's
    // to vouch for, so the quote is still checked.
    let outside = tempfile::TempDir::new().unwrap();
    let file = outside.path().join("some_file_outside_the_workspace.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let path = file.to_string_lossy().into_owned();
    let (workspace, _rel) = repo_map_spill(&path);
    let baseline = std::collections::HashSet::new();
    let reads = std::collections::HashSet::new();
    let out = format!("It lives in `{path}`.");
    assert!(
        unread_spill_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            workspace.path(),
        )
        .await
        .is_some(),
        "only workspace paths are exempt"
    );
}

/// A shell view of `command` whose output was `output`, as `after_tool`
/// records it from a bash envelope.
fn shell_view(command: &str, output: &str) -> ledger::reads::ShellView {
    let envelope = serde_json::json!({
        "code": "ok",
        "summary": "exit=0",
        "data": {"exit": 0, "output": output, "truncated": false,
                 "total_bytes": output.len()},
    })
    .to_string();
    ledger::reads::ShellView {
        command: command.into(),
        evidence: spill_evidence::shell_output_evidence(&envelope, usize::MAX)
            .expect("an envelope with output"),
    }
}

#[tokio::test]
async fn unread_spill_accepts_a_span_seen_through_sed_on_the_spill() {
    let secret = "SHELL_SEEN_marker_line_printed_by_sed_0123456789";
    let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
    let (workspace, rel) = spill_workspace(&content, 100, 50);
    let out = format!("The output contains `{secret}`.");
    let view = shell_view(&format!("sed -n '2,3p' {rel}"), &format!("{secret}\n"));
    assert!(
        unread_spill_feedback_with_shell(&out, &[view], workspace.path())
            .await
            .is_none(),
        "text the shell printed from the spill was seen"
    );
}

#[tokio::test]
async fn unread_spill_accepts_a_span_seen_through_grep_n_by_absolute_path() {
    let secret = "SHELL_SEEN_marker_line_printed_by_grep_0123456789";
    let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
    let (workspace, rel) = spill_workspace(&content, 100, 50);
    let out = format!("The output contains `{secret}`.");
    let absolute = norm_at(&rel, workspace.path());
    let view = shell_view(
        &format!("grep -n SHELL {absolute}"),
        &format!("2:{secret}\n"),
    );
    assert!(
        unread_spill_feedback_with_shell(&out, &[view], workspace.path())
            .await
            .is_none(),
        "a grep -n line prefix does not hide what was seen"
    );
}

#[tokio::test]
async fn unread_spill_ignores_a_shell_view_of_another_file() {
    let secret = "SHELL_SEEN_marker_line_from_another_file_0123456789";
    let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
    let (workspace, _rel) = spill_workspace(&content, 100, 50);
    let out = format!("The output contains `{secret}`.");
    let view = shell_view("cat notes.md", &format!("{secret}\n"));
    assert!(
        unread_spill_feedback_with_shell(&out, &[view], workspace.path())
            .await
            .is_some(),
        "a shell view only vouches for the spill its command names"
    );
}
