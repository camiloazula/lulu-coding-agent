//! The timeout guard for `bash`. A command that timed out is refused when it is
//! retried unchanged at a timeout no larger than the one that killed it. A
//! trailing pipe (`| tail -n 20`) or `2>&1` does not make it a different
//! command: those are how a model re-runs a killed command.
//!
//! The guard belongs to this capability, not to the agent's run loop. Its slot
//! lives in the session's `SessionState`, beside the bash working directory, so
//! there is no process-wide state, and nothing outside `io` has to know what a
//! `bash` argument means. It is a redirect, never a dead end: the refusal names
//! the timeout to pass, and at the maximum nothing is refused.

use std::sync::{Mutex, PoisonError};

use crate::tools::bash::MAX_BASH_TIMEOUT_SECS;

/// The name of the guard's slot in a session's `SessionState` (the owner is
/// the io capability's `STATE_OWNER`).
pub(crate) const GUARD_NAME: &str = "bash-timeout";

/// The last `bash` call, and it timed out: its command in comparable form and
/// the timeout that killed it, in seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TimedOut {
    command: String,
    secs: u32,
}

impl TimedOut {
    pub(crate) fn new(command: &str, secs: u32) -> Self {
        Self {
            command: comparable(command),
            secs,
        }
    }
}

/// The session's guard slot. A call that completes clears it and a timeout
/// replaces it, so it holds only the most recent `bash` call, and only while
/// that call was killed. A command that finished in time is never refused.
#[derive(Debug, Default)]
pub(crate) struct TimeoutGuard(Mutex<Option<TimedOut>>);

impl TimeoutGuard {
    pub(crate) fn last(&self) -> Option<TimedOut> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn record_timeout(&self, command: &str, secs: u32) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(TimedOut::new(command, secs));
    }

    pub(crate) fn record_completed(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// The refusal for running `command` at `secs`, or `None` to run it. A call is
/// refused only when it repeats the command that timed out, at a timeout no
/// larger than that one's, and that timeout was below the maximum. At the
/// maximum there is no larger timeout to ask for, so nothing is refused: the
/// timeout message gives the background advice instead.
pub(crate) fn refusal(last: Option<&TimedOut>, command: &str, secs: u32) -> Option<String> {
    let last = last?;
    if last.command != comparable(command) || last.secs >= MAX_BASH_TIMEOUT_SECS || secs > last.secs
    {
        return None;
    }
    let killed_at = last.secs;
    Some(format!(
        "not run: this command was killed at its {killed_at}s timeout, and running it again at \
         {secs}s is refused. Pass a `timeout` above {killed_at} (up to {MAX_BASH_TIMEOUT_SECS} \
         seconds) for it to run."
    ))
}

/// The command in the form the guard compares: `2>&1` removed, trailing
/// pipeline filters dropped, and whitespace collapsed. The filter rule is
/// deliberately broad: ANY trailing pipe stage with no `;`, `&`, `|` or newline
/// in it is dropped, so `make | tee log` and `producer | xargs rm` compare as
/// `make` and `producer`, and a retry through them is refused like a retry
/// through `| tail`. A stage holding a separator is kept, so `make && make test | tail`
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

    const LIMIT: u32 = MAX_BASH_TIMEOUT_SECS;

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
        // effects are refused as a retry too. Pinned so a narrowing is a choice.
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
    fn no_timeout_on_record_means_no_refusal() {
        assert_eq!(refusal(None, "just verify", 30), None);
    }

    #[test]
    fn the_same_command_at_the_same_or_a_smaller_timeout_is_refused() {
        let last = TimedOut::new("just verify", 30);
        assert!(refusal(Some(&last), "just verify", 30).is_some());
        assert!(refusal(Some(&last), "just verify", 5).is_some());
        assert!(refusal(Some(&last), "just verify | tail -n 20", 30).is_some());
        assert!(refusal(Some(&last), "just verify 2>&1 | grep FAIL", 1).is_some());
    }

    #[test]
    fn a_larger_timeout_runs() {
        let last = TimedOut::new("just verify", 30);
        assert_eq!(refusal(Some(&last), "just verify", 31), None);
        assert_eq!(refusal(Some(&last), "just verify | tail", 120), None);
    }

    #[test]
    fn a_different_command_runs() {
        let last = TimedOut::new("just verify", 30);
        assert_eq!(refusal(Some(&last), "just test", 30), None);
        assert_eq!(refusal(Some(&last), "just verify --fast", 30), None);
    }

    #[test]
    fn nothing_is_refused_at_the_maximum() {
        // A command killed at the maximum is never refused, however the retry
        // is written: there is no larger timeout to redirect it to.
        let last = TimedOut::new("sleep 1000", LIMIT);
        assert_eq!(refusal(Some(&last), "sleep 1000", LIMIT), None);
        assert_eq!(refusal(Some(&last), "sleep 1000 | tail", LIMIT), None);
        assert_eq!(refusal(Some(&last), "sleep 1000", 30), None);
    }

    #[test]
    fn the_refusal_names_the_timeout_to_pass() {
        let last = TimedOut::new("cargo test", 45);
        let message = refusal(Some(&last), "cargo test | tail -n 20", 45).expect("refused");
        assert!(message.contains("killed at its 45s timeout"), "{message}");
        assert!(message.contains("above 45"), "{message}");
        assert!(message.contains(&LIMIT.to_string()), "{message}");
        assert!(message.contains("refused"), "{message}");
    }

    #[test]
    fn a_completed_call_clears_the_slot() {
        let guard = TimeoutGuard::default();
        assert_eq!(guard.last(), None);
        guard.record_timeout("cargo test | tail", 30);
        assert_eq!(guard.last(), Some(TimedOut::new("cargo test", 30)));
        guard.record_completed();
        assert_eq!(guard.last(), None);
    }
}
