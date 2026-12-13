//! Spilled content: markers, manifest lines, records, and readers that refuse links.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

#[test]
fn marker_round_trips_through_parse() {
    let path = ".lulu/sessions/session-7/tool-cache/call-7.txt";
    let m = offload_marker(1234, path);
    assert_eq!(parse_offload_marker(&m), Some(path));
    // Embedded in surrounding head/tail text, still parses.
    let body = format!("head bytes\n\n{m}\n\ntail bytes");
    assert_eq!(parse_offload_marker(&body), Some(path));
}

#[test]
fn every_marker_of_a_body_is_found() {
    let a = offload_marker(5, ".lulu/sessions/s/tool-cache/a.txt");
    let b = offload_marker(9, ".lulu/sessions/s/tool-cache/b.txt");
    let torn = "[… 5 chars truncated. Full output: \n.x. Use the `read` tool on that path to view the omitted region.]";
    let body = format!("{a}\n{torn}\nmiddle\n{b}");
    assert_eq!(
        offload_marker_paths(&body).collect::<Vec<_>>(),
        [
            ".lulu/sessions/s/tool-cache/a.txt",
            ".lulu/sessions/s/tool-cache/b.txt"
        ]
    );
    assert_eq!(offload_marker_paths("no marker").count(), 0);
}

#[test]
fn parse_rejects_non_markers() {
    assert_eq!(parse_offload_marker("no marker here"), None);
    assert_eq!(parse_offload_marker(""), None);
    // A marker whose path region is empty or torn across lines is
    // rejected rather than mis-parsed.
    let torn = "[… 5 chars truncated. Full output: \n.x. Use the `read` tool on that path to view the omitted region.]";
    assert_eq!(parse_offload_marker(torn), None);
}

#[test]
fn manifest_lines_round_trip_and_skip_garbage() {
    let e = SpillEntry {
        version: 1,
        record_id: "record-9".into(),
        session_id: "session-9".into(),
        run_id: "run-9".into(),
        call_id: "call-9".into(),
        tool: "bash".into(),
        path: ".lulu/sessions/session-9/tool-cache/call-9.txt".into(),
        total_chars: 9000,
        head_chars: 2000,
        tail_chars: 1000,
        first_line: "running 47 tests".into(),
        provenance: None,
    };
    let line = e.to_line().unwrap();
    let contents = format!("not json\n{line}\n\n{{\"torn\":");
    let parsed = parse_manifest(&contents);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].call_id, "call-9");
    assert_eq!(parsed[0].tool, "bash");
    assert_eq!(parsed[0].total_chars, 9000);
    assert_eq!(parsed[0].version, 1);
}

#[test]
fn legacy_manifest_entry_defaults_record_id() {
    let legacy = r#"{"call_id":"old","tool":"bash","path":".lulu/tool-cache/old.txt","total_chars":9,"head_chars":4,"tail_chars":2,"first_line":"old"}"#;
    let parsed = parse_manifest(legacy);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].version, 1);
    assert!(parsed[0].record_id.is_empty());
    assert!(parsed[0].session_id.is_empty());
    assert!(parsed[0].provenance.is_none());
    assert!(parsed[0].to_line().unwrap().contains(r#""version":1"#));
}

#[tokio::test]
async fn record_spill_stamps_the_layout_session() {
    let workspace = tempfile::TempDir::new().unwrap();
    let layout = layout("session-stamp");
    record_spill(
        workspace.path(),
        &layout,
        SpillRecord {
            run_id: "run-1",
            call_id: "call-1",
            tool: "bash",
            path: ".lulu/sessions/session-stamp/tool-cache/run-1-call-1.txt",
            content: "line one\nline two",
            excerpt_threshold: 8,
            provenance: None,
        },
    )
    .await;
    let raw = read_manifest_nofollow(workspace.path(), &layout).unwrap();
    let entries = parse_manifest(&raw);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].session_id, "session-stamp");
    assert_eq!(entries[0].first_line, "line one");
    assert_eq!(entries[0].version, SPILL_ENTRY_VERSION);
}

#[test]
fn first_line_caps_chars() {
    assert_eq!(first_line("hello\nworld", 10), "hello");
    assert_eq!(first_line(&"x".repeat(300), 5), "xxxxx");
    assert_eq!(first_line("", 5), "");
}

fn layout(session_id: &str) -> SessionLayout {
    SessionLayout::under(Path::new(".lulu/sessions"), session_id).unwrap()
}

#[cfg(unix)]
#[test]
fn nofollow_readers_reject_symlinked_manifest_and_spill() {
    use std::os::unix::fs::symlink;

    let workspace = tempfile::TempDir::new().unwrap();
    let outside = tempfile::TempDir::new().unwrap();
    let layout = layout("session-symlink");
    let manifest = layout.manifest.clone();
    std::fs::create_dir_all(workspace.path().join(&layout.tool_cache)).unwrap();

    let outside_manifest = outside.path().join("manifest.jsonl");
    std::fs::write(&outside_manifest, "outside manifest").unwrap();
    symlink(&outside_manifest, workspace.path().join(&manifest)).unwrap();
    assert!(
        read_manifest_nofollow(workspace.path(), &layout).is_err(),
        "manifest reads must not follow a symlink outside the workspace"
    );

    std::fs::remove_file(workspace.path().join(&manifest)).unwrap();
    std::fs::write(workspace.path().join(&manifest), "").unwrap();
    let outside_spill = outside.path().join("secret.txt");
    std::fs::write(&outside_spill, "outside spill").unwrap();
    let relative = ".lulu/sessions/session-symlink/tool-cache/call-symlink.txt";
    symlink(&outside_spill, workspace.path().join(relative)).unwrap();
    assert!(
        spill_file_len_nofollow(workspace.path(), &layout, relative).is_err(),
        "spill metadata must not follow a symlink outside the workspace"
    );
    assert!(
        read_spill_nofollow(workspace.path(), &layout, relative).is_err(),
        "spill reads must not follow a symlink outside the workspace"
    );
}

#[test]
fn manifest_reader_rejects_oversized_workspace_input() {
    let workspace = tempfile::TempDir::new().unwrap();
    let layout = layout("session-large");
    std::fs::create_dir_all(workspace.path().join(&layout.root)).unwrap();
    std::fs::write(
        workspace.path().join(&layout.manifest),
        vec![b'x'; MANIFEST_READ_MAX_BYTES as usize + 1],
    )
    .unwrap();

    let error = read_manifest_nofollow(workspace.path(), &layout).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}
