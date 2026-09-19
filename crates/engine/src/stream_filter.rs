use std::sync::OnceLock;

use regex::Regex;

const TOOL_LEAK_MARKER: &str = "[Calling tool";

/// Tags whose entire content (including the tags themselves) should be
/// hidden from the live TUI stream. Some local models emit these as raw
/// text instead of using the native reasoning channel or tool-call API.
const SUPPRESS_TAGS: &[(&str, &str)] = &[
    ("<thinking", "</thinking>"),
    ("<reasoning", "</reasoning>"),
    ("<tool_call", "</tool_call>"),
    // Some local models (e.g. Nemotron) emit tool calls as
    // `<function=…><parameter=…>…</parameter></function>` text. The run loop
    // recovers these into real calls; hide the raw markup from the screen.
    ("<function", "</function>"),
];

/// Standalone closing meta-tags some weak models spam as plain text — a
/// runaway wall of `</thinking>` with no matching opener for the
/// suppress-block logic to catch. Stripped wherever they appear outside a
/// suppress block, including when split across deltas.
const CLOSE_TAGS: &[&str] = &[
    "</thinking>",
    "</think>",
    "</reasoning>",
    "</tool_call>",
    "</function>",
    "</parameter>",
];

pub struct StreamFilter {
    buf: String,
    /// When `Some(closing)`, we are inside a suppress block and discard
    /// everything until we see that closing tag (case-insensitive).
    suppress_until: Option<&'static str>,
    pub had_leaked: bool,
}

impl StreamFilter {
    pub fn new() -> Self {
        Self {
            buf: String::new(),
            suppress_until: None,
            had_leaked: false,
        }
    }

    /// Compiled once per process (not once per call): this regex is checked
    /// on every streamed text delta, potentially hundreds of times per turn.
    fn leak_re() -> &'static Regex {
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| {
            #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
            Regex::new(r"\[Calling tool[^]]*]").unwrap()
        })
    }

    /// Compiled once per process; see [`Self::leak_re`].
    fn close_re() -> &'static Regex {
        static RE: OnceLock<Regex> = OnceLock::new();
        RE.get_or_init(|| {
            #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
            Regex::new(r"(?i)</\s*(?:thinking|think|reasoning|tool_call|function|parameter)\s*>")
                .unwrap()
        })
    }

    /// Remove complete standalone closing meta-tags from an already-emitted
    /// segment (text outside any suppress block), flagging a leak. The
    /// closer that legitimately ends a `<thinking>…</thinking>` block is
    /// consumed by the suppress logic before this ever sees it.
    fn strip_close(&mut self, s: &str) -> String {
        let cleaned = Self::close_re().replace_all(s, "");
        if cleaned != s {
            self.had_leaked = true;
        }
        cleaned.into_owned()
    }

    pub fn push(&mut self, delta: &str) -> String {
        self.buf.push_str(delta);

        // Strip any complete `[Calling tool …]` markers up-front.
        let re = Self::leak_re();
        let cleaned = re.replace_all(&self.buf, "").to_string();
        if cleaned != self.buf {
            self.had_leaked = true;
        }
        self.buf = cleaned;

        let mut out = String::new();
        loop {
            // Inside a suppress block: discard until we see the closing tag.
            if let Some(closing) = self.suppress_until {
                if let Some(idx) = find_ci(&self.buf, closing) {
                    let drop_end = idx + closing.len();
                    self.buf.drain(..drop_end);
                    self.suppress_until = None;
                    continue;
                }
                // Closing tag not yet streamed. Discard the buffered suppressed
                // content NOW instead of holding the whole block until the
                // closer arrives — retain only the longest tail that could be
                // the split start of the closing tag (a closer split across
                // deltas). This bounds `buf` to O(closing.len()) during
                // suppression; the old "hold everything" path made both this
                // scan and the per-delta leak-regex rescan above O(n²) over a
                // long unclosed `<thinking>`/`<tool_call>` dump.
                let keep = partial_tag_suffix_ci(&self.buf, closing);
                let drop_to = self.buf.len() - keep;
                self.buf.drain(..drop_to);
                return out;
            }

            // Look for the earliest opener of any suppress tag.
            let mut earliest: Option<(usize, &'static str)> = None;
            for &(open_prefix, closing) in SUPPRESS_TAGS {
                if let Some(i) = find_ci(&self.buf, open_prefix) {
                    if earliest.is_none_or(|(j, _)| i < j) {
                        earliest = Some((i, closing));
                    }
                }
            }

            if let Some((i, closing)) = earliest {
                // Emit everything before the opener, minus any orphan closers.
                let prefix: String = self.buf.drain(..i).collect();
                let prefix = self.strip_close(&prefix);
                out.push_str(&prefix);
                // Need to see the closing `>` of the opener before we can
                // drop it. If it hasn't streamed yet, hold the `<…` tail.
                if let Some(gt_rel) = self.buf.find('>') {
                    self.buf.drain(..=gt_rel);
                    self.suppress_until = Some(closing);
                    continue;
                }
                return out;
            }

            // No suppress opener present. Emit everything except a tail that
            // might be the *start* of a future opener, leak marker, or orphan
            // closing tag.
            let hold = partial_suppress_suffix(&self.buf)
                .max(partial_leak_suffix(&self.buf))
                .max(partial_close_suffix(&self.buf));
            let split = self.buf.len() - hold;
            let safe: String = self.buf.drain(..split).collect();
            let safe = self.strip_close(&safe);
            out.push_str(&safe);
            return out;
        }
    }

    pub fn flush(&mut self) -> String {
        let re = Self::leak_re();
        let cleaned = re.replace_all(&self.buf, "").to_string();
        if cleaned != self.buf {
            self.had_leaked = true;
        }
        let mut out = cleaned;
        if let Some(idx) = out.rfind(TOOL_LEAK_MARKER) {
            self.had_leaked = true;
            out = out[..idx].to_string();
        }
        self.buf.clear();
        // An unclosed suppress block (e.g. `<thinking>` with no closer)
        // is discarded — we already swallowed the opener and content; the
        // remaining tail is meta-only.
        if self.suppress_until.is_some() {
            self.suppress_until = None;
            return String::new();
        }
        // Strip any complete orphan closers left in the tail.
        let mut out = self.strip_close(&out);
        // Drop a dangling suppress-opener or orphan-closer prefix at the end.
        let hold = partial_suppress_suffix(&out).max(partial_close_suffix(&out));
        if hold > 0 {
            out.truncate(out.len() - hold);
        }
        out
    }
}

impl Default for StreamFilter {
    fn default() -> Self {
        Self::new()
    }
}

/// Case-insensitive substring search. ASCII-only is fine for our patterns.
fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.len() > h.len() {
        return None;
    }
    'outer: for i in 0..=h.len() - n.len() {
        for j in 0..n.len() {
            if !h[i + j].eq_ignore_ascii_case(&n[j]) {
                continue 'outer;
            }
        }
        return Some(i);
    }
    None
}

/// Largest suffix of `s` that is a prefix of any known suppress opener.
/// Used to hold back e.g. `<thi` until the next delta confirms or denies
/// `<thinking>`.
fn partial_suppress_suffix(s: &str) -> usize {
    let mut best = 0;
    for &(open_prefix, _) in SUPPRESS_TAGS {
        let max = open_prefix.len().min(s.len());
        for n in (1..=max).rev() {
            if ends_with_ci(s, &open_prefix[..n]) {
                if n > best {
                    best = n;
                }
                break;
            }
        }
    }
    best
}

/// Largest *strict* suffix of `s` that is a prefix of a closing meta-tag —
/// used to hold back e.g. `</think` until the next delta confirms `</thinking>`.
/// A *complete* closer is excluded here (length capped at `tok.len() - 1`) so
/// it is stripped by [`StreamFilter::strip_close`] rather than held forever.
fn partial_close_suffix(s: &str) -> usize {
    let mut best = 0;
    for &tok in CLOSE_TAGS {
        let max = (tok.len() - 1).min(s.len());
        for n in (1..=max).rev() {
            if ends_with_ci(s, &tok[..n]) {
                if n > best {
                    best = n;
                }
                break;
            }
        }
    }
    best
}

fn partial_leak_suffix(s: &str) -> usize {
    let marker = TOOL_LEAK_MARKER;
    let max = marker.len().min(s.len());
    for n in (1..=max).rev() {
        if s.ends_with(&marker[..n]) {
            return n;
        }
    }
    0
}

/// Longest *strict* suffix of `s` (case-insensitive) that is a prefix of `tag`.
/// Used while suppressing to keep only the bytes that could be the split start
/// of `tag` — everything before them can't contain (or begin) a complete `tag`
/// and is safe to drop. A *complete* `tag` is excluded (`tag.len() - 1` cap);
/// the caller already checked there's no complete closer via `find_ci`. `tag`s
/// are ASCII, so every kept byte is its own char and `s.len() - keep` lands on a
/// char boundary.
fn partial_tag_suffix_ci(s: &str, tag: &str) -> usize {
    let max = tag.len().saturating_sub(1).min(s.len());
    for n in (1..=max).rev() {
        if ends_with_ci(s, &tag[..n]) {
            return n;
        }
    }
    0
}

fn ends_with_ci(s: &str, suffix: &str) -> bool {
    let sb = s.as_bytes();
    let nb = suffix.as_bytes();
    if nb.len() > sb.len() {
        return false;
    }
    let off = sb.len() - nb.len();
    for j in 0..nb.len() {
        if !sb[off + j].eq_ignore_ascii_case(&nb[j]) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_plain_text() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("hello world"), "hello world");
        assert_eq!(f.flush(), "");
    }

    #[test]
    fn strips_closed_thinking_block() {
        let mut f = StreamFilter::new();
        let out = f.push("before <thinking>secret</thinking> after");
        assert_eq!(out, "before  after");
    }

    #[test]
    fn strips_split_across_deltas() {
        let mut f = StreamFilter::new();
        let a = f.push("Hello <thi");
        assert_eq!(a, "Hello ");
        let b = f.push("nking>secret</thinking> world");
        assert_eq!(b, " world");
    }

    #[test]
    fn unclosed_opener_is_discarded() {
        let mut f = StreamFilter::new();
        let a = f.push("<thinking></thinking><tool_call>");
        assert_eq!(a, "");
        assert_eq!(f.flush(), "");
    }

    #[test]
    fn case_insensitive() {
        let mut f = StreamFilter::new();
        let out = f.push("<THINKING>x</Thinking>tail");
        assert_eq!(out, "tail");
    }

    // A long unclosed suppress block streamed as many small deltas must stay
    // fully suppressed and then release the trailing text once the closer
    // finally arrives — even though each delta ends on a partial closer. This
    // is the path that used to hold (and re-scan) the whole growing block every
    // delta (O(n²)); it now drains incrementally, keeping only the partial-tag
    // tail.
    #[test]
    fn long_unclosed_suppress_block_drains_incrementally_then_closes() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("visible <thinking>"), "visible ");
        for _ in 0..1000 {
            // Each delta ends mid-closer (`</thi`); none may leak.
            assert_eq!(f.push("secret reasoning </thi"), "");
        }
        // Closer completes; text after it is emitted normally.
        assert_eq!(f.push("nking> done"), " done");
        assert_eq!(f.flush(), "");
    }

    #[test]
    fn keeps_leak_marker_filtering() {
        let mut f = StreamFilter::new();
        let out = f.push("ok [Calling tool foo] done");
        assert_eq!(out, "ok  done");
        assert!(f.had_leaked);
    }

    #[test]
    fn holds_partial_leak_marker() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("ok [Calling"), "ok ");
        assert_eq!(f.push(" tool x] more"), " more");
    }

    // Regression: a weak model degenerating into a wall of bare `</thinking>`
    // closers (no opener) must be stripped, not leaked to the screen.
    #[test]
    fn strips_orphan_closing_tags() {
        let mut f = StreamFilter::new();
        let out = f.push("</thinking></thinking> </thinking>");
        assert_eq!(out.trim(), "");
        assert_eq!(f.flush(), "");
    }

    #[test]
    fn keeps_real_text_around_orphan_closer() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("Result: 42 </thinking> done"), "Result: 42  done");
    }

    #[test]
    fn strips_orphan_closer_split_across_deltas() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("answer </think"), "answer ");
        assert_eq!(f.push("ing> more"), " more");
        assert_eq!(f.flush(), "");
    }

    #[test]
    fn orphan_closer_is_case_insensitive_and_spaced() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("a </ Thinking > b"), "a  b");
    }

    // A dangling partial closer at flush time is meta — drop it.
    #[test]
    fn flush_drops_dangling_partial_closer() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("done </think"), "done ");
        assert_eq!(f.flush(), "");
    }

    // A `<function=…>…</function>` text tool-call block is hidden from the screen
    // (the run loop recovers it into a real call separately).
    #[test]
    fn strips_function_xml_tool_call_block() {
        let mut f = StreamFilter::new();
        let out = f.push(
            "Let me search. <function=text_search><parameter=pattern>unwrap</parameter></function> ok",
        );
        assert_eq!(out, "Let me search.  ok");
    }

    // Orphan `</parameter>`/`</function>` closers (no opener) are stripped, not leaked.
    #[test]
    fn strips_orphan_function_closers() {
        let mut f = StreamFilter::new();
        assert_eq!(f.push("answer </parameter> </function>").trim(), "answer");
    }
}
