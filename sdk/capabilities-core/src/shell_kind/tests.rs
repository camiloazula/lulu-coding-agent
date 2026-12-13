//! Tests of what a `bash` line is: its kind, its first command, its `cd` and its hint.

use super::{
    classify_shell_line, first_shell_command, runs_inspection_program, shell_hint_kind,
    strip_leading_cd, ShellHintKind, ShellLineKind,
};
use crate::shell_line::ShellScope;

/// [`super::is_shell_inspection_command`] with no workspace known.
fn is_shell_inspection_command(line: &str) -> bool {
    super::is_shell_inspection_command(line, ShellScope::NONE)
}

/// [`classify_shell_line`] with no workspace known.
fn kind(line: &str) -> ShellLineKind {
    classify_shell_line(line, ShellScope::NONE)
}

fn shell_line_writes_file(line: &str) -> bool {
    crate::shell_line::shell_line_writes_file(line, ShellScope::NONE)
}

#[test]
fn shell_inspection_is_judged_by_the_first_command() {
    assert!(is_shell_inspection_command("cat Cargo.toml"));
    assert!(is_shell_inspection_command("grep -r memory sdk/"));
    assert!(is_shell_inspection_command("ls -la"));
    assert!(is_shell_inspection_command("  head -100 GUIDELINES.md"));
    assert!(is_shell_inspection_command("cat f | wc -l"));
    assert!(is_shell_inspection_command("cd crates && ls"));
    assert!(is_shell_inspection_command("cd crates; ls"));
    // Running things is what bash is for.
    assert!(!is_shell_inspection_command("cargo test"));
    assert!(!is_shell_inspection_command("cargo test | tail -20"));
    assert!(!is_shell_inspection_command("cd crates && cargo build"));
    assert!(!is_shell_inspection_command("cd crates"));
    assert!(!is_shell_inspection_command(""));
    // A shell loop is opaque to a first-token check — documented, not caught.
    assert!(!is_shell_inspection_command(
        "for d in sdk/*/; do cat $d/Cargo.toml; done"
    ));
}

/// A line that starts with a reading program but writes a file changes
/// the workspace: it is not reading through the shell. The program alone
/// is still `cat`.
#[test]
fn a_line_that_writes_a_file_is_not_an_inspection() {
    for line in [
        "cat > f.c << 'EOF'\nint main(void) { return 0; }\nEOF",
        "cat >> notes.txt <<EOF\nmore\nEOF",
        "echo x > f",
        "head -n 3 a > b",
        "ls > listing.txt",
        "cd src && ls | tee out.txt",
        "grep -rn todo . &> found.txt",
        "cat a 2> err.log",
    ] {
        assert!(!is_shell_inspection_command(line), "{line}");
    }
    for line in [
        "cat > f.c << 'EOF'\nx\nEOF",
        "ls > listing.txt",
        "cat a 2> err.log",
    ] {
        assert!(runs_inspection_program(line), "{line}");
    }
    // Not a write: a descriptor copy, a redirect to nowhere, a `>` in a
    // quote, a `>` in a heredoc's body, input.
    for line in [
        "cat f 2>&1",
        "grep -rn todo . 2>/dev/null",
        "ls > /dev/null",
        "grep '>' f",
        "cat f | grep \"a > b\"",
        "cat << EOF\nx > y\nEOF",
        "cat < f",
        "ls | tee",
    ] {
        assert!(is_shell_inspection_command(line), "{line}");
    }
}

/// The three outcomes of a line that starts with an inspection program,
/// and the rest, line by line. `Reads` is true of the whole line or it is
/// not said; a line the code cannot say only reads is `Unknown` and is
/// still a gathering call, as every such line was before: it may change
/// files, and the guards bound a repeat of it all the same.
#[test]
fn a_line_is_classified_into_one_of_the_outcomes() {
    use ShellLineKind::{NotInspection, Reads, Unknown, WritesFile};
    let table: &[(&str, ShellLineKind)] = &[
        // READS: every command an inspection program or a pure filter, no
        // writing form, nothing unmodelled, no file written.
        ("cat Cargo.toml", Reads),
        ("  head -100 GUIDELINES.md", Reads),
        ("cat f | head -n 5", Reads),
        ("grep -rn x src | sort | uniq -c", Reads),
        ("cd sub && ls -la", Reads),
        ("cd sub; ls", Reads),
        ("find . -name '*.rs' | wc -l", Reads),
        ("ls; pwd", Reads),
        ("ls && pwd || ls", Reads),
        ("cat a b | sort -n | uniq", Reads),
        ("ls | LANG=C sort", Reads),
        ("ls | cut -d. -f1 | tr a-z A-Z | column -t", Reads),
        ("cat f | tee", Reads),
        ("ls > /dev/null 2>&1", Reads),
        ("cat f 2>&1", Reads),
        ("cat << EOF\nx > y\nEOF", Reads),
        // WRITES A FILE: a real file that is no scratch and no device,
        // whatever the programs are.
        ("cat > f.c << 'EOF'\nint x;\nEOF", WritesFile),
        ("cat >> notes.txt <<EOF\nmore\nEOF", WritesFile),
        ("echo x > f", WritesFile),
        ("ls > listing.txt", WritesFile),
        ("cd src && ls | tee out.txt", WritesFile),
        ("grep -rn todo . &> found.txt", WritesFile),
        ("cat a 2> err.log", WritesFile),
        ("grep $'it\\'s' f > out", WritesFile),
        ("ls $((1<<2))\necho x > f", WritesFile),
        ("make > build.log", WritesFile),
        // UNKNOWN: starts with an inspection program, and is neither: a
        // program later in the line, a writing form, an unmodelled
        // construct, a redirect to scratch. Gathering, repeat-guarded, no
        // change, no hint.
        ("find . -name '*.txt' | xargs grep -n TODO", Unknown),
        ("cat f | awk '{print $1}'", Unknown),
        ("grep x f | sed -n 1,5p", Unknown),
        ("cat a.txt 2>/dev/null || echo missing", Unknown),
        ("wc -l $(find . -name '*.rs')", Unknown),
        ("ls $(pwd)", Unknown),
        ("grep -rl old src | xargs sed -i 's/old/new/'", Unknown),
        ("ls && rm -rf build", Unknown),
        ("ls\nrm x", Unknown),
        ("ls; rm x", Unknown),
        ("ls || rm x", Unknown),
        ("ls & rm x", Unknown),
        ("ls | xargs touch", Unknown),
        ("ls | sed s/a/b/", Unknown),
        ("ls | sh", Unknown),
        ("find . -name '*.o' -delete", Unknown),
        ("find . -exec rm {} \\;", Unknown),
        ("find . -execdir rm {} +", Unknown),
        ("find . -ok rm {} \\;", Unknown),
        ("find . -fprint out.txt", Unknown),
        ("find . -fls out.txt", Unknown),
        ("cat a | sort --output=b", Unknown),
        ("cat a | sort -uo b", Unknown),
        ("cat f | uniq in out", Unknown),
        ("tree -o listing.txt", Unknown),
        ("fd -x rm", Unknown),
        ("rg --pre ./filter x", Unknown),
        ("cat \"$(ls > /tmp/x)\"", Unknown),
        ("cat `ls`", Unknown),
        ("cat <> f", Unknown),
        ("ls $((1<<2))", Unknown),
        ("cat f | awk '{print}' > /tmp/out", Unknown),
        ("grep -rn foo . > /tmp/g.txt && cat /tmp/g.txt", Unknown),
        ("ls > /tmp/x", Unknown),
        ("cat a.rs | tee /tmp/copy", Unknown),
        // NOT AN INSPECTION: the first program is not one.
        ("cargo test", NotInspection),
        ("cargo test | tail -20", NotInspection),
        ("cd crates && cargo build", NotInspection),
        ("cd crates", NotInspection),
        ("echo hi", NotInspection),
        ("sed -i s/a/b/ f", NotInspection),
        ("cp a b", NotInspection),
        ("", NotInspection),
        ("for d in sdk/*/; do cat $d/Cargo.toml; done", NotInspection),
        ("sudo ls", NotInspection),
        // The first word is the program, as it always was.
        ("LANG=C ls", NotInspection),
        ("eval ls", NotInspection),
        ("echo x > /tmp/scratch", NotInspection),
        ("[[ a > b ]]", NotInspection),
    ];
    for (line, expected) in table {
        let found = kind(line);
        assert_eq!(found, *expected, "{line:?}");
        assert_eq!(
            found.gathers(),
            matches!(found, Reads | Unknown),
            "{line:?}"
        );
        assert_eq!(
            is_shell_inspection_command(line),
            found == Reads,
            "{line:?}"
        );
    }
    // A `[[ … ]]`'s `>` is a comparison, no write.
    assert!(!shell_line_writes_file("[[ a > b ]]"));
    // The program alone is what the sanitizer asks.
    for line in [
        "cat > f.c << 'EOF'\nx\nEOF",
        "ls && rm x",
        "ls > listing.txt",
    ] {
        assert!(runs_inspection_program(line), "{line}");
    }
}

#[test]
fn the_first_command_is_its_words_up_to_a_separator() {
    assert_eq!(
        first_shell_command("cd src && nl -ba f | head"),
        ["nl", "-ba", "f"]
    );
    assert_eq!(
        first_shell_command("git show HEAD:f"),
        ["git", "show", "HEAD:f"]
    );
    assert_eq!(
        first_shell_command("cd src; sed -n 1,5p f; ls"),
        ["sed", "-n", "1,5p", "f"]
    );
    assert_eq!(first_shell_command("make && cargo test"), ["make"]);
    assert_eq!(first_shell_command("a || b"), ["a"]);
    assert!(first_shell_command("cd src").is_empty());
    assert!(first_shell_command("   ").is_empty());
}

#[test]
fn a_leading_cd_is_stripped_and_a_bare_one_is_none() {
    assert_eq!(strip_leading_cd("cd /app && pytest -x"), Some(" pytest -x"));
    assert_eq!(strip_leading_cd("  cd /app; ls"), Some(" ls"));
    assert_eq!(strip_leading_cd("cd /app &&"), Some(""));
    assert_eq!(strip_leading_cd("pytest -x"), Some("pytest -x"));
    assert_eq!(strip_leading_cd("  pytest -x"), Some("pytest -x"));
    // Extra spaces and tabs around `&&`, and a multi-byte directory name.
    assert_eq!(strip_leading_cd("cd  /app   &&\t ls"), Some("\t ls"));
    assert_eq!(
        strip_leading_cd("cd /répertoire/日本 && ls é"),
        Some(" ls é")
    );
    assert_eq!(strip_leading_cd("cd /日本; ls"), Some(" ls"));
    assert_eq!(strip_leading_cd("cd /app&&ls"), None);
    assert_eq!(strip_leading_cd("cd /app"), None);
    assert_eq!(strip_leading_cd("cd"), None);
    assert_eq!(strip_leading_cd("cdx /app && ls"), Some("cdx /app && ls"));
    assert_eq!(strip_leading_cd(""), Some(""));
    // A line break ends the `cd` as `;` does: the next line is the command.
    assert_eq!(
        strip_leading_cd("cd /app\ngrep -rn x ."),
        Some("\ngrep -rn x .")
    );
    assert_eq!(strip_leading_cd("cd /app \n  ls"), Some(" \n  ls"));
    assert_eq!(strip_leading_cd("cd /app\n"), None);
    assert_eq!(strip_leading_cd("cd /app\r\nls"), Some("\r\nls"));
}

/// A `cd` on a line of its own is a prelude for the hint and the labels
/// (`strip_leading_cd`), which see the command after it. The run loop's
/// classification reads it as it always did: a poll that starts with a
/// `cd` line is no read, so the repeat guard can never end a turn that is
/// waiting for a job. A banner in front of a command is not read as the
/// command either.
#[test]
fn a_cd_on_its_own_line_is_a_prelude() {
    assert_eq!(
        strip_leading_cd("cd /app\ngrep -rn x ."),
        Some("\ngrep -rn x .")
    );
    for line in [
        "cd /app\ngrep -rn x .",
        "cd /app\n\nls -la",
        "cd /proj\ntail -n 20 /tmp/x.log",
        "cd /app\ncargo test",
    ] {
        assert_eq!(kind(line), ShellLineKind::NotInspection, "{line}");
    }
    assert!(!runs_inspection_program("cd /app\ncat Cargo.toml"));
    assert!(runs_inspection_program("cd /app && cat Cargo.toml"));
    // The run loop's classification still does not see through a banner,
    // so a poll is no read, and never a refused repeat.
    for poll in [
        "echo \"=== poll ===\"; pgrep -f cargo",
        "echo poll && sleep 2 && ls /tmp/log",
        "echo \"===\"; grep -rn x .",
    ] {
        assert_eq!(kind(poll), ShellLineKind::NotInspection, "{poll}");
    }
}

/// The hint reads each command of a line past a prelude of `cd` and
/// banners, and says what the line is.
#[test]
fn the_hint_sees_a_search_after_a_banner_and_anywhere_in_the_line() {
    use ShellHintKind::{Reads, Search};
    let hint = shell_hint_kind;
    // The session's lines: a banner, a `cd`, then the search.
    for line in [
        "echo \"=== unsafe ===\"; grep -rniE 'unsafe|todo' clients | head -30",
        "cd /Users/me/proj\necho \"=== a ===\" && grep -rn x . | head",
        "cd /Users/me/proj && rg -n 'process::exit'",
        "find . -name '*.rs' -not -path '*/target/*' | xargs wc -l",
        "echo \"== a ==\"; grep -rn a src; echo \"== b ==\"; grep -rn b src",
        "cargo build && grep -rn TODO src",
        "grep -n foo src/lib.rs src/main.rs",
        "grep -c foo src/lib.rs",
        "ls src; find . -name '*.toml'",
    ] {
        assert_eq!(hint(line), Some(Search), "{line}");
    }
    for line in [
        "cat Cargo.toml",
        "cd /Users/me/proj\nls -la",
        "echo \"=== files ===\"; ls src; echo; wc -l src/*.rs",
        "head -50 f.rs | tail -20",
        "grep -n foo | head",
    ] {
        assert_eq!(hint(line), Some(Reads), "{line}");
    }
    // No hint: not reading or searching, or not known to only read.
    for line in [
        "cargo test",
        "cargo test 2>&1 | grep -n FAIL",
        "echo \"=== poll ===\"; pgrep -f cargo",
        "echo hi | grep hi",
        "sleep 5; cat /tmp/log | tail -3 > /tmp/out",
        "grep -rn x . > /tmp/out",
        "cat > f.c << 'EOF'\nint x;\nEOF",
        "grep -rn $(cat pat) .",
        "find . -name '*.orig' -delete",
        "",
    ] {
        assert_eq!(hint(line), None, "{line}");
    }
    // A grep of a file after a pattern with a valued flag is a filter, not
    // a search of one file.
    assert_eq!(hint("cargo test | grep -A 3 FAIL"), None);
}
