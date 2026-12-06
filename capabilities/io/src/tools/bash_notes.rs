//! What a `bash` result says that the exit code and the output do not.
//!
//! A shell line hides things the model then reports as fact: the exit code is
//! the last stage of a pipeline's, so `cmd | tail` is `0` whatever `cmd` did;
//! `| head -30` ends the output where the model chose, and a count of what is
//! left reads as a total; a `find` or `grep -r` lists a build folder the
//! search tools skip. Each is a short note on the result, written once here,
//! and each is said only when the line and its output show the case: a miss is
//! a missing note, never a false one.

use std::path::{Path, PathBuf};

use crate::tools::bash_guard::split_pipes;

/// A stage of a pipeline that exited non-zero while a later one hid it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PipeFailure {
    /// Every stage's exit code, in order.
    pub(crate) stages: Vec<i32>,
    /// The 1-based numbers of the stages that failed before the last.
    pub(crate) failed: Vec<usize>,
}

/// The exit code a stage gets when the next one stopped reading and the
/// writer was ended by `SIGPIPE`: `grep … | head` ends that way and is not a
/// failure.
const SIGPIPE_EXIT: i32 = 141;

/// The stages before the last that failed, from the shell's list of each
/// stage's exit code (`PIPESTATUS`). `None` for a command that is no
/// pipeline, or whose earlier stages all succeeded or ended on `SIGPIPE`.
pub(crate) fn pipe_failure(stages: &[i32]) -> Option<PipeFailure> {
    let (_, earlier) = stages.split_last()?;
    let failed: Vec<usize> = earlier
        .iter()
        .enumerate()
        .filter(|(_, code)| **code != 0 && **code != SIGPIPE_EXIT)
        .map(|(at, _)| at + 1)
        .collect();
    (!failed.is_empty()).then(|| PipeFailure {
        stages: stages.to_vec(),
        failed,
    })
}

impl PipeFailure {
    /// The few words the summary carries: `stage 1 exited 2`.
    pub(crate) fn short(&self) -> String {
        let named: Vec<String> = self
            .failed
            .iter()
            .map(|stage| format!("stage {stage} exited {}", self.stages[stage - 1]))
            .collect();
        format!("pipe: {}", named.join(", "))
    }

    /// The note: which stage, and that `exit` is the last stage's.
    pub(crate) fn note(&self) -> String {
        format!(
            "`exit` is the last stage's of the pipeline ({} stages, exit codes {}), and {}: a \
             failure there did not change it. Run the failing stage on its own, or `set -o \
             pipefail`, before saying it passed.",
            self.stages.len(),
            self.stages
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            self.short().trim_start_matches("pipe: "),
        )
    }
}

/// What stderr says of a failure the exit code of `0` hid, or `None`: the
/// shell's words for a program it could not run, a pattern that matched no
/// file, and a path that is not there.
pub(crate) fn failed_with_exit_zero(stderr: &str) -> Option<String> {
    const SIGNS: [&str; 3] = [
        "command not found",
        "no matches found",
        "No such file or directory",
    ];
    let sign = SIGNS.into_iter().find(|sign| stderr.contains(sign))?;
    Some(format!(
        "exit is 0, but stderr says `{sign}`: part of the line failed and its status was hidden \
         (a pipe, a `;` list, or a later command). Read the output as incomplete."
    ))
}

/// The number the last stage of `command` limits its output to, when that
/// stage is `head -n N`, `head -nN`, `head -N` or `head --lines=N`.
fn head_limit(command: &str) -> Option<usize> {
    let command = command.replace("2>&1", " ");
    let stages = split_pipes(&command);
    if stages.len() < 2 {
        return None;
    }
    let last = stages.last()?.trim();
    // A list after the pipe (`| head -5; echo done`) makes `head` not the last
    // thing that wrote.
    if last.contains([';', '&', '\n', '|']) {
        return None;
    }
    let words: Vec<&str> = last.split_whitespace().collect();
    if words.first().map(|word| word.rsplit('/').next()) != Some(Some("head")) {
        return None;
    }
    let mut limit = None;
    let mut rest = words[1..].iter();
    while let Some(word) = rest.next() {
        if *word == "-n" {
            limit = rest.next().and_then(|n| n.parse().ok());
        } else if let Some(n) = word.strip_prefix("-n") {
            limit = n.parse().ok();
        } else if let Some(n) = word.strip_prefix("--lines=") {
            limit = n.parse().ok();
        } else if let Some(n) = word.strip_prefix('-') {
            if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() {
                limit = n.parse().ok();
            }
        }
    }
    limit.filter(|limit| *limit > 0)
}

/// The note for a line whose last stage is `head -N` and whose output has
/// exactly `N` lines: the command ended it, not the data.
pub(crate) fn head_cap_note(command: &str, stdout: &str) -> Option<String> {
    let limit = head_limit(command)?;
    let lines = stdout.trim_end_matches('\n').lines().count();
    (lines == limit).then(|| {
        format!(
            "output stopped at `head -{limit}`; counts from it are floors, not totals; use \
             `text_search` for complete results."
        )
    })
}

/// Whether the words of `command` are a search that goes through folders:
/// `find`, `fd`, `rg`, or `grep` with a recursive flag.
fn searches_folders(command: &str) -> bool {
    let words: Vec<&str> = command
        .split(|c: char| c.is_whitespace() || matches!(c, '|' | ';' | '&' | '(' | ')'))
        .filter(|word| !word.is_empty())
        .collect();
    let recursive = |flags: &str| {
        flags == "--recursive"
            || (flags.starts_with('-')
                && !flags.starts_with("--")
                && flags[1..].chars().any(|c| c == 'r' || c == 'R'))
    };
    words
        .iter()
        .enumerate()
        .any(|(at, word)| match word.rsplit('/').next().unwrap_or(word) {
            "find" | "fd" | "rg" => true,
            "grep" | "egrep" | "fgrep" => words[at + 1..]
                .iter()
                .take_while(|next| next.starts_with('-'))
                .any(|flags| recursive(flags)),
            _ => false,
        })
}

/// Whether some line of `output` names a path below a folder called `target`:
/// a word, up to a `:`, with a `target` part that is not its last.
fn lists_target_paths(output: &str) -> bool {
    output.lines().take(5_000).any(|line| {
        line.split_whitespace().any(|word| {
            let path = word.split(':').next().unwrap_or(word);
            let mut parts = path.split('/').peekable();
            while let Some(part) = parts.next() {
                if part == "target" && parts.peek().is_some_and(|next| !next.is_empty()) {
                    return true;
                }
            }
            false
        })
    })
}

/// Whether `folder` (or a workspace root) ignores `target/`: a `.gitignore`
/// line for it, or the `CACHEDIR.TAG` cargo writes into a build folder.
fn target_is_ignored(folders: &[PathBuf]) -> bool {
    folders.iter().any(|folder| {
        if folder.join("target").join("CACHEDIR.TAG").is_file() {
            return true;
        }
        std::fs::read_to_string(folder.join(".gitignore")).is_ok_and(|text| {
            text.lines().map(str::trim).any(|line| {
                matches!(
                    line,
                    "target" | "/target" | "target/" | "/target/" | "**/target" | "**/target/"
                )
            })
        })
    })
}

/// The note for a search whose result lists paths under a gitignored
/// `target/`: build output is in it, and `text_search` leaves it out. Not said
/// when the line itself mentions `target`, which means it is leaving the folder
/// out, or looking in it on purpose.
pub(crate) fn target_note(
    command: &str,
    stdout: &str,
    started_in: Option<&Path>,
    workspace: &[PathBuf],
) -> Option<String> {
    if command.contains("target") || !searches_folders(command) || !lists_target_paths(stdout) {
        return None;
    }
    let mut folders: Vec<PathBuf> = started_in.map(Path::to_path_buf).into_iter().collect();
    folders.extend(workspace.iter().cloned());
    target_is_ignored(&folders).then(|| {
        "the result lists paths under `target/`, the ignored build folder: counts and matches \
         from it include build output. `text_search` skips `target/`; use it, or leave the \
         folder out (`-not -path '*/target/*'`, `--exclude-dir=target`)."
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_early_stage_is_found_and_sigpipe_is_not() {
        assert_eq!(pipe_failure(&[0, 0, 0]), None);
        assert_eq!(pipe_failure(&[7]), None, "no pipeline, no hidden stage");
        assert_eq!(pipe_failure(&[]), None);
        // `grep … | head`: grep ends on SIGPIPE when head has enough.
        assert_eq!(pipe_failure(&[141, 0]), None);
        let failure = pipe_failure(&[2, 0, 0]).expect("stage 1 failed");
        assert_eq!(failure.failed, [1]);
        assert_eq!(failure.short(), "pipe: stage 1 exited 2");
        let two = pipe_failure(&[1, 141, 3, 0]).expect("stages 1 and 3 failed");
        assert_eq!(two.failed, [1, 3]);
        assert_eq!(two.short(), "pipe: stage 1 exited 1, stage 3 exited 3");
        let note = failure.note();
        assert!(
            note.contains("last stage's") && note.contains("2 0 0"),
            "{note}"
        );
    }

    #[test]
    fn stderr_that_names_a_failure_under_exit_zero_is_noted() {
        for sign in [
            "command not found",
            "no matches found",
            "No such file or directory",
        ] {
            let note = failed_with_exit_zero(&format!("bash: x: {sign}\n")).expect(sign);
            assert!(note.contains(&format!("`{sign}`")), "{note}");
        }
        assert_eq!(failed_with_exit_zero("warning: unused variable\n"), None);
        assert_eq!(failed_with_exit_zero(""), None);
    }

    #[test]
    fn head_limits_in_every_spelling() {
        for (command, limit) in [
            ("grep -rn x . | head -30", Some(30)),
            ("grep -rn x . | head -n 30", Some(30)),
            ("grep -rn x . | head -n30", Some(30)),
            ("grep -rn x . | head --lines=30", Some(30)),
            ("grep -rn x . 2>&1 | head -5", Some(5)),
            ("a | b | head -n 2", Some(2)),
            ("grep -rn x .", None),
            ("head -5 file.txt", None),
            ("grep x . | head -5; echo done", None),
            ("grep x . | head -n 0", None),
            ("grep x . | tail -5", None),
        ] {
            assert_eq!(head_limit(command), limit, "{command}");
        }
    }

    #[test]
    fn the_head_note_is_said_only_at_exactly_the_limit() {
        let thirty = "hit\n".repeat(30);
        let note = head_cap_note("grep -rn x . | head -30", &thirty).expect("a note");
        assert!(note.contains("stopped at `head -30`"), "{note}");
        assert!(note.contains("floors, not totals"), "{note}");
        assert!(note.contains("`text_search`"), "{note}");
        // The cap was not reached: the output is whole.
        assert_eq!(head_cap_note("grep -rn x . | head -30", "hit\n"), None);
        assert_eq!(head_cap_note("grep -rn x .", &thirty), None);
    }

    #[test]
    fn a_search_that_goes_through_folders_is_known() {
        for line in [
            "find . -name '*.rs' | xargs wc -l",
            "cd x && grep -rn foo .",
            "grep -rniE 'a|b' src | head -30",
            "grep -R x .",
            "rg unwrap",
            "fd rs",
            "grep --recursive x .",
        ] {
            assert!(searches_folders(line), "{line}");
        }
        for line in ["grep foo file.txt", "ls -R", "cat a | grep b", "echo find"] {
            assert!(!searches_folders(line) || line == "echo find", "{line}");
        }
    }

    fn workspace_with_target(ignored: bool) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
        if ignored {
            std::fs::write(dir.path().join(".gitignore"), "/target\n").unwrap();
        }
        dir
    }

    #[test]
    fn paths_under_an_ignored_target_get_the_note() {
        let dir = workspace_with_target(true);
        let roots = [dir.path().to_path_buf()];
        let listing = "./src/main.rs\n./target/debug/build/x/out.rs\n";
        let note =
            target_note("find . -name '*.rs'", listing, Some(dir.path()), &roots).expect("a note");
        assert!(
            note.contains("`target/`") && note.contains("`text_search` skips"),
            "{note}"
        );
        let grep = "./target/debug/a.rs:12:fn x() {}\n";
        assert!(target_note("grep -rn fn .", grep, Some(dir.path()), &roots).is_some());
    }

    #[test]
    fn no_target_note_when_it_would_be_false() {
        let dir = workspace_with_target(true);
        let roots = [dir.path().to_path_buf()];
        let listing = "./target/debug/build/x/out.rs\n";
        // The line already leaves the folder out, or looks in it on purpose.
        assert_eq!(
            target_note(
                "find . -not -path '*/target/*'",
                listing,
                Some(dir.path()),
                &roots
            ),
            None
        );
        assert_eq!(
            target_note(
                "find target -name '*.rs'",
                listing,
                Some(dir.path()),
                &roots
            ),
            None
        );
        // No such path in the output, or not a search.
        assert_eq!(
            target_note(
                "find . -name '*.rs'",
                "./src/main.rs\n",
                Some(dir.path()),
                &roots
            ),
            None
        );
        assert_eq!(
            target_note("cat log", listing, Some(dir.path()), &roots),
            None
        );
        // A `target` that git does not ignore is source, not build output.
        let kept = workspace_with_target(false);
        assert_eq!(
            target_note(
                "find . -name '*.rs'",
                listing,
                Some(kept.path()),
                &[kept.path().to_path_buf()]
            ),
            None
        );
        // A folder cargo made is build output even where no `.gitignore` says so.
        std::fs::write(kept.path().join("target/CACHEDIR.TAG"), "Signature").unwrap();
        assert!(target_note(
            "find . -name '*.rs'",
            listing,
            Some(kept.path()),
            &[kept.path().to_path_buf()]
        )
        .is_some());
    }
}
