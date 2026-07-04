//! Block-level markdown renderer backed by `pulldown-cmark`.
//!
//! The crate-internal surface is one function: `render_markdown_block`. It
//! takes a complete markdown text (typically one or more `CommonMark`
//! "blocks" — paragraphs, fenced code, tables, etc., separated by blank
//! lines) and returns a `Vec<Line<'static>>` ready to push into scrollback.
//!
//! Streaming integration: the caller (`scrollback::collect_streaming_lines`)
//! buffers raw text until it observes a block boundary (a blank line that
//! is not inside an open fenced code block). At that point it slices the
//! complete prefix off and hands it here; pulldown-cmark handles all the
//! structural details (list nesting, table alignment, fence/lang labels,
//! inline marks).
//!
//! Why event-based, not AST: pulldown-cmark's pull-based event stream
//! requires no intermediate allocation and maps cleanly onto a stateful
//! visitor that emits ratatui `Line`s as it walks. The visitor lives in
//! `renderer.rs`. Code-block framing and table layout each have a small
//! helper to keep the visitor readable.

mod code_block;
pub(crate) mod highlighter;
mod mermaid;
mod renderer;
mod table;

pub(crate) use renderer::render_markdown_block;
