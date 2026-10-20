//! The picker as a dialog: what a frontend that gives it the keyboard drives
//! (`app.md` §9.14). The terminal never calls any of this: it follows the
//! text ([`Picker::follow`]) and chooses one row.
//!
//! A dialog opens on an `@` that starts a word and that an edit typed or
//! pasted ([`Picker::started_by_edit`]), never on a caret that moved into a
//! mention. Its filter begins as what follows the `@` and is its own from then
//! on; any number of files and folders are selected, a folder is gone into
//! and out of, and `enter` writes the selection into the text as `@path`
//! mentions in place of the whole mention. Leaving it writes back what was
//! typed after the `@`.

use super::{
    detect_at_mention, mention, pick, query_files, Completion, Dialog, FileEntry, Mention, Picked,
    Picker, DIALOG_LIMIT,
};

/// What `enter`, `tab` or a double press did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entered {
    /// The dialog closed; this is what it wrote into the text.
    Wrote(Completion),
    /// The focused row is a folder and the dialog went into it.
    WentInto,
    /// There was nothing to write: no rows.
    Nothing,
}

/// The folder above the one `filter` is in: `clients/cli/` is `clients/`,
/// `src/ma` (typed in `src/`) is the top, and a filter with no folder in it
/// is the top.
fn up_from(filter: &str) -> String {
    let folder = filter.rfind('/').map_or("", |at| &filter[..at]);
    folder
        .rfind('/')
        .map_or_else(String::new, |at| folder[..=at].to_string())
}

/// Where the mention that starts at char `at` ends: at the first whitespace
/// that is not escaped (`\ ` is a space in the path), or the end of the text.
fn mention_end(chars: &[char], at: usize) -> usize {
    let mut place = at + 1;
    while place < chars.len() {
        match chars[place] {
            '\\' => place += 2,
            ch if ch.is_whitespace() => break,
            _ => place += 1,
        }
    }
    place.min(chars.len())
}

impl Picker {
    /// The mention an edit started: `Some((at, query))` when `after` has the
    /// caret (`cursor`, in chars) in a mention that starts a word and whose
    /// `@` is among the chars the edit changed from `before`. A caret that
    /// moved, or typing on in a mention that was already there, changes no
    /// `@`: it starts nothing.
    #[must_use]
    pub fn started_by_edit(before: &str, after: &str, cursor: usize) -> Option<(usize, String)> {
        let (at, query) = detect_at_mention(after, cursor)?;
        let after: Vec<char> = after.chars().collect();
        if at > 0 && !after[at - 1].is_whitespace() {
            return None;
        }
        let before: Vec<char> = before.chars().collect();
        let prefix = before
            .iter()
            .zip(&after)
            .take_while(|(a, b)| a == b)
            .count();
        let room = before.len().min(after.len()) - prefix;
        let suffix = before
            .iter()
            .rev()
            .zip(after.iter().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        (prefix..after.len() - suffix)
            .contains(&at)
            .then_some((at, query))
    }

    /// The files read, as the dialog lists from them.
    #[must_use]
    pub fn index(&self) -> Option<&[FileEntry]> {
        self.index.as_deref().map(Vec::as_slice)
    }

    /// Open as a dialog on the mention the caret (`cursor`, in chars) is in,
    /// its filter what follows the `@`. Whether there was a mention.
    pub fn open_dialog(&mut self, text: &str, cursor: usize) -> bool {
        let Some((at, query)) = detect_at_mention(text, cursor) else {
            return false;
        };
        self.mention = Some(Mention { at, query });
        self.dialog = Some(Dialog {
            end: cursor,
            picked: Vec::new(),
        });
        self.closed_for = None;
        self.seen = None;
        self.focus = 0;
        self.relist();
        true
    }

    /// Whether it is open as a dialog.
    #[must_use]
    pub fn is_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    /// What is selected, in the order it was.
    #[must_use]
    pub fn picked(&self) -> &[Picked] {
        self.dialog.as_ref().map_or(&[], |dialog| &dialog.picked)
    }

    /// Whether `path` is selected.
    #[must_use]
    pub fn is_picked(&self, path: &str) -> bool {
        self.picked().iter().any(|picked| picked.path == path)
    }

    /// Chars typed into the filter; the focus goes back to the first row.
    pub fn type_str(&mut self, typed: &str) {
        if let Some(mention) = self.mention.as_mut().filter(|_| self.dialog.is_some()) {
            mention.query.push_str(typed);
            self.focus = 0;
            self.relist();
        }
    }

    /// `backspace`: remove the filter's last char. False when it was empty
    /// and nothing was removed (the frontend leaves, keeping the `@`).
    pub fn backspace(&mut self) -> bool {
        let Some(mention) = self.mention.as_mut().filter(|_| self.dialog.is_some()) else {
            return false;
        };
        if mention.query.pop().is_none() {
            return false;
        }
        self.focus = 0;
        self.relist();
        true
    }

    /// Select the row `at`, or let it go if it is selected; the focus goes
    /// to it.
    pub fn toggle(&mut self, at: usize) {
        let Some(entry) = self.entries.get(at).cloned() else {
            return;
        };
        self.focus = at;
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        match dialog
            .picked
            .iter()
            .position(|one| one.path == entry.rel_path)
        {
            Some(place) => {
                dialog.picked.remove(place);
            }
            None => dialog.picked.push(Picked {
                path: entry.rel_path,
                is_dir: entry.is_dir,
            }),
        }
    }

    /// Go into the focused folder: the filter becomes `folder/`. False when
    /// the focused row is not a folder.
    pub fn into_folder(&mut self) -> bool {
        let Some(entry) = self.entries.get(self.focus).filter(|entry| entry.is_dir) else {
            return false;
        };
        let filter = format!("{}/", entry.rel_path);
        if let Some(mention) = self.mention.as_mut() {
            mention.query = filter;
        }
        self.focus = 0;
        self.relist();
        true
    }

    /// Go up one folder from where the filter is.
    pub fn up(&mut self) {
        if let Some(mention) = self.mention.as_mut() {
            mention.query = up_from(&mention.query);
        }
        self.focus = 0;
        self.relist();
    }

    /// `enter`: write everything selected, or with nothing selected the
    /// focused row (a folder is gone into instead).
    pub fn enter(&mut self, text: &str) -> Entered {
        let Some(dialog) = self.dialog.as_ref() else {
            return Entered::Nothing;
        };
        if dialog.picked.is_empty() {
            return self.write_focused(text, true);
        }
        let chosen = dialog.picked.clone();
        Entered::Wrote(self.write(text, &chosen, true))
    }

    /// `tab`: write the focused file alone, the caret against it, as the
    /// terminal's `tab` does; a folder is gone into.
    pub fn tab(&mut self, text: &str) -> Entered {
        self.write_focused(text, false)
    }

    /// A double press on the row `at`: exactly that row, whatever else is
    /// selected.
    pub fn write_row(&mut self, text: &str, at: usize) -> Entered {
        self.focus_row(at);
        self.write_focused(text, true)
    }

    /// `esc` (`keep_at`), or `backspace` on an empty filter: close it and
    /// write back what the mention was: `@` and the filter as it was typed.
    /// Without `keep_at` the whole of it goes.
    pub fn leave(&mut self, text: &str, keep_at: bool) -> Option<Completion> {
        let dialog = self.dialog.as_ref()?;
        let at = self.mention.as_ref()?.at;
        let filter = self.query().to_string();
        let chars: Vec<char> = text.chars().collect();
        let (from, to) = (at.min(chars.len()), dialog.end.clamp(at, chars.len()));
        let written = if keep_at {
            format!("@{}", capabilities_core::attach::escape(&filter))
        } else {
            String::new()
        };
        let head: String = chars[..from].iter().collect();
        let tail: String = chars[to..].iter().collect();
        self.end_dialog(text);
        Some(Completion {
            cursor: head.chars().count() + written.chars().count(),
            text: format!("{head}{written}{tail}"),
            reopens: false,
        })
    }

    fn write_focused(&mut self, text: &str, keep_typing: bool) -> Entered {
        let Some(entry) = self.entries.get(self.focus).cloned() else {
            return Entered::Nothing;
        };
        if entry.is_dir {
            self.into_folder();
            return Entered::WentInto;
        }
        let chosen = [Picked {
            path: entry.rel_path,
            is_dir: false,
        }];
        Entered::Wrote(self.write(text, &chosen, keep_typing))
    }

    /// Replace the whole mention with `chosen` as mentions, and close.
    fn write(&mut self, text: &str, chosen: &[Picked], keep_typing: bool) -> Completion {
        let at = self.mention.as_ref().map_or(0, |mention| mention.at);
        let end = self.dialog.as_ref().map_or(at, |dialog| dialog.end);
        let chars: Vec<char> = text.chars().collect();
        let from = at.min(chars.len());
        let to = mention_end(&chars, at).max(end).clamp(from, chars.len());
        let mentions: Vec<String> = chosen
            .iter()
            .map(|one| {
                format!(
                    "{}{}",
                    mention(&one.path),
                    if one.is_dir { "/" } else { "" }
                )
            })
            .collect();
        let tail: String = chars[to..].iter().collect();
        let space = keep_typing && !tail.starts_with(char::is_whitespace);
        let insert = format!("{}{}", mentions.join(" "), if space { " " } else { "" });
        let head: String = chars[..from].iter().collect();
        self.end_dialog(text);
        Completion {
            cursor: head.chars().count() + insert.chars().count(),
            text: format!("{head}{insert}{tail}"),
            reopens: false,
        }
    }

    /// Close the dialog; the text it was opened on is not a mention to open
    /// on again.
    fn end_dialog(&mut self, text: &str) {
        self.dialog = None;
        self.mention = None;
        self.entries.clear();
        self.picks.clear();
        self.focus = 0;
        self.closed_for = Some(text.to_string());
        self.seen = None;
    }

    /// Make the rows again, for the filter.
    pub(super) fn relist(&mut self) {
        let filter = self.query().to_string();
        self.entries = self
            .index
            .as_deref()
            .map_or_else(Vec::new, |index| query_files(index, &filter, DIALOG_LIMIT));
        self.picks = self
            .entries
            .iter()
            .map(|entry| pick(entry, &filter))
            .collect();
        // What a folder says on its right: how many files are in it.
        if let Some(index) = self.index.as_deref() {
            for pick in self.picks.iter_mut().filter(|pick| pick.is_dir) {
                let inside = format!("{}/", pick.path);
                pick.below = index
                    .iter()
                    .filter(|other| !other.is_dir && other.rel_path.starts_with(&inside))
                    .count();
            }
        }
        self.focus = self.focus.min(self.entries.len().saturating_sub(1));
    }
}
