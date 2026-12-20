//! Tests of the repetition watch, one file per topic, and the fixtures they share.

use super::*;

mod fences;
mod holes;
mod loops;
mod report;

const PARAGRAPH: &str = "The configuration file is read once at startup and never reloaded, so a change needs a restart.";

/// The reply, fed in pieces of `step` characters; where it became a loop.
fn loops_at(reply: &str, step: usize) -> Option<usize> {
    let mut watch = RepeatWatch::default();
    let chars: Vec<char> = reply.chars().collect();
    chars
        .chunks(step)
        .find_map(|piece| watch.feed(&piece.iter().collect::<String>()))
}

/// The reply is a loop whatever the size of the pieces it arrives in, and
/// what is kept is the same: returns it.
fn kept_of(reply: &str) -> &str {
    let whole = loops_at(reply, reply.len()).expect("a loop");
    for step in [1, 5, 16, 17, 64] {
        assert_eq!(loops_at(reply, step), Some(whole), "pieces of {step}");
    }
    &reply[..whole]
}
