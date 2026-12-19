//! The tests of what was shown: citations, the journal, shell lines and searches.

use super::*;
use capabilities_core::history::{HistoryEvent, JOURNAL_KEEP_LINES};

#[test]
fn a_citation_is_covered_by_the_lines_shown_with_a_little_slack() {
    let mut shown = Shown::default();
    // Session 1ead766d's reads of sandbox.rs, and a `grep -n` hit of
    // plugins/src/hooks.rs at line 28 with a read of 40-120.
    let sandbox = "/ws/capabilities/io/src/sandbox.rs";
    for (from, to) in [
        (1, 100),
        (1112, 1211),
        (100, 320),
        (120, 291),
        (471, 657),
        (692, 760),
        (1162, 1211),
    ] {
        shown.add(sandbox, from, to);
    }
    let hooks = "/ws/capabilities/plugins/src/hooks.rs";
    shown.add(hooks, 28, 28);
    shown.add(hooks, 40, 120);
    assert!(shown.covers(sandbox, 95, 151));
    assert!(shown.covers(sandbox, 1174, 1208));
    assert!(
        !shown.covers(sandbox, 1, 1211),
        "658-691 and 761-1111 were not shown"
    );
    assert!(shown.covers(hooks, 28, 73), "a gap of 11 lines is bridged");
    assert!(shown.covers(hooks, 69, 73));
    assert!(!shown.covers(hooks, 200, 210));
    assert!(!shown.covers("/ws/other.rs", 1, 1));
    // Many hits of one file are joined, and still cover what they did.
    for line in 1..=300 {
        shown.add("/ws/many.rs", line * 2, line * 2);
    }
    assert!(shown.covers("/ws/many.rs", 2, 600));
    assert!(!shown.covers("/ws/many.rs", 700, 700));
    shown.add_whole("/ws/report.md");
    assert!(shown.covers("/ws/report.md", 1, 9999));
    assert_eq!(shown.ranges_text("/ws/report.md"), None);
    // By the end of the path, a whole component at a time.
    assert_eq!(shown.candidates("sandbox.rs"), [sandbox]);
    assert_eq!(shown.candidates("io/src/sandbox.rs"), [sandbox]);
    assert!(shown.candidates("box.rs").is_empty());
}

/// Session 1ead766d was told "the tools showed you only lines 493 of
/// `source.rs`": one line is a line, and the last of several ranges
/// comes after an "and".
#[test]
fn the_lines_shown_are_said_as_a_sentence_says_them() {
    let mut shown = Shown::default();
    shown.add("/ws/one.rs", 493, 493);
    assert_eq!(shown.ranges_text("/ws/one.rs").as_deref(), Some("line 493"));
    shown.add("/ws/two.rs", 1162, 1211);
    shown.add("/ws/two.rs", 1, 100);
    assert_eq!(
        shown.ranges_text("/ws/two.rs").as_deref(),
        Some("lines 1-100 and 1162-1211")
    );
    shown.add("/ws/two.rs", 101, 101);
    shown.add("/ws/two.rs", 300, 300);
    assert_eq!(
        shown.ranges_text("/ws/two.rs").as_deref(),
        Some("lines 1-101, 300 and 1162-1211")
    );
    shown.add("/ws/three.rs", 5, 5);
    shown.add("/ws/three.rs", 9, 9);
    assert_eq!(
        shown.ranges_text("/ws/three.rs").as_deref(),
        Some("lines 5 and 9")
    );
    assert_eq!(shown.ranges_text("/ws/never.rs"), None);
}

#[test]
fn the_journal_gives_the_reads_and_the_writes_and_where_the_rest_looked() {
    let workspace = Path::new("/ws");
    let event = |tool: &str, status: &str| {
        let mut event = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
        event.tool = Some(tool.to_string());
        event.status = Some(status.to_string());
        event
    };
    let read = |path: &str, status: &str, ranges: &[(usize, usize)]| {
        let mut read = event("read", status);
        read.path = Some(path.to_string());
        read.coverage = Some(history::ReadCoverage {
            ranges: ranges.to_vec(),
            total: 529,
        });
        read
    };
    let mut write = event("write", "ok");
    write.path = Some("notes.md".to_string());
    let mut search = event("text_search", "ok");
    search.path = Some("clients/app".to_string());
    let events = vec![
        HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest),
        read("src/source.rs", "ok", &[(200, 270)]),
        read("src/head.rs", "truncated", &[(1, 100), (430, 529)]),
        read("src/gone.rs", "error", &[(1, 10)]),
        write,
        search,
    ];
    let shown = Shown::from_journal(Some(&journal(events)), workspace);
    assert!(shown.covers("/ws/src/source.rs", 200, 270));
    assert!(!shown.covers("/ws/src/source.rs", 400, 420));
    assert!(shown.covers("/ws/src/head.rs", 440, 500));
    assert!(!shown.covers("/ws/src/gone.rs", 1, 10));
    assert!(shown.covers("/ws/notes.md", 1, 999) && shown.was_written("/ws/notes.md"));
    assert!(!shown.was_written("/ws/src/source.rs"));
    assert!(shown.may_have_shown_before("/ws/clients/app/src/review.rs"));
    assert!(!shown.may_have_shown_before("/ws/clients/application.rs"));
    assert!(!shown.may_have_shown_before("/ws/src/source.rs"));

    // A shell line wrote what it names, in the folder its `cd` went to
    // (or the one it left, had the `cd` failed).
    let shown = from_lines(&["cd sub && sed -i 's/a/b/' x.rs"]);
    assert!(shown.was_written("/ws/sub/x.rs"));
    assert!(!shown.was_written("/ws/sub/y.rs"));
    assert!(from_lines(&["git apply fix.patch"]).was_written("/ws/any.rs"));

    // A journal that could not be read, or may have lost its oldest
    // lines, may have held anything: it counts its lines, not the events
    // it could read.
    assert!(Shown::from_journal(None, workspace).may_have_shown_before("/ws/a.rs"));
    let few = |lines| Journal {
        events: vec![read("src/source.rs", "ok", &[(1, 1)])],
        lines,
    };
    let full = Shown::from_journal(Some(&few(JOURNAL_KEEP_LINES)), workspace);
    assert!(full.may_have_shown_before("/ws/a.rs"));
    let short = Shown::from_journal(Some(&few(JOURNAL_KEEP_LINES - 1)), workspace);
    assert!(!short.may_have_shown_before("/ws/a.rs"));
}

/// A search or a `repo_map` given no `path` looked in every folder of the
/// project: after a resume, a file of a source folder it showed is not
/// flagged as never shown.
#[test]
fn a_search_with_no_path_looked_in_every_folder_of_the_project() {
    let mut search = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
    search.tool = Some("text_search".to_string());
    search.status = Some("ok".to_string());
    let events = vec![
        HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest),
        search,
    ];
    let folders = [PathBuf::from("/ws"), PathBuf::from("/other")];
    let shown = Shown::from_journal_in(Some(&journal(events.clone())), &folders);
    assert!(shown.may_have_shown_before("/ws/a.rs"));
    assert!(
        shown.may_have_shown_before("/other/lib/b.rs"),
        "a source's file"
    );
    assert!(!shown.may_have_shown_before("/elsewhere/c.rs"));
    // With the workspace alone, as before, the source is not covered.
    let alone = Shown::from_journal(Some(&journal(events)), Path::new("/ws"));
    assert!(!alone.may_have_shown_before("/other/lib/b.rs"));
}

/// The journal of `events`, one line each.
fn journal(events: Vec<HistoryEvent>) -> Journal {
    Journal {
        lines: events.len(),
        events,
    }
}

/// A shell call of the journal: `bash` ran `command`, with `exit`.
fn shell_call(tool: &str, command: &str, exit: i64) -> HistoryEvent {
    let mut event = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
    event.tool = Some(tool.to_string());
    event.status = Some(if exit == 0 { "ok" } else { "error" }.to_string());
    event.command = Some(command.to_string());
    event.exit_code = Some(exit);
    event
}

/// The record of a journal of one request whose `bash` calls ran
/// `commands`, each with no error, in the workspace `/ws`.
fn from_lines(commands: &[&str]) -> Shown {
    let mut events = vec![HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest)];
    events.extend(
        commands
            .iter()
            .map(|command| shell_call("bash", command, 0)),
    );
    Shown::from_journal(Some(&journal(events)), Path::new("/ws"))
}

#[test]
fn a_shell_line_before_the_resume_may_have_shown_only_what_it_prints() {
    let source = "/ws/src/source.rs";
    // Lines that print no file's text.
    for command in [
        "git status --short",
        "git log --oneline -5 && git branch -a",
        "git add -A && git commit -m 'fix: the thing'",
        "ls -la src && mkdir -p out && cp a.rs out/ && rm -f b.rs",
        "cargo fmt && wc -l src/*.rs && echo done && pwd && which cargo",
        "find . -name '*.rs' | wc -l",
    ] {
        let shown = from_lines(&[command]);
        assert!(!shown.may_have_shown_before(source), "{command}");
    }
    // Lines that print the files they name: those, and only those.
    let shown = from_lines(&["sed -n '1,80p' src/other.rs | nl", "cat README.md"]);
    assert!(shown.may_have_shown_before("/ws/src/other.rs"));
    assert!(shown.may_have_shown_before("/ws/README.md"));
    assert!(!shown.may_have_shown_before(source));
    // A search: the files under what it searched.
    let shown = from_lines(&["grep -rn 'Command::new' clients", "rg -n spawn sdk/agent"]);
    assert!(shown.may_have_shown_before("/ws/clients/app/src/review.rs"));
    assert!(shown.may_have_shown_before("/ws/sdk/agent/src/lib.rs"));
    assert!(!shown.may_have_shown_before(source));
    assert!(from_lines(&["rg -n spawn"]).may_have_shown_before(source));
    // Lines that may print any file: a build, a test run, a diff, a
    // script, a program it does not know.
    for command in [
        "cargo test -p plugins",
        "cargo build 2>&1 | tail -20",
        "git diff HEAD~1",
        "git show HEAD:src/lib.rs",
        "./scripts/check.sh",
        "python3 tools/report.py",
        "cat $FILE",
    ] {
        assert!(
            from_lines(&[command]).may_have_shown_before(source),
            "{command}"
        );
    }
}

#[test]
fn a_search_of_the_root_or_the_workspace_covers_every_file() {
    for command in ["grep -rn needle /", "grep -rn needle .", "rg needle ./"] {
        let shown = from_lines(&[command]);
        assert!(
            shown.may_have_shown_before("/ws/src/source.rs"),
            "{command}"
        );
    }
    let mut shown = Shown::default();
    shown.looked_before.push("/".to_string());
    assert!(shown.may_have_shown_before("/etc/hosts"));
    let mut search = HistoryEvent::new("s", "r", 1, HistoryKind::ToolCompleted);
    search.tool = Some("text_search".to_string());
    search.status = Some("ok".to_string());
    search.path = Some(".".to_string());
    let shown = Shown::from_journal(Some(&journal(vec![search])), Path::new("/ws"));
    assert!(shown.may_have_shown_before("/ws/src/source.rs"));
    assert!(!shown.may_have_shown_before("/elsewhere/source.rs"));
}

#[test]
fn the_shell_folder_of_a_journal_is_followed_only_where_it_is_known() {
    let at_sub = "/ws/sub/x.rs";
    // A `cd` moves the shell for the lines after it.
    assert!(from_lines(&["cd sub", "cat x.rs"]).may_have_shown_before(at_sub));
    assert!(!from_lines(&["cd sub", "cat x.rs"]).may_have_shown_before("/ws/x.rs"));
    // A new request may be a new process, whose shell starts again in
    // the workspace.
    let events = vec![
        HistoryEvent::new("s", "r", 0, HistoryKind::UserRequest),
        shell_call("bash", "cd sub", 0),
        HistoryEvent::new("s", "r2", 2, HistoryKind::UserRequest),
        shell_call("bash", "cat x.rs", 0),
    ];
    let shown = Shown::from_journal(Some(&journal(events)), Path::new("/ws"));
    assert!(shown.may_have_shown_before(at_sub) && shown.may_have_shown_before("/ws/x.rs"));
    // A `wait` gives the end of a line that ran before: it read where
    // its `cd` went, but does not move the shell again.
    let waited = vec![
        shell_call("bash", "cd sub && sleep 60 && cat x.rs", 0),
        shell_call("wait", "cd sub && sleep 60 && cat x.rs", 0),
        shell_call("bash", "cat y.rs", 0),
    ];
    let shown = Shown::from_journal(Some(&journal(waited)), Path::new("/ws"));
    assert!(shown.may_have_shown_before(at_sub));
    assert!(shown.may_have_shown_before("/ws/sub/y.rs"));
    assert!(!shown.may_have_shown_before("/ws/sub/sub/y.rs"));
    // After a `cd` to where its letters do not say, a relative path may
    // be any file, on its line too.
    let shown = from_lines(&["cd $TARGET && cat a.rs"]);
    assert!(shown.may_have_shown_before("/ws/src/b.rs"));
    // A `cd` that failed, or in a subshell, may not have moved it.
    let failed = vec![
        shell_call("bash", "cd sub && false", 1),
        shell_call("bash", "cat x.rs", 0),
    ];
    let shown = Shown::from_journal(Some(&journal(failed)), Path::new("/ws"));
    assert!(shown.may_have_shown_before(at_sub) && shown.may_have_shown_before("/ws/x.rs"));
    let shown = from_lines(&["(cd sub && make)", "cat x.rs"]);
    assert!(shown.may_have_shown_before("/ws/x.rs"));
    // A `cd` to where its letters do not say leaves a relative path
    // anywhere; an absolute one is still where it says.
    let shown = from_lines(&["cd $TARGET", "cat /ws/src/a.rs"]);
    assert!(shown.may_have_shown_before("/ws/src/a.rs"));
    assert!(!shown.may_have_shown_before("/ws/src/b.rs"));
    assert!(from_lines(&["cd $TARGET", "cat a.rs"]).may_have_shown_before("/ws/src/b.rs"));
    assert!(!from_lines(&["cd -", "git status"]).may_have_shown_before("/ws/src/b.rs"));
    assert!(from_lines(&["cd ~", "echo hi > x"]).was_written("/ws/src/b.rs"));
    // A shell that may be in more folders than it keeps is in none known.
    let many: Vec<String> = (0..=MAX_SHELL_FOLDERS)
        .map(|n| format!("(cd d{n} && make)"))
        .collect();
    let mut lines: Vec<&str> = many.iter().map(String::as_str).collect();
    lines.push("cat a.rs");
    assert!(from_lines(&lines).may_have_shown_before("/ws/src/b.rs"));
}

#[test]
fn the_places_a_search_or_a_compiler_printed_are_read() {
    let out = "sdk/config/src/schema/tests.rs:110:    let cfg: Config = serde_yaml::from_str(yaml).expect(\"nested\");\n\
                   error[E0425]: cannot find value\n  --> src/main.rs:3:5\n\
                   ===== CONFIG SDK =====\nnot a place: 12\nhttp://host:80/x";
    assert_eq!(
        places(out),
        [
            ("sdk/config/src/schema/tests.rs".to_string(), 110),
            ("src/main.rs".to_string(), 3)
        ]
    );
}

#[test]
fn a_file_printed_by_cat_sed_or_head_is_shown() {
    assert_eq!(
        printed_file("cat src/a.rs"),
        Some(("src/a.rs".into(), None))
    );
    assert_eq!(
        printed_file("cd /ws && sed -n '10,40p' src/a.rs"),
        Some(("src/a.rs".into(), Some((10, 40))))
    );
    assert_eq!(
        printed_file("head -n 30 src/a.rs"),
        Some(("src/a.rs".into(), Some((1, 30))))
    );
    assert_eq!(
        printed_file("head -30 a.rs"),
        Some(("a.rs".into(), Some((1, 30))))
    );
    for command in [
        "cat a.rs b.rs",
        "cat a.rs | grep x",
        "sed -i 's/a/b/' a.rs",
        "cat a.rs > b.rs",
        "head -c 10 a.rs",
        "ls",
    ] {
        assert_eq!(printed_file(command), None, "{command}");
    }
}

#[test]
fn a_search_of_one_file_with_numbers_prints_its_lines() {
    for (command, file) in [
        ("grep -n 'fn connect' src/egress.rs", "src/egress.rs"),
        ("rg -n connect a.rs | head -5", "a.rs"),
        ("LANG=C grep -n -F x a.rs | grep -v test | tail -3", "a.rs"),
        // BSD and macOS grep: one operand, so no file name even with `-r`.
        ("grep -rn plugins src/a.rs", "src/a.rs"),
        // A folder too: the caller keeps only a file.
        ("grep -rn x src", "src"),
    ] {
        assert_eq!(
            numbered_search_file(command).as_deref(),
            Some(file),
            "{command}"
        );
    }
    for command in [
        "grep -n x a.rs b.rs",
        "grep -c x a.rs",
        "grep x a.rs",
        "grep -n x a.rs | sort | uniq -c",
        "grep -n x a.rs | grep -n y",
        "cd sub && grep -n x a.rs",
        "cat a.rs | grep -n x",
        "grep -n x a.rs > hits.txt",
    ] {
        assert_eq!(numbered_search_file(command), None, "{command}");
    }
    assert_eq!(
        numbered_lines(
            "12:    let a = 1;\n13-context\nsrc/a.rs:4:x\n0:no\n 7:indented",
            "src/a.rs"
        ),
        vec![12]
    );
    // GNU grep names the one file it searched with `-r`: a file called `12`
    // prints `12:5:text`, a line of it and not line 12.
    assert_eq!(
        numbered_lines("12:5:text\n12:9:more", "12"),
        Vec::<usize>::new()
    );
    assert_eq!(numbered_lines("5:12:text", "12"), vec![5]);
    assert_eq!(
        repo_map_places("src/a.rs: Foo:3, Bar::baz:40\nb.rs: main:1"),
        vec![
            ("src/a.rs".to_string(), 3),
            ("src/a.rs".to_string(), 40),
            ("b.rs".to_string(), 1)
        ]
    );
}

#[test]
fn a_numbered_print_of_one_file_shows_its_lines() {
    for (command, file) in [
        ("cat -n src/a.rs | sed -n '17,28p'", "src/a.rs"),
        ("nl -ba -p a.rs | head -40", "a.rs"),
        ("nl -p -ba a.rs", "a.rs"),
        ("cat -n a.rs", "a.rs"),
        ("cat -n a.rs | grep -v test | tail -3", "a.rs"),
    ] {
        assert_eq!(
            numbered_print_file(command).as_deref(),
            Some(file),
            "{command}"
        );
        assert_eq!(
            numbered_file_lines(command, "     3\tx").map(|(found, _)| found),
            Some(file.to_string()),
            "{command}"
        );
    }
    for command in [
        // `nl` starts counting again at a page delimiter without `-p`.
        "nl -ba a.rs | head -40",
        "nl a.rs",
        "cat a.rs",
        "cat -n a.rs b.rs",
        "nl a.rs",
        "cat -n a.rs | sort",
        "cat -n a.rs | grep -n x",
        "cat -n a.rs | sed 's/a/b/'",
        "cat -n a.rs > b.txt",
        "cat a.rs | cat -n",
        "cat -n a.rs && cat -n b.rs",
    ] {
        assert_eq!(numbered_print_file(command), None, "{command}");
    }
    assert_eq!(
        tab_numbered_lines("     3\tlet a = 1;\n    14\t\n12:no tab\n0\tzero\n\tno number\nx\t1"),
        vec![3, 14]
    );
    assert_eq!(
        numbered_file_lines("grep -n x a.rs", "12:    x"),
        Some(("a.rs".to_string(), vec![12]))
    );
}
