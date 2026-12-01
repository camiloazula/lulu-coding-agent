//! What shedding took from a request to fit the window, for the trace
//! ([`RunEvent::Shed`]): the results cut to a stub, the calls they answered,
//! and the tokens freed. It only measures: the request is shed as before.

use model::{Message, Part};

use super::RunEvent;

/// The tool results of `messages`, in order: each one's call and its size.
/// Shedding changes a result's text, never where it is, so two of these
/// taken before and after compare place by place.
fn results(messages: &[Message]) -> Vec<(&str, usize)> {
    messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { call_id, content } => Some((call_id.as_str(), content.len())),
            _ => None,
        })
        .collect()
}

/// The shedding of one request, as it goes: measured before its first cut
/// and after its last, once for the history and once for the request.
#[derive(Debug, Default)]
pub(super) struct ShedReport {
    results: usize,
    tokens: usize,
    calls: Vec<String>,
    /// The size and the results before the first cut of the pass under way.
    start: Option<(usize, Vec<(String, usize)>)>,
}

impl ShedReport {
    /// A cut is about to be made to `messages`, `tokens` in size: the first
    /// of a pass marks where it began.
    pub(super) fn before(&mut self, tokens: usize, messages: &[Message]) {
        if self.start.is_none() {
            let results = results(messages)
                .into_iter()
                .map(|(call, size)| (call.to_string(), size))
                .collect();
            self.start = Some((tokens, results));
        }
    }

    /// The pass ended with `messages`, `tokens` in size: what changed since
    /// its start counts. Nothing, when no cut was made.
    pub(super) fn after(&mut self, tokens: usize, messages: &[Message]) {
        let Some((was, before)) = self.start.take() else {
            return;
        };
        self.tokens += was.saturating_sub(tokens);
        for ((call, size), (_, now)) in before.into_iter().zip(results(messages)) {
            if size != now {
                self.results += 1;
                if !self.calls.contains(&call) {
                    self.calls.push(call);
                }
            }
        }
    }

    /// What request `n` had shed, when anything was.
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

    fn result(call: &str, body: &str) -> Message {
        Message::new(
            model::Role::User,
            vec![Part::ToolResult {
                call_id: call.to_string(),
                content: body.into(),
            }],
        )
    }

    #[test]
    fn the_results_cut_and_the_tokens_freed_are_counted_once_a_pass() {
        let mut report = ShedReport::default();
        let before = [
            result("a", "long body"),
            result("b", "long body"),
            result("c", "x"),
        ];
        report.before(100, &before);
        // A second cut of the same pass does not move its start.
        report.before(90, &before);
        let after = [
            result("a", "stub"),
            result("b", "long body"),
            result("c", "x"),
        ];
        report.after(70, &after);
        // A pass with no cut says nothing.
        report.after(10, &after);
        let Some(RunEvent::<String>::Shed {
            n,
            results,
            tokens,
            calls,
        }) = report.event(3)
        else {
            panic!("a result was shed");
        };
        assert_eq!(
            (n, results, tokens, calls),
            (3, 1, 30, vec!["a".to_string()])
        );
        assert!(ShedReport::default().event::<String>(1).is_none());
    }
}
