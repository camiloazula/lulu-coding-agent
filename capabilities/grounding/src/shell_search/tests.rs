//! What a shell search counted: listed matches, count flags, a head's floor, alternations.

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
    let out = "a.rs:3:    unsafe { x }\na.rs:9:    std::process::exit(1)\nb.rs:2:    unsafe fn f()";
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
        literals("unwrap(", PatternSyntax::Basic),
        Some(vec!["unwrap(".into()])
    );
    assert_eq!(
        literals("unwrap\\(", PatternSyntax::Extended),
        Some(vec!["unwrap(".into()])
    );
    assert_eq!(
        literals("#\\[allow(", PatternSyntax::Basic),
        Some(vec!["#[allow(".into()])
    );
    assert_eq!(
        literals("a|b", PatternSyntax::Extended),
        Some(vec!["a".into(), "b".into()])
    );
    assert_eq!(
        literals("a|b", PatternSyntax::Basic),
        Some(vec!["a|b".into()])
    );
    assert_eq!(
        literals("a.b", PatternSyntax::Fixed),
        Some(vec!["a.b".into()])
    );
    assert_eq!(literals("a.b", PatternSyntax::Basic), None);
    assert_eq!(literals("\\bfoo", PatternSyntax::Extended), None);
    assert_eq!(literals("a|", PatternSyntax::Extended), None);
}
