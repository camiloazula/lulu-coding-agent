//! What a shell line of a session's journal may have shown of the workspace's
//! files, read from its words alone: the journal keeps the line but not its
//! output, so a session resumed in a new process knows where the line
//! looked, not what it printed ([`super::shown::Shown::from_journal`]).
//!
//! A line is sorted by its programs. One that prints no file's text (`git
//! status`, `ls`, `mkdir`, `cp`, `wc`, `echo`, `cd`, a `find` with no
//! `-exec`) showed nothing. One that prints the files it names (`cat`, `sed
//! -n`, `head`, `tail`, `nl`, `awk`, `sort`, `diff`, …) showed those, and a
//! search (`grep`, `rg`, `git grep`) showed lines of the files under the
//! paths it searched (the shell's folder, when a recursive one names none).
//! Anything else (`cargo build`, `cargo test`, `git diff`, a script, a
//! program this does not know, a word with a variable in it, a line the
//! tokenizer does not model) may have printed any file. A filter that reads
//! its input (`grep x` after a `|`, `sort`, `head` with no file) shows only
//! what the line printed before it, and a file fed to a program's input (`cat
//! < a.rs`, `wc -l < a.rs`) may have been shown whatever the program. A `git`
//! subcommand that prints changes (`log -p`, `status -v`, `add -p`) may have
//! printed any file.

use capabilities_core::ShellLine;

use super::feedback::program_of;
use super::shell_search::{parse_search, SEARCH_PROGRAMS};

/// What a shell line may have shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Looked {
    /// The files and folders it may have shown lines of, as the line spelled
    /// them (relative to the shell's folder); empty when it showed none.
    At(Vec<String>),
    /// Lines of any file.
    Anywhere,
}

/// Programs that print no file's text: what they print is names, counts,
/// the model's own words or nothing.
const SHOW_NOTHING: &[&str] = &[
    "cd",
    "pushd",
    "popd",
    "pwd",
    "true",
    "false",
    ":",
    "echo",
    "printf",
    "ls",
    "tree",
    "mkdir",
    "rmdir",
    "cp",
    "mv",
    "rm",
    "touch",
    "chmod",
    "ln",
    "wc",
    "which",
    "type",
    "sleep",
    "date",
    "whoami",
    "basename",
    "dirname",
    "realpath",
    "test",
    "[",
    "export",
    "unset",
    "stat",
    "file",
    "du",
    "df",
    "uname",
    "tee",
    "shasum",
    "sha256sum",
    "md5",
    "md5sum",
];

/// Programs that print the text of the files they name, or of their input
/// when they name none.
const PRINT_FILES: &[&str] = &[
    "cat", "head", "tail", "nl", "tac", "less", "more", "bat", "sed", "awk", "sort", "uniq", "cut",
    "column", "jq", "diff", "cmp", "xxd", "od", "hexdump", "strings", "fold", "fmt", "rev",
    "paste", "comm", "join", "expand",
];

/// The `git` subcommands that print no file's text.
const GIT_SHOW_NOTHING: &[&str] = &[
    "status",
    "log",
    "commit",
    "add",
    "branch",
    "checkout",
    "switch",
    "fetch",
    "pull",
    "push",
    "init",
    "remote",
    "rev-parse",
    "tag",
    "mv",
    "rm",
    "config",
    "ls-files",
    "describe",
    "rev-list",
    "shortlog",
    "reflog",
];

/// The flags of `find` that run a command on what it finds.
const FIND_RUNS: &[&str] = &["-exec", "-execdir", "-ok", "-okdir"];

/// What the shell line `command` may have shown.
pub(super) fn shell_looked(command: &str) -> Looked {
    let line = ShellLine::parse(command);
    if line.unmodelled {
        return Looked::Anywhere;
    }
    // A file the line feeds a program on its input (`cat < a.rs`, `jq . <
    // cfg.json`) may be printed whatever the program.
    let mut paths = Vec::new();
    for path in line.input_files() {
        match spelled_path(path) {
            Some(path) => paths.push(path),
            None => return Looked::Anywhere,
        }
    }
    for words in &line.commands {
        let Some((program, args)) = program_of(words) else {
            continue;
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let Some(named) = looked_by(program, &args) else {
            return Looked::Anywhere;
        };
        for path in named {
            match spelled_path(path) {
                Some(path) => paths.push(path),
                None => return Looked::Anywhere,
            }
        }
    }
    Looked::At(paths)
}

/// The paths one command of a line may have shown lines of; `None` when it
/// may have shown any file.
fn looked_by<'a>(program: &str, args: &[&'a str]) -> Option<Vec<&'a str>> {
    let operands = || -> Vec<&'a str> {
        args.iter()
            .copied()
            .filter(|arg| !arg.starts_with('-'))
            .collect()
    };
    if SHOW_NOTHING.contains(&program) {
        return Some(Vec::new());
    }
    if program == "find" {
        return (!args.iter().any(|arg| FIND_RUNS.contains(arg))).then(Vec::new);
    }
    if PRINT_FILES.contains(&program) {
        // An in-place edit prints nothing.
        let in_place = program == "sed"
            && args.iter().any(|arg| {
                arg.starts_with("--in-place")
                    || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['i', 'I']))
            });
        // Every word but a flag may be a file: a script (`'10,40p'`) or a
        // count names none that is there, and is harmless.
        return Some(if in_place { Vec::new() } else { operands() });
    }
    if SEARCH_PROGRAMS.contains(&program) || matches!(program, "ag" | "ack") {
        return Some(searched(program, args));
    }
    match program {
        "git" => {
            let sub = args.iter().position(|arg| !arg.starts_with('-'))?;
            // `git -C dir …` runs elsewhere.
            if sub > 0 {
                return None;
            }
            let rest = &args[1..];
            match args[0] {
                "grep" => Some(searched("git-grep", rest)),
                sub if git_prints_changes(sub, rest) => None,
                // A hook that `commit` or `push` runs may print anything; what
                // the repository's hooks do is not read here.
                sub if GIT_SHOW_NOTHING.contains(&sub) => Some(Vec::new()),
                _ => None,
            }
        }
        // A format that rewrites files prints nothing; `--check` prints
        // diffs.
        "cargo" => (args.first() == Some(&"fmt") && !args.contains(&"--check")).then(Vec::new),
        _ => None,
    }
}

/// Whether the `git` subcommand `sub` with the flags in `rest` prints lines
/// of files: a `log` or `reflog` with a patch (`-p`, `-U3`, `--cc`,
/// `--word-diff`, `-L`), a `status -v`, or an `add`, `checkout`, `commit`,
/// `restore` or `reset` that walks the hunks (`-p`, `--interactive`). A
/// cluster of short flags counts when it holds one of those letters.
fn git_prints_changes(sub: &str, rest: &[&str]) -> bool {
    let flags = rest
        .iter()
        .take_while(|arg| **arg != "--")
        .filter(|arg| arg.starts_with('-'));
    let short_has =
        |arg: &str, letters: &[char]| !arg.starts_with("--") && arg[1..].contains(letters);
    match sub {
        "log" | "reflog" => flags.into_iter().any(|arg| {
            short_has(arg, &['p', 'u', 'c', 'L', 'U'])
                || [
                    "--patch",
                    "--unified",
                    "--cc",
                    "--word-diff",
                    "--color-words",
                ]
                .iter()
                .any(|long| arg.starts_with(long))
                || arg.starts_with("--patch-with-")
        }),
        "status" => flags
            .into_iter()
            .any(|arg| arg.starts_with("--verbose") || short_has(arg, &['v'])),
        "add" | "checkout" | "commit" | "restore" | "reset" => flags
            .into_iter()
            .any(|arg| matches!(*arg, "--patch" | "--interactive") || short_has(arg, &['p'])),
        _ => false,
    }
}

/// The paths a search searched: its operands after the pattern, or the
/// shell's folder (`.`) for a recursive one that names none (`rg` and `git
/// grep` always are). One that names none and is not recursive reads its
/// input.
fn searched<'a>(program: &str, args: &[&'a str]) -> Vec<&'a str> {
    let parsed = match program {
        "git-grep" => parse_search("grep", args),
        program if SEARCH_PROGRAMS.contains(&program) => parse_search(program, args),
        _ => None,
    };
    let recursive = !matches!(program, "grep" | "egrep" | "fgrep")
        || args.iter().any(|arg| {
            matches!(*arg, "--recursive" | "--dereference-recursive")
                || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['r', 'R']))
        });
    let mut paths: Vec<&'a str> = if let Some(search) = parsed {
        // The operands as the search read them, after its pattern.
        args.iter()
            .copied()
            .filter(|arg| search.paths.iter().any(|path| path == arg))
            .collect()
    } else {
        // Flags this does not read (`-A3`, `-v`): every word that is no flag
        // but the first, the pattern, unless a flag gave it (`-e`); a flag's
        // value (`-A 3`) names no file that is there.
        let given = args.iter().any(|arg| {
            matches!(*arg, "-e" | "-f" | "--regexp" | "--file") || arg.starts_with("--regexp=")
        });
        args.iter()
            .copied()
            .filter(|arg| !arg.starts_with('-'))
            .skip(usize::from(!given))
            .collect()
    };
    if paths.is_empty() && recursive {
        paths.push(".");
    }
    paths
}

/// `path` as a place to look: a glob looks in the folder before its first
/// wildcard; `None` for a word whose place is not in its letters (a
/// variable, a home folder).
fn spelled_path(path: &str) -> Option<String> {
    if path.contains(['$', '`']) || path.starts_with('~') {
        return None;
    }
    let Some(wild) = path.find(['*', '?', '[', '{']) else {
        return Some(path.to_string());
    };
    let folder = path[..wild]
        .rsplit_once('/')
        .map_or(".", |(folder, _)| folder);
    Some(if folder.is_empty() { "/" } else { folder }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(paths: &[&str]) -> Looked {
        Looked::At(paths.iter().map(|path| (*path).to_string()).collect())
    }

    #[test]
    fn a_line_that_prints_no_file_shows_nothing() {
        for command in [
            "git status && git log --oneline -20",
            "git status -sb && git log --stat --graph -5",
            "git commit -am 'fix: the parser' && git push",
            "git add src/a.rs && git reflog -10",
            "git add -A && git commit -m 'x'",
            "ls -la src && mkdir -p out && cp a.rs out/ && mv b c && rm -f d",
            "cargo fmt --all",
            "wc -l src/*.rs",
            "echo '=== SHELL ===' && pwd && which cargo",
            "find . -name '*.rs' -not -path './target/*' | sort > /tmp/all.txt",
            "cd /ws/capabilities",
            "sed -i 's/a/b/' src/a.rs",
        ] {
            assert_eq!(shell_looked(command), at(&[]), "{command}");
        }
    }

    #[test]
    fn a_line_that_prints_files_shows_those() {
        assert_eq!(shell_looked("cat src/a.rs"), at(&["src/a.rs"]));
        assert_eq!(
            shell_looked("sed -n '10,40p' src/a.rs | nl"),
            at(&["10,40p", "src/a.rs"])
        );
        assert_eq!(
            shell_looked("head -n 30 a.rs && tail -5 b.rs"),
            at(&["30", "a.rs", "b.rs"])
        );
        assert_eq!(shell_looked("cat src/*.rs"), at(&["src"]));
        // A filter of its input shows what came before it.
        assert_eq!(shell_looked("cat a.rs | sort | head -3"), at(&["a.rs"]));
        // A heredoc is the model's own text.
        assert_eq!(shell_looked("cat > notes.md << 'EOF'\nhi\nEOF"), at(&[]));
        assert_eq!(shell_looked("grep -c x <<< 'a x'"), at(&[]));
        // A file fed to a program's input, whatever the program.
        for (command, files) in [
            ("cat < src/a.rs", &["src/a.rs"][..]),
            ("head -80 < src/a.rs", &["src/a.rs"]),
            ("sort < a.rs", &["a.rs"]),
            ("jq . < cfg.json", &["cfg.json", "."]),
            ("grep -n x < a.rs", &["a.rs"]),
            ("wc -l < a.rs", &["a.rs"]),
        ] {
            assert_eq!(shell_looked(command), at(files), "{command}");
        }
        assert_eq!(shell_looked("cat < /dev/null"), at(&[]));
    }

    #[test]
    fn a_search_shows_the_files_under_what_it_searched() {
        assert_eq!(
            shell_looked("grep -rn 'Command::new' capabilities/ sdk/ | head -40"),
            at(&["capabilities/", "sdk/"])
        );
        assert_eq!(shell_looked("rg -n unsafe"), at(&["."]));
        assert_eq!(shell_looked("grep -rn unsafe"), at(&["."]));
        assert_eq!(shell_looked("git grep -n unsafe -- src"), at(&["src"]));
        assert_eq!(
            shell_looked("grep -n -A3 'fn main' src/main.rs"),
            at(&["src/main.rs"])
        );
        assert_eq!(shell_looked("grep -n x a.rs | grep -v test"), at(&["a.rs"]));
        assert_eq!(shell_looked("grep -rn x src/**/*.rs"), at(&["src"]));
    }

    #[test]
    fn a_line_that_may_print_any_file_is_anywhere() {
        for command in [
            "cargo build",
            "cargo test --workspace",
            "cargo fmt --check",
            "git diff",
            "git show HEAD",
            "git log -p src/a.rs",
            "git -C other status",
            "git log -p -3",
            "git log -U5 src/a.rs",
            "git log --unified=0",
            "git log --cc",
            "git log -c",
            "git log --word-diff",
            "git log --patch-with-stat",
            "git log -L 10,20:src/a.rs",
            "git log --oneline -1p",
            "git reflog -p",
            "git status -v",
            "git status --verbose",
            "git add -p src/a.rs",
            "git checkout --patch",
            "git commit -pm 'x'",
            "git reset -p",
            "git restore -p .",
            "diff <(sort a) <(sort b)",
            "python3 scripts/check.py",
            "cat $FILE",
            "cat ~/notes.md",
            "find . -name '*.rs' -exec cat {} +",
            "for f in *.rs; do cat \"$f\"; done",
            "grep -n x $(git ls-files)",
            "echo \"$(cat a.rs)\"",
            "echo `cat a.rs`",
            "(cd sub && cargo test)",
            "make",
        ] {
            assert_eq!(shell_looked(command), Looked::Anywhere, "{command}");
        }
    }
}
