//! Stateful event visitor that walks a pulldown-cmark event stream and
//! produces ratatui `Line`s.
//!
//! Design notes:
//!
//! * **Block elements** (paragraph, heading, list, code block, table,
//!   blockquote, rule) flush completed lines into `out` as they finish.
//! * **Inline elements** (emphasis, strong, strikethrough, inline code,
//!   links) push a style layer onto `style_stack` while their span is open
//!   and contribute characters to the current pending line via `cur_spans`.
//! * **Lists** maintain a stack: each level remembers whether it's
//!   ordered and the next number to emit; `indent_for_list` derives the
//!   left padding from stack depth.
//! * **Code blocks** buffer their body via `code_block::Frame` and emit
//!   a framed unit at end.
//! * **Tables** buffer headers + body rows via `table::TableBuilder` and
//!   emit a column-aligned block at end.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::markdown::code_block::CodeBlockFrame;
use crate::markdown::table::TableBuilder;
use crate::theme::{DIM_COLOR, PRIMARY, SECONDARY};

pub(crate) fn render_markdown_block(text: &str, width: u16) -> Vec<Line<'static>> {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_FOOTNOTES);

    let cleaned = strip_tldr_sections(text);
    let cleaned = normalize_decorative_digits(&cleaned);
    let mut renderer = Renderer::new(width);
    let parser = Parser::new_ext(&cleaned, opts);
    for event in parser {
        renderer.handle(event);
    }
    renderer.finish();
    renderer.out
}

/// Targeted normalization for "decorative number" Unicode the model emits
/// as list markers (`1️⃣ Item`, `① Item`). We only touch these specific
/// sequences — no broad transliteration — so legitimate Unicode content
/// (CJK names, accented letters, em-dashes, smart quotes) flows through
/// unchanged.
///
/// Handled:
///   - Keycap digits: `0️⃣`–`9️⃣` (digit + U+FE0F + U+20E3) → ASCII digit + `.`
///   - Enclosed numerics: `①`–`⑳` (U+2460..) and `⑴`–`⒇` (U+2474..) → digit + `.`
fn normalize_decorative_digits(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];

        // Keycap sequence: digit, optional U+FE0F variation selector,
        // then U+20E3 combining enclosing keycap.
        if c.is_ascii_digit() {
            let mut j = i + 1;
            if chars.get(j) == Some(&'\u{FE0F}') {
                j += 1;
            }
            if chars.get(j) == Some(&'\u{20E3}') {
                out.push(c);
                out.push('.');
                i = j + 1;
                continue;
            }
        }

        // Circled digits 1–20 at U+2460..U+2473 → "1." .. "20."
        if ('\u{2460}'..='\u{2473}').contains(&c) {
            let n = (c as u32 - 0x2460) + 1;
            let _ = write!(out, "{n}.");
            i += 1;
            continue;
        }
        // Parenthesized digits 1–20 at U+2474..U+2487 → "(1)" .. "(20)"
        if ('\u{2474}'..='\u{2487}').contains(&c) {
            let n = (c as u32 - 0x2474) + 1;
            let _ = write!(out, "({n})");
            i += 1;
            continue;
        }
        // Digits with trailing period U+2488..U+249B → "1." .. "20."
        if ('\u{2488}'..='\u{249B}').contains(&c) {
            let n = (c as u32 - 0x2488) + 1;
            let _ = write!(out, "{n}.");
            i += 1;
            continue;
        }

        out.push(c);
        i += 1;
    }
    out
}

struct ListState {
    ordered: bool,
    next: u64,
}

struct Renderer {
    out: Vec<Line<'static>>,
    cur_spans: Vec<Span<'static>>,
    /// Stack of inline modifier-style frames. Push on Start(Emphasis/Strong/
    /// Strikethrough/Link/Image); pop on End. The active style is the merge
    /// of the stack (see `merged_style`).
    style_stack: Vec<Style>,
    lists: Vec<ListState>,
    bq_depth: usize,
    code_block: Option<CodeBlockFrame>,
    table: Option<TableBuilder>,
    /// Set when inside a heading tag — controls how the End event flushes
    /// the accumulated line.
    heading_level: Option<HeadingLevel>,
    /// Set when inside a Link — when the link closes, append " (url)" after
    /// the inner text.
    pending_link_url: Option<String>,
    width: u16,
}

impl Renderer {
    fn new(width: u16) -> Self {
        Self {
            out: Vec::new(),
            cur_spans: Vec::new(),
            style_stack: Vec::new(),
            lists: Vec::new(),
            bq_depth: 0,
            code_block: None,
            table: None,
            heading_level: None,
            pending_link_url: None,
            width,
        }
    }

    fn finish(&mut self) {
        if !self.cur_spans.is_empty() {
            self.flush_line();
        }
    }

    fn handle(&mut self, event: Event<'_>) {
        // While inside a code block, collect text/code events verbatim and
        // do nothing else until we get the End(CodeBlock).
        if let Some(frame) = self.code_block.as_mut() {
            match event {
                Event::Text(t) => frame.push_text(&t),
                Event::End(TagEnd::CodeBlock) => {
                    #[allow(
                        clippy::unwrap_used,
                        reason = "guarded by the enclosing `if let Some` on the same field"
                    )]
                    let frame = self.code_block.take().unwrap();
                    let lines = frame.render(self.width);
                    self.out.extend(lines);
                    // Trailing blank to separate from following block.
                    self.out.push(Line::from(""));
                }
                _ => {}
            }
            return;
        }

        // While inside a table, route events into the table builder until
        // we see End(Table).
        if self.table.is_some() {
            self.handle_in_table(event);
            return;
        }

        match event {
            Event::Start(tag) => self.start_tag(tag),
            Event::End(tag) => self.end_tag(tag),
            Event::Text(t) => self.push_text(t.as_ref()),
            Event::Code(t) => self.push_span(t.to_string(), code_style()),
            Event::Html(t) | Event::InlineHtml(t) => {
                // Render literal — no execution. Dim it so it visually
                // reads as something other than prose.
                self.push_span(t.to_string(), Style::default().fg(DIM_COLOR));
            }
            Event::FootnoteReference(label) => {
                self.push_span(format!("[^{label}]"), Style::default().fg(SECONDARY));
            }
            Event::SoftBreak => self.push_text(" "),
            Event::HardBreak => self.flush_line(),
            Event::Rule => {
                // Suppress horizontal rules. The model sprinkles `---`
                // into responses out of habit from its README/blog
                // training data, but in a streaming TUI conversation
                // the section breaks are already carried by headings,
                // code fences, tables, and blank lines. Rendering them
                // adds ink without information.
                //
                // We still flush any pending inline content so a rule
                // mid-paragraph doesn't swallow text that hadn't been
                // emitted yet (rare, but cheap to handle).
                if !self.cur_spans.is_empty() {
                    self.flush_line();
                }
            }
            Event::TaskListMarker(checked) => {
                let glyph = if checked { "☑ " } else { "☐ " };
                self.push_span(glyph.to_string(), Style::default().fg(PRIMARY));
            }
            Event::DisplayMath(t) | Event::InlineMath(t) => {
                self.push_span(t.to_string(), Style::default().fg(SECONDARY));
            }
        }
    }

    fn start_tag(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph => {
                // Paragraph just opens a line; content fills via Text events.
            }
            Tag::Heading { level, .. } => {
                self.heading_level = Some(level);
            }
            Tag::BlockQuote(_) => {
                self.bq_depth += 1;
            }
            Tag::CodeBlock(kind) => {
                let lang = match &kind {
                    CodeBlockKind::Fenced(s) => Some(s.to_string()),
                    CodeBlockKind::Indented => None,
                };
                self.code_block = Some(CodeBlockFrame::new(lang));
            }
            Tag::List(start) => {
                self.lists.push(ListState {
                    ordered: start.is_some(),
                    next: start.unwrap_or(1),
                });
            }
            Tag::Item => {
                // Emit the bullet/number prefix on a fresh line.
                if !self.cur_spans.is_empty() {
                    self.flush_line();
                }
                let depth = self.lists.len();
                let indent = "  ".repeat(depth);
                let bullet = if let Some(state) = self.lists.last_mut() {
                    if state.ordered {
                        let n = state.next;
                        state.next += 1;
                        format!("{n}. ")
                    } else {
                        "• ".to_string()
                    }
                } else {
                    "• ".to_string()
                };
                self.cur_spans.push(Span::raw(indent));
                self.cur_spans
                    .push(Span::styled(bullet, Style::default().fg(DIM_COLOR)));
            }
            Tag::Emphasis | Tag::Strong | Tag::Strikethrough => {
                if let Some(style) = inline_style(&tag) {
                    self.push_style(style);
                }
            }
            Tag::Link {
                dest_url,
                link_type,
                ..
            } => {
                // Plain "[text](url)" — render text underlined now, append
                // " (url)" at End. Skip URL for autolinks where the text
                // equals the URL.
                let url = dest_url.to_string();
                self.pending_link_url = match link_type {
                    LinkType::Autolink | LinkType::Email => None,
                    _ => Some(url),
                };
                self.push_style(Style::default().add_modifier(Modifier::UNDERLINED));
            }
            Tag::Image { .. } => {
                // No inline images in TUI. Inner Text events get absorbed
                // into a placeholder when we see End(Image).
                self.push_style(Style::default().fg(DIM_COLOR));
            }
            Tag::Table(_) => {
                // Per-column alignment is dropped — TUI tables align left
                // for every cell. Plumb back through `TableBuilder::new`
                // if we ever wire alignment-aware rendering.
                self.table = Some(TableBuilder::new());
            }
            Tag::TableHead | Tag::TableRow | Tag::TableCell => {
                // Routed via handle_in_table when self.table is Some.
            }
            Tag::FootnoteDefinition(_) => {}
            _ => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                if !self.cur_spans.is_empty() {
                    self.flush_line();
                }
                self.out.push(Line::from(""));
            }
            TagEnd::Heading(_) => {
                if !self.cur_spans.is_empty() {
                    let level = self.heading_level.unwrap_or(HeadingLevel::H1);
                    self.flush_heading(level);
                }
                self.heading_level = None;
                self.out.push(Line::from(""));
            }
            TagEnd::BlockQuote(_) => {
                self.bq_depth = self.bq_depth.saturating_sub(1);
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::Item if !self.cur_spans.is_empty() => {
                self.flush_line();
            }
            TagEnd::Item => {}
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.pop_style();
            }
            TagEnd::Link => {
                self.pop_style();
                if let Some(url) = self.pending_link_url.take() {
                    self.push_span(format!(" ({url})"), Style::default().fg(DIM_COLOR));
                }
            }
            TagEnd::Image => {
                self.pop_style();
                self.cur_spans.push(Span::styled(
                    "[image]".to_string(),
                    Style::default().fg(DIM_COLOR),
                ));
            }
            TagEnd::CodeBlock => {
                // Handled in the in-code-block fast path above.
            }
            TagEnd::Table => self.flush_table(),
            _ => {}
        }
    }

    fn flush_table(&mut self) {
        if let Some(builder) = self.table.take() {
            let lines = builder.render(self.width);
            self.out.extend(lines);
            self.out.push(Line::from(""));
        }
    }

    fn handle_in_table(&mut self, event: Event<'_>) {
        let Some(builder) = self.table.as_mut() else {
            return;
        };
        match event {
            Event::Start(Tag::TableHead) => builder.begin_head(),
            Event::End(TagEnd::TableHead) => builder.end_head(),
            Event::Start(Tag::TableRow) => builder.begin_row(),
            Event::End(TagEnd::TableRow) => builder.end_row(),
            Event::Start(Tag::TableCell) => builder.begin_cell(),
            Event::End(TagEnd::TableCell) => builder.end_cell(),
            Event::Text(t) => builder.push_text(t.as_ref()),
            Event::Code(t) => builder.push_styled(t.to_string(), code_style()),
            Event::Start(tag @ (Tag::Strong | Tag::Emphasis | Tag::Strikethrough)) => {
                if let Some(style) = inline_style(&tag) {
                    builder.push_style(style);
                }
            }
            Event::End(TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough) => {
                builder.pop_style();
            }
            Event::End(TagEnd::Table) => self.flush_table(),
            _ => {}
        }
    }

    // ── inline helpers ────────────────────────────────────────────────────

    fn push_text(&mut self, t: &str) {
        let style = self.merged_style();
        self.cur_spans.push(Span::styled(t.to_string(), style));
    }

    fn push_span(&mut self, content: String, style: Style) {
        let merged = self.merge_into(style);
        self.cur_spans.push(Span::styled(content, merged));
    }

    fn push_style(&mut self, s: Style) {
        self.style_stack.push(s);
    }

    fn pop_style(&mut self) {
        self.style_stack.pop();
    }

    fn merged_style(&self) -> Style {
        self.merge_into(Style::default())
    }

    fn merge_into(&self, base: Style) -> Style {
        let mut s = base;
        for layer in &self.style_stack {
            s = s.patch(*layer);
        }
        s
    }

    // ── line-flushing helpers ─────────────────────────────────────────────

    fn flush_line(&mut self) {
        let spans = std::mem::take(&mut self.cur_spans);
        let mut prefixed: Vec<Span<'static>> = Vec::new();
        if self.bq_depth > 0 {
            for _ in 0..self.bq_depth {
                prefixed.push(Span::styled("│ ", Style::default().fg(DIM_COLOR)));
            }
        }
        prefixed.extend(spans);
        self.out.push(Line::from(prefixed));
    }

    fn flush_heading(&mut self, level: HeadingLevel) {
        let spans = std::mem::take(&mut self.cur_spans);
        let (modifier, fg) = match level {
            // Prose headings read as underlined primary. H1 and H2 share the
            // treatment so section levels stay one coherent look.
            HeadingLevel::H1 | HeadingLevel::H2 => {
                (Modifier::BOLD | Modifier::UNDERLINED, Some(PRIMARY))
            }
            HeadingLevel::H3 => (Modifier::BOLD, Some(SECONDARY)),
            _ => (Modifier::BOLD, Some(DIM_COLOR)),
        };
        let mut prefixed: Vec<Span<'static>> = Vec::new();
        for span in spans {
            let mut new_style = span.style.add_modifier(modifier);
            if let Some(c) = fg {
                if new_style.fg.is_none() {
                    new_style = new_style.fg(c);
                }
            }
            prefixed.push(Span::styled(span.content, new_style));
        }
        self.out.push(Line::from(prefixed));
    }
}

/// The inline modifier style for the three pure inline-formatting tags
/// (`Strong` → bold, `Emphasis` → italic, `Strikethrough` → crossed-out);
/// `None` for any other tag. The single truth table shared by both the
/// block sink (`start_tag`) and the table sink (`handle_in_table`) so the two
/// can't drift in what bold/italic/strike mean.
fn inline_style(tag: &Tag<'_>) -> Option<Style> {
    let modifier = match tag {
        Tag::Strong => Modifier::BOLD,
        Tag::Emphasis => Modifier::ITALIC,
        Tag::Strikethrough => Modifier::CROSSED_OUT,
        _ => return None,
    };
    Some(Style::default().add_modifier(modifier))
}

/// The style for inline `` `code` `` spans — shared by both the block sink
/// and the table sink.
fn code_style() -> Style {
    Style::default().fg(SECONDARY)
}

/// Strip TL;DR / TLDR / TL:DR tokens from the source text. Case-
/// insensitive literal substring removal — no attempt to identify
/// surrounding markdown structure.
fn strip_tldr_sections(text: &str) -> String {
    const NEEDLES: &[&str] = &["tl;dr", "tl:dr", "tldr"];
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let mut matched = 0;
        for needle in NEEDLES {
            let nb = needle.as_bytes();
            if i + nb.len() <= bytes.len() && bytes[i..i + nb.len()].eq_ignore_ascii_case(nb) {
                matched = nb.len();
                break;
            }
        }
        if matched > 0 {
            i += matched;
        } else {
            // Copy one UTF-8 character (handles multi-byte safely).
            let ch_start = i;
            let ch_end = ch_start + text[ch_start..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[ch_start..ch_end]);
            i = ch_end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_tldr_removes_all_case_variants() {
        let input = "## TL;DR — what and why\n\nThe TLDR is: use tl:dr blocks.\n";
        let out = strip_tldr_sections(input);
        assert!(
            !out.to_ascii_lowercase().contains("tl;dr")
                && !out.to_ascii_lowercase().contains("tldr")
                && !out.to_ascii_lowercase().contains("tl:dr"),
            "TL;DR token still present:\n{out}",
        );
    }
}
