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

/// An option as written, with the value it took.
pub(super) enum Flag<'a> {
    Short(char, Option<&'a str>),
    Long(&'a str, Option<&'a str>),
}

/// `args` taken apart the way `getopt` does: the options (a bundle of short
/// ones is one word, and a letter of `short_valued` takes the rest of the word
/// or the next word as its value; a long one takes `=value`, or the next word
/// when it is one of `long_valued`) and the operands. The operands and the
/// values come back in order, so a caller can tell the two apart.
pub(super) fn options<'a>(
    args: &[&'a str],
    short_valued: &str,
    long_valued: &[&str],
) -> (Vec<Flag<'a>>, Vec<&'a str>) {
    let mut flags = Vec::new();
    let mut operands = Vec::new();
    let mut words = args.iter().copied();
    while let Some(word) = words.next() {
        if word == "--" {
            operands.extend(words.by_ref());
        } else if let Some(long) = word.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None if long_valued.contains(&long) => (long, words.next()),
                None => (long, None),
            };
            flags.push(Flag::Long(name, value));
        } else if let Some(bundle) = word.strip_prefix('-').filter(|rest| !rest.is_empty()) {
            for (at, letter) in bundle.char_indices() {
                if short_valued.contains(letter) {
                    let rest = &bundle[at + letter.len_utf8()..];
                    let value = if rest.is_empty() {
                        words.next()
                    } else {
                        Some(rest)
                    };
                    flags.push(Flag::Short(letter, value));
                    break;
                }
                flags.push(Flag::Short(letter, None));
            }
        } else {
            operands.push(word);
        }
    }
    (flags, operands)
}

fn has_short(flags: &[Flag<'_>], letters: &str) -> bool {
    flags
        .iter()
        .any(|flag| matches!(flag, Flag::Short(letter, _) if letters.contains(*letter)))
}

fn has_long(flags: &[Flag<'_>], names: &[&str]) -> bool {
    flags
        .iter()
        .any(|flag| matches!(flag, Flag::Long(name, _) if names.contains(name)))
}

/// The values the options of `flags` took, as words that may name a folder.
fn values<'a>(flags: &[Flag<'a>]) -> Vec<&'a str> {
    flags
        .iter()
        .filter_map(|flag| match flag {
            Flag::Short(_, value) | Flag::Long(_, value) => *value,
        })
        .collect()
}

/// A level count a command was given, or `None` when it is not one.
fn level(word: Option<&str>) -> Option<usize> {
    word?.parse().ok()
}

/// The command `program args` read as a search, or `None` when it is not one
/// that goes into the folders below its roots, or is not read whole.
fn search<'a>(program: Program, args: &[&'a str]) -> Option<Search<'a>> {
    match program {
        Program::Find => find(args),
        Program::Grep => grep(args),
        Program::Ls => ls(args),
        Program::Tree => tree(args),
        Program::Du => du(args),
    }
}

fn find<'a>(args: &[&'a str]) -> Option<Search<'a>> {
    let mut at = 0;
    while args
        .get(at)
        .is_some_and(|word| matches!(*word, "-H" | "-L" | "-P"))
    {
        at += 1;
    }
    let is_expression =
        |word: &str| word.starts_with('-') || matches!(word, "!" | "(" | "\\(" | ")" | "\\)");
    let end = args[at..]
        .iter()
        .position(|word| is_expression(word))
        .map_or(args.len(), |found| at + found);
    // `-D` and `-O` are options of the program, and not read.
    if args
        .first()
        .is_some_and(|word| word.starts_with("-D") || word.starts_with("-O"))
    {
        return None;
    }
    let expression = &args[end..];
    // No path is an error for BSD's `find` (macOS), and `-H`, `-L` and `-P`
    // after one are an error for both: a line that errors says nothing.
    if end == at
        || expression
            .iter()
            .any(|word| matches!(*word, "-H" | "-L" | "-P"))
        || filters_by_path(expression)
    {
        return None;
    }
    let mut depth = None;
    for (index, word) in expression.iter().enumerate() {
        if *word == "-maxdepth" {
            depth = Some(level(expression.get(index + 1).copied())?);
        }
    }
    Some(Search {
        program: Program::Find,
        roots: roots(&args[at..end]),
        others: expression.to_vec(),
        depth,
        hidden: true,
    })
}

/// Whether a `find` expression has a test this module does not model that may
/// leave a folder out, or keep only some: a regular expression on the path, a
/// case-insensitive path or name next to a `-prune`, a `-path` that is not
/// negated and not the test of a `-prune` (a filter that keeps only what it
/// matches), or BSD's `-depth <n>` (a depth, where GNU's takes none). Such a
/// line gets no note: a miss is a missing note and never a false one.
fn filters_by_path(expression: &[&str]) -> bool {
    let negation = |word: &str| matches!(word, "!" | "\\!" | "-not");
    let pruned = expression.contains(&"-prune");
    for (at, word) in expression.iter().enumerate() {
        match *word {
            "-regex" | "-iregex" | "-ipath" | "-iwholename" => return true,
            "-iname" if pruned => return true,
            "-depth"
                if expression.get(at + 1).is_some_and(|next| {
                    let digits = next.trim_start_matches(['+', '-']);
                    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                }) =>
            {
                return true;
            }
            "-path" | "-wholename" => {
                let nots = expression[..at]
                    .iter()
                    .rev()
                    .take_while(|word| negation(word))
                    .count();
                let before_prune = expression[(at + 2).min(expression.len())..]
                    .iter()
                    .find(|word| !matches!(**word, "-a" | "-and" | ")" | "\\)"))
                    .is_some_and(|word| *word == "-prune");
                if nots % 2 == 0 && !before_prune {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The roots a command was given, or `.` when it was given none.
fn roots<'a>(given: &[&'a str]) -> Vec<&'a str> {
    if given.is_empty() {
        vec!["."]
    } else {
        given.to_vec()
    }
}

fn grep<'a>(args: &[&'a str]) -> Option<Search<'a>> {
    let (flags, operands) = options(
        args,
        "efmABCdD",
        &[
            "regexp",
            "file",
            "max-count",
            "after-context",
            "before-context",
            "context",
            "directories",
            "devices",
            "include",
            "exclude",
            "exclude-dir",
            "exclude-from",
            "label",
            "binary-files",
        ],
    );
    let recurse_by_directories = flags.iter().any(|flag| {
        matches!(
            flag,
            Flag::Short('d', Some("recurse")) | Flag::Long("directories", Some("recurse"))
        )
    });
    if !(has_short(&flags, "rR")
        || has_long(&flags, &["recursive", "dereference-recursive"])
        || recurse_by_directories)
    {
        return None;
    }
    // The pattern is the first operand unless an option gave it.
    let patterned = has_short(&flags, "ef") || has_long(&flags, &["regexp", "file"]);
    let (pattern, paths) = if patterned {
        (None, operands.as_slice())
    } else {
        let (first, rest) = operands.split_first()?;
        (Some(*first), rest)
    };
    Some(Search {
        program: Program::Grep,
        roots: roots(paths),
        others: [values(&flags), pattern.into_iter().collect()].concat(),
        depth: None,
        hidden: true,
    })
}

fn ls<'a>(args: &[&'a str]) -> Option<Search<'a>> {
    let (flags, operands) = options(args, "", &[]);
    // `-I`, `-w` and `-T` take the next word as their value, which is no
    // operand: a line that gives one that way is not read.
    let separate = flags.iter().any(|flag| {
        matches!(
            flag,
            Flag::Long("ignore" | "hide" | "width" | "tabsize", None)
        )
    });
    if separate || has_short(&flags, "IwT") {
        return None;
    }
    // `-d` lists a folder and not what is in it: `ls -Rd .` goes nowhere.
    if has_short(&flags, "d") || has_long(&flags, &["directory"]) {
        return None;
    }
    if !(has_short(&flags, "R") || has_long(&flags, &["recursive"])) {
        return None;
    }
    Some(Search {
        program: Program::Ls,
        roots: roots(&operands),
        others: values(&flags),
        depth: None,
        hidden: has_short(&flags, "aA") || has_long(&flags, &["all", "almost-all"]),
    })
}

fn tree<'a>(args: &[&'a str]) -> Option<Search<'a>> {
    let (flags, operands) = options(args, "LPIHTo", &["charset", "filelimit", "sort", "timefmt"]);
    // What it leaves out by the repository's own rules is not known here.
    if has_long(&flags, &["gitignore", "fromfile"]) {
        return None;
    }
    let mut depth = None;
    for flag in &flags {
        if let Flag::Short('L', value) = flag {
            depth = Some(level(*value)?);
        }
    }
    Some(Search {
        program: Program::Tree,
        roots: roots(&operands),
        others: values(&flags),
        depth,
        hidden: has_short(&flags, "a"),
    })
}

fn du<'a>(args: &[&'a str]) -> Option<Search<'a>> {
    let (flags, operands) = options(
        args,
        "dBtXI",
        &[
            "max-depth",
            "exclude",
            "block-size",
            "threshold",
            "exclude-from",
        ],
    );
    if has_long(&flags, &["files0-from"]) {
        return None;
    }
    Some(Search {
        program: Program::Du,
        roots: roots(&operands),
        others: values(&flags),
        // A total counts what is below it however deep the listing goes.
        depth: None,
        hidden: true,
    })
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
        .filter_map(|dir| dir.canonicalize().ok())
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
            let Ok(place) = here.join(root).canonicalize() else {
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

/// The most words one word is expanded to ([`expand_braces`]).
const MAX_ALTERNATIVES: usize = 64;

/// `word` with its first brace list written out: the text before it, one of
/// its alternatives, and the text after. `None` when it has none (`{}` and
/// `{x}` are no list).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn first_braces(word: &str) -> Option<(&str, Vec<&str>, &str)> {
    let mut from = 0;
    while let Some(open) = word[from..].find('{').map(|at| at + from) {
        let mut depth = 0usize;
        let mut cuts = vec![open];
        for (at, letter) in word[open..].char_indices().map(|(at, l)| (at + open, l)) {
            match letter {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        cuts.push(at);
                        if cuts.len() > 2 {
                            let alternatives = cuts
                                .windows(2)
                                .map(|pair| &word[pair[0] + 1..pair[1]])
                                .collect();
                            return Some((&word[..open], alternatives, &word[at + 1..]));
                        }
                        break;
                    }
                }
                ',' if depth == 1 => cuts.push(at),
                _ => {}
            }
        }
        from = open + 1;
    }
    None
}

/// The words a shell makes of `word` by brace expansion (`{a,b}` is `a` and
/// `b`, lists nest and sit anywhere in the word), or `None` when that is more
/// than [`MAX_ALTERNATIVES`].
fn expand_braces(word: &str) -> Option<Vec<String>> {
    let mut words = vec![word.to_string()];
    loop {
        let mut next = Vec::new();
        let mut changed = false;
        for item in &words {
            match first_braces(item) {
                Some((before, alternatives, after)) => {
                    changed = true;
                    next.extend(
                        alternatives
                            .into_iter()
                            .map(|alternative| format!("{before}{alternative}{after}")),
                    );
                }
                None => next.push(item.clone()),
            }
        }
        if next.len() > MAX_ALTERNATIVES {
            return None;
        }
        words = next;
        if !changed {
            return Some(words);
        }
    }
}

/// Whether one of `words` names `path`, or a folder above it, the way an
/// exclusion does: a run of its folders, written plain or with a glob, after
/// `!`, `./`, `*/`, a trailing `/*` or `/**` and an `option=` prefix are taken
/// off, a `\` taken out (`'\.claude'` in a regular expression) and a brace
/// list (`--exclude-dir={.git,.claude}`) written out. A word that is not an
/// exclusion but names the same folders (`grep -r worktrees .`) counts too: it
/// leaves a note out, which is the safe side, as does a brace list too long to
/// write out.
fn left_out(words: &[&str], path: &str) -> bool {
    let parts: Vec<&str> = path
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    words.iter().any(|word| {
        let Some(alternatives) = expand_braces(&word.replace('\\', "")) else {
            return true;
        };
        alternatives
            .iter()
            .any(|alternative| names_part_of(alternative, &parts))
    })
}

/// Whether the one `word` names a run of `parts` ([`left_out`]).
fn names_part_of(word: &str, parts: &[&str]) -> bool {
    let word = match word.split_once('=') {
        Some((option, value)) if option.starts_with('-') => value,
        _ => word,
    };
    let mut word = word.trim_start_matches('!');
    loop {
        let trimmed = word
            .strip_prefix("./")
            .or_else(|| word.strip_prefix("*/"))
            .or_else(|| word.strip_prefix("**/"))
            .or_else(|| word.strip_suffix("/**"))
            .or_else(|| word.strip_suffix("/*"))
            .or_else(|| word.strip_suffix('/'));
        match trimmed {
            Some(shorter) => word = shorter,
            None => break,
        }
    }
    let named: Vec<&str> = word
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    !named.is_empty()
        && parts.windows(named.len()).any(|run| {
            run.iter()
                .zip(&named)
                .all(|(part, pattern)| glob_matches(pattern, part))
        })
}

/// Whether `text` is `pattern`, where `*` stands for any run of characters and
/// `?` for any one.
fn glob_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    // `reach[j]`: the first `i` characters of the pattern match the first `j` of the text.
    let mut reach = vec![false; text.len() + 1];
    reach[0] = true;
    for &wanted in &pattern {
        let mut next = vec![false; text.len() + 1];
        next[0] = wanted == '*' && reach[0];
        for at in 1..=text.len() {
            next[at] = match wanted {
                '*' => next[at - 1] || reach[at],
                '?' => reach[at - 1],
                other => reach[at - 1] && text[at - 1] == other,
            };
        }
        reach = next;
    }
    reach[text.len()]
}

/// A name a note can quote: nothing that would break out of a code span or a
/// shell quote.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn quotable(name: &str) -> bool {
    !name
        .chars()
        .any(|c| c.is_control() || matches!(c, '`' | '\'' | '"' | '\\'))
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
        .filter_map(|dir| dir.canonicalize().ok())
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
#[cfg(test)]
pub(crate) mod tests;
