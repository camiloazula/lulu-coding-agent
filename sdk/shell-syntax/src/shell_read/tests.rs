//! A `bash` line that only reads a file, as a `read` call, and what is left to the shell.

use super::*;

/// The read `command` is; a line that is none fails the test.
fn read(command: &str) -> PlainRead {
    plain_read(command).unwrap_or_else(|| panic!("a plain read: {command}"))
}

fn lines(path: &str, start: Option<u64>, end: Option<u64>) -> PlainRead {
    PlainRead {
        path: path.to_string(),
        start_line: start,
        end_line: end,
    }
}

#[test]
fn a_plain_read_is_one_command_reading_one_file() {
    assert_eq!(read("cat src/lib.rs"), lines("src/lib.rs", None, None));
    assert_eq!(
        read("  cat 'my file.rs'  "),
        lines("my file.rs", None, None)
    );
    assert_eq!(read("/bin/cat a.rs"), lines("a.rs", None, None));
    assert_eq!(read("cat ./a/../b.rs"), lines("./a/../b.rs", None, None));
}

#[test]
fn ranges_map_to_start_and_end_lines() {
    let cases = [
        ("head f", Some(1), Some(10)),
        ("head -n 20 f", Some(1), Some(20)),
        ("head -n20 f", Some(1), Some(20)),
        ("head -20 f", Some(1), Some(20)),
        ("head --lines=7 f", Some(1), Some(7)),
        ("tail -n +5 f", Some(5), None),
        ("tail -n+5 f", Some(5), None),
        ("sed -n '12p' f", Some(12), Some(12)),
        ("sed -n '270,340p' f", Some(270), Some(340)),
        ("sed -n 5,5p f", Some(5), Some(5)),
        ("sed -n '270,$p' f", Some(270), None),
    ];
    for (command, start, end) in cases {
        assert_eq!(read(command), lines("f", start, end), "{command}");
    }
}

#[test]
fn anything_else_is_left_to_the_shell() {
    let left = [
        // The three lines of the session.
        r#"find . -name "bash_guard.rs" -not -path "*/target/*" -exec cat {} \;"#,
        r#"cd /w && echo "=== a ===" && find . -name "bash_guard.rs" -exec cat {} \;"#,
        "cd /w && echo \"== p ==\" && sed -n '1,80p' capabilities/permission/src/policy.rs 2>/dev/null; echo x && grep -rn y .",
        // Operators of any kind.
        "cat a.rs | head",
        "cat a.rs && cat b.rs",
        "cat a.rs; ls",
        "cat a.rs 2>/dev/null",
        "cat a.rs > b.rs",
        "cat < a.rs",
        "cat a.rs &",
        "cat <<EOF\nx\nEOF",
        "(cat a.rs)",
        "cat a.rs\ncat b.rs",
        // Assignments and wrappers.
        "FOO=1 cat a.rs",
        "sudo cat a.rs",
        "command cat a.rs",
        // Flags and several files.
        "cat -n a.rs",
        "cat a.rs b.rs",
        "cat",
        "head -c 100 f",
        "head -n -5 f",
        "head -n 0 f",
        "head -0 f",
        "head -n x f",
        "tail f",
        "tail -n 5 f",
        "tail -n +0 f",
        "tail -f f",
        "tail -n +5 -q f",
        // Any other sed.
        "sed -n -e '1p' f",
        "sed -i 's/a/b/' f",
        "sed -n '1,+5p' f",
        "sed -n '/x/p' f",
        "sed -n '5,2p' f",
        "sed -n '1p;3p' f",
        "sed -n 'p' f",
        "sed '1,5p' f",
        "sed -n '1,5d' f",
        "sed -n '1,5p' f g",
        // File words a shell would change or take for an option.
        "cat *.rs",
        "cat a?.rs",
        "cat 'a[1].rs'",
        "cat {a,b}.rs",
        "cat $HOME/f",
        "cat `pwd`/f",
        "cat $(pwd)/f",
        "cat ~/f",
        "cat -- f",
        "cat -",
        "cat ''",
        // Other programs.
        "less a.rs",
        "bat a.rs",
        "grep -n x a.rs",
        "catalog a.rs",
    ];
    for command in left {
        assert_eq!(plain_read(command), None, "{command}");
    }
}

#[test]
fn the_lines_read_suggests_are_left_to_the_shell() {
    // What `read` tells the model to run for a file it will not return
    // whole: all pipes, so a rerouted line never sends it back to `read`.
    for command in [
        "head -n 400 big.rs | tail -n 200",
        "grep -n 'fn main' big.rs",
        "sed -n '1,200p' big.rs | head -50",
        "tail -n 50 big.rs",
    ] {
        assert_eq!(plain_read(command), None, "{command}");
    }
}

#[test]
fn find_exec_cat_is_cut_to_the_find() {
    let find = r#"find . -name "bash_guard.rs" -not -path "*/target/*""#;
    let cut = |line: &str| find_exec_cat(line);
    assert_eq!(
        cut(&format!(r"{find} -exec cat {{}} \;")).as_deref(),
        Some(find)
    );
    assert_eq!(
        cut(&format!("{find} -exec cat {{}} +")).as_deref(),
        Some(find)
    );
    assert_eq!(
        cut(&format!("{find} -exec cat '{{}}' ';'")).as_deref(),
        Some(find)
    );
    assert_eq!(
        cut(&format!("{find} -exec cat \"{{}}\" \";\"  ")).as_deref(),
        Some(find)
    );
    assert_eq!(
        cut(r"find src -exec cat {} \;").as_deref(),
        Some("find src")
    );
    assert_eq!(
        cut(r"/usr/bin/find src -type f -exec cat {} \;").as_deref(),
        Some("/usr/bin/find src -type f")
    );
    for refused in [
        // Another writing form, or a second exec.
        r"find . -delete -exec cat {} \;",
        r"find . -exec rm {} \; -exec cat {} \;",
        r"find . -fprint out -exec cat {} \;",
        // Not at the end, or not cat.
        r"find . -exec cat {} \; -print",
        r"find . -exec grep x {} \;",
        r"find . -exec cat -n {} \;",
        r"find . -exec xcat {} \;",
        // Behind or beside anything else.
        r"cd /w && find . -name a -exec cat {} \;",
        r"find . -name a -exec cat {} \; | head",
        r"find . -name a -exec cat {} \; 2>/dev/null",
        r"echo hi; find . -exec cat {} \;",
        r"ls -exec cat {} \;",
        "cat a.rs",
        "find . -name a",
    ] {
        assert_eq!(find_exec_cat(refused), None, "{refused}");
    }
}
