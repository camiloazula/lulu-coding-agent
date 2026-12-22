//! The shell line's tests: words, pipelines, redirects, writes, scratch and commands.

use std::path::{Path, PathBuf};

use super::{
    shell_line_redirects_to_file, shell_line_words, sole_plain_command, ShellLine, ShellScope,
};

mod tokens;

/// [`super::shell_line_writes_file`] with no workspace known.
fn shell_line_writes_file(line: &str) -> bool {
    super::shell_line_writes_file(line, ShellScope::NONE)
}

/// `path` as a bash line spells it: `\` is an escape there.
fn in_line(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// The raw words keep the quotes and escapes of the line, one for each
/// word of `commands`, so a stage can be run again from them.
#[test]
fn raw_words_keep_the_spelling_of_the_line() {
    let line = ShellLine::parse(
        "grep -E 'eval(' -rn \"a b\" c\\ d 2>/dev/null | head -3\necho \"x\" > out.txt",
    );
    assert_eq!(
        line.commands[0],
        ["grep", "-E", "eval(", "-rn", "a b", "c d"]
    );
    assert_eq!(
        line.raw_commands[0],
        ["grep", "-E", "'eval('", "-rn", "\"a b\"", "c\\ d"]
    );
    assert_eq!(line.raw_commands[1], ["head", "-3"]);
    assert_eq!(line.raw_commands[2], ["echo", "\"x\""]);
    assert_eq!(line.commands.len(), line.raw_commands.len());
    for (words, raw) in line.commands.iter().zip(&line.raw_commands) {
        assert_eq!(words.len(), raw.len());
    }
    // A heredoc's delimiter and a redirect's target are words of the
    // tokens too: the ones after them stay in step.
    let line = ShellLine::parse("cat <<'EOF' > f.txt\nbody\nEOF\ngrep -F 'a(' .");
    assert_eq!(
        line.raw_commands.last().unwrap(),
        &["grep", "-F", "'a('", "."]
    );
    // An unclosed quote is read as far as it goes, and a `$(( ))` word
    // is whole.
    let line = ShellLine::parse("echo $((1 + 2)) 'open");
    assert_eq!(line.raw_commands[0], ["echo", "$((1 + 2))", "'open"]);
    // The raw pipelines are the pipelines of the raw words.
    let line = ShellLine::parse("grep 'a b' . | head; ls");
    let raw = line.raw_pipelines().expect("pipelines");
    assert_eq!(raw.len(), 2);
    assert_eq!(raw[0][0], ["grep", "'a b'", "."]);
    assert_eq!(raw[1][0], ["ls"]);
    assert!(ShellLine::parse("echo $(date)").raw_pipelines().is_none());
}

/// The commands a pipe joins are one pipeline; any other separator ends
/// it, and a line with a group or a substitution has none to tell.
#[test]
fn pipelines_are_the_commands_a_pipe_joins() {
    let programs = |line: &str| {
        ShellLine::parse(line).pipelines().map(|pipelines| {
            pipelines
                .iter()
                .map(|pipeline| {
                    pipeline
                        .iter()
                        .map(|words| words[0].clone())
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(
        programs("cd x\necho '=== a ==='\ngrep -rn a . 2>/dev/null | grep -v t | head -20"),
        Some(vec!["cd".into(), "echo".into(), "grep|grep|head".into()])
    );
    assert_eq!(
        programs("a | b && c || d; e |& f &"),
        Some(vec!["a|b".into(), "c".into(), "d".into(), "e|f".into()])
    );
    assert_eq!(programs("a |\n b"), Some(vec!["a|b".into()]));
    assert_eq!(programs("(a | b); c"), None);
    assert_eq!(programs("a $(b) | c"), None);
}

#[test]
fn programs_are_the_commands_without_their_assignments() {
    let line = ShellLine::parse("cd src && LANG=C grep -rn x . | sort; A=1");
    assert_eq!(
        line.programs(),
        vec![
            ("cd", vec!["src"]),
            ("grep", vec!["-rn", "x", "."]),
            ("sort", vec![]),
        ]
    );
}

#[test]
fn a_redirect_from_a_file_is_an_input() {
    let inputs = |line: &str| ShellLine::parse(line).input_files().to_vec();
    assert_eq!(inputs("cat < src/a.rs"), ["src/a.rs"]);
    assert_eq!(inputs("head -80 <src/a.rs | nl"), ["src/a.rs"]);
    assert_eq!(inputs("jq . < cfg.json > out.json"), ["cfg.json"]);
    assert_eq!(inputs("sort 0<a.rs"), ["a.rs"]);
    assert_eq!(inputs("cat <&3 <&- <&file.txt"), ["file.txt"]);
    // Its target is no argument of the command.
    assert_eq!(ShellLine::parse("cat < a.rs").commands, [["cat"]]);
    for line in [
        "cat << 'EOF'\nbody\nEOF",
        "grep x <<< 'a x'",
        "cat < /dev/null",
        "cat a.rs",
    ] {
        assert!(inputs(line).is_empty(), "{line}");
    }
    // Read and write at once, and a process substitution: not modelled.
    assert!(ShellLine::parse("cat <> a.rs").unmodelled);
    assert!(ShellLine::parse("diff <(sort a) b").unmodelled);
}

#[test]
fn a_redirect_to_a_file_is_a_write() {
    for line in [
        "echo x > f",
        "echo x >f",
        "echo x >> f",
        "echo x >| f",
        "ls &> out.txt",
        "ls &>> out.txt",
        "ls 2> err.log",
        "ls 1>out",
        "ls >&out.txt",
        "cat > f << 'EOF'\nbody\nEOF",
        "cat a b > \"c d\"",
        "cat a >$OUT",
        "cd src && ls; echo done > log",
        "ls | tee out.txt",
        "ls | tee -a out.txt",
        "ls | /usr/bin/tee out.txt",
        "ls | sudo tee out.txt",
        "ls\necho hi > f",
        "ls > ../escape",
        "ls > /tmp/../etc/x",
        "ls > /etc/x",
        "ls > tmp/x",
    ] {
        assert!(shell_line_writes_file(line), "{line}");
    }
}

#[test]
fn what_is_not_a_write_is_not() {
    for line in [
        "",
        "ls",
        "cat f | wc -l",
        "ls 2>&1",
        "ls >&2",
        "ls 2>&1 | head",
        "ls > /dev/null",
        "ls >/dev/null 2>&1",
        "ls 2>/dev/null",
        "ls &>/dev/null",
        "ls >& /dev/null",
        "ls > /dev/stderr",
        "ls > /dev/stdout",
        "ls > /dev/tty",
        "ls 2> /dev/fd/2",
        "cat < f",
        "cat <<< hello",
        "grep '>' f",
        "grep \">\" f",
        "grep -n \"a > b\" f",
        "echo \\> f",
        "ls # > f",
        "ls | tee",
        "ls | tee -a",
        "ls | tee /dev/null",
        "echo tee > /dev/null",
        "grep tee f",
        "ls tee",
        "[[ a > b ]]",
        "[[ 3 -gt 2 && a < b ]] && ls",
        // A descriptor moved, and devices.
        "ls 2>&1-",
        "ls >&2-",
        "ls > /dev/stdin",
        "ls > /dev/zero",
        "ls > /dev/random",
        "ls > /dev/urandom",
    ] {
        assert!(!shell_line_writes_file(line), "{line}");
    }
}

/// A `[[ … ]]` compares with `<` and `>` wherever a command may start: after
/// `if`, `while`, `until`, `do`, `then`, `else`, `elif`, `!` and `{` too,
/// not only at the start of a line.
#[test]
fn a_test_after_a_keyword_compares() {
    for line in [
        "if [[ $a > $b ]]; then echo bigger; fi",
        "if [[ $a > $b ]]\nthen\n  ls\nfi",
        "while [[ $a < $b ]]; do ls; done",
        "until [[ $a > $b ]]; do ls; done",
        "for f in a b; do [[ $f > a ]] && ls; done",
        "if ls; then [[ a > b ]]; else [[ c > d ]]; fi",
        "if ls; then :; elif [[ a > b ]]; then :; fi",
        "if ! [[ a > b ]]; then ls; fi",
        "{ [[ a > b ]]; }",
        "ls && if [[ a > b ]]; then ls; fi",
    ] {
        assert!(!shell_line_writes_file(line), "{line}");
        assert!(!shell_line_redirects_to_file(line), "{line}");
    }
    // The test ends at `]]`: a redirect after it writes.
    assert!(shell_line_writes_file("if [[ a > b ]]; then ls > out; fi"));
    // `[[` that is no command (an argument) is no test: its `>` redirects.
    assert!(shell_line_writes_file("echo if [[ a > b ]]"));
    assert!(shell_line_writes_file("ls [[ a > b ]]"));
    // A comparison that is read as one is still one command's words.
    assert_eq!(
        ShellLine::parse("if [[ $a > $b ]]; then ls; fi").commands,
        [
            vec!["if", "[[", "$a", ">", "$b", "]]"],
            vec!["then", "ls"],
            vec!["fi"]
        ]
    );
}

/// A descriptor moved (`2>&1-`) is no file, and `>&file` still is one.
#[test]
fn a_descriptor_move_is_not_a_file() {
    assert!(!shell_line_redirects_to_file("ls 2>&1-"));
    assert!(!shell_line_redirects_to_file("ls 1>&2-"));
    assert!(shell_line_redirects_to_file("ls >&out-"));
    assert!(shell_line_redirects_to_file("ls >&1x"));
}

/// A scratch folder is no workspace: a line whose only files are there
/// writes none outside it, though it still redirects to a file.
#[test]
fn scratch_folders_are_not_the_workspace() {
    let temp = std::env::temp_dir().join("lulu-scratch-check");
    let in_temp = format!("grep -rn foo . > {}", in_line(&temp));
    for line in [
        "grep -rn foo . > /tmp/g.txt && cat /tmp/g.txt",
        "ls > /tmp/x",
        "cat a.rs | tee /tmp/copy",
        "ls > /var/tmp/x",
        "ls > /private/tmp/x",
        "ls > /private/var/tmp/x",
        "ls >> /tmp/deep/er/x",
        in_temp.as_str(),
    ] {
        assert!(!shell_line_writes_file(line), "{line}");
        assert!(shell_line_redirects_to_file(line), "{line}");
    }
    // A device is neither.
    assert!(!shell_line_redirects_to_file("ls > /dev/null 2>&1"));
    // The folder itself, a sibling that only starts the same, a path that
    // climbs out, a relative one and a variable are the workspace's.
    for line in [
        "ls > /tmp",
        "ls > /tmpfile",
        "ls > /tmp/../x",
        "ls > ./tmp/x",
        "ls > $TMPDIR/x",
    ] {
        assert!(shell_line_writes_file(line), "{line}");
    }
    // One scratch file and one real one: the real one decides.
    assert!(shell_line_writes_file("ls > /tmp/x && ls > out"));
}

/// A target inside the workspace is never scratch, whatever folder the
/// workspace lives in, and in whichever spelling (`/tmp` is `/private/tmp`
/// and `/var/folders/…` is `/private/var/folders/…` on macOS). A relative
/// target is under the shell's folder when it is known; with none, or
/// after a `cd` in the line, it is a real file.
#[test]
fn a_target_inside_the_workspace_is_never_scratch() {
    let dir = tempfile::tempdir().unwrap();
    // The workspace lives in the temp folder: scratch by place.
    let given: PathBuf = dir.path().to_path_buf();
    let canonical = dunce::canonicalize(&given).unwrap();
    let sibling = tempfile::tempdir().unwrap();
    for root in [&given, &canonical] {
        let roots = [root.clone()];
        let scope = ShellScope {
            roots: &roots,
            cwd: Some(root.as_path()),
        };
        for spelled in [&given, &canonical] {
            let inside = format!("cat > {}/main.c << 'EOF'\nint x;\nEOF", in_line(spelled));
            assert!(super::shell_line_writes_file(&inside, scope), "{inside}");
            // A file not yet there, in a folder not yet there.
            let deep = format!("ls > {}/new/dir/x", in_line(spelled));
            assert!(super::shell_line_writes_file(&deep, scope), "{deep}");
            // The root itself is not a file to write, nor scratch.
            assert!(super::shell_line_writes_file(
                &format!("ls > {}", in_line(spelled)),
                scope
            ));
        }
        // Another folder of the temp folder is scratch still.
        let elsewhere = format!("ls > {}/x", in_line(sibling.path()));
        assert!(
            !super::shell_line_writes_file(&elsewhere, scope),
            "{elsewhere}"
        );
        // A relative target is under the shell's folder, which is inside.
        assert!(super::shell_line_writes_file("ls > main.c", scope));
        // With no folder known, or after a `cd`, a relative file is real.
        let blind = ShellScope {
            roots: &roots,
            cwd: None,
        };
        assert!(super::shell_line_writes_file("ls > main.c", blind));
        assert!(super::shell_line_writes_file(
            "cd /tmp && ls > main.c",
            scope
        ));
    }
    // With no workspace known, nothing is inside it: the same line is
    // scratch, which is why callers pass the roots.
    let inside = format!("ls > {}/main.c", in_line(&given));
    assert!(!super::shell_line_writes_file(&inside, ShellScope::NONE));
    // A shell in a scratch folder that is not the workspace: a relative
    // target is scratch.
    let outside = ShellScope {
        roots: &[PathBuf::from("/work/app")],
        cwd: Some(sibling.path()),
    };
    assert!(!super::shell_line_writes_file("ls > out.txt", outside));
    assert!(super::shell_line_writes_file(
        "ls > /work/app/out.txt",
        outside
    ));
}

// Git Bash's `/tmp` is the temp folder: only Windows has two names for it.
#[cfg(windows)]
#[test]
fn a_workspace_in_the_temp_folder_is_no_scratch_as_git_bashs_tmp() {
    let dir = tempfile::tempdir().unwrap();
    let roots = [dir.path().to_path_buf()];
    let scope = ShellScope {
        roots: &roots,
        cwd: Some(dir.path()),
    };
    let name = dir.path().file_name().unwrap().to_str().unwrap();
    let inside = format!("ls > /tmp/{name}/main.c");
    assert!(super::shell_line_writes_file(&inside, scope), "{inside}");
    assert!(!super::shell_line_writes_file(
        "ls > /tmp/lulu-elsewhere/x",
        scope
    ));
}

// A share is not looked at before the call is asked. `\\.\C:\…` is the temp
// folder by its device spelling: asking the disk about it would find it
// scratch.
#[cfg(windows)]
#[test]
fn a_share_or_a_device_is_not_looked_at() {
    let temp = std::env::temp_dir()
        .display()
        .to_string()
        .replace('\\', "/");
    let device = format!("ls > //./{}/lulu-x", temp.trim_end_matches('/'));
    assert!(shell_line_writes_file(&device), "{device}");
}

/// A heredoc's body is text for the program, never scanned: a `>` or a
/// `tee` in it writes nothing. What follows it is read again.
#[test]
fn a_heredoc_body_is_not_scanned() {
    assert!(!shell_line_writes_file(
        "cat << EOF\nx > y\nls | tee out\nEOF"
    ));
    assert!(!shell_line_writes_file("cat <<'EOF'\n> f\nEOF\nls"));
    assert!(!shell_line_writes_file("cat <<-EOF\n\tx > y\n\tEOF\nls"));
    assert!(shell_line_writes_file("cat <<EOF\nbody\nEOF\necho > f"));
    // Two heredocs on one line, each with its own delimiter.
    assert!(!shell_line_writes_file("cat <<A <<B\n> a\nA\n> b\nB\nls"));
    // A heredoc with no delimiter line reads to the end.
    assert!(!shell_line_writes_file("cat <<EOF\n> f\n"));
}

/// What the review found a shell would run and the tokenizer hid.
#[test]
fn what_hid_a_write_is_found() {
    // `<<` in arithmetic is a shift, not a heredoc that swallows the rest.
    assert!(shell_line_writes_file("ls $((1<<2))\necho x > f"));
    assert!(shell_line_writes_file("(( x = 1<<2 ))\necho x > f"));
    // A quote escaped inside `$'…'` does not end it.
    assert!(shell_line_writes_file("grep $'it\\'s' f > out"));
    assert!(ShellLine::parse("grep $'it\\'s' f").unmodelled);
    // A command substitution in double quotes is not modelled.
    for line in [
        "cat \"$(ls > /tmp/x)\"",
        "cat \"`ls`\"",
        "cat `ls`",
        "ls $(pwd)",
        "ls $((1+1))",
        "(( 1 ))",
        "cat <> f",
        "ls > >(tee x)",
        "f() { rm x; }",
        "ls >",
    ] {
        assert!(ShellLine::parse(line).unmodelled, "{line}");
    }
    // Nor is anything else.
    for line in ["ls -la", "cat 'a $(b)'", "grep \"a\\$(b)\" f", "ls | head"] {
        assert!(!ShellLine::parse(line).unmodelled, "{line}");
    }
}

#[test]
fn an_ampersand_that_backgrounds_is_told_from_the_ones_that_do_not() {
    let backgrounds = |line: &str| ShellLine::parse(line).backgrounds;
    for line in [
        "sleep 30 &",
        "sleep 30 > run.log 2>&1 &",
        "(sleep 30 &) ; echo started",
        "make & echo started",
        "echo a &\necho b",
    ] {
        assert!(backgrounds(line), "{line}");
    }
    for line in [
        "cargo test 2>&1 | tail -n 5",
        "make && echo done",
        "make &> out.log",
        "make > out.log 2>&1",
        "echo '&' \"a & b\" # &",
        "cat <<'EOF'\nsleep 30 &\nEOF",
        "wget \"http://x/?a=1&b=2\"",
        "echo a\\&b",
    ] {
        assert!(!backgrounds(line), "{line}");
    }
}

#[test]
fn a_line_is_taken_apart_into_commands() {
    let line = ShellLine::parse("cd src && cat a b > out; ls | wc -l\nfoo=1 pwd");
    assert_eq!(
        line.commands,
        [
            vec!["cd", "src"],
            vec!["cat", "a", "b"],
            vec!["ls"],
            vec!["wc", "-l"],
            vec!["foo=1", "pwd"],
        ]
    );
}

#[test]
fn a_sole_plain_command_is_one_command_with_no_operator() {
    let words = |line: &str| sole_plain_command(line);
    assert_eq!(
        words("sed -n '1,5p' \"a b.rs\""),
        Some(vec![
            "sed".into(),
            "-n".into(),
            "1,5p".into(),
            "a b.rs".into()
        ])
    );
    for line in [
        "",
        "   ",
        "cat a 2>/dev/null",
        "cat a > b",
        "cat < a",
        "cat a | head",
        "cat a && cat b",
        "cat a; ls",
        "cat a &",
        "cat a\ncat b",
        "(cat a)",
        "cat $(pwd)/a",
        "cat `pwd`/a",
    ] {
        assert_eq!(words(line), None, "{line:?}");
    }
}

#[test]
fn a_word_carries_its_quotes_off() {
    assert_eq!(
        shell_line_words("cat 'a b' \"c\\\"d\" e\\ f > out"),
        ["cat", "a b", "c\"d", "e f", "out"]
    );
    assert_eq!(
        shell_line_words("head -n 400 '/ws/it'\\''s.log' | tail -n 200"),
        ["head", "-n", "400", "/ws/it's.log", "tail", "-n", "200"]
    );
    assert_eq!(shell_line_words("cat a # b"), ["cat", "a"]);
    assert_eq!(shell_line_words("echo a#b"), ["echo", "a#b"]);
    // The body of a heredoc is not among the words, its delimiter is.
    assert_eq!(
        shell_line_words("cat <<EOF\nbody words\nEOF\nls"),
        ["cat", "EOF", "ls"]
    );
    assert_eq!(shell_line_words("a\\\nb"), ["ab"]);
    assert_eq!(shell_line_words("echo ''"), ["echo", ""]);
}

#[test]
fn a_descriptor_in_front_of_a_redirect_is_not_a_word() {
    assert_eq!(shell_line_words("ls 2> e"), ["ls", "e"]);
    assert_eq!(shell_line_words("ls 2>&1"), ["ls", "1"]);
    // Quoted, it is an argument.
    assert_eq!(shell_line_words("ls '2' > e"), ["ls", "2", "e"]);
    assert_eq!(shell_line_words("ls 12> e"), ["ls", "e"]);
    assert_eq!(shell_line_words("ls 12 > e"), ["ls", "12", "e"]);
}

#[test]
fn a_commands_redirects_say_whether_its_stderr_is_sent_away() {
    let away = |line: &str| ShellLine::parse(line).stderr_away;
    assert_eq!(away("grep a . 2>/dev/null | head"), [true, false]);
    assert_eq!(away("grep a . > /dev/null 2>&1"), [true]);
    assert_eq!(away("grep a . &>/dev/null"), [true]);
    assert_eq!(away("grep a . 2>err.txt"), [true]);
    assert_eq!(away("grep a . 2>&-"), [true]);
    // Kept: nothing, stdout only, or stderr put back on a stdout that is
    // not away (in either order).
    assert_eq!(away("grep a . >/dev/null"), [false]);
    assert_eq!(away("grep a . 2>&1 | head"), [false, false]);
    assert_eq!(away("grep a . 2>&1 >/dev/null"), [false]);
    assert_eq!(away("grep a . |& head"), [false, false]);
    // `>&-` and `>&1` on stdout leave an away stderr away; the standard
    // streams by name are no files; `|&` puts stderr in the pipe.
    assert_eq!(away("grep a . 2>/dev/null >&-"), [true]);
    assert_eq!(away("grep a . 2>/dev/null >&1"), [true]);
    assert_eq!(away("grep a . 2>/dev/stderr"), [false]);
    assert_eq!(away("grep a . >/dev/stdout"), [false]);
    assert_eq!(away("grep a . 2>/dev/stdout"), [false]);
    assert_eq!(away("grep a . >/dev/null 2>/dev/stdout"), [true]);
    assert_eq!(away("grep a . 2>/dev/null |& head"), [false, false]);
    // A `2` that is an argument is no descriptor.
    assert_eq!(away("echo 2 >/dev/null"), [false]);
}

#[test]
fn each_pipeline_knows_what_joins_it_to_the_next() {
    let line = ShellLine::parse("cd r && grep a x | head; grep b y || echo no\nls");
    assert_eq!(line.pipeline_ends(), Some(vec!["&&", ";", "||", "\n", ""]));
    let line = ShellLine::parse("grep a x 2>/dev/null | head && ls");
    assert_eq!(line.pipeline_ends(), Some(vec!["&&", ""]));
    assert_eq!(
        line.pipeline_stderr_away(),
        Some(vec![&[true, false][..], &[false][..]])
    );
    assert_eq!(ShellLine::parse("(grep a x) && ls").pipeline_ends(), None);
}
