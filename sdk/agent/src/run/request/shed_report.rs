//! What shedding took from a request to fit the window, for the trace
//! ([`RunEvent::Shed`]): the results cut to a stub, the call each answered
//! (by its label), and the tokens freed. It only measures: the request is
//! shed as before.
//!
//! The carried conversation is shed again on every request that needs the
//! room (the request is built from it each time), so a result is said once,
//! the first time a request goes without it ([`ShedSaid`]): the aside marks
//! the moment, not every repeat.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};

use model::{Message, Part};

use crate::run::RunEvent;

/// The results a run's requests were already said to go without: a call and
/// the body it had.
pub(in crate::run) type ShedSaid = HashSet<(String, u64)>;

/// One tool result of a request, where it is: its call, its size and a
/// hash of its body.
#[derive(Debug, Clone)]
struct Result {
    call: String,
    size: usize,
    body: u64,
}

fn hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// The tool results of `messages`, in order. Shedding changes a result's
/// text, never where it is, so two of these taken before and after compare
/// place by place.
fn results(messages: &[Message]) -> Vec<Result> {
    messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { call_id, content } => Some(Result {
                call: call_id.clone(),
                size: content.len(),
                body: hash(content),
            }),
            _ => None,
        })
        .collect()
}

/// The label of the call the `nth` tool result of `messages` answered: the
/// last call with its id before it (an engine may give `call_0` in every
/// reply, and the carried conversation holds earlier turns' calls), read
/// by `label`.
fn label_of(
    messages: &[Message],
    nth: usize,
    label: &dyn Fn(&str, &serde_json::Value) -> String,
) -> Option<String> {
    let mut seen = 0;
    let mut calls: Vec<(&str, &str, &serde_json::Value)> = Vec::new();
    for part in messages.iter().flat_map(|message| &message.parts) {
        match part {
            Part::ToolCall { id, name, args } => calls.push((id, name, args)),
            Part::ToolResult { call_id, .. } => {
                if seen == nth {
                    return calls
                        .iter()
                        .rev()
                        .find(|(id, ..)| *id == call_id)
                        .map(|(_, name, args)| label(name, args));
                }
                seen += 1;
            }
            _ => {}
        }
    }
    None
}

/// The shedding of one request, as it goes: measured before its first cut
/// and after its last, once for the history and once for the request.
#[derive(Debug, Default)]
pub(super) struct ShedReport {
    results: usize,
    tokens: usize,
    calls: Vec<String>,
    /// The size and the results before the first cut of the pass under way.
    start: Option<(usize, Vec<Result>)>,
}

impl ShedReport {
    /// A cut is about to be made to `messages`, `tokens` in size: the first
    /// of a pass marks where it began.
    pub(super) fn before(&mut self, tokens: usize, messages: &[Message]) {
        if self.start.is_none() {
            self.start = Some((tokens, results(messages)));
        }
    }

    /// The pass ended with `messages`, `tokens` in size: each result cut
    /// since its start that no earlier request was said to go without
    /// (`said`) counts, named by `label`. Nothing, when no cut was made.
    pub(super) fn after(
        &mut self,
        tokens: usize,
        messages: &[Message],
        said: &mut ShedSaid,
        label: &dyn Fn(&str, &serde_json::Value) -> String,
    ) {
        let Some((was, before)) = self.start.take() else {
            return;
        };
        let mut new = false;
        for (nth, (old, now)) in before.into_iter().zip(results(messages)).enumerate() {
            if old.size == now.size || !said.insert((old.call.clone(), old.body)) {
                continue;
            }
            new = true;
            self.results += 1;
            self.calls
                .push(label_of(messages, nth, label).unwrap_or(old.call));
        }
        // What a repeat of an earlier cut frees is no news either.
        if new {
            self.tokens += was.saturating_sub(tokens);
        }
    }

    /// What request `n` had shed to fit, when anything was the first time.
    pub(super) fn event<O>(self, n: u32) -> Option<RunEvent<O>> {
        (self.results > 0).then_some(RunEvent::Shed {
            n,
            results: self.results,
            tokens: self.tokens,
            calls: self.calls,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, path: &str) -> Message {
        Message::new(
            model::Role::Assistant,
            vec![Part::ToolCall {
                id: id.to_string(),
                name: "read".to_string(),
                args: serde_json::json!({ "path": path }),
            }],
        )
    }

    fn result(call: &str, body: &str) -> Message {
        Message::new(
            model::Role::User,
            vec![Part::ToolResult {
                call_id: call.to_string(),
                content: body.into(),
            }],
        )
    }

    fn label(name: &str, args: &serde_json::Value) -> String {
        format!("{name} {}", args["path"].as_str().unwrap_or_default())
    }

    /// Replies that all name their call `call_0`: each result cut is named by
    /// the call it answered, one entry a result; a repeat of the same cut on
    /// the next request is not said again.
    #[test]
    fn each_result_cut_is_named_by_its_own_call_once() {
        let mut said = ShedSaid::new();
        let before = [
            call("call_0", "a.rs"),
            result("call_0", "long body a"),
            call("call_0", "b.rs"),
            result("call_0", "long body b"),
            call("call_0", "c.rs"),
            result("call_0", "x"),
        ];
        let mut after = before.clone();
        after[1] = result("call_0", "stub");
        after[3] = result("call_0", "stub");
        let mut report = ShedReport::default();
        report.before(100, &before);
        // A second cut of the same pass does not move its start.
        report.before(90, &before);
        report.after(70, &after, &mut said, &label);
        // A pass with no cut says nothing.
        report.after(10, &after, &mut said, &label);
        let Some(RunEvent::<String>::Shed {
            n,
            results,
            tokens,
            calls,
        }) = report.event(3)
        else {
            panic!("results were shed");
        };
        assert_eq!((n, results, tokens), (3, 2, 30));
        assert_eq!(calls, ["read a.rs", "read b.rs"]);
        // The next request sheds the same results again: nothing to say.
        let mut again = ShedReport::default();
        again.before(100, &before);
        again.after(70, &after, &mut said, &label);
        assert!(again.event::<String>(4).is_none());
        assert!(ShedReport::default().event::<String>(1).is_none());
    }
}
