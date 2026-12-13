//! Which lines of which files the tools put in front of the model this
//! session: what R14 holds a citation (`sandbox.rs:95-151`) to.
//!
//! A `read` shows the lines of its excerpt, a search the lines it hit, a
//! `repo_map` the line of each name it lists, a `bash` line the `path:N` it
//! printed (`grep -rn`, a compiler's `--> a.rs:3:5`), the `N:` lines of a
//! search of one file (`grep -n name a.rs`) and the lines of a file it
//! printed whole or in a range (`cat f`, `sed -n '10,40p' f`, `head -n 30
//! f`), and a `write` or `edit` the file the model wrote. The record is the
//! session's, not the turn's: a report written in the second turn cites what
//! the first turn read.
//!
//! It is kept in the session's state, so a session resumed in another
//! process starts without it: the first turn of a session in this process
//! rebuilds it from the session's journal ([`rebuild`]). The journal says
//! exactly which lines each `read` returned and which files were written; it
//! keeps no output of a search, a `repo_map` or a shell line, so for those the
//! record notes only where they looked, and R14 says nothing of lines it
//! cannot rule out ([`Shown::may_have_shown_before`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use capabilities_core::history::{self, HistoryKind, Journal};
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CapabilityContext, SessionState, ShellLine, ToolIdentity};

use super::feedback::{program_of, written_by_shell};
use super::r11::norm_at;
use super::shell_looked::{shell_looked, Looked};
use super::shell_search::parse_search;

const STATE_OWNER: &str = "grounding";
const SHOWN_KEY: &str = "shown-lines";

/// How far a cited range may reach past the lines shown, and how wide a gap
/// between two shown spans a citation may bridge: a function cited from its
/// signature to its end, a `grep -n` hit a few lines above a read.
pub(super) const SHOWN_SLACK: usize = 15;

/// How many spans of one file are kept before the touching ones are joined.
const MAX_SPANS: usize = 256;

/// The lines shown of each file, by the path as the ledger keys it
/// (absolute, normalized). `None` is the whole file.
#[derive(Clone, Debug, Default)]
pub(super) struct Shown {
    files: HashMap<String, Option<Vec<(usize, usize)>>>,
    /// The files written or edited this session: what their lines hold now
    /// may not be what a sentence about them describes.
    written: HashSet<String>,
    /// A line edited files it does not name (`patch`, `git apply`): any
    /// file may have been.
    all_written: bool,
    /// Where the calls of the session before this process (a resumed
    /// session, [`rebuild`]) looked whose output its journal does not keep:
    /// the files and folders a search, a `repo_map` or a shell line may have
    /// shown lines of ([`super::shell_looked`]), by the path the ledger keys
    /// them by. What they showed there is not in `files`.
    looked_before: Vec<String>,
    /// One such call may have shown any file: a shell line that may print
    /// anything (a build, a test run, a script), or a journal that could not
    /// be read, or may have lost its oldest lines.
    looked_anywhere_before: bool,
}

type ShownStore = Arc<Mutex<Shown>>;

fn store(session: &SessionState) -> ShownStore {
    session.get_or_insert_with(STATE_OWNER, SHOWN_KEY, Default::default)
}

/// What the tools of `session` have shown so far.
pub(super) fn shown_in(session: &SessionState) -> Shown {
    store(session).lock().recover_poisoned().clone()
}

/// Rebuild the record of `ctx`'s session from its journal the first time a
/// turn of it runs in this process, before any call of the turn: a session
/// resumed in a new process starts with what its calls showed before, as far
/// as the journal says ([`Shown::from_journal`]). A session that has a record
/// already, or no journal (a detached context), is left as it is; a new
/// session's journal holds no call yet.
pub(super) async fn rebuild(ctx: &CapabilityContext) {
    if ctx
        .session
        .state
        .get::<Mutex<Shown>>(STATE_OWNER, SHOWN_KEY)
        .is_some()
    {
        return;
    }
    let (Some(layout), Some(workspace)) = (
        ctx.session_layout(),
        ctx.session.workspace_dirs.first().cloned(),
    ) else {
        return;
    };
    let dirs = ctx.session.workspace_dirs.to_vec();
    let shown = tokio::task::spawn_blocking(move || {
        let journal = match history::read_journal_nofollow(&workspace, &layout) {
            Ok(journal) => Some(journal),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Journal::default()),
            Err(_) => None,
        };
        Shown::from_journal_in(journal.as_ref(), &dirs)
    })
    .await
    .unwrap_or_else(|_| Shown::from_journal(None, Path::new("")));
    let _ = ctx
        .session
        .state
        .get_or_insert_with(STATE_OWNER, SHOWN_KEY, || Mutex::new(shown));
}

/// Add what `note` notes to the record of `session`.
pub(super) fn note_shown(session: &SessionState, note: impl FnOnce(&mut Shown)) {
    let store = store(session);
    let mut shown = store.lock().recover_poisoned();
    note(&mut shown);
}

impl Shown {
    /// The record a session's `journal` gives, keyed relative to
    /// `workspace`: the lines each `read` returned (its `excerpt_ranges`) and
    /// the files a `write`, an `edit` or a shell line wrote, which the journal
    /// says exactly; and where each search, `repo_map` and shell line may
    /// have shown lines, whose output it does not keep: the path a search or
    /// a `repo_map` was given, and what a shell line's programs print
    /// ([`shell_looked`]: nothing, the files it names or searched, or any
    /// file). A journal that could not be read (`None`), or may have lost its
    /// oldest lines, may have held anything.
    pub(super) fn from_journal(journal: Option<&Journal>, workspace: &Path) -> Self {
        Self::from_journal_in(journal, &[workspace.to_path_buf()])
    }

    /// [`Self::from_journal`] for a project's `folders`, the first the
    /// workspace root the paths are relative to: a search or a `repo_map` that
    /// was given no `path` looked in every one of them.
    pub(super) fn from_journal_in(journal: Option<&Journal>, folders: &[PathBuf]) -> Self {
        let workspace = folders.first().map_or(Path::new(""), PathBuf::as_path);
        let mut shown = Self::default();
        let Some(journal) = journal else {
            shown.looked_anywhere_before = true;
            return shown;
        };
        shown.looked_anywhere_before = journal.may_have_dropped();
        let mut shell = ShellFolders::new(workspace);
        for event in &journal.events {
            if event.kind == HistoryKind::UserRequest {
                shell.new_turn();
                continue;
            }
            let Some(tool) = event
                .tool
                .as_deref()
                .filter(|_| event.kind == HistoryKind::ToolCompleted)
            else {
                continue;
            };
            let ok = event.status.as_deref() != Some("error");
            let key = |path: &str| key_at(path, workspace);
            match ToolIdentity::parse(tool) {
                Some(ToolIdentity::Read) => {
                    if let (true, Some(path), Some(coverage)) = (ok, &event.path, &event.coverage) {
                        let key = key(path);
                        for &(from, to) in &coverage.ranges {
                            shown.add(&key, from, to);
                        }
                    }
                }
                Some(tool) if tool.writes_file() => {
                    if let (true, Some(path)) = (ok, &event.path) {
                        let key = key(path);
                        shown.add_whole(&key);
                        shown.mark_written(&key);
                    }
                }
                Some(tool) if tool.is_search() || tool == ToolIdentity::RepoMap => {
                    if let Some(looked) = event.path.as_deref() {
                        shown.looked_before.push(key(looked));
                    } else {
                        // No `path`: the workspace root and, in a project, the
                        // other folders too.
                        shown.looked_before.push(key("."));
                        for folder in folders.iter().skip(1) {
                            shown.looked_before.push(key_at(".", folder));
                        }
                    }
                }
                Some(tool @ (ToolIdentity::Bash | ToolIdentity::Wait | ToolIdentity::Stop)) => {
                    let Some(command) = &event.command else {
                        shown.looked_anywhere_before = true;
                        continue;
                    };
                    // A `wait` or a `stop` gives the end of a command that ran
                    // before: its `cd` moved the shell then, if at all, so it
                    // says where it read but does not move it again.
                    let failed = !ok || event.exit_code.is_some_and(|code| code != 0);
                    let folders = if tool == ToolIdentity::Bash {
                        shell.run(command, failed)
                    } else {
                        shell.clone().run(command, failed)
                    };
                    shown.note_shell_line(command, &folders);
                }
                _ => {}
            }
        }
        shown
    }

    /// Note what the shell line `command`, run in one of `folders`, may have
    /// shown and wrote. With no folder known, a file it names by a relative
    /// path may be any file, and so may one it wrote.
    fn note_shell_line(&mut self, command: &str, folders: &[PathBuf]) {
        match shell_looked(command) {
            Looked::Anywhere => self.looked_anywhere_before = true,
            Looked::At(paths) => {
                for path in &paths {
                    if folders.is_empty() && !Path::new(path).is_absolute() {
                        self.looked_anywhere_before = true;
                    }
                    for folder in folders {
                        self.looked_before.push(key_at(path, folder));
                    }
                    if folders.is_empty() && Path::new(path).is_absolute() {
                        self.looked_before.push(key_at(path, Path::new("/")));
                    }
                }
            }
        }
        if folders.is_empty() {
            let (files, all) = written_by_shell(command, Path::new("/"));
            if all || !files.is_empty() {
                self.mark_all_written();
            }
        }
        for folder in folders {
            let (files, all) = written_by_shell(command, folder);
            if all {
                self.mark_all_written();
            }
            for file in &files {
                self.mark_written(file);
            }
        }
    }

    /// Whether a call before the session was resumed may have shown lines of
    /// the file at `normalized` that the record does not hold: a search, a
    /// `repo_map` or a shell line that looked at it or at a folder it is in
    /// (the root `/` included), or one that may have shown any file.
    pub(super) fn may_have_shown_before(&self, normalized: &str) -> bool {
        self.looked_anywhere_before
            || self.looked_before.iter().any(|looked| {
                normalized
                    .strip_prefix(looked.as_str())
                    .is_some_and(|rest| {
                        rest.is_empty() || rest.starts_with('/') || looked.ends_with('/')
                    })
            })
    }

    /// Note that lines `from..=to` of the file at `normalized` were shown.
    pub(super) fn add(&mut self, normalized: &str, from: usize, to: usize) {
        if from == 0 || to < from {
            return;
        }
        let entry = self
            .files
            .entry(normalized.to_string())
            .or_insert_with(|| Some(Vec::new()));
        if let Some(ranges) = entry {
            ranges.push((from, to));
            // A long session greps the same file again and again: the spans
            // are kept joined where they touch, so the record stays small.
            if ranges.len() > MAX_SPANS {
                ranges.sort_unstable();
                let mut joined: Vec<(usize, usize)> = Vec::new();
                for &(from, to) in ranges.iter() {
                    match joined.last_mut() {
                        Some(last) if from <= last.1 + 1 => last.1 = last.1.max(to),
                        _ => joined.push((from, to)),
                    }
                }
                *ranges = joined;
            }
        }
    }

    /// Note that the whole file at `normalized` was shown.
    pub(super) fn add_whole(&mut self, normalized: &str) {
        self.files.insert(normalized.to_string(), None);
    }

    /// Note that the file at `normalized` was written or edited.
    pub(super) fn mark_written(&mut self, normalized: &str) {
        self.written.insert(normalized.to_string());
    }

    /// Note that files the record cannot name were edited.
    pub(super) fn mark_all_written(&mut self) {
        self.all_written = true;
    }

    /// Whether the file at `normalized` was written or edited this session,
    /// as far as the record can tell.
    pub(super) fn was_written(&self, normalized: &str) -> bool {
        self.all_written || self.written.contains(normalized)
    }

    /// The files shown whose path is `cited` or ends with it, by whole
    /// components: `withheld_key.rs` and `schema/withheld_key.rs` are
    /// `sdk/config/src/schema/withheld_key.rs`; `key.rs` is not.
    pub(super) fn candidates(&self, cited: &str) -> Vec<&str> {
        let cited = cited.trim_start_matches("./");
        self.files
            .keys()
            .filter(|path| ends_with_components(path, cited))
            .map(String::as_str)
            .collect()
    }

    /// Whether lines `from..=to` of the file at `normalized` were shown, give
    /// or take [`SHOWN_SLACK`] lines at each end and between two spans.
    pub(super) fn covers(&self, normalized: &str, from: usize, to: usize) -> bool {
        match self.files.get(normalized) {
            Some(None) => true,
            Some(Some(ranges)) => bridged(ranges).iter().any(|&(start, end)| {
                from + SHOWN_SLACK >= start && to <= end.saturating_add(SHOWN_SLACK)
            }),
            None => false,
        }
    }

    /// The lines shown of the file at `normalized`, as a sentence says them:
    /// `line 493`, `lines 1-100 and 1162-1211`, `lines 1-657, 692-760 and
    /// 1112-1211`; `None` when all of it was.
    pub(super) fn ranges_text(&self, normalized: &str) -> Option<String> {
        let ranges = self.files.get(normalized)?.as_ref()?;
        let mut sorted = ranges.clone();
        sorted.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::new();
        for (from, to) in sorted {
            match joined.last_mut() {
                Some(last) if from <= last.1 + 1 => last.1 = last.1.max(to),
                _ => joined.push((from, to)),
            }
        }
        let mut texts: Vec<String> = joined
            .iter()
            .map(|&(from, to)| {
                if from == to {
                    from.to_string()
                } else {
                    format!("{from}-{to}")
                }
            })
            .collect();
        let noun = match joined.as_slice() {
            [(from, to)] if from == to => "line",
            _ => "lines",
        };
        let last = texts.pop()?;
        Some(if texts.is_empty() {
            format!("{noun} {last}")
        } else {
            format!("{noun} {} and {last}", texts.join(", "))
        })
    }

    /// Every file shown, by its normalized path.
    pub(super) fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }
}

/// Whether `path` is `tail` or ends with `/` and `tail`.
pub(super) fn ends_with_components(path: &str, tail: &str) -> bool {
    !tail.is_empty()
        && (path == tail
            || path
                .strip_suffix(tail)
                .is_some_and(|head| head.ends_with('/')))
}

/// `ranges` sorted and joined where they touch or the gap between them is at
/// most [`SHOWN_SLACK`] lines.
fn bridged(ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::new();
    for (from, to) in sorted {
        match joined.last_mut() {
            Some(last) if from <= last.1 + SHOWN_SLACK + 1 => last.1 = last.1.max(to),
            _ => joined.push((from, to)),
        }
    }
    joined
}

/// The `path:N` places `text` names: each whitespace-separated word that is
/// a path with a `.` or a `/`, a `:`, and a line number (`src/a.rs:12:5:`,
/// `--> src/a.rs:3:5`, `a.rs:7`). What a `grep -n`, a search and a
/// compiler print.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn places(text: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    for line in text.lines() {
        // A `grep -n` line's text may hold spaces: its place is its start.
        let words = line.split_whitespace();
        for word in words {
            let word = word.trim_start_matches(['(', '[', '`', '\'', '"']);
            let Some((path, rest)) = word.split_once(':') else {
                continue;
            };
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let Ok(number) = digits.parse::<usize>() else {
                continue;
            };
            let after = rest[digits.len()..].chars().next();
            if !after.is_none_or(|c| matches!(c, ':' | '-' | ')' | ']' | ',' | '`')) {
                continue;
            }
            if path.contains(['.', '/']) && path.chars().any(char::is_alphabetic) {
                found.push((path.to_string(), number));
            }
        }
    }
    found
}

/// The line numbers of the `12:text` lines of `text`: what a search of one
/// file with `-n` prints, with no path before the number.
pub(super) fn numbered_lines(text: &str) -> Vec<usize> {
    text.lines()
        .filter_map(|line| {
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 || line.as_bytes().get(digits) != Some(&b':') {
                return None;
            }
            line[..digits].parse().ok().filter(|&n: &usize| n > 0)
        })
        .collect()
}

/// The one file the `bash` line `command` searched with line numbers on and
/// no file names (`grep -n name src/a.rs`, `rg -n name a.rs | head -20`), as
/// it spelled it: its output lines are `12:text`. The line must be one
/// pipeline whose first command is that search and whose others only keep
/// or drop lines (`head`, `tail`, a search with no `-n`, `-c` or `-o`).
pub(super) fn numbered_search_file(command: &str) -> Option<String> {
    let line = ShellLine::parse(command);
    if line.redirects_to_file() {
        return None;
    }
    let pipelines = line.pipelines()?;
    let [pipeline] = pipelines.as_slice() else {
        return None;
    };
    let (first, rest) = pipeline.split_first()?;
    let (program, args) = program_of(first)?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let file = parse_search(program, &args)?.numbered_file()?.to_string();
    // A filter keeps a line whole: no number, count or part of it in its
    // place (`-n`, `-c`, `-o`, or their long names).
    let keeps_lines = |words: &Vec<String>| {
        program_of(words).is_some_and(|(program, args)| match program {
            "head" | "tail" => true,
            "grep" | "egrep" | "fgrep" | "rg" => {
                args.iter().all(|arg| match arg.strip_prefix("--") {
                    Some(long) => !["line-number", "count", "only-matching"]
                        .iter()
                        .any(|name| long.starts_with(name)),
                    None => !(arg.starts_with('-') && arg.contains(['n', 'c', 'o'])),
                })
            }
            _ => false,
        })
    };
    (!file.starts_with('-') && rest.iter().all(keeps_lines)).then_some(file)
}

/// The `name:line` places of a `repo_map`'s `map`, one row per file (`file:
/// name:line, name:line`), the file as it wrote it.
pub(super) fn repo_map_places(map: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    for row in map.lines() {
        let Some((file, symbols)) = row.split_once(": ") else {
            continue;
        };
        for symbol in symbols.split(", ") {
            let Some((_, number)) = symbol.rsplit_once(':') else {
                continue;
            };
            if let Ok(number) = number.trim().parse::<usize>() {
                found.push((file.to_string(), number));
            }
        }
    }
    found
}

/// What the `bash` line `command` showed of a file by printing it, with the
/// file as it spelled it: all of it (`cat f`, `cat -n f`), a range (`sed -n
/// '10,40p' f`, `sed -n 12p f`) or its head (`head -n 30 f`, `head -30 f`).
/// `None` for any other line, or one with more than one such command.
pub(super) fn printed_file(command: &str) -> Option<(String, Option<(usize, usize)>)> {
    let line = ShellLine::parse(command);
    if line.unmodelled || line.redirects_to_file() {
        return None;
    }
    let mut found = None;
    for (program, args) in line.programs() {
        let printed = match program {
            "cd" | "true" | ":" => continue,
            "cat" => match args.as_slice() {
                [file] | ["-n", file] if !file.starts_with('-') => ((*file).to_string(), None),
                _ => return None,
            },
            "sed" => match args.as_slice() {
                ["-n", script, file] if !file.starts_with('-') => {
                    ((*file).to_string(), Some(sed_range(script)?))
                }
                _ => return None,
            },
            "head" => {
                let (count, file) = match args.as_slice() {
                    ["-n", count, file] => (count.parse().ok()?, *file),
                    [flag, file] => (flag.strip_prefix('-')?.parse().ok()?, *file),
                    _ => return None,
                };
                if file.starts_with('-') {
                    return None;
                }
                (file.to_string(), Some((1, count)))
            }
            _ => return None,
        };
        if found.is_some() {
            return None;
        }
        found = Some(printed);
    }
    found
}

/// The most folders the shell of a journal is taken to be in at once; past
/// it, where it is is not known (dropping one would hold a path to too few).
const MAX_SHELL_FOLDERS: usize = 8;

/// The folders the shell of a session may be in, as its journal is read: the
/// journal does not say where it was. A session's shell starts in the
/// workspace and keeps its folder from one call to the next, but a resumed
/// session's starts again in the workspace, and the journal does not mark
/// where a process began; so at each request of the person the workspace is
/// added to where it may be. A `cd` moves it, unless the line may not have
/// run it (it failed, or the `cd` may be in a subshell or after a `||`):
/// then it may be either side. A `cd` whose folder is not in its letters (`cd $DIR`, `cd`,
/// `cd -`) leaves it nowhere known, which a later request does not undo:
/// the process may be the same.
#[derive(Clone)]
struct ShellFolders {
    workspace: PathBuf,
    /// Where it may be; empty when that is not known.
    folders: Vec<PathBuf>,
}

impl ShellFolders {
    fn new(workspace: &Path) -> Self {
        Self {
            workspace: workspace.to_path_buf(),
            folders: vec![workspace.to_path_buf()],
        }
    }

    /// A request of the person: a new process may have started the shell
    /// again, in the workspace.
    fn new_turn(&mut self) {
        if !self.folders.is_empty() {
            let workspace = self.workspace.clone();
            self.add(workspace);
        }
    }

    fn add(&mut self, folder: PathBuf) {
        if !self.folders.contains(&folder) {
            self.folders.push(folder);
        }
        if self.folders.len() > MAX_SHELL_FOLDERS {
            self.folders.clear();
        }
    }

    /// Run the line `command`, which `failed` or not: the folders it may have
    /// run in, before or after its own `cd`s (where it read and wrote; none
    /// known after a `cd` to where its letters do not say), and where the
    /// shell may be after it.
    fn run(&mut self, command: &str, failed: bool) -> Vec<PathBuf> {
        if self.folders.is_empty() {
            return Vec::new();
        }
        let line = ShellLine::parse(command);
        let mut after: Option<Vec<PathBuf>> = None;
        for (program, args) in line.programs() {
            if !matches!(program, "cd" | "pushd" | "popd") {
                continue;
            }
            match (program, args.as_slice()) {
                ("cd" | "pushd", [folder])
                    if !folder.starts_with(['-', '~']) && !folder.contains(['$', '`']) =>
                {
                    let from = after.take().unwrap_or_else(|| self.folders.clone());
                    let moved = from
                        .iter()
                        .map(|cwd| PathBuf::from(key_at(folder, cwd)))
                        .collect();
                    after = Some(moved);
                }
                _ => {
                    // Gone where its letters do not say, for the rest of
                    // the line and after it.
                    self.folders.clear();
                    return Vec::new();
                }
            }
        }
        let before = self.folders.clone();
        let Some(moved) = after else {
            return before;
        };
        let mut ran = before;
        for folder in &moved {
            if !ran.contains(folder) {
                ran.push(folder.clone());
            }
        }
        // A `cd` that may not have taken: on a line that failed, in a
        // subshell, after a `||`, or on a line the tokenizer does not model.
        let unsure = failed || line.unmodelled || command.contains('(') || command.contains("||");
        self.folders = if unsure { ran.clone() } else { moved };
        if self.folders.len() > MAX_SHELL_FOLDERS {
            self.folders.clear();
        }
        ran
    }
}

/// The lines a `sed -n` script prints: `10,40p` or `12p`.
fn sed_range(script: &str) -> Option<(usize, usize)> {
    let body = script.strip_suffix('p')?;
    let (from, to) = body.split_once(',').unwrap_or((body, body));
    Some((from.parse().ok()?, to.parse().ok()?))
}

/// `path` as the ledger keys it, relative to `base` when it is not absolute.
pub(super) fn key_at(path: &str, base: &Path) -> String {
    norm_at(path, base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use capabilities_core::history::{HistoryEvent, JOURNAL_KEEP_LINES};

    #[test]
    fn a_citation_is_covered_by_the_lines_shown_with_a_little_slack() {
        let mut shown = Shown::default();
        // Session 1ead766d's reads of sandbox.rs, and a `grep -n` hit of
        // plugins/src/hooks.rs at line 28 with a read of 40-120.
        let sandbox = "/ws/capabilities/io/src/sandbox.rs";
        for (from, to) in [
            (1, 100),
            (1112, 1211),
            (100, 320),
            (120, 291),
            (471, 657),
            (692, 760),
            (1162, 1211),
        ] {
            shown.add(sandbox, from, to);
        }
        let hooks = "/ws/capabilities/plugins/src/hooks.rs";
        shown.add(hooks, 28, 28);
        shown.add(hooks, 40, 120);
        assert!(shown.covers(sandbox, 95, 151));
        assert!(shown.covers(sandbox, 1174, 1208));
        assert!(
            !shown.covers(sandbox, 1, 1211),
            "658-691 and 761-1111 were not shown"
        );
        assert!(shown.covers(hooks, 28, 73), "a gap of 11 lines is bridged");
        assert!(shown.covers(hooks, 69, 73));
        assert!(!shown.covers(hooks, 200, 210));
        assert!(!shown.covers("/ws/other.rs", 1, 1));
        // Many hits of one file are joined, and still cover what they did.
        for line in 1..=300 {
            shown.add("/ws/many.rs", line * 2, line * 2);
        }
        assert!(shown.covers("/ws/many.rs", 2, 600));
        assert!(!shown.covers("/ws/many.rs", 700, 700));
        shown.add_whole("/ws/report.md");
        assert!(shown.covers("/ws/report.md", 1, 9999));
        assert_eq!(shown.ranges_text("/ws/report.md"), None);
        // By the end of the path, a whole component at a time.
        assert_eq!(shown.candidates("sandbox.rs"), [sandbox]);
        assert_eq!(shown.candidates("io/src/sandbox.rs"), [sandbox]);
        assert!(shown.candidates("box.rs").is_empty());
    }

    /// Session 1ead766d was told "the tools showed you only lines 493 of
    /// `source.rs`": one line is a line, and the last of several ranges
    /// comes after an "and".
    #[test]
    fn the_lines_shown_are_said_as_a_sentence_says_them() {
        let mut shown = Shown::default();
        shown.add("/ws/one.rs", 493, 493);
        assert_eq!(shown.ranges_text("/ws/one.rs").as_deref(), Some("line 493"));
        shown.add("/ws/two.rs", 1162, 1211);
        shown.add("/ws/two.rs", 1, 100);
        assert_eq!(
            shown.ranges_text("/ws/two.rs").as_deref(),
            Some("lines 1-100 and 1162-1211")
        );
        shown.add("/ws/two.rs", 101, 101);
        shown.add("/ws/two.rs", 300, 300);
        assert_eq!(
            shown.ranges_text("/ws/two.rs").as_deref(),
            Some("lines 1-101, 300 and 1162-1211")
        );
        shown.add("/ws/three.rs", 5, 5);
        shown.add("/ws/three.rs", 9, 9);
        assert_eq!(
            shown.ranges_text("/ws/three.rs").as_deref(),
            Some("lines 5 and 9")
        );
        assert_eq!(shown.ranges_text("/ws/never.rs"), None);
    }

    #[test]
    fn the_journal_gives_the_reads_and_the_writes_and_where_the_rest_looked() {
        let ws = Path::new("/ws");
        let event = |tool: &str, status: &str| {
            let mut event = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
            event.tool = Some(tool.to_string());
            event.status = Some(status.to_string());
            event
        };
        let read = |path: &str, status: &str, ranges: &[(usize, usize)]| {
            let mut read = event("read", status);
            read.path = Some(path.to_string());
            read.coverage = Some(history::ReadCoverage {
                ranges: ranges.to_vec(),
                total: 529,
            });
            read
        };
        let mut write = event("write", "ok");
        write.path = Some("notes.md".to_string());
        let mut search = event("text_search", "ok");
        search.path = Some("clients/app".to_string());
        let events = vec![
            HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest),
            read("src/source.rs", "ok", &[(200, 270)]),
            read("src/head.rs", "truncated", &[(1, 100), (430, 529)]),
            read("src/gone.rs", "error", &[(1, 10)]),
            write,
            search,
        ];
        let shown = Shown::from_journal(Some(&journal(events)), ws);
        assert!(shown.covers("/ws/src/source.rs", 200, 270));
        assert!(!shown.covers("/ws/src/source.rs", 400, 420));
        assert!(shown.covers("/ws/src/head.rs", 440, 500));
        assert!(!shown.covers("/ws/src/gone.rs", 1, 10));
        assert!(shown.covers("/ws/notes.md", 1, 999) && shown.was_written("/ws/notes.md"));
        assert!(!shown.was_written("/ws/src/source.rs"));
        assert!(shown.may_have_shown_before("/ws/clients/app/src/review.rs"));
        assert!(!shown.may_have_shown_before("/ws/clients/application.rs"));
        assert!(!shown.may_have_shown_before("/ws/src/source.rs"));

        // A shell line wrote what it names, in the folder its `cd` went to
        // (or the one it left, had the `cd` failed).
        let shown = from_lines(&["cd sub && sed -i 's/a/b/' x.rs"]);
        assert!(shown.was_written("/ws/sub/x.rs"));
        assert!(!shown.was_written("/ws/sub/y.rs"));
        assert!(from_lines(&["git apply fix.patch"]).was_written("/ws/any.rs"));

        // A journal that could not be read, or may have lost its oldest
        // lines, may have held anything: it counts its lines, not the events
        // it could read.
        assert!(Shown::from_journal(None, ws).may_have_shown_before("/ws/a.rs"));
        let few = |lines| Journal {
            events: vec![read("src/source.rs", "ok", &[(1, 1)])],
            lines,
        };
        let full = Shown::from_journal(Some(&few(JOURNAL_KEEP_LINES)), ws);
        assert!(full.may_have_shown_before("/ws/a.rs"));
        let short = Shown::from_journal(Some(&few(JOURNAL_KEEP_LINES - 1)), ws);
        assert!(!short.may_have_shown_before("/ws/a.rs"));
    }

    /// A search or a `repo_map` given no `path` looked in every folder of the
    /// project: after a resume, a file of a source folder it showed is not
    /// flagged as never shown.
    #[test]
    fn a_search_with_no_path_looked_in_every_folder_of_the_project() {
        let mut search = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
        search.tool = Some("text_search".to_string());
        search.status = Some("ok".to_string());
        let events = vec![
            HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest),
            search,
        ];
        let folders = [PathBuf::from("/ws"), PathBuf::from("/other")];
        let shown = Shown::from_journal_in(Some(&journal(events.clone())), &folders);
        assert!(shown.may_have_shown_before("/ws/a.rs"));
        assert!(
            shown.may_have_shown_before("/other/lib/b.rs"),
            "a source's file"
        );
        assert!(!shown.may_have_shown_before("/elsewhere/c.rs"));
        // With the workspace alone, as before, the source is not covered.
        let alone = Shown::from_journal(Some(&journal(events)), Path::new("/ws"));
        assert!(!alone.may_have_shown_before("/other/lib/b.rs"));
    }

    /// The journal of `events`, one line each.
    fn journal(events: Vec<HistoryEvent>) -> Journal {
        Journal {
            lines: events.len(),
            events,
        }
    }

    /// A shell call of the journal: `bash` ran `command`, with `exit`.
    fn shell_call(tool: &str, command: &str, exit: i64) -> HistoryEvent {
        let mut event = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
        event.tool = Some(tool.to_string());
        event.status = Some(if exit == 0 { "ok" } else { "error" }.to_string());
        event.command = Some(command.to_string());
        event.exit_code = Some(exit);
        event
    }

    /// The record of a journal of one request whose `bash` calls ran
    /// `commands`, each with no error, in the workspace `/ws`.
    fn from_lines(commands: &[&str]) -> Shown {
        let mut events = vec![HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest)];
        events.extend(
            commands
                .iter()
                .map(|command| shell_call("bash", command, 0)),
        );
        Shown::from_journal(Some(&journal(events)), Path::new("/ws"))
    }

    #[test]
    fn a_shell_line_before_the_resume_may_have_shown_only_what_it_prints() {
        let source = "/ws/src/source.rs";
        // Lines that print no file's text.
        for command in [
            "git status --short",
            "git log --oneline -5 && git branch -a",
            "git add -A && git commit -m 'fix: the thing'",
            "ls -la src && mkdir -p out && cp a.rs out/ && rm -f b.rs",
            "cargo fmt && wc -l src/*.rs && echo done && pwd && which cargo",
            "find . -name '*.rs' | wc -l",
        ] {
            let shown = from_lines(&[command]);
            assert!(!shown.may_have_shown_before(source), "{command}");
        }
        // Lines that print the files they name: those, and only those.
        let shown = from_lines(&["sed -n '1,80p' src/other.rs | nl", "cat README.md"]);
        assert!(shown.may_have_shown_before("/ws/src/other.rs"));
        assert!(shown.may_have_shown_before("/ws/README.md"));
        assert!(!shown.may_have_shown_before(source));
        // A search: the files under what it searched.
        let shown = from_lines(&["grep -rn 'Command::new' clients", "rg -n spawn sdk/agent"]);
        assert!(shown.may_have_shown_before("/ws/clients/app/src/review.rs"));
        assert!(shown.may_have_shown_before("/ws/sdk/agent/src/lib.rs"));
        assert!(!shown.may_have_shown_before(source));
        assert!(from_lines(&["rg -n spawn"]).may_have_shown_before(source));
        // Lines that may print any file: a build, a test run, a diff, a
        // script, a program it does not know.
        for command in [
            "cargo test -p plugins",
            "cargo build 2>&1 | tail -20",
            "git diff HEAD~1",
            "git show HEAD:src/lib.rs",
            "./scripts/check.sh",
            "python3 tools/report.py",
            "cat $FILE",
        ] {
            assert!(
                from_lines(&[command]).may_have_shown_before(source),
                "{command}"
            );
        }
    }

    #[test]
    fn a_search_of_the_root_or_the_workspace_covers_every_file() {
        for command in ["grep -rn needle /", "grep -rn needle .", "rg needle ./"] {
            let shown = from_lines(&[command]);
            assert!(
                shown.may_have_shown_before("/ws/src/source.rs"),
                "{command}"
            );
        }
        let mut shown = Shown::default();
        shown.looked_before.push("/".to_string());
        assert!(shown.may_have_shown_before("/etc/hosts"));
        let mut search = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
        search.tool = Some("text_search".to_string());
        search.status = Some("ok".to_string());
        search.path = Some(".".to_string());
        let shown = Shown::from_journal(Some(&journal(vec![search])), Path::new("/ws"));
        assert!(shown.may_have_shown_before("/ws/src/source.rs"));
        assert!(!shown.may_have_shown_before("/elsewhere/source.rs"));
    }

    #[test]
    fn the_shell_folder_of_a_journal_is_followed_only_where_it_is_known() {
        let at_sub = "/ws/sub/x.rs";
        // A `cd` moves the shell for the lines after it.
        assert!(from_lines(&["cd sub", "cat x.rs"]).may_have_shown_before(at_sub));
        assert!(!from_lines(&["cd sub", "cat x.rs"]).may_have_shown_before("/ws/x.rs"));
        // A new request may be a new process, whose shell starts again in
        // the workspace.
        let events = vec![
            HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest),
            shell_call("bash", "cd sub", 0),
            HistoryEvent::new("s", "r2", 2, HistoryKind::UserRequest),
            shell_call("bash", "cat x.rs", 0),
        ];
        let shown = Shown::from_journal(Some(&journal(events)), Path::new("/ws"));
        assert!(shown.may_have_shown_before(at_sub) && shown.may_have_shown_before("/ws/x.rs"));
        // A `wait` gives the end of a line that ran before: it read where
        // its `cd` went, but does not move the shell again.
        let waited = vec![
            shell_call("bash", "cd sub && sleep 60 && cat x.rs", 0),
            shell_call("wait", "cd sub && sleep 60 && cat x.rs", 0),
            shell_call("bash", "cat y.rs", 0),
        ];
        let shown = Shown::from_journal(Some(&journal(waited)), Path::new("/ws"));
        assert!(shown.may_have_shown_before(at_sub));
        assert!(shown.may_have_shown_before("/ws/sub/y.rs"));
        assert!(!shown.may_have_shown_before("/ws/sub/sub/y.rs"));
        // After a `cd` to where its letters do not say, a relative path may
        // be any file, on its line too.
        let shown = from_lines(&["cd $TARGET && cat a.rs"]);
        assert!(shown.may_have_shown_before("/ws/src/b.rs"));
        // A `cd` that failed, or in a subshell, may not have moved it.
        let failed = vec![
            shell_call("bash", "cd sub && false", 1),
            shell_call("bash", "cat x.rs", 0),
        ];
        let shown = Shown::from_journal(Some(&journal(failed)), Path::new("/ws"));
        assert!(shown.may_have_shown_before(at_sub) && shown.may_have_shown_before("/ws/x.rs"));
        let shown = from_lines(&["(cd sub && make)", "cat x.rs"]);
        assert!(shown.may_have_shown_before("/ws/x.rs"));
        // A `cd` to where its letters do not say leaves a relative path
        // anywhere; an absolute one is still where it says.
        let shown = from_lines(&["cd $TARGET", "cat /ws/src/a.rs"]);
        assert!(shown.may_have_shown_before("/ws/src/a.rs"));
        assert!(!shown.may_have_shown_before("/ws/src/b.rs"));
        assert!(from_lines(&["cd $TARGET", "cat a.rs"]).may_have_shown_before("/ws/src/b.rs"));
        assert!(!from_lines(&["cd -", "git status"]).may_have_shown_before("/ws/src/b.rs"));
        assert!(from_lines(&["cd ~", "echo hi > x"]).was_written("/ws/src/b.rs"));
        // A shell that may be in more folders than it keeps is in none known.
        let many: Vec<String> = (0..=MAX_SHELL_FOLDERS)
            .map(|n| format!("(cd d{n} && make)"))
            .collect();
        let mut lines: Vec<&str> = many.iter().map(String::as_str).collect();
        lines.push("cat a.rs");
        assert!(from_lines(&lines).may_have_shown_before("/ws/src/b.rs"));
    }

    #[test]
    fn the_places_a_search_or_a_compiler_printed_are_read() {
        let out = "sdk/config/src/schema/tests.rs:110:    let cfg: Config = serde_yaml::from_str(yaml).expect(\"nested\");\n\
                   error[E0425]: cannot find value\n  --> src/main.rs:3:5\n\
                   ===== CONFIG SDK =====\nnot a place: 12\nhttp://host:80/x";
        assert_eq!(
            places(out),
            [
                ("sdk/config/src/schema/tests.rs".to_string(), 110),
                ("src/main.rs".to_string(), 3)
            ]
        );
    }

    #[test]
    fn a_file_printed_by_cat_sed_or_head_is_shown() {
        assert_eq!(
            printed_file("cat src/a.rs"),
            Some(("src/a.rs".into(), None))
        );
        assert_eq!(
            printed_file("cd /ws && sed -n '10,40p' src/a.rs"),
            Some(("src/a.rs".into(), Some((10, 40))))
        );
        assert_eq!(
            printed_file("head -n 30 src/a.rs"),
            Some(("src/a.rs".into(), Some((1, 30))))
        );
        assert_eq!(
            printed_file("head -30 a.rs"),
            Some(("a.rs".into(), Some((1, 30))))
        );
        for command in [
            "cat a.rs b.rs",
            "cat a.rs | grep x",
            "sed -i 's/a/b/' a.rs",
            "cat a.rs > b.rs",
            "head -c 10 a.rs",
            "ls",
        ] {
            assert_eq!(printed_file(command), None, "{command}");
        }
    }

    #[test]
    fn a_search_of_one_file_with_numbers_prints_its_lines() {
        for (command, file) in [
            ("grep -n 'fn connect' src/egress.rs", "src/egress.rs"),
            ("rg -n connect a.rs | head -5", "a.rs"),
            ("LANG=C grep -n -F x a.rs | grep -v test | tail -3", "a.rs"),
        ] {
            assert_eq!(
                numbered_search_file(command).as_deref(),
                Some(file),
                "{command}"
            );
        }
        for command in [
            "grep -n x a.rs b.rs",
            "grep -rn x src",
            "grep -c x a.rs",
            "grep x a.rs",
            "grep -n x a.rs | sort | uniq -c",
            "grep -n x a.rs | grep -n y",
            "cd sub && grep -n x a.rs",
            "cat a.rs | grep -n x",
            "grep -n x a.rs > hits.txt",
        ] {
            assert_eq!(numbered_search_file(command), None, "{command}");
        }
        assert_eq!(
            numbered_lines("12:    let a = 1;\n13-context\nsrc/a.rs:4:x\n0:no\n 7:indented"),
            vec![12]
        );
        assert_eq!(
            repo_map_places("src/a.rs: Foo:3, Bar::baz:40\nb.rs: main:1"),
            vec![
                ("src/a.rs".to_string(), 3),
                ("src/a.rs".to_string(), 40),
                ("b.rs".to_string(), 1)
            ]
        );
    }
}
