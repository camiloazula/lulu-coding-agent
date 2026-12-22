//! A project's sources are the io capability's workspace folders: the first is
//! where relative paths and the shell start, and every one may be read and
//! written by absolute path.

use crate::capability::*;
use crate::state::{BashOutput, ReadOutput, MAX_FILE_BYTES};
use capabilities_core::workspace_fs::slash_spelled;
use std::path::Path;
use std::time::Duration;

fn file(read: ReadOutput) -> Vec<u8> {
    match read {
        ReadOutput::File(bytes) => bytes,
        other => panic!("not a file: {other:?}"),
    }
}

#[tokio::test]
async fn every_folder_is_reachable_and_the_first_is_where_paths_start() {
    let (first, second, outside) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let io = LocalIo::with_workspace(vec![
        first.path().to_path_buf(),
        second.path().to_path_buf(),
    ])
    .unwrap()
    .without_sandbox();
    let inner = &io.inner;

    let in_b = second.path().join("lib.rs");
    inner.write(&in_b, b"in b").await.unwrap();
    assert_eq!(std::fs::read(&in_b).unwrap(), b"in b");
    assert_eq!(
        file(inner.read(&in_b, MAX_FILE_BYTES).await.unwrap()),
        b"in b"
    );

    inner.write(Path::new("main.rs"), b"in a").await.unwrap();
    assert_eq!(
        std::fs::read(first.path().join("main.rs")).unwrap(),
        b"in a"
    );
    assert!(
        !second.path().join("main.rs").exists(),
        "relative is under a"
    );

    // A path under neither folder is the permission gate's to decide,
    // before the call runs: the tool reads and writes it as it is.
    let notes = outside.path().join("notes.txt");
    std::fs::write(&notes, b"beside").unwrap();
    assert_eq!(
        file(inner.read(&notes, MAX_FILE_BYTES).await.unwrap()),
        b"beside"
    );
    let new = outside.path().join("new").join("file.json");
    inner.write(&new, b"{}").await.unwrap();
    assert_eq!(std::fs::read(&new).unwrap(), b"{}");

    let ctx = CapabilityContext::detached();
    // Git Bash spells a folder its own way; `-W` asks for Windows'.
    let print = if cfg!(windows) { "pwd -W" } else { "pwd" };
    // The disk's name of what was printed: Windows has a short one too.
    let pwd = |out: BashOutput| dunce::canonicalize(out.stdout.trim()).unwrap();
    let started = inner
        .bash(&ctx, print, Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(pwd(started), dunce::canonicalize(first.path()).unwrap());
    // A `cd` into the second folder stays: it is inside the workspace.
    let cd = format!("cd {}", slash_spelled(second.path()));
    inner
        .bash(&ctx, &cd, Duration::from_secs(30))
        .await
        .unwrap();
    let moved = inner
        .bash(&ctx, print, Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(pwd(moved), dunce::canonicalize(second.path()).unwrap());
}

/// A source that is not there (a disk not mounted) takes nothing from the
/// others: the first folder still reads and writes.
#[tokio::test]
async fn a_missing_second_folder_leaves_the_first_working() {
    let (first, elsewhere) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // Beside the first folder, not inside it, so the first grants nothing
    // under it.
    let missing = elsewhere.path().join("gone");
    let io = LocalIo::with_workspace(vec![first.path().to_path_buf(), missing]).unwrap();
    io.inner.write(Path::new("x.txt"), b"x").await.unwrap();
    assert_eq!(
        file(
            io.inner
                .read(Path::new("x.txt"), MAX_FILE_BYTES)
                .await
                .unwrap()
        ),
        b"x"
    );
}
