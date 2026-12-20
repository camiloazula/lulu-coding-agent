//! Where the repetition watch stands among tool calls written as text.

/// A tool call written as text has opened (`<function=…>`, `<tool_call>`):
/// its body is the call's argument, a file's lines say what they say, and the
/// call is the point of the reply, as a native one is. The watch is off until
/// the call's closing tag ends a line, and past `CALL_BYTES` with none it
/// reads the call as a fence.
#[derive(Default)]
pub(super) struct CallText {
    /// A call has opened outside a fence and not closed.
    pub(super) open: bool,
    /// A call has opened inside the fenced block that is open: until the block
    /// closes, it is a call's argument, not prose. The fences inside it (a
    /// markdown file being written) do not close the block; the first bare one
    /// after the call has closed (`fence_closed`) does.
    pub(super) fenced: bool,
    pub(super) fence_closed: bool,
    /// The `<parameter=…>` tags of the call that have no `</parameter>` yet:
    /// the tool recovery reads a parameter's value up to its closing tag, so
    /// while one is open a closing tag at the end of a line is the value's.
    pub(super) parameters: usize,
    /// Where the call that is open (`open`, `fenced`, or its opener on the
    /// line being streamed) began, in bytes.
    pub(super) since: usize,
    /// The calls that have closed: each leaves a line of its own among the
    /// lines, so that no block reads across one.
    pub(super) closed: usize,
}

impl CallText {
    /// A call begins: no parameter is open.
    pub(super) fn begin(&mut self, at: usize) {
        self.since = at;
        self.parameters = 0;
    }

    /// Count the parameter tags of a line of the call, in the order they stand.
    pub(super) fn count_parameters(&mut self, line: &str) {
        let lower = line.to_ascii_lowercase();
        let mut tags: Vec<(usize, bool)> = lower
            .match_indices("<parameter=")
            .map(|(at, _)| (at, true))
            .chain(
                lower
                    .match_indices("</parameter>")
                    .map(|(at, _)| (at, false)),
            )
            .collect();
        tags.sort_unstable();
        for (_, opens) in tags {
            self.parameters = if opens {
                self.parameters + 1
            } else {
                self.parameters.saturating_sub(1)
            };
        }
    }
}
