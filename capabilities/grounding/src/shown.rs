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
use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::history::{self, HistoryEvent, HistoryKind};
use capabilities_core::{CapabilityContext, SessionState, ShellLine, ToolIdentity};

use super::hooks::{program_of, written_by_shell};
use super::r11::norm_at;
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
    /// the files and folders a search or a `repo_map` was given, by the path
    /// the ledger keys them by. What they showed there is not in `files`.
    looked_before: Vec<String>,
    /// One such call may have shown any file: a shell line (whose output
    /// the journal does not keep), or a journal that could not be read, or
    /// may have lost its oldest lines.
    looked_anywhere_before: bool,
}

type ShownStore = Arc<Mutex<Shown>>;

fn store(session: &SessionState) -> ShownStore {
    session.get_or_insert_with(STATE_OWNER, SHOWN_KEY, Default::default)
}

/// What the tools of `session` have shown so far.
pub(super) fn shown_in(session: &SessionState) -> Shown {
    store(session)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Rebuild the record of `ctx`'s session from its journal the first time a
/// turn of it runs in this process, before any call of the turn: a session
/// resumed in a new process starts with what its calls showed before, as far
/// as the journal says ([`Shown::from_journal`]). A session that has a record
/// already, or no journal (a detached context), is left as it is; a new
/// session's journal holds no call yet.
pub(super) async fn rebuild(ctx: &CapabilityContext) {
    if ctx
        .session_state
        .get::<Mutex<Shown>>(STATE_OWNER, SHOWN_KEY)
        .is_some()
    {
        return;
    }
    let (Some(layout), Some(workspace)) =
        (ctx.session_layout(), ctx.workspace_dirs.first().cloned())
    else {
        return;
    };
    let shown = tokio::task::spawn_blocking(move || {
        let events = match history::read_events_nofollow(&workspace, &layout) {
            Ok(events) => Some(events),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => None,
        };
        Shown::from_journal(events.as_deref(), &workspace)
    })
    .await
    .unwrap_or_else(|_| Shown::from_journal(None, Path::new("")));
    let _ = ctx
        .session_state
        .get_or_insert_with(STATE_OWNER, SHOWN_KEY, || Mutex::new(shown));
}

/// Add what `note` notes to the record of `session`.
pub(super) fn note_shown(session: &SessionState, note: impl FnOnce(&mut Shown)) {
    let store = store(session);
    let mut shown = store.lock().unwrap_or_else(PoisonError::into_inner);
    note(&mut shown);
}

impl Shown {
    /// The record the journal `events` of a session give, keyed relative to
    /// `workspace`: the lines each `read` returned (its `excerpt_ranges`) and
    /// the files a `write`, an `edit` or a shell line wrote, which the journal
    /// says exactly; and where each search, `repo_map` and shell line looked,
    /// whose output it does not keep. A shell line may print any file, so one
    /// in the journal leaves every file unsure; so does a journal that could
    /// not be read (`None`) or may have lost its oldest lines.
    pub(super) fn from_journal(events: Option<&[HistoryEvent]>, workspace: &Path) -> Self {
        let mut shown = Self::default();
        let Some(events) = events else {
            shown.looked_anywhere_before = true;
            return shown;
        };
        shown.looked_anywhere_before = history::journal_may_have_dropped(events);
        // Where the shell is: a line's files are its own `cd`'s.
        let mut cwd = workspace.to_path_buf();
        for event in events {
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
                    let looked = event.path.as_deref().unwrap_or(".");
                    shown.looked_before.push(key(looked));
                }
                Some(ToolIdentity::Bash | ToolIdentity::Wait | ToolIdentity::Stop) => {
                    shown.looked_anywhere_before = true;
                    let Some(command) = &event.command else {
                        continue;
                    };
                    cwd = cwd_after(command, &cwd);
                    let (files, all) = written_by_shell(command, &cwd);
                    if all {
                        shown.mark_all_written();
                    }
                    for file in &files {
                        shown.mark_written(file);
                    }
                }
                _ => {}
            }
        }
        shown
    }

    /// Whether a call before the session was resumed may have shown lines of
    /// the file at `normalized` that the record does not hold: a search or a
    /// `repo_map` of it or of a folder it is in, or any shell line.
    pub(super) fn may_have_shown_before(&self, normalized: &str) -> bool {
        self.looked_anywhere_before
            || self.looked_before.iter().any(|looked| {
                normalized
                    .strip_prefix(looked.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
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

/// Where the shell is after the line `command`, run in `cwd`: the folder its
/// last `cd` with a path went to.
fn cwd_after(command: &str, cwd: &Path) -> PathBuf {
    let mut cwd = cwd.to_path_buf();
    for (program, args) in ShellLine::parse(command).programs() {
        if let ("cd", [folder]) = (program, args.as_slice()) {
            if *folder != "-" {
                cwd = PathBuf::from(key_at(folder, &cwd));
            }
        }
    }
    cwd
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
        let shown = Shown::from_journal(Some(&events), ws);
        assert!(shown.covers("/ws/src/source.rs", 200, 270));
        assert!(!shown.covers("/ws/src/source.rs", 400, 420));
        assert!(shown.covers("/ws/src/head.rs", 440, 500));
        assert!(!shown.covers("/ws/src/gone.rs", 1, 10));
        assert!(shown.covers("/ws/notes.md", 1, 999) && shown.was_written("/ws/notes.md"));
        assert!(!shown.was_written("/ws/src/source.rs"));
        assert!(shown.may_have_shown_before("/ws/clients/app/src/review.rs"));
        assert!(!shown.may_have_shown_before("/ws/clients/application.rs"));
        assert!(!shown.may_have_shown_before("/ws/src/source.rs"));

        // A shell line may have printed anything; it wrote what it names,
        // in the folder its `cd` went to.
        let mut shell = event("bash", "ok");
        shell.command = Some("cd sub && sed -i 's/a/b/' x.rs".to_string());
        let shown = Shown::from_journal(Some(&[shell.clone()]), ws);
        assert!(shown.may_have_shown_before("/ws/src/source.rs"));
        assert!(shown.was_written("/ws/sub/x.rs"));
        assert!(!shown.was_written("/ws/x.rs"));
        shell.command = Some("git apply fix.patch".to_string());
        assert!(Shown::from_journal(Some(&[shell]), ws).was_written("/ws/any.rs"));

        // A journal that could not be read, or may have lost its oldest
        // lines, may have held anything.
        assert!(Shown::from_journal(None, ws).may_have_shown_before("/ws/a.rs"));
        let long: Vec<HistoryEvent> = (0..400)
            .map(|_| read("src/source.rs", "ok", &[(1, 1)]))
            .collect();
        assert!(Shown::from_journal(Some(&long), ws).may_have_shown_before("/ws/a.rs"));
        assert!(!Shown::from_journal(Some(&long[..399]), ws).may_have_shown_before("/ws/a.rs"));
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
