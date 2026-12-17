//! Inline reasoning-tag splitter for `OpenAI`-style streamed text, extracted
//! from `openai.rs`. `stream` drives [`ThinkingSplit`]; `partial_tag_start`
//! is private to this module.

/// A run of what a chunk held, in the order the model wrote it: text of the
/// reply, or thinking from between a pair of tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(String),
    Thinking(String),
}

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

    /// What `chunk` holds, with what was held back of the last one, as
    /// pieces in the order written: none empty, and no two neighbours of one
    /// kind.
    pub(crate) fn push(&mut self, chunk: &str) -> Vec<Piece> {
        let mut buf = std::mem::take(&mut self.pending);
        buf.push_str(chunk);

        let mut pieces = Vec::new();

        loop {
            // Inside a reasoning block: route to thinking until its closer.
            if let Some(close) = self.active_close {
                if let Some(at) = buf.find(close) {
                    add(&mut pieces, &buf[..at], Piece::Thinking);
                    buf.replace_range(..at + close.len(), "");
                    self.active_close = None;
                    continue;
                }
                let split = partial_tag_start(&buf, close);
                add(&mut pieces, &buf[..split], Piece::Thinking);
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
            if let Some((at, open, close)) = earliest {
                add(&mut pieces, &buf[..at], Piece::Text);
                buf.replace_range(..at + open.len(), "");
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
            add(&mut pieces, &buf[..split], Piece::Text);
            self.pending = buf[split..].to_string();
            break;
        }

        pieces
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

/// Add `run` to `pieces` as a piece of `kind`: nothing when it is empty, and
/// onto the last piece when that is of the same kind.
fn add(pieces: &mut Vec<Piece>, run: &str, kind: fn(String) -> Piece) {
    if run.is_empty() {
        return;
    }
    match (pieces.last_mut(), kind(String::new())) {
        (Some(Piece::Text(last)), Piece::Text(_))
        | (Some(Piece::Thinking(last)), Piece::Thinking(_)) => last.push_str(run),
        _ => pieces.push(kind(run.to_string())),
    }
}

/// Smallest index `i` into `buf` such that `buf[i..]` is a non-empty
/// prefix of `tag`. If no such index exists, returns `buf.len()` (the
/// whole buffer can be safely emitted).
fn partial_tag_start(buf: &str, tag: &str) -> usize {
    for (i, _) in buf.char_indices() {
        let tail = &buf[i..];
        if !tail.is_empty() && tag.starts_with(tail) {
            return i;
        }
    }
    buf.len()
}

#[cfg(test)]
mod thinking_split_tests;
