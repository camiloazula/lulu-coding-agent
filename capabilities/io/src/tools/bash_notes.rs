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

use crate::tools::search_failure::Explanation;

/// A stage of a pipeline that exited non-zero while a later one hid it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PipeFailure {
    /// Every stage's exit code, in order.
    pub(crate) stages: Vec<i32>,
    /// The 1-based numbers of the stages that failed before the last.
    pub(crate) failed: Vec<usize>,
    /// Of those, the stages that are a search (`grep`, `rg`) and exited 2 or
    /// more: the search itself failed (a pattern it could not read, a file
    /// that is not there), which is no answer of zero matches.
    pub(crate) failed_searches: Vec<usize>,
    /// What to say when nothing says why the first failed search failed
    /// ([`pipe_failure`] assumes the first; the caller reads the line).
    pub(crate) unexplained: Unexplained,
}

/// The exit code a stage gets when the next one stopped reading and the
/// writer was ended by `SIGPIPE`: `grep … | head` ends that way and is not a
/// failure.
const SIGPIPE_EXIT: i32 = 141;

/// The programs whose exit of 1 means "no line matched", not a failure.
const SEARCH_PROGRAMS: [&str; 5] = ["grep", "egrep", "fgrep", "rg", "ag"];

/// The stages before the last that failed, from the shell's list of each
/// stage's exit code (`PIPESTATUS`). `searches` says which stages are a
/// search (see [`search_stages`]): a search that exited 1 found nothing,
/// which is no failure. `None` for a command that is no pipeline, or whose
/// earlier stages all succeeded, ended on `SIGPIPE` or were searches that
/// matched nothing.
pub(crate) fn pipe_failure(stages: &[i32], searches: &[bool]) -> Option<PipeFailure> {
    let (_, earlier) = stages.split_last()?;
    let search = |at: usize| searches.get(at).copied().unwrap_or(false);
    let failed: Vec<usize> = earlier
        .iter()
        .enumerate()
        .filter(|&(at, code)| *code != 0 && *code != SIGPIPE_EXIT && !(search(at) && *code == 1))
        .map(|(at, _)| at + 1)
        .collect();
    let failed_searches = failed
        .iter()
        .copied()
        .filter(|stage| search(stage - 1))
        .collect();
    (!failed.is_empty()).then(|| PipeFailure {
        stages: stages.to_vec(),
        failed,
        failed_searches,
        unexplained: Unexplained::Discarded,
    })
}

/// Which of the `count` stages of the last pipeline of `command` are a search
/// ([`SEARCH_PROGRAMS`]): what `PIPESTATUS` reports on. All `false` when the
/// line's last pipeline is not known or has another number of stages.
pub(crate) fn search_stages(command: &str, count: usize) -> Vec<bool> {
    let line = capabilities_core::ShellLine::parse(command);
    let last = line
        .pipelines()
        .and_then(|pipelines| pipelines.last().map(|pipeline| pipeline.to_vec()));
    match last {
        Some(pipeline) if pipeline.len() == count => pipeline
            .iter()
            .map(|words| program_of(words).is_some_and(|(program, _)| is_search(program)))
            .collect(),
        _ => vec![false; count],
    }
}

/// Whether `program` (a base name) is a search ([`SEARCH_PROGRAMS`]).
pub(crate) fn is_search(program: &str) -> bool {
    SEARCH_PROGRAMS.contains(&program)
}

/// The program of a command's `words`, by its base name, and the words after
/// it: `LANG=C grep`, `sudo -u x grep`, `env -i grep` are `grep`. The
/// assignments, and `sudo` or `env` with their flags (and the value of a
/// flag that takes one), are passed over.
pub(crate) fn program_of(words: &[String]) -> Option<(&str, &[String])> {
    let mut at = 0;
    while at < words.len() {
        let word = words[at].as_str();
        at += 1;
        if word.contains('=') && !word.starts_with('-') {
            continue;
        }
        let takes_value: &[&str] = match word {
            "sudo" => &[
                "-u", "-g", "-p", "-U", "-C", "-D", "-R", "-T", "-r", "-t", "-h",
            ],
            "env" => &["-u", "-C", "-P", "-S"],
            _ => {
                let program = word.rsplit('/').next().unwrap_or(word);
                return Some((program, &words[at..]));
            }
        };
        while let Some(flag) = words.get(at).map(String::as_str) {
            if flag == "--" {
                at += 1;
                break;
            }
            if !flag.starts_with('-') {
                break;
            }
            at += 1;
            if takes_value.contains(&flag) {
                at += 1;
            }
        }
    }
    None
}

/// Whether the search at stage `stage` (from 1) of the last pipeline of
/// `command`, which failed (exit 2), printed matches before it did (`grep -rn
/// x src tests` with no `tests`, `grep -s` on a missing file, `rg` that could
/// not read one file). Told only when every stage after it passes lines on
/// whole (`head`, `tail`, `cat`, `sort`, a filter search with no `-c`, `-n`,
/// `-o`, `-l`): a `| wc -l` prints `0` for no match. The lines are those after
/// the last banner an `echo` or `printf` of the line printed (`echo "=====
/// CONFIG ====="`), or all of them with none, less a search's own error lines
/// (`grep: nothere: No such file or directory`, through a `2>&1`).
pub(crate) fn search_printed(command: &str, stage: usize, stdout: &str) -> bool {
    let line = capabilities_core::ShellLine::parse(command);
    let Some(pipeline) = line
        .pipelines()
        .and_then(|pipelines| pipelines.last().map(|pipeline| pipeline.to_vec()))
    else {
        return false;
    };
    let passes_lines = |words: &Vec<String>| {
        program_of(words).is_some_and(|(program, args)| match program {
            "head" | "tail" | "cat" | "sort" => true,
            program if is_search(program) => args.iter().all(|arg| match arg.strip_prefix("--") {
                Some(long) => ![
                    "count",
                    "line-number",
                    "only-matching",
                    "files-with",
                    "files-without",
                ]
                .iter()
                .any(|name| long.starts_with(name)),
                None => !(arg.starts_with('-') && arg.contains(['c', 'n', 'o', 'l', 'L'])),
            }),
            _ => false,
        })
    };
    if pipeline
        .get(stage..)
        .is_none_or(|after| !after.iter().all(passes_lines))
    {
        return false;
    }
    let banners: Vec<String> = line
        .programs()
        .into_iter()
        .filter(|(program, _)| matches!(*program, "echo" | "printf"))
        .map(|(_, args)| {
            args.iter()
                .filter(|arg| !arg.starts_with('-'))
                .copied()
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_string()
        })
        .filter(|banner| !banner.is_empty())
        .collect();
    let lines: Vec<&str> = stdout.lines().map(str::trim).collect();
    let after = lines
        .iter()
        .rposition(|line| banners.iter().any(|banner| banner == line))
        .map_or(0, |at| at + 1);
    let search_error = |line: &str| {
        line.split_once(": ")
            .is_some_and(|(program, _)| is_search(program.rsplit('/').next().unwrap_or(program)))
    };
    lines[after..]
        .iter()
        .any(|line| !line.is_empty() && !search_error(line))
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

    /// The note of a pipeline whose search failed after it printed matches:
    /// what it printed is real, and may not be all there is. `why` is what is
    /// known of the failure ([`Explanation`]); with none, it says that the
    /// error output is not in the result, and never cites it.
    pub(crate) fn partial_search_note(&self, why: Option<&Explanation>) -> Option<String> {
        let first = *self.failed_searches.first()?;
        let code = self.stages[first - 1];
        Some(format!(
            "stage {first} of the pipeline is a search that exited {code} after printing \
             matches: it could not read a path or a pattern ({}). The matches shown are real, \
             but there may be more where it failed.",
            why_words(why, self.unexplained)
        ))
    }

    /// The error of a pipeline whose search failed, or `None` when no search
    /// stage did: what the call is, since its output is no list of matches.
    /// `why` is as for [`Self::partial_search_note`].
    pub(crate) fn search_error(&self, why: Option<&Explanation>) -> Option<String> {
        let first = *self.failed_searches.first()?;
        let code = self.stages[first - 1];
        Some(format!(
            "search failed (exit {code}), not zero matches: stage {first} of the pipeline could \
             not run its search, so the output says nothing of what it would find; {}. Fix that \
             stage and run it again.",
            why_words(why, self.unexplained)
        ))
    }
}

/// The words after "could not run its search": what is known of why, or that
/// the search's error output is not in the result.
fn why_words(why: Option<&Explanation>, unexplained: Unexplained) -> String {
    match why.filter(|why| !why.is_empty()) {
        Some(why) => why.why(),
        None => match unexplained {
            Unexplained::Discarded => {
                "its error output was discarded; run that stage on its own to see it".to_string()
            }
            Unexplained::NoErrorLine => "no error line from it reached this result; run that \
                 stage on its own to see what it says"
                .to_string(),
            Unexplained::Untied => "the error lines in this result cannot be tied to that \
                 stage; run it on its own to see what it says"
                .to_string(),
        },
    }
}

/// Why a failed search's words are not in the result, when nothing says why it
/// failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unexplained {
    /// The stage sends its own stderr away (`2>/dev/null`).
    Discarded,
    /// Its stderr is not sent away, but the result holds no error line at all.
    NoErrorLine,
    /// The result holds error lines, which the line's other searches may have
    /// written.
    Untied,
}

/// A search stage that failed, as [`crate::tools::bash::add_notes`] saw it:
/// what the call can still say of why, once it has looked
/// ([`crate::tools::search_failure::explain`]).
#[derive(Debug, Clone)]
pub(crate) struct FailedSearch {
    /// The pipeline's failure, which names the search stage.
    pub(crate) failure: PipeFailure,
    /// The search printed matches before it failed (a note, not an error).
    pub(crate) printed: bool,
    /// The result already says why (the search's own words are in it).
    pub(crate) explained: bool,
}

impl FailedSearch {
    /// The 1-based number of the search stage that failed.
    pub(crate) fn stage(&self) -> usize {
        self.failure.failed_searches.first().copied().unwrap_or(1)
    }

    /// Says `why` where the result said its words were not there: in the
    /// error, or in the note of a search that printed before it failed.
    pub(crate) fn explain(
        &self,
        response: &mut crate::response::ToolResponse<crate::response::BashData>,
        why: &Explanation,
    ) {
        if self.printed {
            let (was, now) = (
                self.failure.partial_search_note(None),
                self.failure.partial_search_note(Some(why)),
            );
            if let (Some(data), Some(was), Some(now)) = (response.data.as_mut(), was, now) {
                for note in data.notes.iter_mut().filter(|note| **note == was) {
                    note.clone_from(&now);
                }
            }
        } else if let (Some(was), Some(now)) = (
            self.failure.search_error(None),
            self.failure.search_error(Some(why)),
        ) {
            if response.error.as_deref() == Some(was.as_str()) {
                response.error = Some(now);
            }
        }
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

/// The notes for the pipelines of `command` whose output stopped at their own
/// `head -N` ([`capabilities_core::head_cuts`]): the command ended them, not
/// the data. A line of one pipeline gets the plain note; in a line of several,
/// each note names the part it is about, by the banner the line printed before
/// it or by its first command.
pub(crate) fn head_cap_notes(command: &str, stdout: &str) -> Vec<String> {
    capabilities_core::head_cuts(command, stdout)
        .into_iter()
        .map(|cut| {
            let limit = cut.limit;
            let what = if cut.alone {
                "output".to_string()
            } else if let Some(banner) = cut.after.filter(|banner| !banner.trim().is_empty()) {
                format!("the output after `{}`", shown_words(&banner))
            } else {
                let first = cut.commands.first().map(|words| words.join(" "));
                format!(
                    "the output of `{}`",
                    shown_words(&first.unwrap_or_default())
                )
            };
            format!(
                "{what} stopped at `head -{limit}`; counts from it are floors, not totals; use \
                 `text_search` for complete results."
            )
        })
        .collect()
}

/// How many characters of a banner or a command a note repeats.
const NOTE_WORDS_CHARS: usize = 60;

/// `text` as a note repeats it: whole up to [`NOTE_WORDS_CHARS`], else its
/// start and `…`.
fn shown_words(text: &str) -> String {
    if text.chars().count() <= NOTE_WORDS_CHARS {
        return text.to_string();
    }
    let start: String = text.chars().take(NOTE_WORDS_CHARS).collect();
    format!("{start}…")
}

/// Whether the words of `command` are a search that goes through folders:
/// `find`, `fd`, `rg`, or `grep` with a recursive flag.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        assert_eq!(pipe_failure(&[0, 0, 0], &[]), None);
        assert_eq!(
            pipe_failure(&[7], &[]),
            None,
            "no pipeline, no hidden stage"
        );
        assert_eq!(pipe_failure(&[], &[]), None);
        // `grep … | head`: grep ends on SIGPIPE when head has enough.
        assert_eq!(pipe_failure(&[141, 0], &[true, false]), None);
        let failure = pipe_failure(&[2, 0, 0], &[]).expect("stage 1 failed");
        assert_eq!(failure.failed, [1]);
        assert_eq!(failure.short(), "pipe: stage 1 exited 2");
        assert_eq!(failure.search_error(None), None, "not a search");
        let two = pipe_failure(&[1, 141, 3, 0], &[]).expect("stages 1 and 3 failed");
        assert_eq!(two.failed, [1, 3]);
        assert_eq!(two.short(), "pipe: stage 1 exited 1, stage 3 exited 3");
        let note = failure.note();
        assert!(
            note.contains("last stage's") && note.contains("2 0 0"),
            "{note}"
        );
    }

    /// What is said of a search whose words are nowhere: only a stage that
    /// sent its stderr away "discarded" it, and no error line is claimed to
    /// exist where the result holds none.
    #[test]
    fn what_is_said_when_nothing_says_why_follows_what_the_result_holds() {
        let mut failure = pipe_failure(&[2, 0], &[true, false]).expect("a failed search");
        let said = |failure: &PipeFailure| failure.search_error(None).expect("an error");
        assert!(said(&failure).contains("error output was discarded"));
        failure.unexplained = Unexplained::NoErrorLine;
        let error = said(&failure);
        assert!(
            error.contains("no error line from it reached this result"),
            "{error}"
        );
        assert!(
            !error.contains("tied") && !error.contains("discarded"),
            "{error}"
        );
        failure.unexplained = Unexplained::Untied;
        assert!(said(&failure).contains("cannot be tied to that stage"));
    }

    /// Turn 2 of session 1ead766d: `grep -E "…eval(" | grep -v … | grep -v …
    /// | grep -v … | head -30` printed only its banner. The first grep could
    /// not read its pattern (exit 2), and the three `grep -v` after it
    /// matched nothing in no input (exit 1), and the result said `exit=0
    /// (pipe: stage 1 exited 2, stage 2 exited 1, …)`: an `ok` that read as
    /// no matches. A search that exits 2 fails the call; one that exits 1
    /// found nothing, which is no failure to name.
    #[test]
    fn a_search_that_failed_is_an_error_and_one_that_matched_nothing_is_not() {
        let command = "cd /Users/camilo/Development/lulu-coding-agent\n\
             echo \"===== EVAL / RUNTIME / DYNAMIC =====\"\n\
             grep -rn --include=*.rs -E \"eval|eval\\(|eval_command|eval(\" . | grep -v '/target/' | grep -v '/tests/' | grep -v '\\.rs:.*//' | head -30";
        let searches = search_stages(command, 5);
        assert_eq!(searches, [true, true, true, true, false]);
        let failure = pipe_failure(&[2, 1, 1, 1, 0], &searches).expect("a failed search");
        assert_eq!(failure.failed, [1]);
        assert_eq!(failure.short(), "pipe: stage 1 exited 2");
        let error = failure.search_error(None).expect("a search error");
        assert!(
            error.starts_with("search failed (exit 2), not zero matches"),
            "{error}"
        );
        // Matching nothing is the answer of a search, not a failure.
        assert_eq!(
            pipe_failure(&[1, 1, 0], &search_stages("grep a . | grep -v b | head", 3)),
            None
        );
        // Not a search: the exit of 1 is a failure, and not a search's.
        let other = pipe_failure(&[1, 0], &search_stages("false | cat", 2)).expect("failed");
        assert_eq!(other.search_error(None), None);
        // A line whose last pipeline is not the one the codes are of.
        assert_eq!(search_stages("grep a . | head", 3), [false, false, false]);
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
    fn the_head_note_is_said_only_at_exactly_the_limit() {
        let thirty = "hit\n".repeat(30);
        let notes = head_cap_notes("grep -rn x . | head -30", &thirty);
        let [note] = notes.as_slice() else {
            panic!("one note: {notes:?}");
        };
        assert!(note.starts_with("output stopped at `head -30`"), "{note}");
        assert!(note.contains("floors, not totals"), "{note}");
        assert!(note.contains("`text_search`"), "{note}");
        // The cap was not reached: the output is whole.
        assert!(head_cap_notes("grep -rn x . | head -30", "hit\n").is_empty());
        assert!(head_cap_notes("grep -rn x .", &thirty).is_empty());
    }

    /// Turn 2 of session 1ead766d ran five scans like this one, each behind
    /// an `echo` banner, cut at 60 of 319, 60 of 1603, 40 of 1591, 40 of 853
    /// and 40 of 2984 lines, and none got the note: the banner made the
    /// output one line longer than the limit. In a line of two searches each
    /// cut search is named by its banner.
    #[test]
    fn a_search_behind_a_banner_or_beside_another_gets_its_own_note() {
        let banner = "===== FILESYSTEM / PATH =====";
        let command = format!(
            "cd /Users/camilo/Development/lulu-coding-agent\necho \"{banner}\"\ngrep -rn \
             --include=*.rs -E \"fs::read|fs::write|fs::remove\" . | grep -v '/target/' | \
             grep -v '/tests/' | grep -v '\\.rs:.*//' | head -60"
        );
        let stdout = format!("{banner}\n{}", "./a.rs:1: fs::read\n".repeat(60));
        let notes = head_cap_notes(&command, &stdout);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with(&format!(
                "the output after `{banner}` stopped at `head -60`"
            )),
            "{notes:?}"
        );
        let two = "echo '== env =='; grep -rn env . | head -40; echo '== net =='; \
                   grep -rn net . | head -40";
        let stdout = format!(
            "== env ==\n{}== net ==\n{}",
            "x\n".repeat(40),
            "y\n".repeat(40)
        );
        let notes = head_cap_notes(two, &stdout);
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[1].contains("after `== net ==`"), "{notes:?}");
        // A search before any banner is named by its command.
        let notes = head_cap_notes(
            "grep -rn env . | head -2; echo '== net =='",
            "x\nx\n== net ==\n",
        );
        assert!(
            notes[0].starts_with("the output of `grep -rn env .`"),
            "{notes:?}"
        );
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
