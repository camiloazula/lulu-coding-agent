//! The welcome's languages walk: how long the start waits for it, and on which thread.

use super::*;

/// The welcome's languages: what the walk found, and none without a
/// walk, after a failed one, or past the wait.
#[tokio::test(start_paused = true)]
async fn the_welcome_waits_for_its_languages_only_so_long() {
    let (found_tx, found) = tokio::sync::oneshot::channel();
    found_tx.send(vec!["rust".to_string()]).unwrap();
    assert_eq!(welcome_languages(Some(found)).await, ["rust"]);
    assert!(welcome_languages(None).await.is_empty());
    let (failed_tx, failed) = tokio::sync::oneshot::channel::<Vec<String>>();
    drop(failed_tx);
    assert!(welcome_languages(Some(failed)).await.is_empty());
    let (_slow_tx, slow) = tokio::sync::oneshot::channel::<Vec<String>>();
    assert!(welcome_languages(Some(slow)).await.is_empty());
}

/// A walk still running at quit never holds the runtime (and so the
/// process) open, and its result still arrives when it ends.
#[test]
fn the_languages_walk_never_holds_the_runtime_open() {
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let walk = runtime
        .block_on(async {
            spawn_languages_walk(move || {
                let _ = release_rx.recv();
                vec!["rust".to_string()]
            })
        })
        .expect("the walk thread starts");
    let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        drop(runtime);
        let _ = dropped_tx.send(());
    });
    let dropped = dropped_rx.recv_timeout(std::time::Duration::from_secs(10));
    release_tx.send(()).unwrap();
    assert!(dropped.is_ok(), "the runtime waited for the walk");
    assert_eq!(walk.blocking_recv().unwrap(), ["rust"]);
}
