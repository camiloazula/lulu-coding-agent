//! The TUI's start: the welcome block's languages walk.

/// The longest start-up waits for the welcome block's languages; a slower
/// walk (a very large workspace) leaves them out.
const WELCOME_LANGUAGES_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// Runs the welcome's languages `walk` on a detached OS thread and hands back
/// its result's receiver, or none when the thread cannot start. Like
/// [`spawn_startup_build`](crate::startup::spawn_startup_build), it stays off
/// Tokio's blocking pool: the runtime waits for running `spawn_blocking`
/// closures when it drops, so a walk of a very large tree would hold the
/// process open after quit.
pub(crate) fn spawn_languages_walk(
    walk: impl FnOnce() -> Vec<String> + Send + 'static,
) -> Option<tokio::sync::oneshot::Receiver<Vec<String>>> {
    let (found_tx, found_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("lulu-welcome-languages".to_string())
        .spawn(move || {
            let _ = found_tx.send(walk());
        })
        .ok()?;
    Some(found_rx)
}

/// The languages `walk` found, or none when it is missing, failed, or takes
/// longer than [`WELCOME_LANGUAGES_WAIT`].
pub(crate) async fn welcome_languages(
    walk: Option<tokio::sync::oneshot::Receiver<Vec<String>>>,
) -> Vec<String> {
    let Some(walk) = walk else {
        return Vec::new();
    };
    tokio::time::timeout(WELCOME_LANGUAGES_WAIT, walk)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
