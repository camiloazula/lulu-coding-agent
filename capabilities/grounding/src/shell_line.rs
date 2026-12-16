//! What the grounding hooks read of a shell line: what it writes, what it
//! is to a claim that the work was checked, and what its output printed.

use std::path::Path;

use capabilities_core::{
    classify_shell_line, shell_cwd_now, CapabilityContext, ShellLine, ShellLineKind, ShellScope,
};

use crate::ledger::ShellEffect;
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
/// to the unrun-change check. A call that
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
