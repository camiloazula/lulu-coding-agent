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
mod tests {
    use super::*;

    fn same(word: &str) -> String {
        word.to_string()
    }

    /// The first command that reads or searches gets it, in a turn; the rest
    /// do not, and a new turn gets it again. A command that does not only read
    /// or search never does, and does not use the turn's one up. What it says
    /// is what the line did.
    #[test]
    fn the_hint_is_said_once_a_turn() {
        let hint = ShellHint::default();
        assert_eq!(hint.hint_for("a", "cargo test", same), None);
        assert_eq!(hint.hint_for("a", "cat > f << 'EOF'\nx\nEOF", same), None);
        // Not "only reads": a redirect to a file, scratch or not, and a line
        // that also removes. None of them uses the turn's one up.
        for line in [
            "ls > /tmp/x",
            "cat a | tee /tmp/copy",
            "ls && rm x",
            "cat f | awk '{print $1}'",
            "ls $(pwd)",
            "echo \"=== poll ===\"; pgrep -f cargo",
        ] {
            assert_eq!(hint.hint_for("a", line, same), None, "{line}");
        }
        let reads = hint.hint_for("a", "cat Cargo.toml", same).expect("reads");
        assert!(reads.contains("only reads"), "{reads}");
        for later in ["ls", "grep -rn x .", "cd /ws\nfind . -name '*.rs'"] {
            assert_eq!(hint.hint_for("a", later, same), None, "{later}");
        }
        // The next turn's first is a search, through a `cd` on its own line and
        // a banner, which the line's first word used to hide.
        let search = hint
            .hint_for(
                "b",
                "cd /ws\necho \"=== x ===\"; grep -rn x . | head -30",
                same,
            )
            .expect("a search through a banner");
        assert!(
            search.contains("`text_search`") && search.contains("`| head -N`"),
            "{search}"
        );
        assert!(!search.contains("only reads"), "{search}");
        assert_eq!(hint.hint_for("b", "ls", same), None);
        // A search that is only part of a line is told too.
        assert!(hint
            .hint_for("c", "cargo build && grep -rn TODO src", same)
            .is_some_and(|said| said.contains("searches files")));
        // Back to an earlier turn: the notes are the latest turn's alone.
        assert!(hint.hint_for("a", "ls", same).is_some());
    }

    /// A command that names a file the last `read` of which sent the model to
    /// the shell is that line, however it is quoted or spelled, and gets no
    /// hint and uses none up; a later `read` of the file that went whole lifts
    /// it.
    #[test]
    fn a_line_a_read_asked_for_gets_no_hint() {
        let hint = ShellHint::default();
        hint.record_read("a", "/ws/it's big.log", true);
        let line = "head -n 400 '/ws/it'\\''s big.log' | tail -n 200";
        assert_eq!(hint.hint_for("a", line, same), None);
        assert_eq!(
            hint.hint_for("a", "grep -n ERROR \"/ws/it's big.log\"", same),
            None
        );
        // A relative spelling of it, placed as `read` places a path.
        let place = |word: &str| format!("/ws/{word}");
        hint.record_read("a", "/ws/big.log", true);
        assert_eq!(hint.hint_for("a", "tail -n 20 big.log", place), None);
        // Other files are not covered, and the turn's hint was not spent.
        assert!(hint.hint_for("a", "cat other.txt", place).is_some());
        // Read again, whole: the shell line is no longer what it asked for.
        hint.record_read("b", "/ws/big.log", true);
        hint.record_read("b", "/ws/big.log", false);
        assert!(hint.hint_for("b", "cat /ws/big.log", same).is_some());
        // A new turn forgets what the last one's reads told.
        hint.record_read("c", "/ws/old.log", true);
        assert!(hint.hint_for("d", "cat /ws/old.log", same).is_some());
    }
}
