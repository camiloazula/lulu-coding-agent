//! An edit's diff (`app.md` §9.7): a `surface` block with a 1 px `line`
//! border, each row a line number, a sign and the code in syntax colours
//! (gpui-component's tree-sitter `SyntaxHighlighter`), added and removed
//! rows tinted and the words that changed tinted again, a header on each
//! hunk that does not start the file, folded as the TUI folds it.
//!
//! What the rows are is `agent::turn::diff`'s plan, the same the TUI draws:
//! this module colours it and lays it out. It holds no element but
//! [`render`], so its tests run without a window.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

use agent::capabilities_core::ToolIdentity;
use agent::present::{self, FileChange};
use agent::turn::diff::{self as plan, first_n_lines, Extent, Item, Sign};
use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_kit::component::{h_flex, v_flex, Rope};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    combine_highlights, div, px, AnyElement, App, ClickEvent, ElementId, HighlightStyle,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window,
};

use crate::theme::{TextRole, Tokens, Type as _};

/// A file longer than this is drawn without syntax colours: the parse would
/// cost more than the diff is worth.
const HIGHLIGHT_LIMIT: usize = 400_000;

/// One line of code in the block.
#[derive(Debug, Clone)]
pub(in crate::views) struct CodeLine {
    /// Its number in the new file, or in the old one for a removed line.
    pub number: usize,
    pub sign: Sign,
    pub text: SharedString,
    /// Syntax colours with the changed words' tint folded in.
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
}

/// One row of the block.
#[derive(Debug, Clone)]
pub(in crate::views) enum DiffRow {
    /// `⋯ fn client · lines 38–43`.
    Hunk(String),
    Line(CodeLine),
}

/// The rows of a diff, and what its fold left out.
#[derive(Debug, Clone)]
pub(in crate::views) struct DiffBlock {
    pub rows: Vec<DiffRow>,
    /// `… 21 more lines`, when the fold left some out.
    pub more: Option<String>,
}

/// A cut of a diff drawn for one theme.
type Drawn = RefCell<Option<(bool, Rc<DiffBlock>)>>;

/// An edit or a new file, as its call reported it.
pub(super) struct EditFacts {
    pub added: usize,
    pub removed: usize,
    /// The call created the file: it has no removed lines and says `+N`.
    pub created: bool,
    change: FileChange,
    step: Drawn,
    whole: Drawn,
}

/// The edits of the transcript, by turn and call id: the lines they changed,
/// and their diff once it is asked for. A call that is not one is `None`.
pub(super) type Edits = HashMap<agent::turn::trace::CallRef, Option<Rc<EditFacts>>>;

impl EditFacts {
    /// The edit the successful call `name` reported in `result`.
    pub(super) fn of(name: &str, result: &str) -> Option<Rc<Self>> {
        let tool = ToolIdentity::parse(name)?;
        let change = present::file_change(tool, result)?;
        Some(Self::from_change(change))
    }

    /// The edit `change` describes: a question previews one before it is made.
    pub(super) fn from_change(change: FileChange) -> Rc<Self> {
        let (added, removed) = change.line_changes();
        Rc::new(Self {
            added,
            removed,
            created: change.before.is_none(),
            change,
            step: RefCell::new(None),
            whole: RefCell::new(None),
        })
    }

    /// The diff under its step (`whole`: the rest of it, with the context
    /// of a unified diff), built on first use with `theme`'s syntax colours
    /// and the tints of `tokens`, and again after the theme changes.
    pub(super) fn block(
        &self,
        whole: bool,
        theme: &HighlightTheme,
        tokens: &Tokens,
    ) -> Rc<DiffBlock> {
        let cell = if whole { &self.whole } else { &self.step };
        if let Some((dark, block)) = &*cell.borrow() {
            if *dark == tokens.dark {
                return block.clone();
            }
        }
        let extent = if whole { Extent::Whole } else { Extent::Step };
        let block = Rc::new(DiffBlock::build(&self.change, extent, theme, tokens));
        *cell.borrow_mut() = Some((tokens.dark, block.clone()));
        block
    }
}

/// The language a file's extension names, as the highlighter spells it.
pub(in crate::views) fn language_of(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map_or("", |(_, ext)| ext);
    match ext.to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "py" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "java" => "java",
        "css" | "scss" => "css",
        "html" | "htm" => "html",
        "toml" => "toml",
        "sh" | "bash" | "zsh" => "bash",
        "json" | "jsonc" => "json",
        "diff" | "patch" => "diff",
        _ => "text",
    }
}

/// What is laid over the code of the rows of a diff: for each row (by its
/// place in the block) the byte ranges of its text and their styles, in order
/// and apart.
pub(in crate::views) type Marks = HashMap<usize, Vec<(Range<usize>, HighlightStyle)>>;

impl DiffBlock {
    /// This block with `marks` laid over the code of its rows (the matches of
    /// a search): the tint is combined with the syntax colours and the changed
    /// words' tint already there.
    pub(in crate::views) fn marked(&self, marks: &Marks) -> Self {
        let mut rows = self.rows.clone();
        for (at, over) in marks {
            if let Some(DiffRow::Line(line)) = rows.get_mut(*at) {
                let under = std::mem::take(&mut line.highlights);
                line.highlights = combine_highlights(under, over.iter().cloned()).collect();
            }
        }
        Self {
            rows,
            more: self.more.clone(),
        }
    }

    /// The rows of `change` as `extent` shows them, each line's syntax
    /// colours from `theme`.
    pub(in crate::views) fn build(
        change: &FileChange,
        extent: Extent,
        theme: &HighlightTheme,
        tokens: &Tokens,
    ) -> Self {
        let before = change.before.as_deref();
        let plan = plan::plan(before, &change.after, extent);
        let (mut old_wanted, mut new_wanted) = (BTreeSet::new(), BTreeSet::new());
        for item in &plan.items {
            if let Item::Line(line) = item {
                match line.sign {
                    Sign::Removed => old_wanted.extend(line.old.map(|at| at - 1)),
                    _ => new_wanted.extend(line.new.map(|at| at - 1)),
                }
            }
        }
        let language = language_of(&change.path);
        // Highlight only through the last line drawn.
        let old_styles = before.map_or_else(HashMap::new, |before| {
            side_styles(
                first_n_lines(before, plan.old_end),
                language,
                theme,
                &old_wanted,
            )
        });
        let new_styles = side_styles(
            first_n_lines(&change.after, plan.new_end),
            language,
            theme,
            &new_wanted,
        );
        let rows = plan
            .items
            .iter()
            .map(|item| match item {
                Item::Header(words) => DiffRow::Hunk(format!("⋯ {words}")),
                Item::Line(line) => {
                    let (styles, at) = match line.sign {
                        Sign::Removed => (&old_styles, line.old),
                        _ => (&new_styles, line.new),
                    };
                    DiffRow::Line(make_line(
                        line.number(),
                        line.sign,
                        &line.text,
                        at.and_then(|at| styles.get(&(at - 1))),
                        &line.words,
                        tokens,
                    ))
                }
            })
            .collect();
        Self {
            rows,
            more: plan.more_words(),
        }
    }
}

/// The syntax colours of the lines `wanted` of `source`, per line, with
/// offsets inside the line.
fn side_styles(
    source: &str,
    language: &str,
    theme: &HighlightTheme,
    wanted: &BTreeSet<usize>,
) -> HashMap<usize, Vec<(Range<usize>, HighlightStyle)>> {
    let mut found = HashMap::new();
    if language == "text" || source.len() > HIGHLIGHT_LIMIT || wanted.is_empty() {
        return found;
    }
    let mut highlighter = SyntaxHighlighter::new(language);
    highlighter.update(None, &Rope::from_str(source), None);
    let mut starts = Vec::new();
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        starts.push((at, at + line.trim_end_matches(['\n', '\r']).len()));
        at += line.len();
    }
    for &index in wanted {
        let Some(&(start, end)) = starts.get(index) else {
            continue;
        };
        if start == end {
            continue;
        }
        let styles = highlighter
            .styles(&(start..end), theme)
            .into_iter()
            .map(|(range, style)| (range.start - start..range.end - start, style))
            .collect();
        found.insert(index, styles);
    }
    found
}

fn make_line(
    number: usize,
    sign: Sign,
    text: &str,
    syntax: Option<&Vec<(Range<usize>, HighlightStyle)>>,
    words: &[Range<usize>],
    tokens: &Tokens,
) -> CodeLine {
    let tint = HighlightStyle {
        background_color: Some(match sign {
            Sign::Removed => tokens.sign_remove,
            _ => tokens.sign_add,
        }),
        ..HighlightStyle::default()
    };
    let words = words.iter().map(|range| (range.clone(), tint));
    let syntax = syntax.cloned().unwrap_or_default();
    let mut highlights: Vec<_> = combine_highlights(syntax, words).collect();
    let text = if text.contains('\t') {
        expand_tabs(text, &mut highlights)
    } else {
        text.to_string()
    };
    CodeLine {
        number,
        sign,
        text: text.into(),
        highlights,
    }
}

/// A tab is four spaces; the ranges follow.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn expand_tabs(text: &str, highlights: &mut [(Range<usize>, HighlightStyle)]) -> String {
    // `moved[b]`: where byte `b` of the line lands in the output.
    let mut moved = vec![0; text.len() + 1];
    let mut out = String::with_capacity(text.len() + 8);
    for (at, c) in text.char_indices() {
        moved[at..at + c.len_utf8()].fill(out.len());
        if c == '\t' {
            out.push_str("    ");
        } else {
            out.push(c);
        }
    }
    moved[text.len()] = out.len();
    for (range, _) in highlights.iter_mut() {
        range.start = moved[range.start.min(text.len())];
        range.end = moved[range.end.min(text.len())];
    }
    out
}

/// The sign cell's glyph.
fn glyph(sign: Sign) -> &'static str {
    match sign {
        Sign::Context => "",
        Sign::Added => "+",
        Sign::Removed => "−",
    }
}

/// The block as the transcript draws it. `on_more` opens the rows folded
/// away.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn render(
    id: impl Into<ElementId>,
    block: &DiffBlock,
    tokens: &Tokens,
    mono: &SharedString,
    on_more: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = *tokens;
    v_flex()
        .id(id)
        .test_support()
        .code(TextRole::Ui, &t, mono.clone())
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(8.))
        .overflow_hidden()
        .children(block.rows.iter().map(|row| {
            match row {
                DiffRow::Hunk(words) => div()
                    .px(px(12.))
                    .text_color(t.hint)
                    .child(words.clone())
                    .into_any_element(),
                DiffRow::Line(line) => {
                    let (tint, sign_colour) = match line.sign {
                        Sign::Context => (None, t.hint),
                        Sign::Added => (Some(t.diff_add), t.ok),
                        Sign::Removed => (Some(t.diff_remove), t.err),
                    };
                    h_flex()
                        .when_some(tint, gpui_kit::Styled::bg)
                        .child(
                            div()
                                .w(px(44.))
                                .flex_none()
                                .pr(px(10.))
                                .text_right()
                                .text_color(t.hint)
                                .child(line.number.to_string()),
                        )
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .strong()
                                .text_color(sign_colour)
                                .child(glyph(line.sign)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pr(px(12.))
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_color(t.text)
                                .child(
                                    StyledText::new(line.text.clone())
                                        .with_highlights(line.highlights.clone()),
                                ),
                        )
                        .into_any_element()
                }
            }
        }))
        .when_some(block.more.clone(), |block, words| {
            block.child(
                div()
                    .id("diff-more")
                    .cursor_pointer()
                    .px(px(12.))
                    .pl(px(60.))
                    .text_color(t.hint)
                    .hover(|row| row.bg(t.raised))
                    .on_click(on_more)
                    .child(words),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests;
