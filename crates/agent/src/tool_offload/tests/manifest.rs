use super::*;
use tempfile::TempDir;

#[tokio::test]
async fn spill_records_a_manifest_entry() {
    let dir = TempDir::new().unwrap();
    let huge = format!("first line of output\n{}", "y".repeat(9000));
    let _ = offload_if_large_to(dir.path(), "call-m1", "bash", huge, OFFLOAD_THRESHOLD).await;

    let manifest = dir
        .path()
        .join(spill::manifest_rel_path("test-session").unwrap());
    let contents = std::fs::read_to_string(&manifest).unwrap();
    let entries = spill::parse_manifest(&contents);
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.call_id, "call-m1");
    assert_eq!(e.tool, "bash");
    assert_eq!(
        e.path,
        ".lulu/sessions/test-session/tool-cache/test-run-call-m1.txt"
    );
    assert_eq!(e.first_line, "first line of output");
    assert_eq!(e.head_chars, OFFLOAD_THRESHOLD / 2);
    assert_eq!(e.tail_chars, OFFLOAD_THRESHOLD / 4);
    assert!(e.total_chars > 9000);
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

    let contents = std::fs::read_to_string(
        dir.path()
            .join(spill::manifest_rel_path("test-session").unwrap()),
    )
    .unwrap();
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
        "session-a",
        "run-a",
    )
    .await;
    offload_if_large_to_for_run(
        dir.path(),
        "call-1",
        "bash",
        second.clone(),
        OFFLOAD_THRESHOLD,
        "session-b",
        "run-b",
    )
    .await;

    let first_entries = spill::parse_manifest(
        &std::fs::read_to_string(
            dir.path()
                .join(spill::manifest_rel_path("session-a").unwrap()),
        )
        .unwrap(),
    );
    let second_entries = spill::parse_manifest(
        &std::fs::read_to_string(
            dir.path()
                .join(spill::manifest_rel_path("session-b").unwrap()),
        )
        .unwrap(),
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
    let manifest = dir
        .path()
        .join(spill::manifest_rel_path("test-session").unwrap());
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
    // Pruned to the newest MANIFEST_KEEP_LINES, then the new entry appended.
    assert_eq!(entries.len(), MANIFEST_KEEP_LINES + 1);
    assert_eq!(entries.first().unwrap().call_id, "old-800");
    assert_eq!(entries.last().unwrap().call_id, "call-new");
}

#[tokio::test]
async fn concurrent_prune_and_appends_keep_every_new_record() {
    let dir = TempDir::new().unwrap();
    let manifest = dir
        .path()
        .join(spill::manifest_rel_path("test-session").unwrap());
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
                }
                .to_line()
                .unwrap();
                let options = workspace_fs::LockedJsonlOptions {
                    lock_file_name: "manifest.lock",
                    max_bytes: MANIFEST_MAX_BYTES,
                    tail_read_bytes: MANIFEST_TAIL_READ_BYTES,
                    keep_lines: MANIFEST_KEEP_LINES,
                    lock_timeout: Duration::from_secs(30),
                    retry_interval: MANIFEST_LOCK_RETRY,
                };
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
    let manifest = dir
        .path()
        .join(spill::manifest_rel_path("test-session").unwrap());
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
    let raw_lines = raw.lines().filter(|l| !l.trim().is_empty()).count();
    assert_eq!(entries.len(), raw_lines, "torn or corrupt manifest line");
    let landed = (0..12)
        .filter(|i| {
            let id = format!("concurrent-{i}");
            entries.iter().any(|entry| entry.call_id == id)
        })
        .count();
    assert!(landed >= 1, "no concurrent append landed at all");
}
