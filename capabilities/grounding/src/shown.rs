//! Which lines of which files the tools put in front of the model this session:
//! what the unshown-citation rule holds a citation (`sandbox.rs:95-151`) to.
//!
//! A `read` shows the lines of its excerpt, a search the lines it hit, a
//! `repo_map` the line of each name it lists, a `bash` line the `path:N` it
//! printed (`grep -rn`, a compiler's `--> a.rs:3:5`), the `N:` lines of a
//! search of one file (`grep -n name a.rs`; `grep -rn name a.rs` of BSD and
//! macOS grep), the numbered lines of a file it printed (`cat -n f | sed -n
//! '17,28p'`, `nl -ba -p f`) and
//! the lines of a file it printed whole or in a range (`cat f`, `sed -n
//! '10,40p' f`, `head -n 30 f`), and a `write` or `edit` the file the model
//! wrote. The record is the
//! session's, not the turn's: a report written in the second turn cites what
//! the first turn read.
//!
//! It is kept in the session's state, so a session resumed in another process
//! starts without it: the first turn of a session in this process rebuilds it
//! from the session's journal ([`rebuild`]). The journal says exactly which
//! lines each `read` returned and which files were written; it keeps no output
//! of a search, a `repo_map` or a shell line, so for those the record notes
//! only where they looked, and the unshown-citation rule says nothing of lines
//! it cannot rule out ([`Shown::may_have_shown_before`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use capabilities_core::history::{self, HistoryKind, Journal};
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CapabilityContext, SessionState, ShellLine, ToolIdentity};

use super::rules::unread_spill::norm_at;
use super::shell_line::{program_of, written_by_shell};
use super::shell_looked::{shell_looked, Looked};
use super::shell_search::parse_search;

const STATE_OWNER: &str = crate::ID;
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
                    // The line's paths are the shell's, where `/x` needs no
                    // folder to say where it is, Git Bash's too.
                    let rooted = Path::new(path).has_root();
                    if folders.is_empty() && !rooted {
                        self.looked_anywhere_before = true;
                    }
                    for folder in folders {
                        self.looked_before.push(key_at(path, folder));
                    }
                    if folders.is_empty() && rooted {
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
        let cited = slash_spelled(Path::new(cited.trim_start_matches("./")));
        self.files
            .keys()
            .filter(|path| ends_with_components(path, &cited))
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
            if !after.is_none_or(|ch| matches!(ch, ':' | '-' | ')' | ']' | ',' | '`')) {
                continue;
            }
            if path.contains(['.', '/']) && path.chars().any(char::is_alphabetic) {
                found.push((path.to_string(), number));
            }
        }
    }
    found
}

/// The line numbers of the `12:text` lines of `text`, the output of a search
/// of `file` with `-n`: what it prints with no path before the number. A
/// line that starts with the file's own name and a `:` is GNU grep's named
/// form (`12:5:text` of a file called `12`), whose number is not its first.
pub(super) fn numbered_lines(text: &str, file: &str) -> Vec<usize> {
    text.lines()
        .filter(|line| {
            !line
                .strip_prefix(file)
                .is_some_and(|rest| rest.starts_with(':'))
        })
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
/// no file names (`grep -n name src/a.rs`, `rg -n name a.rs | head -20`,
/// `grep -rn name a.rs` of BSD and macOS grep, which names no file for one
/// operand; GNU grep's `-r` names it, and the `path:N` scan reads that), as it
/// spelled it: its output lines are `12:text`.
/// The operand may be a folder, which prints names: the caller checks it is a
/// file. The line must be one pipeline whose first command is that search
/// and whose others only keep or drop lines ([`keeps_whole_lines`]).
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
    (!file.starts_with('-') && rest.iter().all(|words| keeps_whole_lines(words))).then_some(file)
}

/// Whether the command `words` keeps a line whole, or drops it: `head`,
/// `tail`, `sed -n 'A,Bp'`, or a search with no number, count or part of the
/// line in its place (`-n`, `-c`, `-o`, or their long names).
fn keeps_whole_lines(words: &[String]) -> bool {
    program_of(words).is_some_and(|(program, args)| match program {
        "head" | "tail" => true,
        "sed" => matches!(args, [flag, script] if flag == "-n" && sed_range(script).is_some()),
        "grep" | "egrep" | "fgrep" | "rg" => args.iter().all(|arg| match arg.strip_prefix("--") {
            Some(long) => !["line-number", "count", "only-matching"]
                .iter()
                .any(|name| long.starts_with(name)),
            None => !(arg.starts_with('-') && arg.contains(['n', 'c', 'o'])),
        }),
        _ => false,
    })
}

/// The one file the `bash` line `command` printed with numbers before each
/// line (`cat -n f | sed -n '17,28p'`, `nl -ba -p f | head -40`), as it
/// spelled it: its output lines are `    17<tab>text`. `nl` counts from 1 again
/// at a logical page delimiter (`\:\:\:`) unless `-p` says not to, so
/// `nl -ba f` alone is not taken. The line must be one pipeline whose first
/// command is that print and whose others keep or drop whole lines
/// ([`keeps_whole_lines`]).
pub(super) fn numbered_print_file(command: &str) -> Option<String> {
    let line = ShellLine::parse(command);
    if line.redirects_to_file() {
        return None;
    }
    let pipelines = line.pipelines()?;
    let [pipeline] = pipelines.as_slice() else {
        return None;
    };
    let (first, rest) = pipeline.split_first()?;
    let file = match program_of(first)? {
        ("cat", [flag, file]) if flag == "-n" => file,
        ("nl", [first, second, file])
            if matches!(
                (first.as_str(), second.as_str()),
                ("-ba", "-p") | ("-p", "-ba")
            ) =>
        {
            file
        }
        _ => return None,
    };
    (!file.starts_with('-') && rest.iter().all(|words| keeps_whole_lines(words)))
        .then(|| file.clone())
}

/// The line numbers of the `<spaces><number><tab>text` lines of `text`: what
/// `cat -n` and `nl -ba -p` print.
pub(super) fn tab_numbered_lines(text: &str) -> Vec<usize> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start_matches(' ');
            let digits = line.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 || line.as_bytes().get(digits) != Some(&b'\t') {
                return None;
            }
            line[..digits].parse().ok().filter(|&n: &usize| n > 0)
        })
        .collect()
}

/// The one file `command` printed with its line numbers, as it spelled it,
/// and the numbers `stdout` shows of it: a search of it
/// ([`numbered_search_file`]), else a numbered print ([`numbered_print_file`]).
pub(super) fn numbered_file_lines(command: &str, stdout: &str) -> Option<(String, Vec<usize>)> {
    if let Some(file) = numbered_search_file(command) {
        let numbers = numbered_lines(stdout, &file);
        return Some((file, numbers));
    }
    numbered_print_file(command).map(|file| (file, tab_numbered_lines(stdout)))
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
mod tests;
