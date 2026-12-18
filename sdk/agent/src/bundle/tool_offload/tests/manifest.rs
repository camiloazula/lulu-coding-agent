use super::*;
use std::time::Duration;
use tempfile::TempDir;

#[tokio::test]
async fn spill_records_a_manifest_entry() {
    let dir = TempDir::new().unwrap();
    let huge = format!("first line of output\n{}", "y".repeat(9000));
    let _ = offload_if_large_to(dir.path(), "call-m1", "bash", huge, OFFLOAD_THRESHOLD).await;

    let manifest = dir.path().join(test_layout("test-session").manifest);
    let contents = std::fs::read_to_string(&manifest).unwrap();
    let entries = spill::parse_manifest(&contents);
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.call_id, "call-m1");
    assert_eq!(entry.tool, "bash");
    assert_eq!(
        entry.path,
        ".lulu/sessions/test-session/tool-cache/test-run-call-m1.txt"
    );
    assert_eq!(entry.first_line, "first line of output");
    assert_eq!(entry.head_chars, OFFLOAD_THRESHOLD / 2);
    assert_eq!(entry.tail_chars, OFFLOAD_THRESHOLD / 4);
    assert!(entry.total_chars > 9000);
    assert_eq!(entry.version, 2);
    let provenance = entry.provenance.as_ref().unwrap();
    assert!(matches!(provenance.basis, spill::FreshnessBasis::Unknown));
    assert!(provenance.captured_at_ms > 0);
    assert!(provenance.input_sha256.is_some());
}

/// The manifest's hash is of the spill file as written, whatever the result
/// looked like when the tool returned it: a pretty envelope whose text of
/// several lines the file keeps as lines. A hash of the result instead would
/// make the freshness check call every such spill corrupt, and the recall
/// drops a corrupt spill.
#[tokio::test]
async fn a_spill_of_an_envelope_with_text_is_not_read_as_corrupt() {
    let dir = TempDir::new().unwrap();
    let hits = (0..400)
        .map(|n| format!("src/file_{n}.rs:{n}: let \"quoted\" = {n};"))
        .collect::<Vec<_>>()
        .join("\n");
    let envelope = serde_json::to_string_pretty(&serde_json::json!({
        "code": "truncated",
        "summary": "the first 400 of 900 hit(s)",
        "next": "narrow `path`",
        "data": { "hits": hits, "count": 400 }
    }))
    .unwrap();
    let workspace_dirs = vec![dir.path().to_path_buf()];
    let args = serde_json::json!({ "pattern": "let" });
    let layout = test_layout("test-session");
    // As the run loop does: the provenance is finished on the result the
    // tool returned, and the model's compact body is what is offloaded.
    let provenance = spill::finish_provenance(
        spill::FreshnessBasis::Historical,
        spill::FreshnessBasis::Historical,
        Some(&args),
        &envelope,
    );
    let view = offload_if_large_in(
        ToolOffloadRequest {
            workspace_dirs: &workspace_dirs,
            call_id: "call-h1",
            tool: "text_search",
            args: &args,
            threshold: OFFLOAD_THRESHOLD,
            layout: Some(&layout),
            run_id: "test-run",
            provenance,
        },
        capabilities_core::model_body(&envelope, &[]),
    )
    .await;
    assert!(spill::parse_offload_marker(&view).is_some(), "{view}");

    let contents = std::fs::read_to_string(dir.path().join(&layout.manifest)).unwrap();
    let entries = spill::parse_manifest(&contents);
    assert_eq!(entries.len(), 1);
    let file = std::fs::read_to_string(dir.path().join(&entries[0].path)).unwrap();
    assert!(
        file.contains("\nsrc/file_7.rs:7: let \"quoted\" = 7;\n"),
        "a hit is a line of the file"
    );
    assert_eq!(
        entries[0].provenance.as_ref().unwrap().content_sha256,
        spill::content_sha256(&file)
    );
    let status = spill::FreshnessEvaluator::new(&workspace_dirs, &layout).evaluate(&entries[0]);
    assert!(
        matches!(status, spill::FreshnessStatus::Historical),
        "{status:?}"
    );
}

#[tokio::test]
async fn manifest_appends_accumulate_and_small_results_add_nothing() {
    let dir = TempDir::new().unwrap();
    let _ = offload_if_large_to(
        dir.path(),
        "call-m2",
        "bash",
        "z".repeat(9000),
        OFFLOAD_THRESHOLD,
    )
    .await;
    let _ = offload_if_large_to(
        dir.path(),
        "call-m3",
        "text_search",
        "q".repeat(9000),
        OFFLOAD_THRESHOLD,
    )
    .await;
    // Small result: no spill, no manifest line.
    let _ = offload_if_large_to(
        dir.path(),
        "call-m4",
        "bash",
        "tiny".to_string(),
        OFFLOAD_THRESHOLD,
    )
    .await;

    let contents =
        std::fs::read_to_string(dir.path().join(test_layout("test-session").manifest)).unwrap();
    let entries = spill::parse_manifest(&contents);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].call_id, "call-m2");
    assert_eq!(entries[1].call_id, "call-m3");
    assert_eq!(entries[1].tool, "text_search");
}

#[tokio::test]
async fn sessions_have_independent_manifests_and_spill_files() {
    let dir = TempDir::new().unwrap();
    let first = "a".repeat(9000);
    let second = "b".repeat(9000);
    offload_if_large_to_for_run(
        dir.path(),
        "call-1",
        "bash",
        first.clone(),
        OFFLOAD_THRESHOLD,
        SpillRun {
            session_id: "session-a",
            run_id: "run-a",
        },
    )
    .await;
    offload_if_large_to_for_run(
        dir.path(),
        "call-1",
        "bash",
        second.clone(),
        OFFLOAD_THRESHOLD,
        SpillRun {
            session_id: "session-b",
            run_id: "run-b",
        },
    )
    .await;

    let first_entries = spill::parse_manifest(
        &std::fs::read_to_string(dir.path().join(test_layout("session-a").manifest)).unwrap(),
    );
    let second_entries = spill::parse_manifest(
        &std::fs::read_to_string(dir.path().join(test_layout("session-b").manifest)).unwrap(),
    );
    assert_eq!(first_entries.len(), 1);
    assert_eq!(second_entries.len(), 1);
    assert_ne!(first_entries[0].path, second_entries[0].path);
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&first_entries[0].path)).unwrap(),
        first
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join(&second_entries[0].path)).unwrap(),
        second
    );
}

#[tokio::test]
async fn oversized_manifest_is_pruned_to_newest_lines() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join(test_layout("test-session").manifest);
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    // A manifest well over the byte cap, with recognizable line ordering.
    let filler = "x".repeat(1500);
    let lines: Vec<String> = (0..1000)
        .map(|i| {
            spill::SpillEntry {
                version: 1,
                record_id: format!("record-{i}"),
                session_id: "test-session".into(),
                run_id: "old-run".into(),
                call_id: format!("old-{i}"),
                tool: "bash".into(),
                path: format!(".lulu/sessions/test-session/tool-cache/old-{i}.txt"),
                total_chars: 1,
                head_chars: 1,
                tail_chars: 1,
                first_line: filler.clone(),
                provenance: None,
            }
            .to_line()
            .unwrap()
        })
        .collect();
    std::fs::write(&manifest, format!("{}\n", lines.join("\n"))).unwrap();

    let _ = offload_if_large_to(
        dir.path(),
        "call-new",
        "bash",
        "n".repeat(9000),
        OFFLOAD_THRESHOLD,
    )
    .await;

    let contents = std::fs::read_to_string(&manifest).unwrap();
    let entries = spill::parse_manifest(&contents);
    // Pruned to the canonical newest-line retention, then appended.
    let keep_lines = spill::manifest_write_options(Duration::from_secs(30)).keep_lines;
    assert_eq!(entries.len(), keep_lines + 1);
    assert_eq!(
        entries.first().unwrap().call_id,
        format!("old-{}", 1000 - keep_lines)
    );
    assert_eq!(entries.last().unwrap().call_id, "call-new");
}

#[tokio::test]
async fn concurrent_prune_and_appends_keep_every_new_record() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join(test_layout("test-session").manifest);
    std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    let filler = "x".repeat(1500);
    let old: Vec<String> = (0..300)
        .map(|i| {
            spill::SpillEntry {
                version: 1,
                record_id: format!("old-record-{i}"),
                session_id: "test-session".into(),
                run_id: "old-run".into(),
                call_id: format!("old-{i}"),
                tool: "bash".into(),
                path: format!(".lulu/sessions/test-session/tool-cache/old-{i}.txt"),
                total_chars: 1,
                head_chars: 1,
                tail_chars: 1,
                first_line: filler.clone(),
                provenance: None,
            }
            .to_line()
            .unwrap()
        })
        .collect();
    std::fs::write(&manifest, format!("{}\n", old.join("\n"))).unwrap();

    // Drive the locked transaction directly with an AMPLE lock budget:
    // this test asserts the no-lost-update invariant (an append that
    // happened is never dropped by a concurrent prune), not the
    // production skip-under-contention policy. With the production 250ms
    // budget a queued writer may deliberately SKIP on a loaded machine
    // (best-effort by design — first seen as a CI-only failure on the
    // starved 2-core runner); that contract is covered separately below.
    let handles: Vec<_> = (0..12)
        .map(|i| {
            let manifest = manifest.clone();
            let filler = filler.clone();
            tokio::task::spawn_blocking(move || {
                let line = spill::SpillEntry {
                    version: 1,
                    record_id: format!("new-record-{i}"),
                    session_id: "test-session".into(),
                    run_id: "new-run".into(),
                    call_id: format!("concurrent-{i}"),
                    tool: "bash".into(),
                    path: format!(".lulu/sessions/test-session/tool-cache/new-{i}.txt"),
                    total_chars: 1,
                    head_chars: 1,
                    tail_chars: 1,
                    first_line: filler,
                    provenance: None,
                }
                .to_line()
                .unwrap();
                let options = spill::manifest_write_options(Duration::from_secs(30));
                let outcome =
                    workspace_fs::append_jsonl_locked(&manifest, &format!("{line}\n"), &options)
                        .unwrap();
                assert!(
                    matches!(outcome, workspace_fs::LockedJsonlOutcome::Appended),
                    "ample-budget append must not time out"
                );
            })
        })
        .collect();
    for handle in handles {
        handle.await.unwrap();
    }

    let entries = spill::parse_manifest(&std::fs::read_to_string(&manifest).unwrap());
    for i in 0..12 {
        let id = format!("concurrent-{i}");
        assert!(
            entries.iter().any(|entry| entry.call_id == id),
            "locked manifest transaction lost {id}"
        );
    }
}

/// The full offload path's manifest append is BEST-EFFORT: under lock
/// contention a writer may skip rather than block a tool result (the
/// spill file itself is still written). So concurrency here asserts only
/// the honest contract — whatever landed is intact, nothing is torn —
/// while the strict no-lost-update invariant is proven above at the
/// transaction layer with an ample lock budget.
#[tokio::test]
async fn concurrent_offloads_append_best_effort_without_corruption() {
    let dir = TempDir::new().unwrap();
    let manifest = dir.path().join(test_layout("test-session").manifest);
    let workspace = dir.path().to_path_buf();
    let writes = (0..12).map(|i| {
        let workspace = workspace.clone();
        async move {
            let id = format!("concurrent-{i}");
            offload_if_large_to(&workspace, &id, "bash", "n".repeat(9000), OFFLOAD_THRESHOLD).await;
        }
    });
    futures::future::join_all(writes).await;

    let raw = std::fs::read_to_string(&manifest).unwrap();
    let entries = spill::parse_manifest(&raw);
    let raw_lines = raw.lines().filter(|line| !line.trim().is_empty()).count();
    assert_eq!(entries.len(), raw_lines, "torn or corrupt manifest line");
    let landed = (0..12)
        .filter(|i| {
            let id = format!("concurrent-{i}");
            entries.iter().any(|entry| entry.call_id == id)
        })
        .count();
    assert!(landed >= 1, "no concurrent append landed at all");
}
