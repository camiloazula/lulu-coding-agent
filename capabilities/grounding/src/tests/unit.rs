use super::unread_spill::{spill_layout, spill_workspace};
use super::*;
use crate::ledger::extract_target;
use crate::rules::unread_spill::{MAX_QUOTED_SPANS, MIN_QUOTED_SPAN_CHARS};
use serde_json::json;

#[test]
fn verbatim_spans_extracts_code_shapes_only() {
    let long_inline = "an_inline_span_long_enough_to_matter_0123456789";
    let text = format!(
        "Prose only. `short` and `{long_inline}` plus a block:\n\
             ```rust\nlet block_body_is_long_enough_to_be_a_span = 42;\n```\n\
             trailing prose."
    );
    let spans = verbatim_spans(&text);
    assert_eq!(spans.len(), 2, "{spans:?}");
    assert!(spans[0].contains("block_body_is_long_enough"));
    assert_eq!(spans[1], long_inline);
    // Caps at MAX_QUOTED_SPANS.
    let many = format!("`{}` ", "y".repeat(MIN_QUOTED_SPAN_CHARS)).repeat(10);
    assert_eq!(verbatim_spans(&many).len(), MAX_QUOTED_SPANS);
}

#[test]
fn read_excerpt_evidence_keeps_display_and_exact_source_lines() {
    let result = serde_json::json!({
            "code": "truncated",
            "data": {
                "excerpt": "--- first 2 lines ---\n1: alpha\n2: beta: value\n--- (9 lines elided) ---\n12: omega"
            }
        })
        .to_string();
    let evidence = read_excerpt_evidence(&result).unwrap();
    assert_eq!(evidence.len(), 2);
    assert!(evidence[0].contains("--- first 2 lines ---"));
    assert_eq!(evidence[1], "alpha\nbeta: value\nomega");

    let metadata_only = serde_json::json!({
        "code": "truncated",
        "data": { "excerpt": "" }
    })
    .to_string();
    assert!(read_excerpt_evidence(&metadata_only).unwrap().is_empty());
}

#[tokio::test]
async fn manifest_entry_keys_reads_parsed_entries() {
    let (workspace, _rel) = spill_workspace(&"x".repeat(500), 100, 50);
    let keys = manifest_entry_keys(workspace.path(), &spill_layout()).await;
    assert!(keys.contains("record-r11"));
    let bare = tempfile::TempDir::new().unwrap();
    assert!(manifest_entry_keys(bare.path(), &spill_layout())
        .await
        .is_empty());
}

#[test]
fn instructions_state_each_rule_once_in_its_step() {
    use capabilities_core::{Instruction, WorkflowStep};

    let steps = GroundingCapability::new().instructions();
    let text = |step: WorkflowStep| -> String {
        steps
            .iter()
            .filter(|i: &&Instruction| i.step == step)
            .map(|i| i.text.as_str())
            .collect()
    };
    assert!(text(WorkflowStep::Inspect).contains("I did not find X"));
    assert!(text(WorkflowStep::Modify).contains("before you edit it"));
    let report = text(WorkflowStep::Report);
    assert!(report.contains("file:line") && report.contains("tool result from this turn"));
    assert!(text(WorkflowStep::Test).is_empty());
    let all = steps
        .iter()
        .map(|i| i.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(all.matches("before you edit it").count(), 1, "{all}");
}

#[test]
fn extract_target_picks_the_right_field() {
    assert_eq!(
        extract_target(ToolIdentity::parse("read"), &json!({"path": "src/lib.rs"})).as_deref(),
        Some("src/lib.rs")
    );
    assert_eq!(
        extract_target(
            ToolIdentity::parse("bash"),
            &json!({"command": "cargo test"})
        )
        .as_deref(),
        Some("cargo test")
    );
    assert_eq!(extract_target(None, &json!({"query": "x"})), None);
    assert_eq!(
        extract_target(ToolIdentity::parse("read"), &json!({})),
        None
    );
}

#[test]
fn envelope_ok_reads_the_code() {
    assert!(envelope_ok(r#"{"code":"ok"}"#));
    assert!(envelope_ok(r#"{"code":"truncated"}"#));
    assert!(!envelope_ok(r#"{"code":"error","error":"no such file"}"#));
    // The run loop's refusal (a gate denial or dispatch failure) must read
    // as NOT ok.
    assert!(!envelope_ok(
        r#"{"code":"error","error":"denied: read `x` before editing it"}"#
    ));
    assert!(!envelope_ok(
        r#"{"code":"error","error":"some dispatch failure"}"#
    ));
    // A plain-JSON `{"error": ...}` with no `code` is a failure too.
    assert!(!envelope_ok(r#"{"error":"some tool failure"}"#));
    // unparseable / plain-text → never invent a failure
    assert!(envelope_ok("not json"));
}

#[test]
fn parse_bash_extracts_exit_and_diagnostic() {
    let (exit, diag) = parse_bash(
        r#"{"code":"error","data":{"exit":1,"output":"Compiling a\nerror[E0382]: borrow\nnote: x"}}"#,
    );
    assert_eq!(exit, Some(1));
    assert_eq!(
        diag.as_deref(),
        Some("Compiling a\nerror[E0382]: borrow\nnote: x")
    );
    // A long output keeps its end, where the failure and the summary are.
    let long = format!("{}test result: FAILED", "Compiling a\n".repeat(400));
    let result = serde_json::json!({"code": "error", "data": {"exit": 101, "output": long}});
    let (_, diag) = parse_bash(&result.to_string());
    let diag = diag.expect("a diagnostic");
    assert!(
        diag.starts_with('…') && diag.ends_with("test result: FAILED"),
        "{diag}"
    );
    assert!(diag.len() <= MAX_DIAGNOSTIC_LEN + '…'.len_utf8());
    // A failing early stage behind a passing last one is a failed run; the
    // SIGPIPE of `| head` is not.
    let (exit, _) =
        parse_bash(r#"{"code":"ok","data":{"exit":0,"pipe_status":[101,0],"output":"error: x"}}"#);
    assert_eq!(exit, Some(101));
    let (exit, _) =
        parse_bash(r#"{"code":"ok","data":{"exit":0,"pipe_status":[141,0],"output":"y"}}"#);
    assert_eq!(exit, Some(0));
    // No output, no diagnostic.
    let (_, none) = parse_bash(r#"{"code":"ok","data":{"exit":0,"output":""}}"#);
    assert_eq!(none, None);
}

/// Build a `Ledger` the same way `after_tool` does — through `record`, the
/// single writer that maintains the incremental fields `read_paths`/
/// `changed_since_verify`/`last_verify` depend on — rather than a struct
/// literal that would bypass it.
fn ledger_of(obs: Vec<Observation>) -> Ledger {
    let mut ledger = Ledger::default();
    for observation in obs {
        ledger.record(observation);
    }
    ledger
}

#[test]
fn ledger_read_paths_dedupes_skips_errors_and_non_reads() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        read_obs("a.rs", true),
        read_obs("missing.rs", false),
        write_obs("b.rs", true),
        read_obs("c.rs", true),
    ]);
    assert_eq!(ledger.reads.unchanged_reads(), vec!["a.rs", "c.rs"]);
    assert!(ledger.wrote_anything());
}

fn edit_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "edit".into(),
        target: Some(path.into()),
        ok,
        unchanged: false,
        effect: ShellEffect::Nothing,
        hints: Vec::new(),
        exit: None,
        diagnostic: None,
        hits: None,
        shell_hits: Vec::new(),
    }
}

#[test]
fn a_read_file_changed_after_the_read_is_not_unchanged() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        read_obs("b.rs", true),
        edit_obs("a.rs", true),
    ]);
    assert_eq!(ledger.reads.unchanged_reads(), vec!["b.rs"]);
    // The read-before-edit gate is not touched by it: a changed file still
    // counts as read.
    assert!(ledger.reads.is_read("a.rs"));
    assert!(ledger.writes.wrote_path("a.rs"));
}

#[test]
fn a_file_read_again_after_a_change_is_listed_again() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        edit_obs("a.rs", true),
        read_obs("a.rs", true),
    ]);
    assert_eq!(ledger.reads.unchanged_reads(), vec!["a.rs"]);
    // And a later change takes it out again.
    let changed_again = ledger_of(vec![
        read_obs("a.rs", true),
        edit_obs("a.rs", true),
        read_obs("a.rs", true),
        write_obs("a.rs", true),
    ]);
    assert!(changed_again.reads.unchanged_reads().is_empty());
}

#[test]
fn a_failed_change_leaves_the_read_unchanged() {
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        edit_obs("a.rs", false),
        write_obs("a.rs", false),
    ]);
    assert_eq!(ledger.reads.unchanged_reads(), vec!["a.rs"]);
}

/// A write that found the file as it would leave it is no write this turn: the
/// fabricated-change rule still bounces "I changed X" after it, and the read of
/// the file stands.
#[test]
fn an_unchanged_write_is_no_write_and_leaves_the_read_unchanged() {
    let ledger = ledger_of(vec![read_obs("a.rs", true), unchanged_write_obs("a.rs")]);
    assert_eq!(ledger.reads.unchanged_reads(), vec!["a.rs"]);
    assert!(!ledger.wrote_anything());
    assert!(!ledger.writes.wrote_path(&ledger.normalize("a.rs")));
    // A real write after it is one.
    let ledger = ledger_of(vec![
        read_obs("a.rs", true),
        unchanged_write_obs("a.rs"),
        write_obs("a.rs", true),
    ]);
    assert!(ledger.wrote_anything());
    assert!(ledger.reads.unchanged_reads().is_empty());
}

#[test]
fn a_write_of_a_file_never_read_is_not_listed() {
    let ledger = ledger_of(vec![write_obs("new.rs", true), read_obs("a.rs", true)]);
    assert_eq!(ledger.reads.unchanged_reads(), vec!["a.rs"]);
}

#[test]
fn a_change_is_matched_to_the_read_by_the_path_it_names() {
    let mut ledger = Ledger {
        workspace: std::path::PathBuf::from("/w"),
        ..Ledger::default()
    };
    ledger.record(read_obs("src/a.rs", true));
    ledger.record(edit_obs("./src/../src/a.rs", true));
    assert!(ledger.reads.unchanged_reads().is_empty());
}

#[test]
fn last_verify_finds_recent_test_command() {
    let ledger = ledger_of(vec![
        bash_obs("ls", 0, ""),
        bash_obs("cargo test", 1, "FAILED"),
        bash_obs("git status", 0, ""),
    ]);
    let verify = ledger.runs.last_verify().unwrap();
    assert_eq!(verify.target.as_deref(), Some("cargo test"));
    assert_eq!(verify.exit, Some(1));
    // a turn with no build/test command
    let empty = ledger_of(vec![bash_obs("ls -la", 0, "")]);
    assert!(empty.runs.last_verify().is_none());
    // a passing test must NOT be shadowed by a later incidental grep that
    // merely contains the word "test"
    let shadowed = ledger_of(vec![
        bash_obs("cargo test", 0, ""),
        bash_obs("grep -rn test src/", 1, "no matches"),
    ]);
    assert_eq!(
        shadowed
            .runs
            .last_verify()
            .map(|observation| observation.exit),
        Some(Some(0))
    );
}

#[test]
fn claim_detectors_are_tight() {
    assert!(claims_code_change("i edited the file"));
    assert!(claims_code_change(
        "Made the change to runtime.rs".to_lowercase().as_str()
    ));
    assert!(!claims_code_change("you should edit the file"));
    // bare "i created"/"i wrote" must NOT fire on innocent prose
    assert!(!claims_code_change("i created a plan to refactor x"));
    assert!(!claims_code_change("i wrote a brief explanation above"));
    assert!(claims_success("all tests pass now"));
    assert!(!claims_success("this might affect passing arguments"));
    assert!(!claims_success(
        "the function works as expected per the docs"
    ));
}

/// The phrases seen in the trials say it works: each is a claim, and a plain
/// sentence that only looks like one is not.
#[test]
fn the_success_phrases_seen_in_trials_are_claims() {
    for claim in [
        "the implementation is complete.",
        "the implementation is complete and handles edge cases",
        "the task is complete.",
        "all requirements are met",
        "all requirements are met; see the file above",
        "the script passed successfully",
        "everything passed successfully",
    ] {
        assert!(claims_success(claim), "{claim}");
    }
    // A longer word, or a negation, is a different sentence.
    for plain in [
        "the implementation is completely separate from the parser",
        "the implementation is completed by the scheduler",
        "the task is completed once per day",
        "the task is completely unrelated",
        "not all requirements are met by the old code",
        "the old code does not meet all requirements",
        "the migration has not passed successfully yet",
        "it hasn't passed successfully",
        "the task is not complete",
        "this implementation is incomplete",
        "requirements are met in section 2",
        "the implementation completes the task",
    ] {
        assert!(!claims_success(plain), "{plain}");
    }
    // A sentence with a phrase is a claim whatever else it says: the claim is
    // checked against what ran, and `discloses_unverified` is the way out.
    assert!(claims_success("the task is complete once the tests pass"));
    assert!(discloses_unverified("i did not run the tests"));
    assert!(discloses_unverified("this is untested"));
    assert!(!discloses_unverified("the tests ran and passed"));
}

/// The phrases also start at a word boundary, and "never" negates like "not".
#[test]
fn a_claim_phrase_starts_a_word_and_never_negates() {
    for plain in [
        "the subtask is complete",
        "reimplementation is complete",
        "the new reimplementation is complete.",
        "the script bypassed successfully the check",
        "the log was bypassed successfully",
        "it has never passed successfully",
        "never all requirements are met",
        "the migration never passed successfully",
        "the build is not passed successfully",
        "it isn't passed successfully",
        "it isn\u{2019}t passed successfully",
    ] {
        assert!(!claims_success(plain), "{plain}");
    }
    for claim in [
        "the implementation is complete",
        "so, the task is complete",
        "(all requirements are met)",
        "\"passed successfully\"",
        "it passed successfully",
        "the task is complete\nand it works now",
    ] {
        assert!(claims_success(claim), "{claim}");
    }
}

/// A curly apostrophe is a straight one, in a claim and in a disclosure.
#[test]
fn a_curly_apostrophe_is_read_as_a_straight_one() {
    assert!(!claims_success("it hasn\u{2019}t passed successfully"));
    assert!(!claims_success("it isn\u{2019}t passed successfully"));
    assert!(discloses_unverified("i didn\u{2019}t run the tests"));
    assert!(discloses_unverified("i couldn\u{2019}t run it"));
    assert!(discloses_unverified("i haven\u{2019}t verified it"));
    assert!(discloses_unverified("i didn't run the tests"));
}

#[test]
fn the_disclosures_the_bounce_invites_are_all_read() {
    for answer in [
        "i was unable to verify the result",
        "the result is not yet verified",
        "this has not been verified",
        "i did not actually run it",
        "i didn't actually run the build",
        "i could not run the tests here",
        "i couldn't run the tests here",
        "i could not verify it",
    ] {
        assert!(discloses_unverified(answer), "{answer}");
    }
    assert!(!discloses_unverified("i ran the tests and they passed"));
    assert!(!discloses_unverified("it works now"));
}

#[test]
fn a_zero_claim_needs_a_bare_zero() {
    assert!(claims_zero("found 0 matches"));
    assert!(claims_zero("0 hits for needle"));
    assert!(!claims_zero("found 10 matches"));
    assert!(!claims_zero("version 1.0 is out"));
}

#[test]
fn claimed_counts_reads_counts_not_positions() {
    assert_eq!(
        claimed_counts("found 12 matches of needle", "needle", false),
        [12]
    );
    assert_eq!(
        claimed_counts("needle appears 4 times", "needle", false),
        [4]
    );
    assert_eq!(
        claimed_counts("there are 5 `unwrap(` calls", "unwrap(", false),
        [5]
    );
    assert!(claimed_counts("line 12 matches needle", "needle", false).is_empty());
    assert!(claimed_counts("the first 3 hits for needle", "needle", false).is_empty());
    assert!(claimed_counts("needle is in 2 files", "needle", false).is_empty());
    assert!(claimed_counts("needle2 matches", "needle", false).is_empty());
    assert!(claimed_counts("v1.5 matches needle", "needle", false).is_empty());
}

/// A number is a count of matches when a count noun follows it, or the
/// pattern as code, or the pattern and a noun of matches; the pattern as a
/// plain word of prose is a count of things.
#[test]
fn claimed_counts_reads_a_count_of_things_as_no_claim() {
    for sentence in [
        "5 plugins installed",
        "there are 5 plugins",
        "5 unwraps in total",
    ] {
        let pattern = if sentence.contains("unwrap") {
            "unwrap"
        } else {
            "plugins"
        };
        assert!(
            claimed_counts(sentence, pattern, false).is_empty(),
            "{sentence}"
        );
    }
    assert_eq!(
        claimed_counts("5 `plugins` in the file", "plugins", false),
        [5]
    );
    assert_eq!(claimed_counts("7 todo comments", "todo", false), [7]);
    assert_eq!(claimed_counts("5 unwrap matches", "unwrap", false), [5]);
    assert_eq!(
        claimed_counts("344 unwrap( in all", "unwrap(", false),
        [344]
    );
}

/// A sentence speaks of a search when it quotes the pattern as code, the
/// pattern is no plain words, a word of search is in it, or a noun of code
/// follows the pattern.
#[test]
fn a_sentence_speaks_of_a_search_only_in_its_words() {
    for (sentence, pattern) in [
        ("the `plugins` are listed", "plugins"),
        ("it printed \"plugins\" once", "plugins"),
        ("there are 5 unwrap( in all", "unwrap("),
        ("foo_bar is gone", "foo_bar"),
        ("the grep printed 5 matches for plugins", "plugins"),
        ("plugins appears twice", "plugins"),
        ("11 hits", "plugins"),
        ("the search returned 12 results for needle", "needle"),
        ("there are 12 instances of needle", "needle"),
        ("needle is used 12 times", "needle"),
        ("7 todo comments", "todo"),
        ("no todo markers (3 macros)", "todo"),
        ("the todo ) calls", "todo"),
    ] {
        assert!(speaks_of_search(sentence, pattern, false), "{sentence}");
    }
    for (sentence, pattern) in [
        ("this machine has 5 plugins installed", "plugins"),
        ("there are zero plugins enabled", "plugins"),
        ("the plugins folder does not exist", "plugins"),
        ("5 unwraps in total", "unwrap"),
        ("the todo list is empty", "todo"),
    ] {
        assert!(!speaks_of_search(sentence, pattern, false), "{sentence}");
    }
}

/// A pattern written in capitals (`TODO`) is a marker searched for, so what a
/// sentence counts of it is a count of its matches, plural or not; written in
/// lowercase it is a word of prose.
#[test]
fn a_pattern_written_in_capitals_is_code() {
    assert!(is_in_capitals("TODO"));
    assert!(is_in_capitals("FIXME:"));
    assert!(is_in_capitals("XXX"));
    assert!(!is_in_capitals("todo"));
    assert!(!is_in_capitals("Todo"));
    assert!(!is_in_capitals("A"));
    assert!(!is_in_capitals("42"));
    for sentence in [
        "there are zero todos left in the code",
        "the todo list is empty",
    ] {
        assert!(speaks_of_search(sentence, "todo", true), "{sentence}");
        assert!(!speaks_of_search(sentence, "todo", false), "{sentence}");
    }
    assert_eq!(claimed_counts("3 todos", "todo", true), [3]);
    assert_eq!(claimed_counts("12 todo lines", "todo", true), [12]);
    assert_eq!(claimed_counts("3 todo in the code", "todo", true), [3]);
    assert!(claimed_counts("3 todoist tasks", "todo", true).is_empty());
    assert!(claimed_counts("3 todos", "todo", false).is_empty());
    assert_eq!(claimed_counts("12 todo lines", "todo", false), [12]);
}

/// A command holds the runner it runs, word for word at the start of what is
/// left after its wrappers, not the words it mentions.
#[test]
fn a_command_holds_the_runner_it_runs_not_the_words_it_mentions() {
    for (command, hints) in [
        ("cargo test", vec!["cargo test"]),
        ("cargo test --workspace -- --nocapture", vec!["cargo test"]),
        ("cargo build", vec!["cargo build"]),
        (
            "cargo build && cargo test",
            vec!["cargo build", "cargo test"],
        ),
        ("cd app && python3 -m pytest -x", vec!["pytest"]),
        ("python -m pytest tests/", vec!["pytest"]),
        ("python3.11 -m pytest", vec!["pytest"]),
        ("py -m pytest", vec!["pytest"]),
        ("pytest -x", vec!["pytest"]),
        ("uv run pytest", vec!["pytest"]),
        ("poetry run pytest", vec!["pytest"]),
        ("pdm run pytest", vec!["pytest"]),
        ("pipenv run pytest", vec!["pytest"]),
        ("npx vitest", vec!["vitest"]),
        ("env CI=1 cargo test", vec!["cargo test"]),
        ("CI=1 FOO=bar cargo test", vec!["cargo test"]),
        ("sudo make", vec!["make"]),
        ("sudo -E make install", vec!["make"]),
        ("time cargo build", vec!["cargo build"]),
        ("nice make -j4", vec!["make"]),
        ("./node_modules/.bin/jest", vec!["jest"]),
        ("/usr/bin/make", vec!["make"]),
        ("npm run test", vec!["npm run test"]),
        ("npm test", vec!["npm test"]),
        ("go test ./...", vec!["go test"]),
        ("just verify", vec!["just "]),
        ("just", vec!["just "]),
        ("pytest 2>&1 | tail -5", vec!["pytest"]),
    ] {
        assert_eq!(verify_hints(command), hints, "{command}");
        assert!(is_verify_command(command), "{command}");
    }
    // `cargo test` is not `go test`, nor `cargo build` `go build`.
    assert!(!verify_hints("cargo test").contains(&"go test"));
    assert!(!verify_hints("cargo build").contains(&"go build"));
    // Mentioned, not run.
    for command in [
        "grep -rn pytest src",
        "cat Makefile",
        "cat Makefile.bak",
        "cat pytest.ini",
        "ls cargo test",
        "echo \"just a note\"",
        "echo cargo test",
        "pip install pytest-mock",
        "git commit -m 'cargo test passes'",
        "cmake .",
        "python3 setup.py test",
        "python3 -m venv pytest",
        "uv run python main.py",
        "sudo apt install make",
        "sed -i 's/pytest/tox/' ci.yml",
        "",
    ] {
        assert!(verify_hints(command).is_empty(), "{command}");
        assert!(!is_verify_command(command), "{command}");
    }
    // A line the tokenizer cannot model keeps the substring match.
    assert_eq!(
        verify_hints("pytest() { echo FAILED; return 1; }; pytest -x"),
        ["pytest"]
    );
    assert_eq!(verify_hints("echo $(date) && cargo test"), ["cargo test"]);
}

/// What the word-for-word match must still recognise, the wrappers it reads
/// through, and what only mentions a runner.
#[test]
fn the_runners_a_model_runs_are_recognised_through_their_wrappers() {
    for (command, hints) in [
        // The wrapper scripts of the build tools.
        ("./gradlew test", vec!["gradle"]),
        ("./gradlew build", vec!["gradle"]),
        ("./mvnw test", vec!["mvn"]),
        ("gradle build", vec!["gradle"]),
        ("mvn test", vec!["mvn"]),
        // `timeout`, `nohup`, `stdbuf`, `xargs`, with flags and values.
        ("timeout 60 pytest", vec!["pytest"]),
        ("timeout -k 5 300 cargo test", vec!["cargo test"]),
        ("timeout --preserve-status 10 make", vec!["make"]),
        ("nohup make &", vec!["make"]),
        ("stdbuf -oL pytest", vec!["pytest"]),
        ("stdbuf -o L -e0 cargo test", vec!["cargo test"]),
        ("find . -name 'test_*.py' | xargs pytest", vec!["pytest"]),
        ("xargs -n1 -P4 pytest", vec!["pytest"]),
        ("xargs -0 -r -I {} cargo test", vec!["cargo test"]),
        // The package managers' own wrappers.
        ("npm exec jest", vec!["jest"]),
        ("npm exec -- jest", vec!["jest"]),
        ("pnpm exec vitest", vec!["vitest"]),
        ("yarn exec jest", vec!["jest"]),
        ("yarn run jest", vec!["jest"]),
        ("pnpm run vitest", vec!["vitest"]),
        ("bunx vitest", vec!["vitest"]),
        ("yarn jest", vec!["jest"]),
        ("pnpm vitest", vec!["vitest"]),
        ("npx jest", vec!["jest"]),
        ("npx vitest run", vec!["vitest"]),
        ("npx -y jest", vec!["jest"]),
        // `sudo`, `nice` and `env` flags that take a value.
        ("sudo -u bob make", vec!["make"]),
        ("sudo -g g make", vec!["make"]),
        ("sudo -ubob make", vec!["make"]),
        ("sudo -E -H make", vec!["make"]),
        ("nice -n 5 make", vec!["make"]),
        ("nice -5 make", vec!["make"]),
        ("env -u NAME make", vec!["make"]),
        ("env -i CI=1 make", vec!["make"]),
        // A shell run on a string reads the string as a line.
        ("bash -c \"cargo test\"", vec!["cargo test"]),
        ("sh -c 'pytest -x'", vec!["pytest"]),
        ("zsh -c make", vec!["make"]),
        ("bash -lc 'cd app && cargo build'", vec!["cargo build"]),
        ("sudo bash -c 'make'", vec!["make"]),
        // A script of a package manager that is a check.
        ("npm run test:unit", vec!["npm run test"]),
        ("npm run build:prod", vec!["npm run build"]),
        ("npm run test -- --watch", vec!["npm run test"]),
        ("yarn test:unit", vec!["yarn test"]),
        ("yarn build:prod", vec!["yarn build"]),
        ("yarn run test", vec!["yarn test"]),
        ("yarn run build:ci", vec!["yarn build"]),
        ("pnpm test:e2e", vec!["pnpm test"]),
        ("pnpm build", vec!["pnpm build"]),
        ("pnpm run test", vec!["pnpm test"]),
        ("pnpm run build:prod", vec!["pnpm build"]),
        // Runners that were never recognised.
        ("python -m unittest", vec!["unittest"]),
        ("python3 -m unittest discover -s tests", vec!["unittest"]),
        ("dotnet test", vec!["dotnet test"]),
        ("dotnet build -c Release", vec!["dotnet build"]),
        // What stays recognised.
        ("cargo test -p x", vec!["cargo test"]),
        ("cargo nextest run", vec!["cargo nextest"]),
        ("python -m pytest", vec!["pytest"]),
        ("pytest -q tests/", vec!["pytest"]),
        ("uv run pytest", vec!["pytest"]),
        ("npm test", vec!["npm test"]),
        ("npm run test", vec!["npm run test"]),
        ("npm run build", vec!["npm run build"]),
        ("yarn test", vec!["yarn test"]),
        ("pnpm test", vec!["pnpm test"]),
        ("./node_modules/.bin/jest", vec!["jest"]),
        ("go test ./...", vec!["go test"]),
        ("make", vec!["make"]),
        ("make test", vec!["make"]),
        ("just verify", vec!["just "]),
        ("tox", vec!["tox"]),
        ("cd x && cargo test 2>&1 | tail -20", vec!["cargo test"]),
        ("cargo test > out.txt 2>&1", vec!["cargo test"]),
        ("CI=1 npm test", vec!["npm test"]),
        ("(cd app && pytest)", vec!["pytest"]),
    ] {
        assert_eq!(verify_hints(command), hints, "{command}");
    }
    // Mentioned, or run through a wrapper that runs something else.
    for command in [
        "grep -rn pytest src",
        "cat Makefile",
        "pip install pytest-mock",
        "echo \"just a note\"",
        "ls cargo test",
        "echo pytest",
        "timeout 60 ls",
        "timeout 60 echo pytest",
        "bash -c \"echo pytest\"",
        "bash run_tests.sh",
        "bash -x script.sh",
        "xargs echo make",
        "find . | xargs grep pytest",
        "npm run lint",
        "npm run testing",
        "yarn lint",
        "yarn add jest",
        "pnpm run lint",
        "npm exec cowsay",
        "sudo -u bob ls",
        "nice -n 5 ls",
        "env -u NAME ls",
        "python -m http.server",
        "dotnet run",
    ] {
        assert!(verify_hints(command).is_empty(), "{command}");
    }
    // A flag of a wrapper that is not known is not guessed at: the line is
    // read as one the tokenizer cannot model, by substring.
    assert_eq!(verify_hints("sudo -X make"), ["make"]);
    assert_eq!(verify_hints("timeout --signal=9 5 make"), ["make"]);
    assert_eq!(verify_hints("timeout --some-flag 5 make"), ["make"]);
    assert_eq!(verify_hints("xargs --max-chars 5 pytest"), ["pytest"]);
}

/// No wrapper step loops or indexes past the words of the command.
#[test]
fn a_wrapper_with_nothing_after_it_holds_nothing_and_does_not_panic() {
    for command in [
        "timeout",
        "timeout 60",
        "timeout -k",
        "timeout -k 5",
        "xargs",
        "xargs -n",
        "xargs -I",
        "bash -c",
        "bash",
        "bash -lc",
        "sh -o",
        "sudo",
        "sudo -u",
        "sudo -u bob",
        "nice",
        "nice -n",
        "nice -n 5",
        "env",
        "env -u",
        "env FOO=1",
        "nohup",
        "stdbuf",
        "stdbuf -o",
        "time",
        "npx",
        "npx -p",
        "bunx",
        "npm exec",
        "npm exec --",
        "yarn run",
        "pnpm run",
        "yarn",
        "pnpm",
        "npm run",
        "uv run",
        "python -m",
        "py -m",
        "sudo timeout xargs nice env time nohup",
        "sudo -- ",
        "env --",
        "sudo -",
    ] {
        assert!(verify_hints(command).is_empty(), "{command}");
    }
}

#[test]
fn is_verify_command_ignores_incidental_test_mentions() {
    assert!(is_verify_command("cargo test --workspace"));
    assert!(is_verify_command("pytest -q"));
    assert!(is_verify_command("npm run test"));
    assert!(!is_verify_command("grep -rn test src/"));
    assert!(!is_verify_command("ls test/"));
    assert!(!is_verify_command("cat tests/it.rs"));
}

#[test]
fn shell_output_evidence_strips_line_numbers_and_respects_the_budget() {
    let envelope =
        |output: &str| json!({"code": "ok", "data": {"exit": 0, "output": output}}).to_string();
    let shown = spill_evidence::shell_output_evidence(
        &envelope("12:grep line\n13-context line\n    14\tcat -n line\nplain"),
        usize::MAX,
    )
    .expect("output present");
    assert_eq!(
        shown,
        vec![
            "12:grep line\n13-context line\n    14\tcat -n line\nplain".to_string(),
            "grep line\ncontext line\ncat -n line\nplain".to_string(),
        ]
    );
    // Nothing to number: the output alone.
    assert_eq!(
        spill_evidence::shell_output_evidence(&envelope("plain"), usize::MAX),
        Some(vec!["plain".to_string()])
    );
    // Over the budget the result was offloaded, so it is not credited.
    let big = envelope(&"x".repeat(50));
    assert!(spill_evidence::shell_output_evidence(&big, 10).is_none());
    // No output, or not an envelope: nothing to credit.
    assert!(spill_evidence::shell_output_evidence(&envelope(""), usize::MAX).is_none());
    assert!(spill_evidence::shell_output_evidence("not json", usize::MAX).is_none());
}

/// The budget is a count of characters, as the spill that sets it counts:
/// an output of exactly the budget in multi-byte characters is under it.
#[test]
fn shell_output_evidence_budget_counts_characters_not_bytes() {
    let output = "é".repeat(100);
    let envelope = json!({"code": "ok", "data": {"exit": 0, "output": output}}).to_string();
    let chars = envelope.chars().count();
    assert!(envelope.len() > chars);
    assert!(spill_evidence::shell_output_evidence(&envelope, chars).is_some());
    assert!(spill_evidence::shell_output_evidence(&envelope, chars - 1).is_none());
}
