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
mod tests;
