//! `/title <words>`: naming the session a list shows, decided once for every
//! frontend. The name is the memory capability's
//! ([`SessionMemory::set_title`]); this reads what was typed, asks it, and
//! says the outcome in the same words in the terminal, an editor and the
//! app, whose sidebar renames through it too.

use std::path::Path;

use capabilities_core::{tidy_title, MemoryError, SessionMemory};

use crate::{present, worktree};

/// Name the session `session_id` what `words` say. `Ok` is the notice to
/// show; `Err` the reason it could not be done, also a notice.
///
/// No words, or words with nothing in them, are a usage line and change
/// nothing; `--clear` takes the name back
/// ([`present::TITLE_CLEAR_FLAG`]); a frontend with no session saved yet
/// passes `None` and is told to send a message first.
///
/// # Errors
/// The words of [`present::TITLE_USAGE`], [`present::TITLE_NOTHING_SAVED`] or
/// [`present::title_failed`].
pub async fn set(
    memory: &dyn SessionMemory,
    session_id: Option<&str>,
    words: &str,
) -> Result<String, String> {
    let clearing = words.trim().eq_ignore_ascii_case(present::TITLE_CLEAR_FLAG);
    let title = tidy_title(words);
    if title.is_none() {
        return Err(present::TITLE_USAGE.to_string());
    }
    let Some(session_id) = session_id else {
        return Err(present::TITLE_NOTHING_SAVED.to_string());
    };
    if clearing {
        return match memory.set_title(session_id, "").await {
            Ok(()) => Ok(present::TITLE_CLEARED.to_string()),
            Err(MemoryError::NotFound(_)) => Err(present::TITLE_NOTHING_SAVED.to_string()),
            Err(error) => Err(present::title_failed(&error.to_string())),
        };
    }
    let title = title.unwrap_or_default();
    match memory.set_title(session_id, &title).await {
        Ok(()) => {
            name_branch(memory, session_id, &title).await;
            Ok(present::title_set(&title))
        }
        Err(MemoryError::NotFound(_)) => Err(present::TITLE_NOTHING_SAVED.to_string()),
        Err(error) => Err(present::title_failed(&error.to_string())),
    }
}

/// A session in a worktree of its own (`crate::worktree`) has its branch
/// renamed `lulu/<title-slug>` while the branch may be: no commit of its own,
/// not pushed. When it may not, or the title has nothing to name a branch
/// with, the branch keeps its name and the title is set all the same; the
/// row and the strip show the branch as it is.
async fn name_branch(memory: &dyn SessionMemory, session_id: &str, title: &str) {
    let Some(slug) = worktree::slug(title) else {
        return;
    };
    let Some(meta) = memory.session_meta(session_id).await else {
        return;
    };
    let Some((workspace, name)) = worktree::of_cwd(Path::new(&meta.cwd)) else {
        return;
    };
    let renamed =
        tokio::task::spawn_blocking(move || worktree::rename_branch(&workspace, &name, &slug))
            .await;
    if let Ok(Err(refusal)) = renamed {
        tracing::debug!(%refusal, "a worktree's branch keeps its name");
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use capabilities_core::SessionMemory as _;
    use capability_memory::FileMemory;
    use model::Message;

    use super::*;

    async fn saved() -> (tempfile::TempDir, FileMemory, String) {
        let home = tempfile::tempdir().unwrap();
        let memory = FileMemory::at(home.path().to_path_buf());
        let id = memory.reserve_session_id(Path::new("/w")).await.unwrap();
        memory
            .save_transcript(&id, &[Message::user("fix the bridge")], "m", "/w")
            .await
            .unwrap();
        (home, memory, id)
    }

    #[tokio::test]
    async fn words_name_the_saved_session_and_say_so() {
        let (_home, memory, id) = saved().await;
        let said = set(&memory, Some(&id), "  Bridge   rewrite ").await;
        assert_eq!(said, Ok("Session titled: Bridge rewrite".to_string()));
        assert_eq!(
            memory.session_meta(&id).await.unwrap().title.as_deref(),
            Some("Bridge rewrite")
        );
    }

    #[tokio::test]
    async fn clear_takes_the_name_back() {
        let (_home, memory, id) = saved().await;
        set(&memory, Some(&id), "Bridge rewrite").await.unwrap();
        let said = set(&memory, Some(&id), " --CLEAR ").await;
        assert_eq!(said, Ok(present::TITLE_CLEARED.to_string()));
        assert_eq!(
            memory.session_meta(&id).await.unwrap().title.as_deref(),
            Some("fix the bridge")
        );
        assert_eq!(
            set(&memory, None, "--clear").await,
            Err(present::TITLE_NOTHING_SAVED.to_string())
        );
    }

    #[tokio::test]
    async fn no_words_no_session_or_nothing_saved_name_nothing_and_say_why() {
        let (_home, memory, id) = saved().await;
        assert_eq!(
            set(&memory, Some(&id), "  ").await,
            Err(present::TITLE_USAGE.to_string())
        );
        assert_eq!(
            set(&memory, None, "a name").await,
            Err(present::TITLE_NOTHING_SAVED.to_string())
        );
        assert_eq!(
            set(&memory, Some("never-saved"), "a name").await,
            Err(present::TITLE_NOTHING_SAVED.to_string())
        );
        assert_eq!(
            set(&memory, Some("../x"), "a name").await,
            Err(present::TITLE_NOTHING_SAVED.to_string()),
            "an id that names no session is no session"
        );
        assert_eq!(
            memory.session_meta(&id).await.unwrap().title.as_deref(),
            Some("fix the bridge")
        );
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .current_dir(dir)
            .args(["-c", "user.email=t@example.com", "-c", "user.name=T"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// A session saved from inside a worktree of a repository, with the
    /// worktree's folder and the repository.
    async fn in_worktree(
        home: &Path,
    ) -> (tempfile::TempDir, std::path::PathBuf, FileMemory, String) {
        let repo = tempfile::tempdir().unwrap();
        git(repo.path(), &["init", "-q", "-b", "main"]);
        git(repo.path(), &["commit", "-q", "--allow-empty", "-m", "one"]);
        let made = worktree::add(repo.path(), "ab12cd34").unwrap();
        let memory = FileMemory::at(home.to_path_buf());
        let id = memory.reserve_session_id(&made.folder).await.unwrap();
        memory
            .save_transcript(
                &id,
                &[Message::user("wrap the chips")],
                "m",
                &made.folder.to_string_lossy(),
            )
            .await
            .unwrap();
        (repo, made.folder, memory, id)
    }

    #[tokio::test]
    async fn titling_a_session_in_a_worktree_renames_its_branch_while_it_may_be() {
        let home = tempfile::tempdir().unwrap();
        let (_repo, folder, memory, id) = in_worktree(home.path()).await;
        let said = set(&memory, Some(&id), "Chips wrap under 760").await;
        assert_eq!(said, Ok("Session titled: Chips wrap under 760".to_string()));
        assert_eq!(
            git(&folder, &["branch", "--show-current"]),
            "lulu/chips-wrap-under-760"
        );

        // Clearing the title leaves the branch as it is.
        set(&memory, Some(&id), "--clear").await.unwrap();
        assert_eq!(
            git(&folder, &["branch", "--show-current"]),
            "lulu/chips-wrap-under-760"
        );

        // With a commit of its own the branch keeps its name; the title is set
        // all the same.
        git(&folder, &["commit", "-q", "--allow-empty", "-m", "work"]);
        let said = set(&memory, Some(&id), "Another name").await;
        assert_eq!(said, Ok("Session titled: Another name".to_string()));
        assert_eq!(
            git(&folder, &["branch", "--show-current"]),
            "lulu/chips-wrap-under-760"
        );
    }

    #[tokio::test]
    async fn a_title_with_nothing_for_a_branch_or_a_session_outside_a_worktree_renames_nothing() {
        let home = tempfile::tempdir().unwrap();
        let (_repo, folder, memory, id) = in_worktree(home.path()).await;
        set(&memory, Some(&id), "日本語").await.unwrap();
        assert_eq!(git(&folder, &["branch", "--show-current"]), "lulu/ab12cd34");

        let (_other_home, plain, plain_id) = saved().await;
        set(&plain, Some(&plain_id), "Bridge rewrite")
            .await
            .unwrap();
    }
}
