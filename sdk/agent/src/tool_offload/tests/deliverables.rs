use super::*;
use capabilities_core::budget::WindowPlan;
use tempfile::TempDir;

#[tokio::test]
async fn deliverable_spill_writes_artifact_and_manifest() {
    let dir = TempDir::new().unwrap();
    let answer = format!("# Big report\n{}", "detail ".repeat(2000));
    let view = spill_deliverable_to(dir.path(), &answer, OFFLOAD_THRESHOLD)
        .await
        .unwrap();

    // View is a head+marker+tail pointing at an artifacts file.
    assert!(view.starts_with("# Big report"));
    assert!(view.contains(".lulu/sessions/test-session/artifacts/answer-"));
    assert!(view.chars().count() < answer.chars().count());

    // The artifact holds the full answer.
    let entry = {
        let contents =
            std::fs::read_to_string(dir.path().join(test_layout("test-session").manifest)).unwrap();
        spill::parse_manifest(&contents).pop().unwrap()
    };
    assert_eq!(entry.tool, spill::DELIVERABLE_TOOL);
    assert_eq!(entry.first_line, "# Big report");
    assert_eq!(entry.version, 2);
    assert!(matches!(
        entry.provenance.as_ref().unwrap().basis,
        spill::FreshnessBasis::Historical
    ));
    let stored = std::fs::read_to_string(dir.path().join(&entry.path)).unwrap();
    assert_eq!(stored, answer);
}

#[tokio::test]
async fn deliverable_spill_is_content_addressed_and_size_gated() {
    let dir = TempDir::new().unwrap();
    // Under threshold → no spill, no artifact dir.
    assert!(
        spill_deliverable_to(dir.path(), "short answer", OFFLOAD_THRESHOLD)
            .await
            .is_none()
    );
    // Same oversized answer twice → same artifact file, not a duplicate.
    let answer = "again ".repeat(2000);
    let v1 = spill_deliverable_to(dir.path(), &answer, OFFLOAD_THRESHOLD)
        .await
        .unwrap();
    let v2 = spill_deliverable_to(dir.path(), &answer, OFFLOAD_THRESHOLD)
        .await
        .unwrap();
    assert_eq!(v1, v2);
    let artifacts: Vec<_> =
        std::fs::read_dir(dir.path().join(test_layout("test-session").artifacts))
            .unwrap()
            .collect();
    assert_eq!(artifacts.len(), 1, "content-addressed name must dedup");
}

#[tokio::test]
async fn spill_path_displays_relative_to_workspace() {
    let dir = TempDir::new().unwrap();
    let huge = "a".repeat(10_000);
    let out = offload_if_large_to(dir.path(), "call-5", "bash", huge, OFFLOAD_THRESHOLD).await;
    // Path in the marker is workspace-relative, not absolute.
    let abs = dir.path().to_string_lossy().to_string();
    assert!(
        !out.contains(&abs),
        "absolute workspace path must not leak into marker"
    );
    assert!(out.contains(".lulu/sessions/test-session/tool-cache/test-run-call-5.txt"));
}

#[tokio::test]
async fn fallback_on_path_with_no_workspace_returns_original() {
    // Use a non-writable path so create_dir_all fails. /dev/null
    // is a regular file on macOS; trying to mkdir under it errors
    // cleanly without breaking anything.
    let huge = "a".repeat(10_000);
    let out = offload_if_large_to(
        Path::new("/dev/null/nope"),
        "call-6",
        "bash",
        huge.clone(),
        OFFLOAD_THRESHOLD,
    )
    .await;
    assert_eq!(out, huge, "filesystem error must return original unchanged");
}

/// A deliverable's budget counts characters too: exactly the budget in
/// multi-byte characters stays whole, one more spills.
#[tokio::test]
async fn deliverable_threshold_counts_characters_not_bytes() {
    let dir = TempDir::new().unwrap();
    let exactly = "é".repeat(OFFLOAD_THRESHOLD);
    assert!(exactly.len() > OFFLOAD_THRESHOLD);
    assert!(
        spill_deliverable_to(dir.path(), &exactly, OFFLOAD_THRESHOLD)
            .await
            .is_none()
    );
    let over = "é".repeat(OFFLOAD_THRESHOLD + 1);
    assert!(spill_deliverable_to(dir.path(), &over, OFFLOAD_THRESHOLD)
        .await
        .is_some());
}

/// A saved conversation is cut to `MAX_ASSISTANT_TEXT_BYTES` on every load
/// (`model::normalize_messages_default`), and the next save writes the cut
/// back. An answer is kept whole up to the deliverable budget, and a longer
/// one is kept as head, marker and tail; the cap must hold the largest of
/// both, counted in bytes, or the load cuts the marker off the answer.
#[test]
fn the_assistant_cap_holds_the_largest_kept_answer() {
    let largest = [1_000, 8_000, 100_000, 1_000_000, 10_000_000]
        .into_iter()
        .map(|window| WindowPlan::new(window).deliverable_offload_chars)
        .max()
        .unwrap();
    assert_eq!(
        largest,
        OFFLOAD_THRESHOLD * 2,
        "the largest deliverable budget is the offload cap doubled"
    );

    // Four bytes to the character, the widest UTF-8 allows.
    let wide = '\u{1F600}';
    let unspilled: String = std::iter::repeat_n(wide, largest).collect();
    assert!(unspilled.chars().count() <= largest);
    assert!(
        unspilled.len() <= model::MAX_ASSISTANT_TEXT_BYTES,
        "an answer at the budget, {} bytes, is cut on load",
        unspilled.len()
    );

    // A spilled view: head and tail at the threshold, and the marker with a
    // long path (a deep workspace, a long session id).
    let answer: String = std::iter::repeat_n(wide, largest * 3).collect();
    let path = format!(
        ".lulu/sessions/{}/artifacts/answer-{}.md",
        "s".repeat(200),
        "f".repeat(64)
    );
    let view = build_truncated_view(&answer, &path, largest);
    assert!(spill::parse_offload_marker(&view).is_some(), "{view}");
    assert!(
        view.len() <= model::MAX_ASSISTANT_TEXT_BYTES,
        "a spilled view, {} bytes, is cut on load",
        view.len()
    );

    // And the load leaves both whole, marker included.
    for kept in [unspilled, view] {
        let loaded =
            model::normalize_messages_default(vec![model::Message::assistant_text(kept.clone())]);
        assert_eq!(loaded[0].text_content(), kept);
    }
}
