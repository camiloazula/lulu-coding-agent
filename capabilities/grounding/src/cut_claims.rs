//! The contradicted-count rule's cut: a claim of none, or of a thing found only
//! in tests, that rests on a search the line cut short with `| head`.
//!
//! Session 1ead766d searched for `serde_yaml` and `from_str` with
//! `grep -rn -E "from_str|…|yaml|…" sdk/config/src/ | grep -v '/tests/' |
//! head -20`, the output stopped at the twentieth line, and its report said
//! "My scan only surfaced `serde_yaml::from_str` in **test files**": the
//! loader that parses the untrusted file was past the cut. The count rule
//! reads only a line it can count (one literal search, no `grep -v`); this
//! reads any line whose search pipeline the `head` certainly cut
//! ([`capabilities_core::head_cuts`]), and the words its pattern names, a
//! regular expression's included.

use capabilities_core::head_cuts;

use super::shell_line::program_of;
use super::shell_search::{literals, parse_search, COMMON_WORDS, SEARCH_PROGRAMS};

/// The shortest word of a regular expression taken as a name of what it
/// searched for: `yaml` is one, `rs` is not.
const MIN_NAME: usize = 4;

/// The names each search pipeline of the `bash` line `command` searched for,
/// lowercase, one list per pipeline its `head` cut: the output `stdout`
/// shows. A search the line inverts or lists files with (`-v`, `-l`) is not
/// read.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn cut_search_names(command: &str, stdout: &str) -> Vec<Vec<String>> {
    head_cuts(command, stdout)
        .into_iter()
        .filter_map(|cut| {
            let first = cut.commands.first()?;
            let (program, args) = program_of(first)?;
            if !SEARCH_PROGRAMS.contains(&program) {
                return None;
            }
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let search = parse_search(program, &args)?;
            let pattern = search.pattern.as_deref().filter(|p| !p.is_empty())?;
            let names = literals(pattern, search.fixed, search.ere)
                .unwrap_or_else(|| regex_names(pattern, search.ere));
            let names: Vec<String> = names
                .into_iter()
                .map(|name| name.to_lowercase())
                .filter(|name| name.chars().filter(|c| c.is_alphanumeric()).count() >= 3)
                .collect();
            (!names.is_empty()).then_some(names)
        })
        .collect()
}

/// The words a regular expression names: for each alternative, its runs of
/// letters, digits, `_` and `::` at least [`MIN_NAME`] long and no common
/// word (`\.parse\(` names `parse`, `serde_yaml|toml::` names `serde_yaml`
/// and `toml::`).
fn regex_names(pattern: &str, ere: bool) -> Vec<String> {
    let separator = if ere { "|" } else { "\\|" };
    let mut names = Vec::new();
    for alternative in pattern.split(separator) {
        let mut run = String::new();
        let mut chars = alternative.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                // An escaped character is itself, but `\w`, `\d` and the
                // like are classes, which end a run.
                if let Some(next @ ('_' | ':')) = chars.next() {
                    run.push(next);
                    continue;
                }
                push_name(&mut names, &mut run);
                continue;
            }
            if ch.is_alphanumeric() || ch == '_' || ch == ':' {
                run.push(ch);
            } else {
                push_name(&mut names, &mut run);
            }
        }
        push_name(&mut names, &mut run);
    }
    names
}

fn push_name(names: &mut Vec<String>, run: &mut String) {
    let name = std::mem::take(run);
    let word = name.trim_matches(':');
    if word.chars().count() >= MIN_NAME
        && !COMMON_WORDS.contains(&word.to_lowercase().as_str())
        && !names.iter().any(|known| known == &name)
    {
        names.push(name);
    }
}

/// Whether the lowercase `sentence` says a thing is found only in tests:
/// "only surfaced `x` in **test files**", "test-only", "only in tests". A
/// "not only" says the opposite.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn claims_only_in_tests(sentence: &str) -> bool {
    let plain = sentence.replace(['*', '_'], " ");
    if plain.contains("not only") {
        return false;
    }
    if [
        "test-only",
        "test only",
        "only in test",
        "only used in test",
    ]
    .iter()
    .any(|phrase| plain.contains(phrase))
    {
        return true;
    }
    let words: Vec<&str> = plain
        .split(|c: char| !(c.is_alphanumeric() || c == '-'))
        .filter(|word| !word.is_empty())
        .collect();
    // "only … in test files": the place the thing was found is the tests.
    words.iter().enumerate().any(|(at, word)| {
        *word == "only"
            && (at + 2..words.len().min(at + 10)).any(|later| {
                matches!(words[later], "test" | "tests")
                    && matches!(words[later - 1], "in" | "inside" | "within")
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    /// The YAML scan of session 1ead766d: two searches, each after a banner
    /// and cut by its own `head`. The first printed its twenty lines.
    #[test]
    fn the_names_a_cut_search_looked_for_are_read() {
        let command = "cd /ws\necho \"===== CONFIG SDK =====\"\n\
                       grep -rn --include=*.rs -E \"from_str|from_slice|from_reader|serde_json|toml::|yaml|from_value|\\.parse\\(|regex::\" sdk/config/src/ 2>/dev/null | grep -v '/tests/' | head -20\n\
                       echo \"===== GIT SOURCE (plugins) =====\"\n\
                       grep -rn --include=*.rs -E \"Command::new|\\.args|\\.env\\(|git|protocol|GIT_\" capabilities/plugins/src/source.rs | head -20";
        let mut stdout = String::from("===== CONFIG SDK =====\n");
        for n in 0..20 {
            let _ = writeln!(
                stdout,
                "sdk/config/src/schema/tests.rs:{n}: serde_yaml::from_str(x)"
            );
        }
        stdout.push_str("===== GIT SOURCE (plugins) =====\nsource.rs:218: git\n");
        let cut = cut_search_names(command, &stdout);
        assert_eq!(cut.len(), 1, "{cut:?}");
        for name in ["from_str", "yaml", "serde_json", "toml::", ".parse("] {
            assert!(cut[0].iter().any(|n| n == name), "{name}: {cut:?}");
        }
        // A search the head did not cut, or no search, is none.
        assert!(cut_search_names("grep -rn yaml src | head -20", "a.rs:1: yaml\n").is_empty());
        assert!(cut_search_names("cat log | head -2", "a\nb\n").is_empty());
        // An inverted search is not read.
        assert!(cut_search_names("grep -rv yaml src | head -2", "a\nb\n").is_empty());
        // A literal search names its words.
        assert_eq!(
            cut_search_names("grep -rn 'unwrap(' src | head -2", "a\nb\n"),
            [vec!["unwrap(".to_string()]]
        );
    }

    #[test]
    fn a_claim_of_only_in_tests_is_read() {
        for sentence in [
            "my scan only surfaced `serde_yaml::from_str` in **test files** (`key_variable_tests.rs:13`, `tests.rs:110`)",
            "my scan only found `serde_yaml::from_str` in *test* files",
            "`command::new(\"kill\")` in tests — test-only",
            "it is used only in tests",
        ] {
            assert!(claims_only_in_tests(sentence), "{sentence}");
        }
        for sentence in [
            "the loader parses `.lulu/config.yaml` with `serde_yaml::from_str`",
            "it is not only in tests but in the loader too",
            "only the loader calls it, the tests do not",
            "i ran only the unit tests",
        ] {
            assert!(!claims_only_in_tests(sentence), "{sentence}");
        }
    }
}
