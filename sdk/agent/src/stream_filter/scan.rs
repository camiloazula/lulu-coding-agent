//! What the live filter looks for at the front of a piece of text: a markup
//! tag, a `[Calling tool …]` marker, a code fence. Each scan reads only the
//! text it is given and says when it cannot tell yet (`Partial`, `Wait`): the
//! caller keeps the text and asks again with more, or with `last` set once
//! the stream is over.

use std::sync::OnceLock;

use capabilities_core::{CodeFence, TURN_MARKER_TAGS};

use super::MAX_FENCE_LINE_LEN;

/// The marker some models write in place of a tool call.
const LEAK_MARKER: &str = "[Calling tool";

/// The longest tag, or `[Calling tool …]` marker, looked for, in bytes. Text
/// that runs this long without its closing bracket is prose.
pub(super) const MAX_TAG_LEN: usize = 1024;

/// A tag name the filter knows.
pub(super) struct Tag {
    name: &'static str,
    /// Some local models write the reasoning and tool-call tags in any case;
    /// lulu's own turn markers are matched as the sanitizer matches them:
    /// lowercase only.
    case_insensitive: bool,
    /// A tag that opens a block hidden from the screen up to its closing tag.
    /// The others are only ever stray tags, hidden alone.
    block: bool,
    /// A tag with no block of its own whose opening tag, too, is hidden alone
    /// (`<parameter=…>` outside the call it belongs to).
    stray_open: bool,
}

impl Tag {
    /// Whether an opening tag of this kind begins a block.
    pub(super) fn opens_block(&self) -> bool {
        self.block
    }
}

/// The reasoning and tool-call tags whose blocks some local models write as
/// text instead of using the reasoning channel or the tool-call API. Nemotron
/// writes a call as `<function=…><parameter=…>…</parameter></function>`; the
/// run loop recovers it into a real call, and the raw markup is hidden.
const LEAKED_BLOCKS: [&str; 4] = ["thinking", "reasoning", "tool_call", "function"];

/// Closing tags some weak models spam as plain text with no opener: a runaway
/// wall of `</thinking>`. `<parameter=…>` is hidden when it stands alone, too.
const LEAKED_CLOSERS: [&str; 2] = ["think", "parameter"];

fn tags() -> &'static [Tag] {
    static TAGS: OnceLock<Vec<Tag>> = OnceLock::new();
    TAGS.get_or_init(|| {
        let leaked = |name: &'static str, block| Tag {
            name,
            case_insensitive: true,
            block,
            stray_open: name == "parameter",
        };
        let own = |name| Tag {
            name,
            case_insensitive: false,
            block: true,
            stray_open: false,
        };
        LEAKED_BLOCKS
            .map(|name| leaked(name, true))
            .into_iter()
            .chain(LEAKED_CLOSERS.map(|name| leaked(name, false)))
            .chain(TURN_MARKER_TAGS.map(own))
            .collect()
    })
}

/// A tag name continues through letters, digits and underscores.
fn continues_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

enum Name {
    /// The name, and a byte after it that ends it.
    Full(usize),
    /// The text ends inside the name, or right after it.
    Partial,
    No,
}

impl Tag {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn matches(&self, text: &str) -> Name {
        let (text, name) = (text.as_bytes(), self.name.as_bytes());
        let same = |a: &[u8], b: &[u8]| {
            if self.case_insensitive {
                a.eq_ignore_ascii_case(b)
            } else {
                a == b
            }
        };
        if text.len() < name.len() {
            return if same(text, &name[..text.len()]) {
                Name::Partial
            } else {
                Name::No
            };
        }
        if !same(&text[..name.len()], name) {
            return Name::No;
        }
        match text.get(name.len()) {
            None => Name::Partial,
            Some(byte) if continues_name(*byte) => Name::No,
            Some(_) => Name::Full(name.len()),
        }
    }

    /// Whether this is one of lulu's own markers.
    fn is_own(&self) -> bool {
        !self.case_insensitive
    }

    /// Whether `other` is this tag: a block closes at its own closing tag.
    pub(super) fn is(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// What a `<` begins.
pub(super) enum Angle {
    /// Not a tag the filter knows: the `<` is text.
    Plain,
    /// It may become one with more text.
    Partial,
    /// The stream ended inside a tag's name: it is hidden.
    Cut,
    /// An opening tag of a block, `len` bytes long, `>` included.
    Open(&'static Tag, usize),
    /// A closing tag, `len` bytes long, `>` included.
    Close(&'static Tag, usize),
}

/// Read the tag at the front of `rest`, which starts with `<`. A tag runs to
/// the first `>` (`<turn_incomplete reason="x">` has attributes), as the
/// sanitizer reads one.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn angle(rest: &str, last: bool) -> Angle {
    let bytes = rest.as_bytes();
    // lulu's own markers may be written with spaces after the `<` and after
    // the `/` (`< /lulu_notice>`), as the sanitizer strips them; the other
    // tags only after the `/`.
    let spaces = |from: usize| {
        bytes.get(from..).map_or(0, |tail| {
            tail.iter().take_while(|b| b.is_ascii_whitespace()).count()
        })
    };
    let lead = spaces(1);
    let closing = bytes.get(1) == Some(&b'/');
    let mut name_at = if closing { 2 } else { 1 };
    if closing {
        name_at += spaces(name_at);
    }
    // The name of an own marker, read past any spaces after the `<`.
    let own_closing = bytes.get(1 + lead) == Some(&b'/');
    let mut own_at = 1 + lead;
    if own_closing {
        own_at += 1;
        own_at += spaces(own_at);
    }
    if own_at >= MAX_TAG_LEN {
        return Angle::Plain;
    }
    let mut undecided = false;
    let mut cut = false;
    for tag in tags() {
        let (closing, name_at) = if tag.is_own() {
            (own_closing, own_at)
        } else {
            (closing, name_at)
        };
        if !closing && !tag.block && !tag.stray_open {
            continue;
        }
        match tag.matches(&rest[name_at..]) {
            Name::No => {}
            // Only spaces after the `<` so far: undecided, but a stub only
            // when more than the spaces is cut.
            Name::Partial if tag.is_own() && lead > 0 && name_at == rest.len() => {
                undecided |= !last;
            }
            Name::Partial => cut = true,
            Name::Full(len) => {
                let after = name_at + len;
                match rest[after..].find('>') {
                    Some(gt) if after + gt < MAX_TAG_LEN => {
                        let len = after + gt + 1;
                        return if closing {
                            Angle::Close(tag, len)
                        } else {
                            Angle::Open(tag, len)
                        };
                    }
                    Some(_) => {}
                    None if rest.len() < MAX_TAG_LEN && !last => undecided = true,
                    None => {}
                }
            }
        }
    }
    match (undecided, cut, last) {
        (true, _, _) | (_, true, false) => Angle::Partial,
        // A stream cut off inside `</think` or `<thi`: the stub is meta. A
        // lone `<` or `</` or `<t` is text.
        (_, true, true) if rest.len() >= 3 => Angle::Cut,
        _ => Angle::Plain,
    }
}

/// What a `[` begins.
pub(super) enum Leak {
    Plain,
    /// It may become a marker with more text.
    Partial,
    /// A `[Calling tool …]` marker, `len` bytes long.
    Marker(usize),
    /// The stream ended inside a marker: it is hidden.
    Cut,
}

/// Read the `[Calling tool …]` marker at the front of `rest`, which starts
/// with `[`.
pub(super) fn leak(rest: &str, last: bool) -> Leak {
    if rest.len() < LEAK_MARKER.len() {
        return if LEAK_MARKER.starts_with(rest) && !last {
            Leak::Partial
        } else {
            Leak::Plain
        };
    }
    if !rest.starts_with(LEAK_MARKER) {
        return Leak::Plain;
    }
    match rest.find(']') {
        Some(end) if end < MAX_TAG_LEN => Leak::Marker(end + 1),
        Some(_) => Leak::Plain,
        None if rest.len() >= MAX_TAG_LEN => Leak::Plain,
        None if last => Leak::Cut,
        None => Leak::Partial,
    }
}

/// Whether the line at the front of `rest` opens a fenced code block.
pub(super) enum FenceLine {
    /// Not enough of the line to tell.
    Wait,
    No,
    /// It does: the line is `len` bytes long, newline included.
    Opens(usize, CodeFence),
}

/// How much whitespace may indent a fence, or make a line blank, before the
/// scan gives up on it: what is held waiting stays small.
const MAX_BLANK_SCAN: usize = 256;

/// Look at the line that starts `rest`. Only a line that begins with three or
/// more fence characters needs the whole line (a backtick fence's info string
/// holds no backtick), so any other line is told apart at once, and a line
/// longer than [`MAX_FENCE_LINE_LEN`] is no fence. Each answer depends on the
/// text alone, never on how much of it has arrived.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn fence_line(rest: &str, last: bool) -> FenceLine {
    let newline = rest
        .bytes()
        .take(MAX_FENCE_LINE_LEN + 1)
        .position(|byte| byte == b'\n');
    if newline.is_none() && rest.len() > MAX_FENCE_LINE_LEN {
        return FenceLine::No;
    }
    // Without a newline the line may still grow.
    let waits = newline.is_none() && !last;
    let line = &rest[..newline.unwrap_or(rest.len())];
    let indent = line
        .find(|c: char| !c.is_whitespace())
        .unwrap_or(line.len());
    if indent > MAX_BLANK_SCAN {
        return FenceLine::No;
    }
    let body = &line[indent..];
    let Some(marker) = body.chars().next().filter(|c| matches!(c, '`' | '~')) else {
        return if body.is_empty() && waits {
            FenceLine::Wait
        } else {
            FenceLine::No
        };
    };
    let run = body.chars().take_while(|c| *c == marker).count();
    if run < 3 {
        return if run == body.len() && waits {
            FenceLine::Wait
        } else {
            FenceLine::No
        };
    }
    if marker == '`' && body[run..].contains('`') {
        return FenceLine::No;
    }
    if waits {
        return FenceLine::Wait;
    }
    let len = newline.map_or(rest.len(), |at| at + 1);
    match CodeFence::opening(&rest[..len]) {
        Some(fence) => FenceLine::Opens(len, fence),
        None => FenceLine::No,
    }
}

/// Whether the line after a newline is blank, so a paragraph ends there:
/// `None` when the text ends before the line does. A line that is whitespace
/// past [`MAX_BLANK_SCAN`] is not taken for blank.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn blank_line_follows(after_newline: &str, last: bool) -> Option<bool> {
    for (at, c) in after_newline.char_indices() {
        if c == '\n' {
            return Some(true);
        }
        if !c.is_whitespace() || at >= MAX_BLANK_SCAN {
            return Some(false);
        }
    }
    // Only whitespace to the end: a final blank line is one, otherwise the
    // line may still grow a character.
    last.then_some(!after_newline.is_empty())
}
