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
    /// Where the call that is open (`open`, `fenced`, or its opener on the
    /// line being streamed) began, in bytes.
    pub(super) since: usize,
    /// The calls that have closed: each leaves a line of its own among the
    /// lines, so that no block reads across one.
    pub(super) closed: usize,
}
