//! `/title <words>`: naming the session a list shows, decided once for every
//! frontend. The name is the memory capability's
//! ([`SessionMemory::set_title`]); this reads what was typed, asks it, and
//! says the outcome in the same words in the terminal, an editor and the
//! app, whose sidebar renames through it too.

use capabilities_core::{tidy_title, MemoryError, SessionMemory};

use crate::present;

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
        Ok(()) => Ok(present::title_set(&title)),
        Err(MemoryError::NotFound(_)) => Err(present::TITLE_NOTHING_SAVED.to_string()),
        Err(error) => Err(present::title_failed(&error.to_string())),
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
}
