//! When a `bash` result carries the hint to use the structured tools: once a
//! turn, on the first line that only reads files or lists directories
//! (`ShellHintKind::Reads`) or searches (`ShellHintKind::Search`), and not
//! when a `read` itself told the model to run that command.
//!
//! The hint was attached to every such result and followed 4.7% of the time
//! (242 results), so it was noise on all but the first. And a `read` of a
//! file too large for it ends with a shell line to run (`head -n 400 f | tail
//! -n 200`); a hint on the result of that very line contradicts the tool that
//! asked for it.
//!
//! Once a turn stays the limit, for the two kinds together. What changed is
//! which line earns it: a line is read past a `cd` and `echo` banners and
//! judged by each of its commands (`capabilities_core::shell_hint_kind`), so
//! the thirty `grep -rn` lines of one session, every one behind an `echo`
//! banner or a `cd` on its own line, would have earned it on the first. Its
//! text says what that line did: a search is told that `| head -N` hides the
//! rest without saying so, and both texts name `text_search`, so a second hint
//! for the other kind adds nothing the first did not say.
//!
//! The slot lives in the session's `SessionState`, beside the other `bash`
//! state, and is reset when the turn (the run id) changes. A line a `read`
//! suggested is known by the file it names: `read` records the path it
//! suggested a line for, and a `bash` command with that path among its words
//! (`capabilities_core::shell_line_words`, quotes off) is that line, or a
//! variant of it.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard};

use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{shell_hint_kind, ShellHintKind};

/// The name of the slot in a session's `SessionState` (the owner is the io
/// capability's `STATE_OWNER`).
pub(crate) const SLOT_NAME: &str = "bash-inspection-hint";

/// What the hint says of a line that only reads or lists.
const READS_HINT: &str = "this command only reads files or lists directories, and shell output is \
                          clamped and unnumbered. Use `read` for a file's full numbered contents \
                          or a directory listing, `text_search` for every match with file:line, \
                          and `repo_map` for a project overview. Keep `bash` for builds, tests, \
                          and scripts.";

/// What the hint says of a line that searches.
const SEARCH_HINT: &str =
    "this command searches files through the shell. Shell output is clamped, \
                           a `| head -N` hides the matches past it without saying so, and nothing \
                           says whether the matches are all of them. Use `text_search` for every \
                           match with file:line (it says when it stopped at its limit, and skips \
                           ignored folders such as `target/`), `read` for the lines around a \
                           match, and `repo_map` for a project overview. Keep `bash` for builds, \
                           tests, and scripts.";

#[derive(Debug, Default)]
struct Notes {
    /// The turn the rest belongs to.
    run: String,
    /// The hint was attached to a result this turn.
    said: bool,
    /// Files whose last `read` this turn ended with a shell line to run.
    read_told_the_shell: HashSet<String>,
}

/// The session's slot: what the hint knows of the current turn.
#[derive(Debug, Default)]
pub(crate) struct ShellHint(Mutex<Notes>);

impl ShellHint {
    /// The notes of the turn `run_id`: fresh when the last call was another's.
    fn notes(&self, run_id: &str) -> MutexGuard<'_, Notes> {
        let mut notes = self.0.lock().recover_poisoned();
        if notes.run != run_id {
            *notes = Notes {
                run: run_id.to_string(),
                ..Notes::default()
            };
        }
        notes
    }

    /// A `read` of `on_disk` (the file as a shell line names it) ended with a
    /// shell line to run (`told`), or with none: the last `read` of a file is
    /// the one that counts.
    pub(crate) fn record_read(&self, run_id: &str, on_disk: &str, told: bool) {
        let mut notes = self.notes(run_id);
        if told {
            notes.read_told_the_shell.insert(on_disk.to_string());
        } else {
            notes.read_told_the_shell.remove(on_disk);
        }
    }

    /// The hint for the result of `command` in the turn `run_id`, or `None`.
    /// It is for a line that only reads (`ShellHintKind::Reads`) or one
    /// that searches (`ShellHintKind::Search`), the first of the turn; not for a line that redirects to a file (a line with a `> out` or
    /// a `tee out`, scratch folders included, is not said to "only read"), and
    /// not for one that names a file the last `read` of which sent the model
    /// to the shell (`place` turns a word of the line into the file as a
    /// `read` names it). A command that gets none does not use the turn's
    /// one up.
    pub(crate) fn hint_for(
        &self,
        run_id: &str,
        command: &str,
        place: impl Fn(&str) -> String,
    ) -> Option<String> {
        // Neither kind writes a file or runs the line's other programs on its
        // own account, so where the workspace is does not decide it.
        let kind = shell_hint_kind(command)?;
        let mut notes = self.notes(run_id);
        if notes.said {
            return None;
        }
        let from_a_read = capabilities_core::shell_line_words(command)
            .iter()
            .any(|word| {
                notes.read_told_the_shell.contains(word)
                    || notes.read_told_the_shell.contains(&place(word))
            });
        if from_a_read {
            return None;
        }
        notes.said = true;
        Some(
            match kind {
                ShellHintKind::Reads => READS_HINT,
                ShellHintKind::Search => SEARCH_HINT,
            }
            .to_string(),
        )
    }
}

#[cfg(test)]
mod tests;
