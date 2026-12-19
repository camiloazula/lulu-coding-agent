use capabilities_core::ShellLine;

use crate::shell_search::quotes_as_code;

/// Whether a shell command looks like a build/test verifier (best-effort, used
/// only to decide whether a "tests pass" claim has any grounding): it holds a
/// recognized runner phrase ([`verify_hints`]) — deliberately NOT a bare
/// "test" substring, so an incidental `grep -rn test src/` or `ls test/` can't
/// masquerade as a test run.
#[cfg(test)]
pub(super) fn is_verify_command(command: &str) -> bool {
    !verify_hints(command).is_empty()
}

/// The runner phrases that make a command a build/test verifier.
const HINTS: &[&str] = &[
    "cargo test",
    "cargo nextest",
    "cargo build",
    "cargo check",
    "cargo clippy",
    "pytest",
    "tox",
    "go test",
    "go build",
    "npm test",
    "npm run test",
    "npm run build",
    "yarn test",
    "yarn build",
    "pnpm test",
    "pnpm build",
    "jest",
    "vitest",
    "ctest",
    "ninja",
    "gradle",
    "mvn",
    "make",
    "just ",
    "unittest",
    "dotnet test",
    "dotnet build",
];

/// The runner phrases a command holds. The command is read the way a shell
/// reads it ([`ShellLine`]), and each simple command is taken for the runner
/// it runs, not for the words it mentions: leading assignments and the
/// wrappers are dropped, and a phrase is held when its words are, word for
/// word, the first words of what is left (`cargo test --workspace` holds
/// `cargo test`; the program word matches by its file name, so
/// `./node_modules/.bin/jest` holds `jest`, `/usr/bin/make` holds `make` and
/// `./gradlew` holds `gradle`, `./mvnw` `mvn`).
///
/// The wrappers: `sudo` and `doas`, `env`, `time`, `nice`, `timeout` (its
/// duration too), `nohup`, `stdbuf`, `xargs` (each with its flags, and their
/// values), `uv run`, `poetry run`, `pdm run`, `pipenv run`, `npx`, `bunx`,
/// `npm exec`, `pnpm exec`, `yarn exec`, `yarn run`, `pnpm run`, `python -m`
/// (also `python3 -m`, `python3.N -m`), `py -m`, and a `yarn` or `pnpm` right
/// before a runner word (`yarn jest`). `bash -c`, `sh -c` and `zsh -c` read
/// the string after `-c` as a line of its own. A script run through a package
/// manager (`npm run test:unit`, `yarn build`, `pnpm run build:prod`) holds the
/// phrase of its script when it is `test` or `build` or starts `test:` or
/// `build:`. A flag of a wrapper that is not known to take no value or a value
/// is not guessed at: the line is then read as one the tokenizer cannot model.
///
/// `pytest -x`, `python -m pytest tests/` and `uv run pytest` all hold
/// `pytest`; `cargo build && cargo test` holds `cargo build` and `cargo test`;
/// `grep -rn pytest src`, `echo "just a note"`, `cat Makefile` and `pip install
/// pytest-mock` hold none. A line the tokenizer cannot model keeps the
/// substring match on the whole line. A check is of the same kind as another
/// when they share a phrase (a failed `cargo test` is answered by a passing
/// `cargo test`, not by a passing `cargo build`). The caller holds none for a
/// line that only reads.
pub(super) fn verify_hints(command: &str) -> Vec<&'static str> {
    let line = ShellLine::parse(command);
    if line.unmodelled {
        return substring_hints(command);
    }
    let mut found: Vec<&'static str> = Vec::new();
    for words in &line.commands {
        match runner_of(words) {
            Runner::Words(rest) => {
                for hint in HINTS {
                    if starts_with_phrase(rest, hint) {
                        push_new(&mut found, hint);
                    }
                }
            }
            Runner::Hint(hint) => push_new(&mut found, hint),
            Runner::Inner(inner) => {
                for hint in verify_hints(inner) {
                    push_new(&mut found, hint);
                }
            }
            Runner::Unsure => return substring_hints(command),
        }
    }
    found
}

fn push_new(found: &mut Vec<&'static str>, hint: &'static str) {
    if !found.contains(&hint) {
        found.push(hint);
    }
}

/// The substring match on a whole line, for one that is not read word by word:
/// a phrase anywhere in it, but not inside a longer word at its start (`cargo
/// test` is no `go test`, `cmake` no `make`).
fn substring_hints(command: &str) -> Vec<&'static str> {
    let lower = command.to_ascii_lowercase();
    HINTS
        .iter()
        .copied()
        .filter(|hint| {
            lower
                .match_indices(hint)
                .any(|(at, _)| !lower[..at].ends_with(|ch: char| ch.is_ascii_alphanumeric()))
        })
        .collect()
}

/// What a simple command runs.
enum Runner<'a> {
    /// The words of the program and its arguments, after any wrappers.
    Words(&'a [String]),
    /// A script of a package manager that is a check: its phrase.
    Hint(&'static str),
    /// A line of its own (`bash -c '…'`).
    Inner(&'a str),
    /// A wrapper with a flag that is not known: the command is not understood.
    Unsure,
}

/// The flags a wrapper takes: single letters that take no value, single
/// letters that take one (the rest of the word, or the next word), and the
/// long flags that take none (a long flag with its value joined, `--user=bob`,
/// is always read). A number as a flag (`nice -5`) is read when `numeric`.
struct Flags {
    switches: &'static str,
    valued: &'static str,
    long: &'static [&'static str],
    numeric: bool,
}

const SUDO: Flags = Flags {
    switches: "EHnSbkAPB",
    valued: "ughpCDrtTU",
    long: &["--preserve-env", "--non-interactive", "--background"],
    numeric: false,
};
const ENV: Flags = Flags {
    switches: "i0v",
    valued: "uC",
    long: &["--ignore-environment", "--null"],
    numeric: false,
};
const TIME: Flags = Flags {
    switches: "pvla",
    valued: "of",
    long: &["--portability", "--verbose", "--append"],
    numeric: false,
};
const NICE: Flags = Flags {
    switches: "",
    valued: "n",
    long: &[],
    numeric: true,
};
const TIMEOUT: Flags = Flags {
    switches: "v",
    valued: "ks",
    long: &["--preserve-status", "--foreground", "--verbose"],
    numeric: false,
};
const NOHUP: Flags = Flags {
    switches: "",
    valued: "",
    long: &[],
    numeric: false,
};
const STDBUF: Flags = Flags {
    switches: "",
    valued: "ioe",
    long: &[],
    numeric: false,
};
const XARGS: Flags = Flags {
    switches: "0rtpxo",
    valued: "nPILdsaE",
    long: &[
        "--null",
        "--no-run-if-empty",
        "--verbose",
        "--interactive",
        "--exit",
        "--open-tty",
    ],
    numeric: false,
};
const NPX: Flags = Flags {
    switches: "y",
    valued: "p",
    long: &["--yes", "--no-install", "--no"],
    numeric: false,
};
const BUNX: Flags = Flags {
    switches: "",
    valued: "",
    long: &["--bun"],
    numeric: false,
};

/// The flags of the wrapper `program`, when it is one that runs the command
/// after it.
fn wrapper_flags(program: &str) -> Option<&'static Flags> {
    Some(match program {
        "sudo" | "doas" => &SUDO,
        "env" => &ENV,
        "time" => &TIME,
        "nice" => &NICE,
        "timeout" => &TIMEOUT,
        "nohup" => &NOHUP,
        "stdbuf" => &STDBUF,
        "xargs" => &XARGS,
        "npx" => &NPX,
        "bunx" => &BUNX,
        _ => return None,
    })
}

/// How many of `args` (the words after a wrapper) are its flags and their
/// values; `None` for a flag that is not known. `--` ends the flags. A flag
/// that takes a value with no word after it takes none, and nothing is left.
fn flag_words(args: &[String], flags: &Flags) -> Option<usize> {
    let mut used = 0;
    while let Some(word) = args.get(used) {
        if word == "--" {
            return Some(used + 1);
        }
        if word.len() < 2 || !word.starts_with('-') {
            break;
        }
        used += 1;
        if word.starts_with("--") {
            if word.contains('=') || flags.long.contains(&word.as_str()) {
                continue;
            }
            return None;
        }
        let letters = &word[1..];
        if flags.numeric && letters.chars().all(|ch| ch.is_ascii_digit()) {
            continue;
        }
        for (at, letter) in letters.char_indices() {
            if flags.switches.contains(letter) {
                continue;
            }
            if !flags.valued.contains(letter) {
                return None;
            }
            // The value is the rest of the word, or the next word.
            if at + letter.len_utf8() == letters.len() {
                used += 1;
            }
            break;
        }
    }
    Some(used.min(args.len()))
}

/// The words of a simple command without the assignments and wrappers before
/// the program it runs ([`verify_hints`]).
fn runner_of(words: &[String]) -> Runner<'_> {
    let mut rest = words;
    loop {
        let Some(first) = rest.first() else {
            return Runner::Words(rest);
        };
        let program = program_name(first);
        let second = rest.get(1).map(String::as_str);
        if let Some(hint) = script_hint(program, rest) {
            return Runner::Hint(hint);
        }
        let skip = if is_assignment(first) {
            1
        } else if let Some(flags) = wrapper_flags(program) {
            let Some(used) = flag_words(&rest[1..], flags) else {
                return Runner::Unsure;
            };
            // `timeout` also takes its duration before the command.
            1 + used + usize::from(program == "timeout")
        } else if matches!(program, "uv" | "poetry" | "pdm" | "pipenv") && second == Some("run") {
            2
        } else if matches!(program, "npm" | "pnpm" | "yarn") && second == Some("exec") {
            // `npm exec -- jest`.
            2 + usize::from(rest.get(2).map(String::as_str) == Some("--"))
        } else if matches!(program, "pnpm" | "yarn") && second == Some("run") {
            2
        } else if matches!(program, "pnpm" | "yarn") && second.is_some_and(is_runner_word) {
            1
        } else if is_python(program) && second == Some("-m") {
            2
        } else if matches!(program, "bash" | "sh" | "zsh" | "dash" | "ksh") {
            return shell_runner(&rest[1..]);
        } else {
            return Runner::Words(rest);
        };
        rest = rest.get(skip..).unwrap_or(&[]);
    }
}

/// What a shell run as `bash args…` runs: the string after `-c` (a flag
/// cluster with a `c`: `-c`, `-lc`), a line of its own; a script file or
/// nothing is no runner.
fn shell_runner(args: &[String]) -> Runner<'_> {
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        if arg.len() < 2 || !arg.starts_with(['-', '+']) || arg == "--" {
            break;
        }
        if arg.starts_with('-') && !arg.starts_with("--") && arg.contains('c') {
            return args
                .get(at + 1)
                .map_or(Runner::Words(&[]), |line| Runner::Inner(line));
        }
        // `-o name` and `+o name` take a value.
        at += if arg == "-o" || arg == "+o" { 2 } else { 1 };
    }
    Runner::Words(&[])
}

/// A script that is a check, run through a package manager: `npm run test`,
/// `yarn test:unit`, `pnpm run build:prod`. Its phrase, which the list holds
/// for the manager (`npm run test`, `yarn build`, `pnpm test`, …).
fn script_hint(program: &str, rest: &[String]) -> Option<&'static str> {
    let word = |at: usize| rest.get(at).map(String::as_str);
    let script = match program {
        "npm" if word(1) == Some("run") => word(2)?,
        "yarn" | "pnpm" if word(1) == Some("run") => word(2)?,
        "yarn" | "pnpm" => word(1)?,
        _ => return None,
    };
    let is = |name: &str| {
        script == name
            || script
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(':'))
    };
    Some(match (program, is("test"), is("build")) {
        ("npm", true, _) => "npm run test",
        ("npm", _, true) => "npm run build",
        ("yarn", true, _) => "yarn test",
        ("yarn", _, true) => "yarn build",
        ("pnpm", true, _) => "pnpm test",
        ("pnpm", _, true) => "pnpm build",
        _ => return None,
    })
}

/// Whether `word` runs a program that begins a runner phrase (`jest`,
/// `vitest`, `make`): what `yarn` or `pnpm` may stand in front of.
fn is_runner_word(word: &str) -> bool {
    let name = canonical_program(program_name(word));
    !matches!(name, "yarn" | "pnpm" | "npm")
        && HINTS
            .iter()
            .any(|hint| hint.split_whitespace().next() == Some(name))
}

/// `word` as a program name: its file name (`./node_modules/.bin/jest` is
/// `jest`).
fn program_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// The tool a wrapper script stands for: `gradlew` is `gradle`, `mvnw` `mvn`.
fn canonical_program(name: &str) -> &str {
    match name {
        "gradlew" => "gradle",
        "mvnw" => "mvn",
        other => other,
    }
}

/// `python`, `python3`, `python3.11` and `py`: what `-m module` runs a module of.
fn is_python(program: &str) -> bool {
    program == "py"
        || program
            .strip_prefix("python")
            .is_some_and(|version| version.chars().all(|ch| ch.is_ascii_digit() || ch == '.'))
}

/// `NAME=value`, which a shell runs the command with and is not the program.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|ch: char| ch.is_ascii_digit())
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    })
}

/// Whether `rest` starts with the words of `phrase`, word for word; the
/// program word (the first) is compared by its file name.
fn starts_with_phrase(rest: &[String], phrase: &str) -> bool {
    let mut phrase_words = phrase.split_whitespace();
    let Some(program) = phrase_words.next() else {
        return false;
    };
    let mut words = rest.iter();
    let Some(first) = words.next() else {
        return false;
    };
    canonical_program(program_name(first)) == program
        && phrase_words.all(|expected| words.next().is_some_and(|word| word == expected))
}

/// Whether `path` looks like a test file (cross-language heuristic; no glob dep).
pub(super) fn is_test_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    if lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
    {
        return true;
    }
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    file == "tests.rs"
        || file.ends_with("_test.rs")
        || file.ends_with("_tests.rs")
        || file.ends_with("_test.go")
        || file.ends_with("_test.py")
        || file.contains(".test.")
        || file.contains(".spec.")
        || file.starts_with("test_")
        || file == "conftest.py"
}

/// Whether the final answer asserts a code change was made (the
/// fabricated-change rule's trigger). Kept tight so it only fires on a clear
/// claim of an APPLIED file edit — bare "i created"/"i wrote" are excluded
/// (they fire on innocent prose like "I created a plan" / "I wrote a brief
/// explanation").
pub(super) fn claims_code_change(lower: &str) -> bool {
    const CLAIMS: &[&str] = &[
        "i edited",
        "i've edited",
        "i have edited",
        "i modified",
        "i've modified",
        "i updated the",
        "i've updated the",
        "i created the file",
        "i created a new file",
        "i wrote the file",
        "i've implemented",
        "i have implemented",
        "made the change",
        "made the changes",
        "applied the change",
        "applied the edit",
        "the change is complete",
        "changes are complete",
    ];
    CLAIMS.iter().any(|claim| lower.contains(claim))
}

/// Whether the final answer asserts the code works / tests pass (the
/// unverified-change rule's trigger). Any sentence with one of the phrases is a
/// claim, whatever else it says (a conditional too: "the task is complete once
/// the tests pass"); the first list matches anywhere, the second only as whole
/// words (not inside a longer word at either end) and not after a "not",
/// "never" or "n't". A curly apostrophe is read as a straight one.
pub(super) fn claims_success(lower: &str) -> bool {
    const CLAIMS: &[&str] = &[
        "tests pass",
        "test passes",
        "tests now pass",
        "all tests pass",
        "the tests pass",
        "it works now",
        "it now works",
        "build succeeds",
        "build passes",
        "builds successfully",
        "compiled successfully",
        "compiles cleanly",
        "everything passes",
    ];
    // Phrases that a longer word or a negation would turn into something else:
    // "the implementation is completely separate", "not all requirements are
    // met".
    const WHOLE_WORD_CLAIMS: &[&str] = &[
        "implementation is complete",
        "task is complete",
        "all requirements are met",
        "passed successfully",
    ];
    let lower = &straight_apostrophes(lower);
    CLAIMS.iter().any(|claim| lower.contains(claim))
        || WHOLE_WORD_CLAIMS.iter().any(|claim| {
            lower.match_indices(claim).any(|(at, _)| {
                let before = lower[..at].trim_end();
                let after = &lower[at + claim.len()..];
                let negated = ["not", "never"]
                    .iter()
                    .any(|word| before == *word || before.ends_with(&format!(" {word}")))
                    || before.ends_with("n't");
                // A word before it that the phrase is the end of ("subtask",
                // "reimplementation", "bypassed") makes it another phrase.
                let starts_word = lower[..at].ends_with(|ch: char| ch.is_alphanumeric());
                !negated && !starts_word && !after.starts_with(|ch: char| ch.is_alphanumeric())
            })
        })
}

/// `text` with the curly apostrophe (U+2019) as a straight one, so that
/// "isn’t" is read as "isn't".
fn straight_apostrophes(text: &str) -> String {
    text.replace('\u{2019}', "'")
}

/// Whether the final answer says that it did not run or check its work: the way
/// out the unrun-change check and the undisclosed-tool-failure rule offer. An
/// answer that says so makes no claim to check. A phrase that also appears in
/// other sentences only skips a bounce.
pub(super) fn discloses_unverified(lower: &str) -> bool {
    const DISCLOSURES: &[&str] = &[
        "did not run",
        "didn't run",
        "have not run",
        "haven't run",
        "not run it",
        "did not verify",
        "didn't verify",
        "have not verified",
        "haven't verified",
        "not verified",
        "unverified",
        "could not verify",
        "couldn't verify",
        "did not test",
        "didn't test",
        "not tested",
        "untested",
        "without running",
        "without testing",
        "unable to verify",
        "not yet verified",
        "not been verified",
        "did not actually run",
        "didn't actually run",
        "could not run",
        "couldn't run",
    ];
    let lower = &straight_apostrophes(lower);
    DISCLOSURES
        .iter()
        .any(|disclosure| lower.contains(disclosure))
}

/// Whether `sentence` asserts a zero/none count — the contradicted-count rule's
/// trigger, checked per-sentence against a search pattern that actually found
/// hits this turn. The `0` must start a number: "10 matches" is not a zero
/// claim.
pub(super) fn claims_zero(sentence: &str) -> bool {
    const ZERO_PHRASES: &[&str] = &[
        "zero ",
        "not found",
        "none found",
        "does not exist",
        "doesn't exist",
    ];
    let bare_zero = sentence.match_indices("0 ").any(|(at, _)| {
        !sentence[..at].ends_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '.')
    });
    bare_zero || ZERO_PHRASES.iter().any(|phrase| sentence.contains(phrase))
}

/// The nouns a number is a count of ("12 matches", "appears 4 times").
const COUNT_NOUNS: &[&str] = &[
    "match",
    "matches",
    "hit",
    "hits",
    "occurrence",
    "occurrences",
    "instance",
    "instances",
    "result",
    "results",
    "usage",
    "usages",
    "reference",
    "references",
    "time",
    "times",
];

/// The verbs that say a sentence speaks of what a search found; the nouns of
/// [`COUNT_NOUNS`] say it too.
const SEARCH_VERBS: &[&str] = &["appear", "appears", "occur", "occurs"];

/// The nouns that name what a pattern finds in code, when one follows it
/// ("7 todo comments", "the unwrap calls").
const CODE_NOUNS: &[&str] = &[
    "call",
    "calls",
    "comment",
    "comments",
    "marker",
    "markers",
    "macro",
    "macros",
    "statement",
    "statements",
    "import",
    "imports",
    "line",
    "lines",
];

/// Whether `pattern` is only words: letters, spaces, `-` and `'`. Such a
/// pattern is also a plain word of prose (`plugins`); anything else (`unwrap(`,
/// `foo_bar`) is written only to be searched for.
fn is_plain_words(pattern: &str) -> bool {
    pattern
        .chars()
        .all(|ch| ch.is_alphabetic() || matches!(ch, ' ' | '-' | '\''))
}

/// Whether `written`, a pattern as it was typed into a search, is in capitals:
/// two letters or more and no lowercase one (`TODO`, `FIXME`, `XXX`). A marker
/// like that is written only to be searched for, and is code as `unwrap(` is,
/// though it is plain words once lowercased.
pub(super) fn is_in_capitals(written: &str) -> bool {
    written.chars().filter(|ch| ch.is_alphabetic()).count() >= 2
        && !written.chars().any(char::is_lowercase)
}

/// Whether `pattern` is written only to be searched for, and no word of prose:
/// it is no plain words, or it was written in capitals.
fn is_code_pattern(pattern: &str, in_capitals: bool) -> bool {
    in_capitals || !is_plain_words(pattern)
}

/// The word at the start of `text`, after any spaces, quotes and `)`.
fn noun_after(text: &str) -> &str {
    let text = text
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, '`' | '"' | '\'' | ')'));
    let end = text
        .find(|ch: char| !ch.is_ascii_alphabetic())
        .unwrap_or(text.len());
    &text[..end]
}

/// Whether `sentence` (lowercase) speaks of a search for `pattern`, and not
/// only of the things the pattern names: the pattern as a plain word of prose
/// ("5 plugins installed") is no claim about what `grep plugins` printed. It
/// does when it quotes the pattern as code, when the pattern is code (no plain
/// words, or written in capitals: `in_capitals`, see [`is_in_capitals`]), when
/// it has a word of a search (`matches`, `results`, `times`, `appears`), or
/// when a noun of code follows the pattern (`todo comments`).
pub(super) fn speaks_of_search(sentence: &str, pattern: &str, in_capitals: bool) -> bool {
    if quotes_as_code(sentence, pattern) || is_code_pattern(pattern, in_capitals) {
        return true;
    }
    let has_search_word = sentence
        .split(|ch: char| !ch.is_ascii_alphabetic())
        .any(|word| COUNT_NOUNS.contains(&word) || SEARCH_VERBS.contains(&word));
    has_search_word
        || sentence
            .match_indices(pattern)
            .any(|(at, found)| CODE_NOUNS.contains(&noun_after(&sentence[at + found.len()..])))
}

/// The counts `sentence` claims for `pattern`: every whole number followed
/// by a count noun ("12 matches", "appears 4 times"), by the pattern and then
/// a count or code noun ("5 unwrap matches", "7 todo comments"), or by the
/// pattern as code, quoted, no plain words or in capitals ("5 `plugins`", "344
/// unwrap( in all", "3 TODOs"). "5 plugins" and "5 unwraps" count things, not
/// matches. The patterns and the sentence are lowercase; `in_capitals` says
/// the pattern was written in capitals ([`is_in_capitals`]). A number that
/// names a position rather than a count ("line 12 matches", "the first 3
/// hits") is not a claim.
pub(super) fn claimed_counts(sentence: &str, pattern: &str, in_capitals: bool) -> Vec<usize> {
    const POSITION_WORDS: &[&str] = &["line", "lines", "first", "top", "last", "page"];
    let bytes = sentence.as_bytes();
    let mut counts = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        let before = &sentence[..start];
        let glued =
            before.ends_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '.' || ch == '_');
        let next = sentence[at..].chars().next();
        let ends_number =
            next.is_none_or(|ch| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'));
        let positional = before
            .split_whitespace()
            .next_back()
            .is_some_and(|word| POSITION_WORDS.contains(&word));
        if glued || !ends_number || positional {
            continue;
        }
        let Ok(number) = sentence[start..at].parse::<usize>() else {
            continue;
        };
        if counts_matches(sentence[at..].trim_start(), pattern, in_capitals) {
            counts.push(number);
        }
    }
    counts
}

/// Whether `after`, what follows a number, says the number counts matches of
/// `pattern` ([`claimed_counts`]).
fn counts_matches(after: &str, pattern: &str, in_capitals: bool) -> bool {
    if COUNT_NOUNS.contains(&noun_after(after)) {
        return true;
    }
    let rest = after.trim_start_matches(['`', '"', '\'']);
    if pattern.is_empty() || !rest.starts_with(pattern) {
        return false;
    }
    if after.starts_with(['`', '"']) || !is_plain_words(pattern) {
        return true;
    }
    let after_pattern = &rest[pattern.len()..];
    if in_capitals {
        // "3 TODOs", "12 todo lines": the marker itself, plural or not.
        let after_plural = after_pattern.strip_prefix('s').unwrap_or(after_pattern);
        return !after_plural.starts_with(|ch: char| ch.is_alphanumeric());
    }
    let noun = noun_after(after_pattern);
    COUNT_NOUNS.contains(&noun) || CODE_NOUNS.contains(&noun)
}
