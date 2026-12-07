//! The repeat guard for `bash`. A command sent again while its own job still
//! runs is answered with that job's status instead of a duplicate run: a
//! trailing pipe (`| tail -n 20`) or `2>&1` does not make it a different
//! command, because those are how a model re-sends a command it was told is
//! running.
//!
//! The guard belongs to this capability, not to the agent's run loop: the
//! session's job is kept in its `SessionState` (`capabilities_core::jobs`), and
//! nothing outside `io` has to know what a `bash` argument means. It is a
//! redirect, never a dead end: the answer names the job, and `wait`.

/// The command in the form the guard compares: `2>&1` removed, trailing
/// pipeline filters dropped, and whitespace collapsed. The filter rule is
/// deliberately broad: ANY trailing pipe stage with no `;`, `&`, `|` or newline
/// in it is dropped, so `make | tee log` and `producer | xargs rm` compare as
/// `make` and `producer`, and a re-send through them is the same command as
/// one through `| tail`. A stage holding a separator is kept, so `make && make test | tail`
/// compares as `make && make test`, and `a | b && c` keeps its middle pipe.
/// Pipes inside quotes, parentheses or backticks do not split.
pub(crate) fn comparable(command: &str) -> String {
    let without_stderr = command.replace("2>&1", " ");
    let mut segments: Vec<&str> = split_pipes(&without_stderr);
    while segments.len() > 1 && segments.last().is_some_and(|last| is_filter(last)) {
        segments.pop();
    }
    segments
        .iter()
        .map(|segment| segment.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Whether `command` is the command the running job was started with.
pub(crate) fn is_the_jobs(job_command: &str, command: &str) -> bool {
    comparable(job_command) == comparable(command)
}

fn is_filter(segment: &str) -> bool {
    !segment.contains([';', '&', '|', '\n'])
}

/// Split `command` at its top-level single pipes. `||` is not a pipe, and a
/// backslash escapes the byte after it outside single quotes.
pub(crate) fn split_pipes(command: &str) -> Vec<&str> {
    let bytes = command.as_bytes();
    let mut segments = Vec::new();
    let mut start = 0;
    let mut quote: Option<u8> = None;
    let mut depth = 0_usize;
    let mut backtick = false;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        match quote {
            Some(open) => {
                if byte == b'\\' && open == b'"' {
                    i += 2;
                    continue;
                }
                if byte == open {
                    quote = None;
                }
            }
            None => match byte {
                b'\\' => {
                    i += 2;
                    continue;
                }
                b'\'' | b'"' => quote = Some(byte),
                b'`' => backtick = !backtick,
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b'|' if depth == 0 && !backtick => {
                    if bytes.get(i + 1) == Some(&b'|') {
                        i += 2;
                        continue;
                    }
                    segments.push(&command[start..i]);
                    start = i + 1;
                }
                _ => {}
            },
        }
        i += 1;
    }
    segments.push(&command[start..]);
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(command: &str) -> String {
        comparable(command)
    }

    #[test]
    fn trailing_pipes_and_stderr_redirects_are_not_part_of_the_command() {
        assert_eq!(key("just verify | tail -n 20"), "just verify");
        assert_eq!(key("just verify | head -n 5 | grep FAIL"), "just verify");
        assert_eq!(key("cargo test 2>&1 | grep FAIL"), "cargo test");
        assert_eq!(key("cargo test 2>&1"), "cargo test");
        assert_eq!(key("cargo test 2>&1|tail"), "cargo test");
        assert_eq!(key("make && make test | tail"), "make && make test");
    }

    #[test]
    fn any_trailing_pipe_stage_counts_as_a_filter_tee_and_xargs_included() {
        // The rule is any trailing stage, not a list of filters: these side
        // effects are the same command too. Pinned so a narrowing is a choice.
        assert_eq!(key("make | tee build.log"), "make");
        assert_eq!(key("producer | xargs rm"), "producer");
    }

    #[test]
    fn a_pipe_that_is_not_a_trailing_filter_stays_in_the_command() {
        // The last segment has `&&`, so the pipe before it is part of the
        // command, not a filter on it.
        assert_eq!(key("a | b && c"), "a | b && c");
        assert_eq!(key("a | b; c"), "a | b; c");
    }

    #[test]
    fn pipes_inside_quotes_parentheses_and_backticks_do_not_split() {
        assert_eq!(key("echo \"a|b\""), "echo \"a|b\"");
        assert_eq!(key("echo 'a | b'"), "echo 'a | b'");
        assert_eq!(key("echo $(a | b)"), "echo $(a | b)");
        assert_eq!(key("echo `a | b`"), "echo `a | b`");
        assert_eq!(key("echo \"x\" | tail"), "echo \"x\"");
    }

    #[test]
    fn logical_or_is_not_a_pipe() {
        assert_eq!(key("a || b"), "a || b");
        assert_eq!(key("a || b | tail"), "a || b");
    }

    #[test]
    fn spacing_does_not_make_a_different_command() {
        assert_eq!(key("cargo   test"), key("cargo test"));
        assert_eq!(key("a |b"), key("a | b"));
        assert_eq!(key("just verify|tail"), key("just verify"));
    }

    #[test]
    fn different_commands_compare_apart() {
        assert_ne!(key("just verify"), key("just test"));
        assert_ne!(key("cargo test -p io"), key("cargo test"));
    }

    #[test]
    fn a_re_sent_command_is_the_jobs_however_its_output_is_filtered() {
        assert!(is_the_jobs("just verify", "just verify"));
        assert!(is_the_jobs("just verify", "just verify | tail -n 20"));
        assert!(is_the_jobs("just verify 2>&1", "just   verify"));
        assert!(!is_the_jobs("just verify", "just test"));
        assert!(!is_the_jobs("just verify", "just verify --fast"));
    }
}
