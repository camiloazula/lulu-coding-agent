//! Other checkouts of the repository, said where a tool or a command would
//! otherwise count them. A linked git worktree below the folder a search looks
//! in holds a second copy of every file of this checkout, so a `find` that
//! counts `.rs` files, or a `grep -r` that lists matches, reports each one
//! again (a model counted 4,220 Rust files where the checkout has 1,062,
//! because three copies sat under `.claude/worktrees`). The in-process tools
//! leave such a checkout out (`workspace_fs::walk_nofollow`); a shell command
//! cannot be made to, so its result says so instead ([`shell_note`]), and a
//! search that found nothing names what it did not look in ([`not_searched`]).
//!
//! The rule is that a miss is a missing note and never a false one: a line that
//! is not read whole, that moves the shell other than by one leading `cd`, or
//! whose program, root or option this module does not model gets no note. No
//! folder name is known here (`.claude/worktrees` is one tool's choice, not
//! git's): what is named is what `workspace_fs::nested_worktrees` finds in the
//! repository's own record of its worktrees. A search rooted inside a
//! worktree names nothing, since a path is how one is asked for, and the
//! session's own checkout is never named, whichever folder the search is in.
//! A later command that takes the search's output (anything but `wc`, `sort`,
//! `uniq` and `cat`) may filter the checkouts out, so a line that pipes one
//! gets no note.

use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{nested_worktrees, LinkedWorktrees, ToolSpelling};
use capabilities_core::{strip_leading_cd, ShellLine};

use braces::left_out;
use programs::search;
pub(super) use programs::{options, Flag};

/// The most bytes a note takes: it is one field of a result, not the result.
const NOTE_BYTES: usize = 500;

/// The most checkouts a note names; the rest are counted.
const NAMED: usize = 3;

/// The words after a program that is a search or a listing this module reads:
/// a program it models gets an answer, any other gets `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Program {
    Find,
    Grep,
    Ls,
    Tree,
    Du,
}

impl Program {
    fn of(word: &str) -> Option<Self> {
        match word.rsplit('/').next()? {
            "find" => Some(Self::Find),
            "grep" | "egrep" | "fgrep" => Some(Self::Grep),
            "ls" => Some(Self::Ls),
            "tree" => Some(Self::Tree),
            "du" => Some(Self::Du),
            _ => None,
        }
    }

    /// What the note calls the command.
    fn name(self) -> &'static str {
        match self {
            Self::Find => "find",
            Self::Grep => "grep -r",
            Self::Ls => "ls -R",
            Self::Tree => "tree",
            Self::Du => "du",
        }
    }

    /// What the command's output then holds of the other checkouts.
    fn includes(self) -> &'static str {
        match self {
            Self::Find => "this output, and any count made from it, includes",
            Self::Grep => "its matches include",
            Self::Ls | Self::Tree => "this listing includes",
            Self::Du => "these sizes include",
        }
    }
}

/// One command that looks through folders, as far as its words say.
struct Search<'a> {
    program: Program,
    /// Where it looks, as written (`.` when it names none).
    roots: Vec<&'a str>,
    /// Its other words: the ones that may leave a folder out.
    others: Vec<&'a str>,
    /// The deepest level it goes to below a root, when it says.
    depth: Option<usize>,
    /// It goes into folders whose name starts with a dot.
    hidden: bool,
}

/// Where the shell is when the line's commands run: `cwd`, or the folder of
/// one leading `cd <dir> &&` (or `;`). `None` when the line moves the shell
/// any other way, or to a folder this cannot name.
fn start_of(line: &ShellLine, command: &str, cwd: &Path) -> Option<(PathBuf, usize)> {
    let programs = line.programs();
    let moves = |program: &str| matches!(program, "cd" | "pushd" | "popd");
    let (first, args) = programs.first()?;
    if !moves(first) {
        // A move later in the line, or in a subshell, is not read.
        return programs
            .iter()
            .all(|(program, _)| !moves(program))
            .then(|| (cwd.to_path_buf(), 0));
    }
    if *first != "cd" || programs[1..].iter().any(|(program, _)| moves(program)) {
        return None;
    }
    // Only `cd <dir> && …` and `cd <dir>; …` set the folder for what follows;
    // `cd <dir> | …` and `(cd <dir> && …)` do not.
    let after = strip_leading_cd(command)?;
    if after.len() >= command.trim_start().len() {
        return None;
    }
    let [dir] = args.as_slice() else {
        return None;
    };
    (!dir.starts_with('-') && !unplaced(dir)).then(|| (cwd.join(dir), 1))
}

/// Whether a word is more than a path as written: a shell would expand it.
fn unplaced(word: &str) -> bool {
    word.is_empty() || word.contains(['$', '`', '*', '?', '[', '{', '\\']) || word.starts_with('~')
}

/// The most roots one line is looked into: each is a few file reads, and a
/// line that names more than this is not worth reading to the end.
const MAX_ROOTS: usize = 16;

/// The programs that only count, order or repeat what they are given, so what
/// a search's output holds of the other checkouts is still there after them.
/// Any other later command may filter them out (`grep -v`), and a line that
/// has one gets no note.
fn passes_through(program: &str) -> bool {
    matches!(
        program.rsplit('/').next(),
        Some("wc" | "sort" | "uniq" | "cat")
    )
}

/// Whether `line` has a command this module models: the cheap look that says
/// whether [`shell_note`] has anything to do.
pub(crate) fn models(line: &ShellLine) -> bool {
    line.programs()
        .iter()
        .any(|(program, _)| Program::of(program).is_some())
}

/// What to tell the model about a `bash` line that went through other
/// checkouts of the repository, or `None`: the line is not read whole, is not
/// a search this module models, left them out, or there are none. `line` is
/// `command` parsed; `cwd` is where the shell was when the line began, and
/// `workspace` the session's folders, whose own checkout is never named.
pub(crate) fn shell_note(
    line: &ShellLine,
    command: &str,
    cwd: &Path,
    workspace: &[PathBuf],
) -> Option<String> {
    if line.unmodelled {
        return None;
    }
    let (here, moved) = start_of(line, command, cwd)?;
    let programs = line.programs();
    let session: Vec<PathBuf> = workspace
        .iter()
        .filter_map(|dir| dunce::canonicalize(dir).ok())
        .collect();
    // The worktrees of each repository the line looks into, read once.
    let mut lists: Vec<LinkedWorktrees> = Vec::new();
    let mut examined = 0;
    for (at, (program, args)) in programs.iter().enumerate().skip(moved) {
        let Some(program) = Program::of(program) else {
            continue;
        };
        // A command after it may take the output and leave the checkouts out.
        if !programs[at + 1..]
            .iter()
            .all(|(later, _)| passes_through(later))
        {
            continue;
        }
        let Some(mut search) = search(program, args) else {
            continue;
        };
        // The words of the line's other commands may leave them out too.
        for (other, (name, rest)) in programs.iter().enumerate().skip(moved) {
            if other != at {
                search.others.push(name);
                search.others.extend(rest);
            }
        }
        for root in &search.roots {
            if unplaced(root) {
                continue;
            }
            examined += 1;
            if examined > MAX_ROOTS {
                return None;
            }
            let Ok(place) = dunce::canonicalize(here.join(root)) else {
                continue;
            };
            let index = if let Some(index) = lists.iter().position(|list| list.serves(&place)) {
                index
            } else {
                let Some(list) = LinkedWorktrees::of(&place) else {
                    continue;
                };
                lists.push(list);
                lists.len() - 1
            };
            let found = reached(&search, root, &place, &lists[index], &session);
            if !found.is_empty() {
                return note(&search, root, &found);
            }
        }
    }
    None
}

/// The checkouts below `root` (the canonical place of the word `word` of
/// `search`) that the command goes into, from `list`: how each is written from
/// the root, as a command says it. The checkout a session runs in (or one that
/// holds it) is never among them.
fn reached(
    search: &Search<'_>,
    word: &str,
    root: &Path,
    list: &LinkedWorktrees,
    session: &[PathBuf],
) -> Vec<String> {
    let written = word.trim_end_matches('/');
    list.below(root)
        .into_iter()
        .filter(|checkout| !session.iter().any(|own| own.starts_with(checkout)))
        .filter_map(|checkout| {
            let below = checkout.strip_prefix(root).ok()?;
            let parts: Vec<String> = below
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            if search.depth.is_some_and(|deepest| deepest <= parts.len()) {
                return None;
            }
            if !search.hidden && parts.iter().any(|part| part.starts_with('.')) {
                return None;
            }
            let path = if written.is_empty() {
                format!("/{}", parts.join("/"))
            } else {
                format!("{written}/{}", parts.join("/"))
            };
            (!left_out(&search.others, &path)).then_some(path)
        })
        .collect()
}

/// A name a note can quote: nothing that would break out of a code span or a
/// shell quote.
fn quotable(name: &str) -> bool {
    !name
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '`' | '\'' | '"' | '\\'))
}

/// `1 other checkout` or `3 other checkouts`.
fn checkouts(count: usize) -> String {
    format!(
        "{count} other checkout{} of this repository (git worktrees)",
        if count == 1 { "" } else { "s" }
    )
}

/// `build` with as many of `names` as keep the note within [`NOTE_BYTES`], up
/// to [`NAMED`]. It is given the list (`: `a`, `b` and 2 more`, or nothing when
/// not even one name fits) and how many names the list shows. A name is never
/// cut.
fn fitted(names: &[String], build: impl Fn(&str, usize) -> String) -> String {
    let total = names.len();
    for shown in (1..=total.min(NAMED)).rev() {
        let list = names[..shown]
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let more = if total > shown {
            format!(" and {} more", total - shown)
        } else {
            String::new()
        };
        let text = build(&format!(": {list}{more}"), shown);
        if text.len() <= NOTE_BYTES {
            return text;
        }
    }
    build("", 0)
}

/// The note for `search` rooted at `root`, which went into the checkouts
/// `found`, each written as the command writes a path below `root`. `None`
/// when a name could not be quoted.
fn note(search: &Search<'_>, root: &str, found: &[String]) -> Option<String> {
    if !found.iter().all(|name| quotable(name)) || !quotable(root) {
        return None;
    }
    let program = search.program;
    let one = found.len() == 1;
    let (them, their) = if one {
        ("it", "its")
    } else {
        ("them", "their")
    };
    let names: Vec<String> = found
        .iter()
        .map(|name| name.strip_prefix("./").unwrap_or(name).to_string())
        .collect();
    Some(fitted(&names, |list, shown| {
        let remedy = match program {
            Program::Find => format!(
                "add `-not -path '{}/*'`{}",
                found
                    .first()
                    .filter(|_| shown > 0)
                    .map_or("<folder>", String::as_str),
                if one { "" } else { " for each" },
            ),
            Program::Grep => {
                "use `text_search`, or `git grep`, which look at this checkout only".to_string()
            }
            Program::Ls | Program::Tree => {
                "use `git ls-files`, which lists this checkout's files only".to_string()
            }
            Program::Du => format!("name the folders to measure instead of `{root}`"),
        };
        format!(
            "`{root}` holds {}{list}. `{}` went into {them}, so {} {their} copies of the \
             files. To leave {them} out {remedy}; to look at one on purpose, give its folder.",
            checkouts(found.len()),
            program.name(),
            program.includes(),
        )
    }))
}

/// What a search that found nothing tells the model about the other checkouts
/// of the repository below the folder it searched, which no in-process search
/// goes into: they were not searched, so the zero says nothing of them.
/// `searched` is the absolute folder (or file) the search ran on; `workspace`
/// the session's roots, whose first is what a `path` is written relative to.
/// The session's own checkout is never named. `None` when there are none.
pub(crate) fn not_searched(searched: &Path, workspace: &[PathBuf]) -> Option<String> {
    let session: Vec<PathBuf> = workspace
        .iter()
        .filter_map(|dir| dunce::canonicalize(dir).ok())
        .collect();
    let found = nested_worktrees(searched);
    let spelling = ToolSpelling::new(workspace.first()?);
    let names: Vec<String> = found
        .iter()
        .filter(|dir| !session.iter().any(|own| own.starts_with(dir)))
        .map(|dir| spelling.of(dir))
        .collect();
    if names.is_empty() || !names.iter().all(|name| quotable(name)) {
        return None;
    }
    let count = checkouts(names.len());
    let were = if names.len() == 1 { "was" } else { "were" };
    Some(fitted(&names, |list, _| {
        format!(
            "{count} under the folder searched {were} not searched{list}. To search one, set \
             `path` to it."
        )
    }))
}

/// The layout of a repository with linked worktrees, for the tests of the
/// tools that leave them out.
mod braces;
mod programs;

#[cfg(test)]
pub(crate) mod tests;
