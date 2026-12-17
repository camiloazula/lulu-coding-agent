//! What each program's line searches: its options, the paths it is given
//! and how deep it goes.

use super::{Program, Search};
/// An option as written, with the value it took.
pub(in crate::tools) enum Flag<'a> {
    Short(char, Option<&'a str>),
    Long(&'a str, Option<&'a str>),
}

/// `args` taken apart the way `getopt` does: the options (a bundle of short
/// ones is one word, and a letter of `short_valued` takes the rest of the word
/// or the next word as its value; a long one takes `=value`, or the next word
/// when it is one of `long_valued`) and the operands. The operands and the
/// values come back in order, so a caller can tell the two apart.
pub(in crate::tools) fn options<'a>(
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
pub(super) fn search<'a>(program: Program, args: &[&'a str]) -> Option<Search<'a>> {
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
