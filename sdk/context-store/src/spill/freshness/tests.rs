//! A spill's freshness: content hashes, workspace changes, snapshots, tool policies.

use super::*;

const SESSION: &str = "freshness-test";
const SPILL_PATH: &str = ".lulu/sessions/freshness-test/tool-cache/run-call.txt";

fn layout() -> SessionLayout {
    SessionLayout::under(Path::new(".lulu/sessions"), SESSION).unwrap()
}

/// Recorded provenance and content-addressed filenames depend on this
/// exact encoding: lowercase, zero-padded hex of SHA-256.
#[test]
fn content_sha256_is_lowercase_hex_of_sha256() {
    assert_eq!(
        content_sha256(""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        content_sha256("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

fn write_spill(workspace: &Path, content: &str) {
    std::fs::create_dir_all(workspace.join(layout().tool_cache)).unwrap();
    std::fs::write(workspace.join(SPILL_PATH), content).unwrap();
}

fn entry(content: &str, provenance: SpillProvenance) -> SpillEntry {
    SpillEntry {
        version: 2,
        record_id: "record".into(),
        session_id: SESSION.into(),
        run_id: "run".into(),
        call_id: "call".into(),
        tool: "text_search".into(),
        path: SPILL_PATH.into(),
        total_chars: content.chars().count(),
        head_chars: 10,
        tail_chars: 5,
        first_line: "result".into(),
        provenance: Some(provenance),
    }
}

#[test]
fn dependency_hashes_detect_workspace_changes_and_spill_tampering() {
    let workspace = tempfile::TempDir::new().unwrap();
    let roots = vec![workspace.path().to_path_buf()];
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    std::fs::write(workspace.path().join("src/lib.rs"), "pub fn one() {}").unwrap();
    let args = serde_json::json!({"path": "src", "pattern": "fn"});
    let before = capture_tool_basis(&roots, "text_search", &args);
    let after = capture_tool_basis(&roots, "text_search", &args);
    let content = "large search result";
    write_spill(workspace.path(), content);
    let entry = entry(
        content,
        finish_provenance(before, after, Some(&args), content),
    );

    let layout = layout();
    let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
    assert_eq!(evaluator.evaluate(&entry), FreshnessStatus::Fresh);

    let mut partial = entry.clone();
    let Some(SpillProvenance {
        basis: FreshnessBasis::Dependencies { complete, .. },
        ..
    }) = partial.provenance.as_mut()
    else {
        panic!("test entry should have dependency provenance");
    };
    *complete = false;
    let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
    assert_eq!(evaluator.evaluate(&partial), FreshnessStatus::Unknown);

    std::fs::write(workspace.path().join("src/lib.rs"), "pub fn two() {}").unwrap();
    let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
    assert!(matches!(
        evaluator.evaluate(&entry),
        FreshnessStatus::Stale { changed_paths } if changed_paths == ["src"]
    ));
    let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
    assert!(matches!(
        evaluator.evaluate(&partial),
        FreshnessStatus::Stale { .. }
    ));

    std::fs::write(workspace.path().join(SPILL_PATH), "tampered").unwrap();
    let mut evaluator = FreshnessEvaluator::new(&roots, &layout);
    assert_eq!(evaluator.evaluate(&entry), FreshnessStatus::Corrupt);
}

#[test]
fn mutation_during_generation_never_certifies_freshness() {
    let workspace = tempfile::TempDir::new().unwrap();
    let roots = vec![workspace.path().to_path_buf()];
    std::fs::write(workspace.path().join("source.rs"), "one").unwrap();
    let args = serde_json::json!({"path": "source.rs"});
    let before = dependency_basis(&roots, &args, false);
    std::fs::write(workspace.path().join("source.rs"), "two").unwrap();
    let after = dependency_basis(&roots, &args, false);
    let provenance = finish_provenance(before, after, Some(&args), "result");
    assert_eq!(provenance.basis, FreshnessBasis::Unknown);
}

#[test]
fn directory_snapshot_detects_created_and_deleted_paths() {
    let workspace = tempfile::TempDir::new().unwrap();
    let roots = vec![workspace.path().to_path_buf()];
    std::fs::create_dir(workspace.path().join("src")).unwrap();
    let args = serde_json::json!({"path": "src"});
    let empty = capture_tool_basis(&roots, "repo_map", &args);
    std::fs::write(workspace.path().join("src/new.rs"), "fn new() {}").unwrap();
    let created = capture_tool_basis(&roots, "repo_map", &args);
    assert_ne!(empty, created);
    std::fs::remove_file(workspace.path().join("src/new.rs")).unwrap();
    assert_eq!(empty, capture_tool_basis(&roots, "repo_map", &args));
}

#[test]
fn tool_families_choose_safe_freshness_policies() {
    let workspace = tempfile::TempDir::new().unwrap();
    let roots = vec![workspace.path().to_path_buf()];
    let args = serde_json::json!({});
    assert_eq!(
        capture_tool_basis(&roots, "web_search", &args),
        FreshnessBasis::External
    );
    assert_eq!(
        capture_tool_basis(&roots, "write", &args),
        FreshnessBasis::Historical
    );
    assert_eq!(
        capture_tool_basis(&roots, "bash", &args),
        FreshnessBasis::Unknown
    );
    assert_eq!(
        capture_deliverable_basis(&roots),
        FreshnessBasis::Historical
    );
}
