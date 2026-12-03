//! The empty session's starter (`app.md` §9.16): one thing to ask, drawn from
//! the workspace itself and shown as a chip under the composer, only when
//! there is something to offer: the files the last session changed (from the
//! io capability's record).
//!
//! Nothing here is the model's: a starter is a message the person would have
//! typed, and one click sends it.

use std::path::PathBuf;
use std::sync::Arc;

use agent::capabilities_core::SessionMemory;

/// How many changed files a starter names before it only counts them.
const NAMED_FILES: usize = 2;

/// One thing to begin with: the words on the chip and the message one click
/// sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Starter {
    pub text: String,
    pub prompt: String,
}

impl Starter {
    /// The words on the chip.
    #[must_use]
    pub fn text(&self) -> String {
        self.text.clone()
    }
}

/// What the empty session offers: the chips under its composer, at most one;
/// none when the last session changed nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Starters {
    pub chips: Vec<Starter>,
}

/// A starter that reviews the files the last session changed.
#[must_use]
pub fn changed(paths: &[PathBuf]) -> Option<Starter> {
    if paths.is_empty() {
        return None;
    }
    let shown = |path: &PathBuf| path.to_string_lossy().into_owned();
    let count = paths.len();
    let text = if count == 1 {
        "Review the file the last session changed".to_string()
    } else {
        format!("Review the {count} files the last session changed")
    };
    let named: Vec<String> = paths.iter().take(NAMED_FILES).map(shown).collect();
    let more = count.saturating_sub(NAMED_FILES);
    let prompt = if more == 0 {
        format!(
            "Review what the last session changed: {}.",
            named.join(", ")
        )
    } else {
        format!(
            "Review what the last session changed: {} and {more} more.",
            named.join(", ")
        )
    };
    Some(Starter { text, prompt })
}

/// The empty session of `workspace`: what to begin with. It lists the
/// workspace's saved sessions itself (so what it reads is what is there when
/// it runs, not what a sidebar had read by then), then reads the last
/// session's record, which is not needed for the window to draw.
pub async fn gather(workspace: PathBuf, memory: Arc<dyn SessionMemory>) -> Starters {
    // The same list the sidebar shows: an archived session is not offered.
    let listed = crate::sessions::workspace_sessions(
        |n| agent::sessions::listed(memory.as_ref(), n, false),
        &workspace,
    )
    .await;
    let saved = crate::sessions::rows(listed, chrono::Utc::now(), crate::clock::Zone::Local);
    let mut paths = Vec::new();
    if let Some(layout) = saved.first().and_then(|last| memory.layout(&last.id)) {
        let (root, dir) = (workspace.clone(), layout.changes);
        paths = tokio::task::spawn_blocking(move || {
            lulu_sdk::capabilities::io::recorded_paths(&root, &dir)
        })
        .await
        .unwrap_or_default();
    }
    Starters {
        chips: changed(&paths).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_the_last_session_changed_are_counted_and_two_are_named_to_the_model() {
        assert_eq!(changed(&[]), None);
        let one = changed(&[PathBuf::from("src/a.rs")]).unwrap();
        assert_eq!(one.text(), "Review the file the last session changed");
        let three = changed(&[
            PathBuf::from("a.rs"),
            PathBuf::from("b.rs"),
            PathBuf::from("c.rs"),
        ])
        .unwrap();
        assert_eq!(three.text(), "Review the 3 files the last session changed");
        assert_eq!(
            three.prompt,
            "Review what the last session changed: a.rs, b.rs and 1 more."
        );
    }
}
