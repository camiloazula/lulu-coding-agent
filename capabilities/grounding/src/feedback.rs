//! What the grounding hooks say, and what they read of a shell line.

use std::path::Path;

use capabilities_core::{
    classify_shell_line, history::shown_command, shell_cwd_now, CapabilityContext, OutputVerdict,
    ShellLine, ShellLineKind, ShellScope, ToolIdentity,
};
use serde_json::Value;

use crate::claims::{claimed_counts, claims_zero};
use crate::ledger::{Observation, SearchHits, ShellEffect};
use crate::limits::{truncate, MAX_TARGET_LEN};
use crate::shell_search::names_pattern;
use crate::shown::{key_at, note_shown, places};

/// The part of a `bash` result's output its command printed to stdout: up
/// to the `[stderr]` line.
pub(super) fn stdout_of(output: &str) -> &str {
    output
        .split_once("\n[stderr]\n")
        .map_or(output, |(stdout, _)| stdout)
}

/// Note the files the shell line `command` writes as written
/// ([`written_by_shell`]).
pub(super) fn note_written_by_shell(ctx: &CapabilityContext, command: &str, cwd: &Path) {
    let (files, all) = written_by_shell(command, cwd);
    if files.is_empty() && !all {
        return;
    }
    note_shown(&ctx.session.state, |shown| {
        if all {
            shown.mark_all_written();
        }
        for file in &files {
            shown.mark_written(file);
        }
    });
}

/// The files the shell line `command` writes (its redirects and `tee`s) or
/// edits in place (the operands of a `sed -i`), as the ledger keys them
/// relative to `cwd`; and whether it edits files it does not name: a `patch`
/// or `git apply` names its files inside the patch, so every file is then
/// taken as written.
pub(super) fn written_by_shell(command: &str, cwd: &Path) -> (Vec<String>, bool) {
    let line = ShellLine::parse(command);
    let mut files: Vec<String> = line.output_files().to_vec();
    let mut all = false;
    if edits_in_place(command) == Some(true) {
        for words in &line.commands {
            match program_of(words) {
                Some(("sed", args)) => {
                    files.extend(args.iter().filter(|arg| !arg.starts_with('-')).cloned());
                }
                Some(("cd" | "true" | ":", _)) | None => {}
                Some(_) => all = true,
            }
        }
    }
    let files = files.iter().map(|file| key_at(file, cwd)).collect();
    (files, all)
}

/// Note the `path:N` places `text` printed as shown, the paths relative to
/// `base`.
pub(super) fn note_places(ctx: &CapabilityContext, text: &str, base: &Path) {
    let found = places(text);
    if found.is_empty() {
        return;
    }
    note_shown(&ctx.session.state, |shown| {
        for (path, line) in &found {
            shown.add(&key_at(path, base), *line, *line);
        }
    });
}

/// The verdict on an answer with `problems`: accepted with none, sent back
/// with the one, or with all of them numbered in one message. Session
/// 1ead766d was sent back once for each problem, each time with the whole
/// context again; one message lets the model fix them in one revision.
pub(super) fn one_bounce(problems: Vec<String>) -> OutputVerdict {
    match problems.len() {
        0 => OutputVerdict::Accept,
        1 => OutputVerdict::Retry(problems.into_iter().next().unwrap_or_default()),
        count => {
            let listed: Vec<String> = problems
                .iter()
                .enumerate()
                .map(|(at, problem)| format!("{}. {problem}", at + 1))
                .collect();
            OutputVerdict::Retry(format!(
                "Your answer has {count} problems. Fix all of them in one revision:\n\n{}",
                listed.join("\n\n")
            ))
        }
    }
}

/// R6: an answer that `claims` it works, held to the checks of the turn. One
/// problem at most: R6c, else R6a, else R6b, the first that applies.
/// `failure` is the outstanding failed check and whether the code changed
/// after it; `unchecked`, whether the code changed and nothing ran since.
pub(super) fn unverified_change_feedback(
    claims: bool,
    discloses: bool,
    unchecked: bool,
    failure: Option<&(Observation, bool)>,
) -> Option<String> {
    if !claims {
        return None;
    }
    // R6c — a check failed, no check of its kind has passed since, and
    // the code changed after it. No other command can pass a failed
    // check (`echo ok`, `python3 main.py`, a passing `cargo build` for
    // a failed `cargo test`): only that kind of check, run again. R6a
    // would take such a command for a run, and R6b stands down because
    // the code changed, so this comes first. An answer that says it
    // did not verify makes no claim to check.
    if let Some((failed, true)) = failure {
        if !discloses {
            let cmd = shown_command(failed.target.as_deref().unwrap_or("the build/test"));
            return Some(format!(
                "You said it works, but `{cmd}` failed and has not been run since your \
                 last change. Run it again and say what the result was, or say in your \
                 answer that you did not verify it."
            ));
        }
    }
    // R6a — the code was changed this turn and nothing ran after the
    // last change (a command that ran before it checked the code as it
    // was), yet the answer says it works. Any command that completed
    // and gathered nothing is a run, whatever it is (`python3
    // benchmark.py`, not only a known test runner). Gated on an actual
    // change, not any tool work, so read-only / docs / config turns
    // aren't pestered for a run. An answer that says it did not verify
    // makes the claim R6a is asking for.
    if unchecked && !discloses {
        return Some(
            "You said it works, but nothing was run after your last change. Run it \
             (the test, the build or the program) and say what the result was, or say \
             in your answer that you did not verify it."
                .to_string(),
        );
    }
    // R6b — a check failed, no check of its kind has passed since, and
    // the code has not changed since: a failure of code that was
    // changed after it says nothing about the code now (R6c and R6a
    // are the gates that apply then).
    if let Some((failed, false)) = failure {
        let diag = failed
            .diagnostic
            .as_deref()
            .unwrap_or("(no diagnostic captured)");
        let cmd = shown_command(failed.target.as_deref().unwrap_or("the build/test"));
        let code = failed
            .exit
            .map_or_else(|| "non-zero".to_string(), |status| status.to_string());
        return Some(format!(
            "You said it works, but `{cmd}` failed with exit {code} and no check of its \
             kind has passed since. Fix the code, run it again and say what the result \
             was. Do not change the test to make it pass.\n\nDiagnostic:\n{diag}"
        ));
    }
    None
}

/// R10 over the lowercase answer `lower`: for each pattern of `searches`
/// (`(pattern, hits, from_shell)`), the first sentence whose count the
/// searches for it contradict, or whose zero rests on a cut output.
pub(super) fn contradicted_count_feedback(
    lower: &str,
    searches: &[(String, SearchHits, bool)],
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut patterns: Vec<&String> = searches.iter().map(|(searched, _, _)| searched).collect();
    patterns.sort();
    patterns.dedup();
    for pattern in patterns {
        let found: Vec<SearchHits> = searches
            .iter()
            .filter(|(searched, _, _)| searched == pattern)
            .map(|(_, hits, _)| *hits)
            .collect();
        // A pattern only a shell line searched for is a string typed into
        // a command (`grep -rn test src`), often a common word: a
        // sentence is held to it only when it names the pattern.
        let shell_only = searches
            .iter()
            .filter(|(searched, _, _)| searched == pattern)
            .all(|(_, _, shell)| *shell);
        let supports = |n: usize| {
            found
                .iter()
                .any(|hits| n == hits.count || (!hits.complete && n > hits.count))
        };
        let real = found
            .iter()
            .map(|hits| {
                if hits.complete {
                    hits.count.to_string()
                } else {
                    format!("at least {}", hits.count)
                }
            })
            .collect::<Vec<_>>()
            .join(" / ");
        for sentence in lower.split(['.', '\n', ';']) {
            if !sentence.contains(pattern.as_str()) {
                continue;
            }
            if shell_only && !names_pattern(sentence, pattern) {
                continue;
            }
            let zero_contradicted =
                claims_zero(sentence) && found.iter().any(|hits| hits.count > 0);
            // A zero from a line that cut its output says nothing of the
            // matches it cut, unless the sentence says it was cut.
            let zero_unproven = claims_zero(sentence)
                && found.iter().all(|hits| hits.cut_output)
                && !discloses_cut(sentence);
            let wrong_count = claimed_counts(sentence, pattern)
                .into_iter()
                .find(|n| !supports(*n));
            if zero_unproven && !zero_contradicted && wrong_count.is_none() {
                problems.push(format!(
                    "Your answer claims zero/none for `{pattern}`, but the command that \
                     searched for it this turn printed only part of its matches (`| head`, \
                     or a cut output), so what it shows says nothing of the rest. Search \
                     again without the cut, or say the result was only the first matches."
                ));
                break;
            }
            if zero_contradicted || wrong_count.is_some() {
                let claim = wrong_count.map_or_else(|| "zero/none".to_string(), |n| n.to_string());
                problems.push(format!(
                    "Your answer claims {claim} for `{pattern}`, but a search for that \
                     pattern this turn found {real} hit(s). Don't report a count that \
                     contradicts your own tool result from this turn — report the real count."
                ));
                break;
            }
        }
    }
    problems
}

/// Whether `sentence` (lowercase) says what it counted was only part of the
/// matches: it names the cut, a limit or a floor.
pub(super) fn discloses_cut(sentence: &str) -> bool {
    [
        "head", "first", "shown", "visible", "truncat", "limit", "capped", "at least", "not all",
        "partial", "cut",
    ]
    .iter()
    .any(|word| sentence.contains(word))
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

/// Programs of a shell line that only put text in a file: with a redirect, the
/// line writes the file and runs nothing.
const FILE_WRITERS: [&str; 7] = ["cat", "echo", "printf", "tee", "true", ":", "cd"];

/// What the run loop's classification makes of the `bash` line `command`
/// ([`ShellLineKind`]), with the scope it builds: the workspace roots and the
/// shell's folder.
pub(super) fn shell_kind(ctx: &CapabilityContext, command: &str) -> ShellLineKind {
    let roots = ctx.session.workspace_dirs.to_vec();
    let cwd = shell_cwd_now(ctx).or_else(|| roots.first().cloned());
    classify_shell_line(
        command,
        ShellScope {
            roots: &roots,
            cwd: cwd.as_deref(),
        },
    )
}

/// What the `bash` call `command` of line kind `kind`, which exited `exit`, is
/// to R6a. A call that
/// never completed (no exit code) or never started (126, 127) ran nothing. The
/// run loop's own classification of the line decides the rest
/// ([`ShellLineKind`], with the scope the run loop builds): a line that only
/// reads (`Reads`) gathers and ran nothing; any other is a run, including an
/// `Unknown` one, which starts with an inspection program and goes on to run
/// another (`cat input.txt | python3 main.py`, `ls && cargo test`). Two kinds
/// of line are a change of the workspace instead, which an earlier run did not
/// check: one that writes a file and whose every program is a plain file
/// writer ([`FILE_WRITERS`]: `cat > f << 'EOF'`, `echo x > f`), and one that
/// edits files in place ([`edits_in_place`]: `sed -i`, `patch`, `git apply`). A
/// line of only `cd`, `true` and `:` did nothing. Everything else that is not
/// an inspection (`cp`, `rm`, `mkdir`, `touch`, a build) is a run: a clean-up
/// after a test run must not take the run back.
pub(super) fn shell_effect(kind: ShellLineKind, command: &str, exit: Option<i32>) -> ShellEffect {
    if exit.is_none_or(|code| matches!(code, 126 | 127)) {
        return ShellEffect::Nothing;
    }
    match kind {
        ShellLineKind::Reads => ShellEffect::Nothing,
        ShellLineKind::Unknown => ShellEffect::Ran,
        ShellLineKind::NotInspection => match edits_in_place(command) {
            Some(true) => ShellEffect::Wrote,
            Some(false) => ShellEffect::Nothing,
            None => ShellEffect::Ran,
        },
        ShellLineKind::WritesFile if only_writes_files(command) => ShellEffect::Wrote,
        ShellLineKind::WritesFile => ShellEffect::Ran,
    }
}

/// The program of a command's `words` and the words after it: the first word
/// that is no assignment and no `sudo` or `env`, by its base name.
pub(super) fn program_of(words: &[String]) -> Option<(&str, &[String])> {
    let at = words
        .iter()
        .position(|word| !word.contains('=') && !matches!(word.as_str(), "sudo" | "env"))?;
    let program = words[at].rsplit('/').next().unwrap_or(&words[at]);
    Some((program, &words[at + 1..]))
}

/// Whether every command of the line is one of [`FILE_WRITERS`].
fn only_writes_files(command: &str) -> bool {
    let line = ShellLine::parse(command);
    !line.commands.is_empty()
        && line.commands.iter().all(|words| {
            program_of(words).is_some_and(|(program, _)| FILE_WRITERS.contains(&program))
        })
}

/// Whether the shell line `command`, which only writes files, writes the
/// model's own text: an `echo` or a `printf` (into a `tee` too), or a `cat`
/// or `tee` of a heredoc (`cat > f << 'EOF'`). A `cat a.log b.log > out.txt` copies files
/// the model did not write.
pub(super) fn writes_own_text(command: &str) -> bool {
    let line = ShellLine::parse(command);
    let heredoc = command.contains("<<");
    let echoes = line
        .commands
        .iter()
        .any(|words| matches!(program_of(words), Some(("echo" | "printf", _))));
    line.commands.iter().all(|words| match program_of(words) {
        Some(("cat", args)) => heredoc && args.iter().all(|arg| arg.starts_with('-')),
        Some(("tee", _)) => heredoc || echoes,
        Some(_) | None => true,
    })
}

/// What a line without an inspection program is, by its programs alone:
/// `Some(true)` when it edits files in place and does nothing else (every
/// command is `sed` with an in-place flag (`-i`, `-i.bak`, `--in-place`, a
/// cluster with an `i`, or macOS's `-I`), `patch` or `git apply`, or `cd`,
/// `true` or `:`, and one is an edit; a `patch --dry-run` and a `git apply
/// --check`, `--stat`, `--numstat` or `--summary` change nothing and are not
/// an edit); `Some(false)` when it only moves or does nothing (`cd`, `true`,
/// `:`); `None` for anything else, which runs something.
fn edits_in_place(command: &str) -> Option<bool> {
    let line = ShellLine::parse(command);
    if line.commands.is_empty() {
        return None;
    }
    let mut edits = false;
    for words in &line.commands {
        let (program, args) = program_of(words)?;
        let in_place = match program {
            "sed" => args.iter().any(|arg| {
                arg.starts_with("--in-place")
                    || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['i', 'I']))
            }),
            "patch" => !args.iter().any(|arg| arg == "--dry-run"),
            "git" => {
                args.iter()
                    .find(|arg| !arg.starts_with('-'))
                    .map(String::as_str)
                    == Some("apply")
                    && !args.iter().any(|arg| {
                        matches!(
                            arg.as_str(),
                            "--check" | "--stat" | "--numstat" | "--summary"
                        )
                    })
            }
            "cd" | "true" | ":" => false,
            _ => return None,
        };
        edits |= in_place;
        if !in_place && !matches!(program, "cd" | "true" | ":") {
            return None;
        }
    }
    Some(edits)
}

/// The files read this turn and unchanged since, for the end of the request,
/// each with the lines read when that was not all of it
/// ([`ReadCandidate::listed`]); `None` with nothing to list.
pub(super) fn render_reads(reads: &[String]) -> Option<String> {
    if reads.is_empty() {
        return None;
    }
    Some(format!(
        "Files you read this turn, unchanged since: {}",
        reads.join(", ")
    ))
}

/// The call's primary subject by tool, for the ledger. PATH targets are stored
/// in full (they feed exact identity comparisons in the read-before-edit gate);
/// only the free-form `bash` command / search pattern is length-capped.
pub(super) fn extract_target(tool: Option<ToolIdentity>, args: &Value) -> Option<String> {
    match tool? {
        ToolIdentity::Read | ToolIdentity::Write | ToolIdentity::Edit | ToolIdentity::RepoMap => {
            args.get("path").and_then(Value::as_str).map(str::to_string)
        }
        ToolIdentity::Bash => args
            .get("command")
            .and_then(Value::as_str)
            .map(|target| truncate(target, MAX_TARGET_LEN)),
        ToolIdentity::TextSearch | ToolIdentity::AstSearch => args
            .get("pattern")
            .and_then(Value::as_str)
            .map(|target| truncate(target, MAX_TARGET_LEN)),
        _ => None,
    }
}
