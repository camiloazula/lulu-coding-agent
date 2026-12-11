//! What a `bash` search line counted, for R10.
//!
//! A model that has `text_search` still reaches for `grep -rn … | head -30`,
//! and states a count from it. R10 checked only the structured searches, so a
//! claim from the shell was never held to its own output. This reads the line
//! (`grep`, `egrep`, `fgrep`, `rg`, with `-c` or `-n`, and `head`, `tail` and
//! `wc -l` after it) and the output it printed, and says what that count was:
//! a total, or only a floor, because the line stopped at `| head -N`, or the
//! output was clamped.
//!
//! It abstains whenever the count cannot be read from the output alone: a
//! second search in the line, a filter that changes the lines (`sort`, `uniq`,
//! `cut`, `awk`), context lines (`-A`), an inverted or file-name search (`-v`,
//! `-l`), a pattern that is a regex rather than literal words. An unread line
//! is never a contradicted one.

use capabilities_core::ShellLine;

use super::ledger::SearchHits;

/// The programs whose output is a list of matches or a count of them.
pub(super) const SEARCH_PROGRAMS: [&str; 4] = ["grep", "egrep", "fgrep", "rg"];

/// The most alternatives of one pattern that are counted apart.
const MAX_ALTERNATIVES: usize = 12;

/// What a search's flags say of its output.
#[derive(Debug, Default)]
pub(super) struct Search {
    pub(super) pattern: Option<String>,
    pub(super) fixed: bool,
    pub(super) ere: bool,
    ignore_case: bool,
    /// `-c`: the output is a count, per file or whole.
    count: bool,
    /// `-n`: each line carries its number.
    numbers: bool,
    /// `-H`, or `-r` and more than one file: each line carries its file.
    names: bool,
    no_names: bool,
    recursive: bool,
    /// `-o`: a line is a match, not a line holding one.
    only_matching: bool,
    /// The program is `rg`.
    rg: bool,
    /// `-w`, `-x`: the line that holds a literal may not be a match of it.
    whole: bool,
    /// `-m N`: each file stops at N matches, so the count is a floor.
    capped: bool,
    files: usize,
    /// The file operand, when there is one alone.
    file: Option<String>,
    /// Every file or folder operand, as the line spelled it.
    pub(super) paths: Vec<String>,
}

/// The counts a search line made, one per pattern it can be told apart by:
/// the pattern (lowercase), and what the output says of its hits. Empty for a
/// line this does not read (see the module).
///
/// `output` is the call's `data.output`; `clamped` is its `truncated` flag
/// (a middle was left out, so the lines seen are a floor).
pub(super) fn shell_search_counts(
    command: &str,
    output: &str,
    clamped: bool,
) -> Vec<(String, SearchHits)> {
    read_counts(command, output, clamped).unwrap_or_default()
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn read_counts(command: &str, output: &str, clamped: bool) -> Option<Vec<(String, SearchHits)>> {
    if command.contains("<<") {
        return None;
    }
    let line = ShellLine::parse(command);
    if line.unmodelled || line.redirects_to_file() {
        return None;
    }
    let mut search: Option<Search> = None;
    let mut banners: Vec<String> = Vec::new();
    let mut cap: Option<usize> = None;
    let mut cut_unknown = false;
    let mut counts_lines = false;
    // A program that is no prelude has run: the search must be the first.
    let mut ran_other = false;
    for (program, args) in line.programs() {
        match program {
            "cd" | "true" | ":" => {}
            "echo" => banners.push(
                args.iter()
                    .filter(|arg| !matches!(**arg, "-n" | "-e" | "-E"))
                    .copied()
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            "head" | "tail" => {
                match count_of(program, &args) {
                    Some(n) => cap = Some(cap.map_or(n, |c| c.min(n))),
                    None => cut_unknown = true,
                }
                // Cut before the search, or with no search to cut.
                search.as_ref()?;
            }
            "wc" if args == ["-l"] && search.is_some() => counts_lines = true,
            program if SEARCH_PROGRAMS.contains(&program) => {
                // A second search, or one fed by something else.
                if search.is_some() || ran_other {
                    return None;
                }
                search = Some(parse_search(program, &args)?);
                ran_other = true;
            }
            _ => return None,
        }
    }
    let search = search?;
    let pattern = search.pattern.as_deref().filter(|p| !p.is_empty())?;
    let output = stdout_lines(output, &banners);
    let hit_cap = |shown: usize| cap.is_some_and(|c| shown >= c);
    let floor = clamped || cut_unknown || search.capped;
    let literals = literals(pattern, search.fixed, search.ere)?;

    if counts_lines {
        // `grep … | wc -l`: the one number printed is the count of lines.
        if search.count || literals.len() != 1 {
            return None;
        }
        let [only] = output.as_slice() else {
            return None;
        };
        let count = only.trim().parse::<usize>().ok()?;
        let complete = !floor && !hit_cap(count);
        return Some(vec![counted(&literals[0], count, complete)]);
    }
    if search.count {
        if literals.len() != 1 {
            return None;
        }
        let count: usize = output
            .iter()
            .filter_map(|line| line.rsplit(':').next()?.trim().parse::<usize>().ok())
            .sum();
        let complete = !floor && !hit_cap(output.len());
        return Some(vec![counted(&literals[0], count, complete)]);
    }
    let complete = !floor && !hit_cap(output.len());
    if literals.len() == 1 {
        return Some(vec![counted(&literals[0], output.len(), complete)]);
    }
    // An alternation: how many of the lines shown hold each of its words. A
    // match of another word may hold this one by chance, so a line is never
    // told apart when the flags make "holds" differ from "matches".
    if search.only_matching || search.whole {
        return None;
    }
    // `rg` names each line's file unless it searches one file, which is not
    // known here, so its lines are taken to carry one.
    let with_names =
        search.names || (!search.no_names && (search.recursive || search.files != 1 || search.rg));
    let texts: Vec<&str> = output
        .iter()
        .map(|line| text_of(line, with_names, search.numbers))
        .collect();
    Some(
        literals
            .iter()
            .map(|word| {
                let count = texts
                    .iter()
                    .filter(|text| holds(text, word, search.ignore_case))
                    .count();
                counted(word, count, complete)
            })
            .collect(),
    )
}

/// Words too common to take as the subject of a count: a grep for one of them
/// finds what the sentence about "tests" or "errors" never meant.
pub(super) const COMMON_WORDS: [&str; 24] = [
    "test", "tests", "error", "errors", "fail", "failed", "pass", "passed", "true", "false",
    "none", "null", "self", "name", "file", "files", "type", "data", "code", "list", "text",
    "line", "main", "call",
];

/// Whether `sentence` (lowercase) is about `pattern`, a pattern a `bash` search
/// line used. A sentence that quotes it as code (backticks or double quotes)
/// is about it. Otherwise it must hold it as a whole word, not a plural, and
/// it must be at least four characters and no common word: "All 14 tests
/// passed" after `grep -rn test src | head -20` is a claim about a test run,
/// not about that search.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn names_pattern(sentence: &str, pattern: &str) -> bool {
    let quoted = |quote: char| {
        sentence
            .split(quote)
            .skip(1)
            .step_by(2)
            .any(|inside| inside.contains(pattern))
    };
    if quoted('`') || quoted('"') {
        return true;
    }
    if pattern.chars().count() < 4 || COMMON_WORDS.contains(&pattern) {
        return false;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    sentence.match_indices(pattern).any(|(at, found)| {
        let before = sentence[..at].chars().next_back();
        let after = sentence[at + found.len()..].chars().next();
        let starts = !pattern.starts_with(word) || before.is_none_or(|c| !word(c));
        let ends = !pattern.ends_with(word) || after.is_none_or(|c| !word(c));
        starts && ends
    })
}

fn counted(pattern: &str, count: usize, complete: bool) -> (String, SearchHits) {
    (
        pattern.to_ascii_lowercase(),
        SearchHits {
            count,
            complete,
            cut_output: !complete,
        },
    )
}

/// Whether `text` holds `word`, in any case when the search ignored it.
fn holds(text: &str, word: &str, ignore_case: bool) -> bool {
    if ignore_case {
        text.to_ascii_lowercase()
            .contains(&word.to_ascii_lowercase())
    } else {
        text.contains(word)
    }
}

/// The text of a match line, past the file and the line number it begins with.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn text_of(line: &str, names: bool, numbers: bool) -> &str {
    let mut rest = line;
    if names {
        if let Some((_, after)) = rest.split_once(':') {
            rest = after;
        }
    }
    if numbers {
        if let Some((number, after)) = rest.split_once(':') {
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
                rest = after;
            }
        }
    }
    rest
}

/// The lines of a result's output that are the search's: the stdout part
/// (before the `[stderr]` line), without the banners the line printed, the
/// `--` between groups, the clamp's marker and empty lines.
fn stdout_lines<'a>(output: &'a str, banners: &[String]) -> Vec<&'a str> {
    output
        .lines()
        .take_while(|line| *line != "[stderr]")
        .filter(|line| {
            !line.trim().is_empty()
                && *line != "--"
                && !line.starts_with("…[")
                && !banners.iter().any(|banner| banner == line)
        })
        .collect()
}

/// The `N` of a `head`/`tail` stage: `-n N`, `-nN`, `-N`, `--lines=N`, or 10
/// when none is given. `None` for a form this does not read (`tail -n +5`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn count_of(program: &str, args: &[&str]) -> Option<usize> {
    let mut found = None;
    let mut at = 0;
    while at < args.len() {
        let arg = args[at];
        at += 1;
        let value = if arg == "-n" || arg == "--lines" {
            let next = args.get(at)?;
            at += 1;
            *next
        } else if let Some(value) = arg
            .strip_prefix("--lines=")
            .or_else(|| arg.strip_prefix("-n"))
        {
            value
        } else if arg.starts_with('-')
            && arg.len() > 1
            && arg[1..].bytes().all(|b| b.is_ascii_digit())
        {
            &arg[1..]
        } else {
            // A file, or a flag this does not read.
            return None;
        };
        if value.starts_with('+') && program == "tail" {
            return None;
        }
        found = Some(value.parse::<usize>().ok()?);
    }
    Some(found.unwrap_or(10))
}

/// What a `grep` or `rg` command line asks for, or `None` for flags that make
/// its output something other than matching lines or counts.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn parse_search(program: &str, args: &[&str]) -> Option<Search> {
    let mut search = Search {
        fixed: program == "fgrep",
        ere: matches!(program, "egrep" | "rg"),
        rg: program == "rg",
        ..Search::default()
    };
    let mut operands: Vec<&str> = Vec::new();
    let valued: &str = if program == "rg" {
        "efgtTjmABCMd"
    } else {
        "efmABCdD"
    };
    let mut at = 0;
    let mut flags_over = false;
    while at < args.len() {
        let arg = args[at];
        at += 1;
        if flags_over || !arg.starts_with('-') || arg == "-" {
            operands.push(arg);
            continue;
        }
        if arg == "--" {
            flags_over = true;
            continue;
        }
        if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = long
                .split_once('=')
                .map_or((long, None), |(n, v)| (n, Some(v)));
            match name {
                "count" => search.count = true,
                "fixed-strings" => search.fixed = true,
                "extended-regexp" => search.ere = true,
                "ignore-case" | "smart-case" => search.ignore_case = true,
                "recursive" | "dereference-recursive" => search.recursive = true,
                "line-number" => search.numbers = true,
                "with-filename" => search.names = true,
                "no-filename" => search.no_names = true,
                "only-matching" => search.only_matching = true,
                "word-regexp" | "line-regexp" => search.whole = true,
                "max-count" => search.capped = true,
                "regexp" => {
                    let value = value.map(str::to_string).or_else(|| {
                        let next = args.get(at)?;
                        at += 1;
                        Some((*next).to_string())
                    })?;
                    search.pattern.get_or_insert(value);
                }
                "include" | "exclude" | "exclude-dir" | "glob" | "type" | "type-not" | "color"
                | "colour" | "binary-files" | "no-messages" | "text" | "hidden" | "no-ignore" => {
                    // A flag that takes its value as the next word.
                    if value.is_none() && matches!(name, "glob" | "type" | "type-not") {
                        at += 1;
                    }
                }
                _ => return None,
            }
            continue;
        }
        // A cluster of short flags: `-rn`, `-c`, `-A3`, `-e pattern`.
        let letters: Vec<char> = arg[1..].chars().collect();
        for (index, letter) in letters.iter().enumerate() {
            if valued.contains(*letter) {
                let rest: String = letters[index + 1..].iter().collect();
                let value = if rest.is_empty() {
                    let next = args.get(at)?;
                    at += 1;
                    (*next).to_string()
                } else {
                    rest
                };
                match letter {
                    'e' => {
                        search.pattern.get_or_insert(value);
                    }
                    'm' => search.capped = true,
                    // Context lines, or a pattern file: not countable.
                    'A' | 'B' | 'C' | 'f' | 'M' => return None,
                    _ => {}
                }
                break;
            }
            match letter {
                'c' => search.count = true,
                'F' => search.fixed = true,
                'E' => search.ere = true,
                'G' => search.ere = false,
                'i' | 'y' | 'S' => search.ignore_case = true,
                'r' | 'R' => search.recursive = true,
                'n' => search.numbers = true,
                'H' => search.names = true,
                'h' => search.no_names = true,
                'o' => search.only_matching = true,
                'w' | 'x' => search.whole = true,
                's' | 'I' | 'a' | 'T' | 'N' | 'u' => {}
                _ => return None,
            }
        }
    }
    let mut operands = operands.into_iter();
    if search.pattern.is_none() {
        search.pattern = operands.next().map(str::to_string);
    }
    let files: Vec<&str> = operands.collect();
    search.files = files.len();
    search.paths = files.iter().map(|file| (*file).to_string()).collect();
    if let [file] = files.as_slice() {
        search.file = Some((*file).to_string());
    }
    Some(search)
}

impl Search {
    /// The one file a search with line numbers and no file names reads: its
    /// output lines are `12:text`.
    pub(super) fn numbered_file(&self) -> Option<&str> {
        let alone = self.numbers && !self.count && !self.recursive && !self.names;
        self.file.as_deref().filter(|file| alone && *file != "-")
    }
}

/// The literal words `pattern` is, one per alternative, or `None` when it is
/// a regular expression (a `.`, a class, a repeat, an anchor, a group): a
/// count of lines cannot be told apart by what they hold then. A fixed string
/// is itself.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn literals(pattern: &str, fixed: bool, ere: bool) -> Option<Vec<String>> {
    if fixed {
        return Some(vec![pattern.to_string()]);
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut chars = pattern.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                let escaped = chars.next()?;
                match escaped {
                    '|' if !ere => words.push(std::mem::take(&mut word)),
                    // Operators of a basic expression, written with a `\`.
                    '(' | ')' | '{' | '}' | '+' | '?' if !ere => return None,
                    c if c.is_ascii_alphanumeric() => return None,
                    c => word.push(c),
                }
            }
            '|' if ere => words.push(std::mem::take(&mut word)),
            '.' | '*' | '[' | ']' | '^' | '$' => return None,
            '+' | '?' | '(' | ')' | '{' | '}' if ere => return None,
            c => word.push(c),
        }
    }
    words.push(word);
    (words.len() <= MAX_ALTERNATIVES && words.iter().all(|word| !word.is_empty())).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(command: &str, output: &str) -> Vec<(String, usize, bool)> {
        shell_search_counts(command, output, false)
            .into_iter()
            .map(|(pattern, hits)| (pattern, hits.count, hits.complete))
            .collect()
    }

    fn lines(n: usize) -> String {
        (1..=n)
            .map(|i| format!("src/a.rs:{i}:    x.unwrap();"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_grep_that_listed_its_matches_counted_them() {
        let out = lines(7);
        assert_eq!(
            counts("grep -rn 'unwrap(' src", &out),
            [("unwrap(".to_string(), 7, true)]
        );
        // The same through rg, and past a `cd` and a banner it printed.
        assert_eq!(
            counts("rg -n 'unwrap\\(' src", &out),
            [("unwrap(".to_string(), 7, true)]
        );
        let banner = format!("=== unwrap ===\n{out}");
        assert_eq!(
            counts(
                "cd /ws && echo \"=== unwrap ===\"; grep -rn unwrap src",
                &banner
            ),
            [("unwrap".to_string(), 7, true)]
        );
        // The stderr part is not matches.
        let with_error = format!("{out}\n[stderr]\ngrep: nope: No such file");
        assert_eq!(counts("grep -rn unwrap src nope", &with_error)[0].1, 7);
    }

    #[test]
    fn a_count_flag_is_summed_over_files() {
        assert_eq!(
            counts("grep -c unwrap src/a.rs", "12"),
            [("unwrap".to_string(), 12, true)]
        );
        assert_eq!(
            counts("grep -rc unwrap src", "src/a.rs:5\nsrc/b.rs:0\nsrc/c.rs:4"),
            [("unwrap".to_string(), 9, true)]
        );
        assert_eq!(
            counts("grep -rn unwrap src | wc -l", "      27\n"),
            [("unwrap".to_string(), 27, true)]
        );
    }

    /// The count of a line that stopped at `head -N` is a floor.
    #[test]
    fn a_line_cut_by_head_is_a_floor() {
        let out = lines(30);
        assert_eq!(
            counts("grep -rn unwrap src | head -30", &out),
            [("unwrap".to_string(), 30, false)]
        );
        // Under the cap, the head cut nothing.
        assert_eq!(
            counts("grep -rn unwrap src | head -30", &lines(29)),
            [("unwrap".to_string(), 29, true)]
        );
        for form in ["head -n 30", "head -n30", "head --lines=30"] {
            assert!(
                !counts(&format!("grep -rn unwrap src | {form}"), &out)[0].2,
                "{form}"
            );
        }
        // No number: head's default of 10.
        assert!(!counts("grep -rn unwrap src | head", &lines(10))[0].2);
        // A clamped output and `-m` are floors too.
        let clamped = shell_search_counts("grep -rn unwrap src", &lines(5), true);
        assert!(!clamped[0].1.complete && clamped[0].1.cut_output);
        assert!(!counts("grep -rnm 3 unwrap src", &lines(3))[0].2);
    }

    /// Each word of an alternation is counted by the lines that hold it: the
    /// audit's `grep -rniE 'unsafe|process::exit|…' | head -30`, where thirty
    /// lines of `.unwrap(` said nothing of `process::exit`.
    #[test]
    fn an_alternation_is_counted_word_by_word() {
        let out =
            "a.rs:3:    unsafe { x }\na.rs:9:    std::process::exit(1)\nb.rs:2:    unsafe fn f()";
        let got = counts("grep -rnE 'unsafe|process::exit' .", out);
        assert_eq!(
            got,
            [
                ("unsafe".to_string(), 2, true),
                ("process::exit".to_string(), 1, true)
            ]
        );
        // The basic form's `\|`, and a floor when head cut it.
        let got = counts("grep -rn 'unsafe\\|todo' . | head -3", out);
        assert_eq!(
            got,
            [
                ("unsafe".to_string(), 2, false),
                ("todo".to_string(), 0, false)
            ]
        );
        // A file name that holds the word is not a hit of it.
        let named = "unsafe_code.rs:1:    x";
        assert_eq!(counts("grep -rnE 'unsafe|todo' .", named)[0].1, 0);
        // Case is the line's own unless the search ignored it.
        assert_eq!(counts("grep -rnE 'Unsafe|todo' .", out)[0].1, 0);
        assert_eq!(counts("grep -rniE 'Unsafe|todo' .", out)[0].1, 2);
    }

    #[test]
    fn a_line_this_cannot_read_gives_nothing() {
        let out = lines(4);
        for command in [
            // A regex, not words.
            "grep -rn 'unwrap(.*)' src",
            "grep -rnE 'a+b' src",
            // Another filter changes the lines.
            "grep -rn unwrap src | sort | uniq -c",
            "grep -rn unwrap src | awk '{print $1}'",
            "grep -rn unwrap src | grep -v test",
            // More than one search, or a search that is not first.
            "grep -rn a src; grep -rn b src",
            "cat f | grep unwrap",
            // Context, inversion, file names, a pattern file.
            "grep -rn -C 2 unwrap src",
            "grep -rnv unwrap src",
            "grep -rl unwrap src",
            "grep -f pats src",
            // A heredoc, a substitution, a redirect.
            "grep -rn $(echo a) src",
            "grep -rn unwrap src > /tmp/out",
            "grep -rn unwrap src << 'EOF'\nx\nEOF",
        ] {
            assert_eq!(counts(command, &out), [], "{command}");
        }
    }

    #[test]
    fn literals_are_words_not_regexes() {
        assert_eq!(
            literals("unwrap(", false, false),
            Some(vec!["unwrap(".into()])
        );
        assert_eq!(
            literals("unwrap\\(", false, true),
            Some(vec!["unwrap(".into()])
        );
        assert_eq!(
            literals("#\\[allow(", false, false),
            Some(vec!["#[allow(".into()])
        );
        assert_eq!(
            literals("a|b", false, true),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(literals("a|b", false, false), Some(vec!["a|b".into()]));
        assert_eq!(literals("a.b", true, false), Some(vec!["a.b".into()]));
        assert_eq!(literals("a.b", false, false), None);
        assert_eq!(literals("\\bfoo", false, true), None);
        assert_eq!(literals("a|", false, true), None);
    }
}
