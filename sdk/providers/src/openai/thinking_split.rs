//! Inline reasoning-tag splitter for `OpenAI`-style streamed text, extracted
//! from `openai.rs`. `stream` drives [`ThinkingSplit`]; `partial_tag_start`
//! is private to this module.

/// Streaming splitter for inline `<thinking>…</thinking>` markers.
///
/// Models served by OpenAI-compatible endpoints sometimes reason inline,
/// between literal tags, instead of in a separate reasoning field. The tag
/// bytes leak into the rendered text unless we recognize them inline and
/// re-route the inner content to `ThinkingDelta`.
///
/// Handles tags split across chunk boundaries by retaining a tail of
/// at most `tag.len()-1` bytes that could still be the start of a
/// matching tag.
pub(crate) struct ThinkingSplit {
    /// When `Some`, we are inside a reasoning block and route bytes to
    /// `ThinkingDelta` until this exact closing tag is seen.
    active_close: Option<&'static str>,
    pending: String,
}

impl ThinkingSplit {
    /// Reasoning-delimiter tag pairs models emit inline as raw text.
    /// `<thinking>` is the wrapper lulu once replayed prior
    /// `Part::Thinking` as, which a model may still write; `<think>` and
    /// `<reasoning>` are the common variants weak local reasoning models
    /// produce. Without recognizing
    /// them, the inner reasoning leaks into the rendered answer instead of
    /// the thinking block.
    const PAIRS: &'static [(&'static str, &'static str)] = &[
        ("<thinking>", "</thinking>"),
        ("<think>", "</think>"),
        ("<reasoning>", "</reasoning>"),
    ];

    pub(crate) fn new() -> Self {
        Self {
            active_close: None,
            pending: String::new(),
        }
    }

    pub(crate) fn push(&mut self, chunk: &str) -> (String, String) {
        let mut buf = std::mem::take(&mut self.pending);
        buf.push_str(chunk);

        let mut text_out = String::new();
        let mut think_out = String::new();

        loop {
            // Inside a reasoning block: route to thinking until its closer.
            if let Some(close) = self.active_close {
                if let Some(idx) = buf.find(close) {
                    think_out.push_str(&buf[..idx]);
                    buf.replace_range(..idx + close.len(), "");
                    self.active_close = None;
                    continue;
                }
                let split = partial_tag_start(&buf, close);
                think_out.push_str(&buf[..split]);
                self.pending = buf[split..].to_string();
                break;
            }

            // Not in a block: route to text until the earliest opener of any
            // recognized pair. `<think>` can't false-match inside `<thinking>`
            // (the trailing `>` differs), so earliest-by-index is unambiguous.
            let mut earliest: Option<(usize, &'static str, &'static str)> = None;
            for &(open, close) in Self::PAIRS {
                if let Some(i) = buf.find(open) {
                    if earliest.is_none_or(|(j, _, _)| i < j) {
                        earliest = Some((i, open, close));
                    }
                }
            }
            if let Some((idx, open, close)) = earliest {
                text_out.push_str(&buf[..idx]);
                buf.replace_range(..idx + open.len(), "");
                self.active_close = Some(close);
                continue;
            }

            // No opener present: hold the longest tail that could still be the
            // start of ANY opener (smallest split across the pairs).
            let split = Self::PAIRS
                .iter()
                .map(|&(open, _)| partial_tag_start(&buf, open))
                .min()
                .unwrap_or(buf.len());
            text_out.push_str(&buf[..split]);
            self.pending = buf[split..].to_string();
            break;
        }

        (text_out, think_out)
    }

    pub(crate) fn finish(&mut self) -> (String, String) {
        let rest = std::mem::take(&mut self.pending);
        if self.active_close.is_some() {
            (String::new(), rest)
        } else {
            (rest, String::new())
        }
    }
}

/// Smallest index `i` into `buf` such that `buf[i..]` is a non-empty
/// prefix of `tag`. If no such index exists, returns `buf.len()` (the
/// whole buffer can be safely emitted).
fn partial_tag_start(buf: &str, tag: &str) -> usize {
    for i in 0..buf.len() {
        if !buf.is_char_boundary(i) {
            continue;
        }
        let tail = &buf[i..];
        if !tail.is_empty() && tag.starts_with(tail) {
            return i;
        }
    }
    buf.len()
}

#[cfg(test)]
mod thinking_split_tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn passes_plain_text() {
        let mut s = ThinkingSplit::new();
        let (t, th) = s.push("hello world");
        assert_eq!(t, "hello world");
        assert_eq!(th, "");
    }

    #[test]
    fn splits_single_chunk() {
        let mut s = ThinkingSplit::new();
        let (t, th) = s.push("a<thinking>b</thinking>c");
        assert_eq!(t, "ac");
        assert_eq!(th, "b");
    }

    #[test]
    fn splits_across_chunks() {
        let mut s = ThinkingSplit::new();
        let (t1, th1) = s.push("a<thin");
        assert_eq!(t1, "a");
        assert_eq!(th1, "");
        let (t2, th2) = s.push("king>reason</think");
        assert_eq!(t2, "");
        assert_eq!(th2, "reason");
        let (t3, th3) = s.push("ing>tail");
        assert_eq!(t3, "tail");
        assert_eq!(th3, "");
    }

    #[test]
    fn holds_back_only_tag_prefix() {
        let mut s = ThinkingSplit::new();
        // Trailing "<" could be the start of `<thinking>` — must stay pending.
        let (t, th) = s.push("hello <");
        assert_eq!(t, "hello ");
        assert_eq!(th, "");
        let (t2, _) = s.push(" world");
        assert_eq!(t2, "< world");
    }

    #[test]
    fn flushes_partial_on_finish() {
        let mut s = ThinkingSplit::new();
        let _ = s.push("hello <thin");
        let (t, th) = s.finish();
        assert_eq!(t, "<thin");
        assert_eq!(th, "");
    }

    // The short `<think>` form most local reasoning models emit must route to
    // thinking, not leak into the answer text.
    #[test]
    fn splits_short_think_tag() {
        let mut s = ThinkingSplit::new();
        let (t, th) = s.push("a<think>b</think>c");
        assert_eq!(t, "ac");
        assert_eq!(th, "b");
    }

    #[test]
    fn splits_reasoning_tag() {
        let mut s = ThinkingSplit::new();
        let (t, th) = s.push("x<reasoning>why</reasoning>y");
        assert_eq!(t, "xy");
        assert_eq!(th, "why");
    }

    // `<think>` must not false-match inside `<thinking>`; the long form still
    // pairs with its own `</thinking>` closer.
    #[test]
    fn long_thinking_tag_still_pairs_correctly() {
        let mut s = ThinkingSplit::new();
        let (t, th) = s.push("p<thinking>q</thinking>r");
        assert_eq!(t, "pr");
        assert_eq!(th, "q");
    }

    // Ambiguous `<think` tail (could be `<think>` or `<thinking>`) is held
    // until the next chunk disambiguates.
    #[test]
    fn holds_ambiguous_think_prefix() {
        let mut s = ThinkingSplit::new();
        let (t, _) = s.push("hi <think");
        assert_eq!(t, "hi ");
        let (t2, th2) = s.push("ing>deep</thinking> done");
        assert_eq!(t2, " done");
        assert_eq!(th2, "deep");
    }
}
