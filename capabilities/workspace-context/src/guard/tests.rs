//! The guide guard: the guides a journal read, a rebuild, other names, case-folding disks.

use super::*;
use capabilities_core::history::{HistoryEvent, Journal};

fn event(kind: HistoryKind, tool: &str, status: &str, path: &str) -> HistoryEvent {
    let mut event = HistoryEvent::new("s", "r", 1, kind);
    event.tool = Some(tool.to_string());
    event.status = Some(status.to_string());
    event.path = Some(path.to_string());
    event
}

/// The journal gives back the guides a session read, by real path, and
/// nothing else: not a failed read, a write, a file that is no guide, or
/// a guide of the same name in another folder.
#[test]
fn a_journal_gives_the_guides_that_were_read() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dunce::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(workspace.join("svc")).unwrap();
    for guide in ["AGENTS.md", "svc/AGENTS.md", "README.md"] {
        std::fs::write(workspace.join(guide), "text").unwrap();
    }
    let done = || HistoryKind::ToolCompleted;
    let events = vec![
        event(done(), "read", "ok", "AGENTS.md"),
        event(done(), "read", "ok", "svc/AGENTS.md"),
        event(done(), "read", "error", "CLAUDE.md"),
        event(done(), "write", "ok", "svc/CLAUDE.md"),
        event(done(), "read", "ok", "README.md"),
        event(HistoryKind::UserRequest, "read", "ok", "svc/CLAUDE.md"),
    ];
    let journal = Journal {
        lines: events.len(),
        events,
    };
    let read = read_in(&journal, &workspace);
    assert_eq!(
        read,
        HashSet::from([workspace.join("AGENTS.md"), workspace.join("svc/AGENTS.md")])
    );
}

/// A session with a record already is left as it is, and one with no
/// journal (a detached context) starts with none.
#[tokio::test]
async fn a_rebuild_leaves_a_session_with_a_record_alone() {
    let ctx = CapabilityContext::detached();
    rebuild(&ctx).await;
    assert!(ctx
        .session
        .state
        .get::<GuidesRead>(OWNER, GUIDES_READ)
        .is_none());
    note_read(&ctx, PathBuf::from("/ws/AGENTS.md"));
    rebuild(&ctx).await;
    assert!(guides_read(&ctx).has(Path::new("/ws/AGENTS.md")));
}

/// A guide the file system names otherwise than its convention does is
/// still one: the file a link `AGENTS.md` leads to, and (on a disk that
/// folds case) `agents.md`, which `AGENTS.md` opens.
#[test]
fn a_guide_under_another_name_is_read_as_a_guide() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dunce::canonicalize(dir.path()).unwrap();
    std::fs::write(workspace.join("CONVENTIONS.md"), "text").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        workspace.join("CONVENTIONS.md"),
        workspace.join("AGENTS.md"),
    )
    .unwrap();
    std::fs::write(workspace.join("NOTES.md"), "text").unwrap();
    let done = || HistoryKind::ToolCompleted;
    let events = vec![
        event(done(), "read", "ok", "CONVENTIONS.md"),
        event(done(), "read", "ok", "NOTES.md"),
    ];
    let journal = Journal {
        lines: events.len(),
        events,
    };
    let read = read_in(&journal, &workspace);
    #[cfg(unix)]
    assert_eq!(read, HashSet::from([workspace.join("CONVENTIONS.md")]));
    #[cfg(not(unix))]
    assert!(read.is_empty());
    // The read result's own path is the real file's, as a call records it.
    #[cfg(unix)]
    {
        let result = format!(
            r#"{{"code":"ok","data":{{"path":"{}"}}}}"#,
            workspace.join("CONVENTIONS.md").display()
        );
        let place = guide_read(
            "read",
            &serde_json::json!({}),
            &result,
            std::slice::from_ref(&workspace),
        );
        assert_eq!(place, Some(workspace.join("CONVENTIONS.md")));
    }
}

/// On a disk that folds case a guide lives as `agents.md` and is opened
/// as `AGENTS.md`: the real name is what the read is recorded under.
#[test]
fn a_guide_on_a_case_folding_disk_is_read_as_a_guide() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dunce::canonicalize(dir.path()).unwrap();
    std::fs::write(workspace.join("agents.md"), "text").unwrap();
    if !workspace.join("AGENTS.md").exists() {
        return;
    }
    let place = guide_read(
        "read",
        &serde_json::json!({ "path": "AGENTS.md" }),
        r#"{"code":"ok","data":{}}"#,
        std::slice::from_ref(&workspace),
    );
    assert_eq!(place, Some(workspace.join("agents.md")));
}
