//! `/title <words>`: naming the session a list shows, decided once for every
//! frontend. The name is the memory capability's
//! ([`SessionMemory::set_title`]); this reads what was typed, asks it, and
//! says the outcome in the same words in the terminal, an editor and the
//! app, whose sidebar renames through it too.

use std::path::Path;

use capabilities_core::{tidy_title, MemoryError, SessionMemory};

use crate::{present, sessions::worktree, sessions::TitleError};

/// Name the session `session_id` what `words` say. `Ok` is the notice to
/// show; `Err` the reason it could not be done, whose words are a notice too.
///
/// No words, or words with nothing in them, are a usage line and change
/// nothing; `--clear` takes the name back
/// ([`present::TITLE_CLEAR_FLAG`]); a frontend with no session saved yet
/// passes `None` and is told to send a message first.
///
/// # Errors
/// [`TitleError`], in the words of [`present::TITLE_USAGE`],
/// [`present::TITLE_NOTHING_SAVED`] or [`present::title_failed`].
pub async fn set(
    memory: &dyn SessionMemory,
    session_id: Option<&str>,
    words: &str,
) -> Result<String, TitleError> {
    let clearing = words.trim().eq_ignore_ascii_case(present::TITLE_CLEAR_FLAG);
    let title = tidy_title(words);
    if title.is_none() {
        return Err(TitleError::Usage);
    }
    let Some(session_id) = session_id else {
        return Err(TitleError::NothingSaved);
    };
    if clearing {
        return match memory.set_title(session_id, "").await {
            Ok(()) => Ok(present::TITLE_CLEARED.to_string()),
            Err(MemoryError::NotFound(_)) => Err(TitleError::NothingSaved),
            Err(error) => Err(TitleError::Failed { error }),
        };
    }
    let title = title.unwrap_or_default();
    match memory.set_title(session_id, &title).await {
        Ok(()) => {
            name_branch(memory, session_id, &title).await;
            Ok(present::title_set(&title))
        }
        Err(MemoryError::NotFound(_)) => Err(TitleError::NothingSaved),
        Err(error) => Err(TitleError::Failed { error }),
    }
}

/// A session in a worktree of its own (`crate::sessions::worktree`) has its branch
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
mod tests;
