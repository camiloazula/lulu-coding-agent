//! The `@` file picker as plain data (`app.md` §9.14): which workspace files
//! the `@…` the caret is in lists, which row has the focus, and what choosing
//! one writes into the text. The rules are the SDK's (`agent::file_picker`,
//! which the TUI calls too): the walk, the fuzzy rows, the mention with its
//! spaces escaped. This keeps the index of files and the picker's state
//! between keystrokes; `views::files` draws it and carries its keys out.
//! Nothing here draws or touches a window, so its tests run without one.
//!
//! Unlike a tray popover the picker never takes the keyboard: typing goes on
//! in the composer and narrows the list, so [`Files::follow`] is told the text
//! and the caret after every change and moves the picker with them.

use std::sync::Arc;

use agent::file_picker::{self, Completion, FileEntry, Pick};

/// What [`Files::follow`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    /// The picker is as it was, closed or open.
    Same,
    /// A mention was started: the workspace's files are read again, so a file
    /// made a moment ago is found. The files already read are used until then.
    Opened,
}

/// The `@…` the picker is narrowing on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mention {
    /// The `@`'s place in the text, in chars.
    at: usize,
    /// What follows it up to the caret, with its escaped spaces undone.
    query: String,
}

/// The picker: the files read, the mention it follows and the rows it leaves.
#[derive(Default)]
pub struct Files {
    index: Option<Arc<Vec<FileEntry>>>,
    /// The text and caret the rows were made for, so a frame that changed
    /// neither does no work.
    seen: Option<(String, usize)>,
    mention: Option<Mention>,
    entries: Vec<FileEntry>,
    focus: usize,
    /// `esc` closed the picker at this text; it opens again when the text
    /// changes.
    closed_for: Option<String>,
}

impl Files {
    /// Hand over the files a scan found; the rows are made again.
    pub fn set_index(&mut self, files: Vec<FileEntry>) {
        self.index = Some(Arc::new(files));
        self.seen = None;
    }

    /// Whether the workspace's files have been read.
    pub fn has_index(&self) -> bool {
        self.index.is_some()
    }

    /// Follow the text and the caret (in chars): open on a mention, narrow it,
    /// close when the caret leaves it.
    pub fn follow(&mut self, text: &str, cursor: usize) -> Follow {
        if self
            .seen
            .as_ref()
            .is_some_and(|(seen, at)| seen == text && *at == cursor)
        {
            return Follow::Same;
        }
        self.seen = Some((text.to_string(), cursor));
        if self.closed_for.as_deref() != Some(text) {
            self.closed_for = None;
        }
        let found = if self.closed_for.is_some() {
            None
        } else {
            file_picker::detect_at_mention(text, cursor)
        };
        let was_open = self.mention.is_some();
        let Some((at, query)) = found else {
            self.mention = None;
            self.entries.clear();
            self.focus = 0;
            return Follow::Same;
        };
        let mention = Mention { at, query };
        self.entries = self.index.as_deref().map_or_else(Vec::new, |index| {
            file_picker::query_files(index, &mention.query, file_picker::LIMIT)
        });
        // Moving through the list is not a new query; typing is.
        if self.mention.as_ref() == Some(&mention) {
            self.focus = self.focus.min(self.entries.len().saturating_sub(1));
        } else {
            self.focus = 0;
        }
        self.mention = Some(mention);
        if was_open {
            Follow::Same
        } else {
            Follow::Opened
        }
    }

    /// Whether the picker shows: a mention with files to list.
    pub fn is_open(&self) -> bool {
        self.mention.is_some() && !self.entries.is_empty()
    }

    /// The rows, each with where the query sits in it.
    pub fn rows(&self) -> Vec<Pick> {
        let query = self.mention.as_ref().map_or("", |mention| &mention.query);
        self.entries
            .iter()
            .map(|entry| file_picker::pick(entry, query))
            .collect()
    }

    /// The focused row's place in [`Self::rows`].
    pub fn focus(&self) -> usize {
        self.focus
    }

    /// The focused row's path.
    pub fn focused(&self) -> Option<&str> {
        self.entries.get(self.focus).map(|e| e.rel_path.as_str())
    }

    /// `↑` (negative) or `↓` (positive), stopping at the ends.
    pub fn move_focus(&mut self, by: isize) {
        let last = self.entries.len().saturating_sub(1);
        self.focus = self.focus.saturating_add_signed(by).min(last);
    }

    /// Put the focus on the row at `at`.
    pub fn focus_row(&mut self, at: usize) {
        if at < self.entries.len() {
            self.focus = at;
        }
    }

    /// What choosing the focused row writes into `text` (the caret `cursor`
    /// in chars): `tab` leaves the caret against a file, `enter` (`keep_typing`)
    /// adds a space after it; a folder ends in `/` either way.
    pub fn choose(&self, text: &str, cursor: usize, keep_typing: bool) -> Option<Completion> {
        let mention = self.mention.as_ref()?;
        let entry = self.entries.get(self.focus)?;
        Some(file_picker::complete(
            text,
            mention.at,
            cursor,
            entry,
            keep_typing,
        ))
    }

    /// A file was chosen and the text is now `done.text`: the picker stays
    /// shut until the text changes (it would list the file just chosen).
    pub fn chosen(&mut self, done: &Completion) {
        if !done.reopens {
            self.closed_for = Some(done.text.clone());
        }
        self.seen = None;
    }

    /// `esc`: close at this text; typing opens it again.
    pub fn close(&mut self, text: &str) {
        self.closed_for = Some(text.to_string());
        self.mention = None;
        self.entries.clear();
        self.focus = 0;
        self.seen = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, is_dir: bool) -> FileEntry {
        FileEntry {
            rel_path: path.to_string(),
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            is_dir,
        }
    }

    fn files() -> Files {
        let mut files = Files::default();
        files.set_index(vec![
            entry("src", true),
            entry("src/main.rs", false),
            entry("src/tui", true),
            entry("README.md", false),
            entry("my dir", true),
            entry("my dir/a b.md", false),
        ]);
        files
    }

    fn labels(files: &Files) -> Vec<String> {
        files.rows().into_iter().map(|row| row.label).collect()
    }

    #[test]
    fn an_at_opens_it_on_the_top_level_and_the_first_open_asks_for_a_scan() {
        let mut files = files();
        assert_eq!(files.follow("hello", 5), Follow::Same);
        assert!(!files.is_open());
        assert_eq!(files.follow("hello @", 7), Follow::Opened);
        assert!(files.is_open());
        assert_eq!(labels(&files), ["my dir/", "src/", "README.md"]);
        assert_eq!(files.follow("hello @s", 8), Follow::Same, "already open");
        assert_eq!(labels(&files), ["src/", "src/main.rs", "src/tui/"]);
    }

    #[test]
    fn a_picker_with_no_files_read_is_closed_until_they_arrive() {
        let mut files = Files::default();
        assert_eq!(files.follow("@s", 2), Follow::Opened);
        assert!(!files.is_open(), "nothing to list yet");
        files.set_index(vec![entry("src", true)]);
        files.follow("@s", 2);
        assert!(files.is_open());
    }

    #[test]
    fn typing_starts_at_the_first_row_and_moving_stays_where_it_is() {
        let mut files = files();
        files.follow("@", 1);
        files.move_focus(1);
        assert_eq!(files.focused(), Some("src"));
        files.follow("@", 1);
        assert_eq!(files.focused(), Some("src"), "the same text is not typing");
        files.follow("@m", 2);
        assert_eq!(files.focus(), 0);
        files.move_focus(10);
        assert_eq!(files.focus(), files.rows().len() - 1, "stops at the end");
        files.move_focus(-10);
        assert_eq!(files.focus(), 0, "stops at the start");
    }

    #[test]
    fn the_caret_leaving_the_mention_closes_it() {
        let mut files = files();
        files.follow("@sr and", 3);
        assert!(files.is_open());
        files.follow("@sr and", 7);
        assert!(!files.is_open(), "the caret is past a space");
    }

    #[test]
    fn tab_inserts_a_file_against_the_caret_and_enter_adds_a_space() {
        let mut files = files();
        files.follow("see @src/ma", 11);
        assert_eq!(files.focused(), Some("src/main.rs"));
        let tab = files.choose("see @src/ma", 11, false).unwrap();
        assert_eq!(tab.text, "see @src/main.rs");
        assert_eq!(tab.cursor, 16);
        let enter = files.choose("see @src/ma", 11, true).unwrap();
        assert_eq!(enter.text, "see @src/main.rs ");
        assert_eq!(enter.cursor, 17);
    }

    #[test]
    fn a_path_with_spaces_is_chosen_as_a_mention_the_loader_reads() {
        let mut files = files();
        files.follow("@my dir/".replace(' ', "\\ ").as_str(), 9);
        assert_eq!(labels(&files), ["my dir/a b.md"]);
        let done = files.choose("@my\\ dir/", 9, true).unwrap();
        assert_eq!(done.text, "@my\\ dir/a\\ b.md ");
    }

    #[test]
    fn a_folder_goes_in_and_stays_open_while_a_file_closes_until_the_text_changes() {
        let mut files = files();
        files.follow("@sr", 3);
        let folder = files.choose("@sr", 3, true).unwrap();
        assert_eq!(folder.text, "@src/");
        files.chosen(&folder);
        files.follow(&folder.text, folder.cursor);
        assert!(files.is_open(), "into the folder");
        assert_eq!(labels(&files), ["src/tui/", "src/main.rs"]);

        files.follow("@src/ma", 7);
        let file = files.choose("@src/ma", 7, false).unwrap();
        files.chosen(&file);
        files.follow(&file.text, file.cursor);
        assert!(!files.is_open(), "it would list the file just chosen");
        files.follow("@src/main.rs2", 13);
        assert!(!files.is_open(), "no file matches");
        files.follow("@src/main.r", 11);
        assert!(files.is_open(), "the text changed, so it opens again");
    }

    #[test]
    fn esc_closes_it_until_the_text_changes() {
        let mut files = files();
        files.follow("@s", 2);
        files.close("@s");
        assert!(!files.is_open());
        files.follow("@s", 2);
        assert!(!files.is_open(), "the same text stays shut");
        files.follow("@sr", 3);
        assert!(files.is_open());
    }
}
