//! An edit's diff (`app.md` §9.7): a `surface` block with a 1 px `line`
//! border, each row a line number, a sign and the code in syntax colours
//! (gpui-component's tree-sitter `SyntaxHighlighter`), added and removed
//! rows tinted and the words that changed tinted again, a header on each
//! hunk, folded after twelve rows.
//!
//! The model is built from the file the call reports (`agent::present::
//! file_change`) and holds no element, so its tests run without a window.

use std::cell::OnceCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

use agent::capabilities_core::ToolIdentity;
use agent::present::{self, FileChange};
use gpui_kit::component::highlighter::{HighlightTheme, SyntaxHighlighter};
use gpui_kit::component::{h_flex, v_flex, Rope};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    combine_highlights, div, px, AnyElement, App, ClickEvent, ElementId, HighlightStyle,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window,
};
use similar::{ChangeTag, DiffOp, TextDiff};

use crate::theme::Tokens;

/// Rows shown before the rest folds (§9.7).
pub(super) const FOLD_AFTER: usize = 12;
/// Lines of unchanged code kept around a change.
const CONTEXT: usize = 3;
/// A file longer than this is drawn without syntax colours: the parse would
/// cost more than the diff is worth.
const HIGHLIGHT_LIMIT: usize = 400_000;
/// A line longer than this gets no word tints.
const WORD_LIMIT: usize = 2_000;

/// What a row does to the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sign {
    Context,
    Add,
    Remove,
}

impl Sign {
    fn glyph(self) -> &'static str {
        match self {
            Self::Context => "",
            Self::Add => "+",
            Self::Remove => "−",
        }
    }
}

/// One line of code in the block.
#[derive(Debug, Clone)]
pub(super) struct Line {
    /// Its number in the new file, or in the old one for a removed line.
    pub number: usize,
    pub sign: Sign,
    pub text: SharedString,
    /// Syntax colours with the changed words' tint folded in.
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
}

/// One row of the block.
#[derive(Debug, Clone)]
pub(super) enum DiffRow {
    Hunk(String),
    Line(Line),
}

/// The whole diff of one file.
#[derive(Debug, Clone)]
pub(super) struct DiffBlock {
    pub rows: Vec<DiffRow>,
}

/// An edit or a new file, as its call reported it.
pub(super) struct EditInfo {
    pub added: usize,
    pub removed: usize,
    change: FileChange,
    block: OnceCell<Rc<DiffBlock>>,
}

/// The edits of the transcript, by call id: the lines they changed, and
/// their diff once it is asked for. A call that is not one is `None`.
pub(super) type Edits = HashMap<String, Option<Rc<EditInfo>>>;

impl EditInfo {
    /// The edit the successful call `name` reported in `result`.
    pub(super) fn of(name: &str, result: &str) -> Option<Rc<Self>> {
        let tool = ToolIdentity::parse(name)?;
        let change = present::file_change(tool, result)?;
        let (added, removed) = change.line_changes();
        Some(Rc::new(Self {
            added,
            removed,
            change,
            block: OnceCell::new(),
        }))
    }

    /// The diff, built on first use with `theme`'s syntax colours and the
    /// tints of `tokens`.
    pub(super) fn block(&self, theme: &HighlightTheme, tokens: &Tokens) -> Rc<DiffBlock> {
        self.block
            .get_or_init(|| Rc::new(DiffBlock::build(&self.change, theme, tokens)))
            .clone()
    }
}

/// The language a file's extension names, as the highlighter spells it.
pub(super) fn language_of(path: &str) -> &'static str {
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

impl DiffBlock {
    /// The rows of `change`: hunks of changed lines with three of context,
    /// each line's syntax colours from `theme`, and the words that differ
    /// between a removed line and the one that replaced it.
    pub(super) fn build(change: &FileChange, theme: &HighlightTheme, tokens: &Tokens) -> Self {
        let before = change.before.as_deref().unwrap_or("");
        let diff = TextDiff::from_lines(before, change.after.as_str());
        let groups = diff.grouped_ops(CONTEXT);
        let (mut old_wanted, mut new_wanted) = (BTreeSet::new(), BTreeSet::new());
        for op in groups.iter().flatten() {
            old_wanted.extend(old_lines(op));
            new_wanted.extend(new_lines(op));
        }
        let language = language_of(&change.path);
        let old_styles = side_styles(before, language, theme, &old_wanted);
        let new_styles = side_styles(&change.after, language, theme, &new_wanted);
        let mut rows = Vec::new();
        for group in &groups {
            rows.push(DiffRow::Hunk(hunk_header(group)));
            for op in group {
                let (mut removed, mut added) = (Vec::new(), Vec::new());
                for line in diff.iter_changes(op) {
                    let text = line.value().trim_end_matches(['\n', '\r']);
                    match line.tag() {
                        ChangeTag::Equal => {
                            let at = line.new_index().unwrap_or_default();
                            rows.push(DiffRow::Line(make_line(
                                at + 1,
                                Sign::Context,
                                text,
                                new_styles.get(&at),
                                &[],
                                tokens,
                            )));
                        }
                        ChangeTag::Delete => {
                            removed.push((line.old_index().unwrap_or_default(), text));
                        }
                        ChangeTag::Insert => {
                            added.push((line.new_index().unwrap_or_default(), text));
                        }
                    }
                }
                let (removed_words, added_words) = word_ranges(&removed, &added);
                for (at, (index, text)) in removed.iter().enumerate() {
                    rows.push(DiffRow::Line(make_line(
                        index + 1,
                        Sign::Remove,
                        text,
                        old_styles.get(index),
                        &removed_words[at],
                        tokens,
                    )));
                }
                for (at, (index, text)) in added.iter().enumerate() {
                    rows.push(DiffRow::Line(make_line(
                        index + 1,
                        Sign::Add,
                        text,
                        new_styles.get(index),
                        &added_words[at],
                        tokens,
                    )));
                }
            }
        }
        Self { rows }
    }

    /// The rows drawn while the block is folded, and how many are left out.
    pub(super) fn shown(&self, whole: bool) -> (&[DiffRow], usize) {
        if whole || self.rows.len() <= FOLD_AFTER {
            (&self.rows, 0)
        } else {
            (&self.rows[..FOLD_AFTER], self.rows.len() - FOLD_AFTER)
        }
    }
}

fn old_lines(op: &DiffOp) -> Range<usize> {
    op.old_range()
}

fn new_lines(op: &DiffOp) -> Range<usize> {
    op.new_range()
}

/// `⋯ lines 38–43`: where the hunk sits in the new file (the old one when
/// the hunk only removes).
fn hunk_header(group: &[DiffOp]) -> String {
    let new =
        group.first().map(|op| op.new_range().start)..group.last().map(|op| op.new_range().end);
    let old =
        group.first().map(|op| op.old_range().start)..group.last().map(|op| op.old_range().end);
    let (start, end) = match (new.start, new.end) {
        (Some(start), Some(end)) if end > start => (start + 1, end),
        _ => (
            old.start.unwrap_or_default() + 1,
            old.end
                .unwrap_or_default()
                .max(old.start.unwrap_or_default() + 1),
        ),
    };
    if start == end {
        format!("⋯ line {start}")
    } else {
        format!("⋯ lines {start}–{end}")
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

/// The words that changed in each removed line and the added line that
/// replaces it (the same position in a run of equal length).
#[allow(clippy::type_complexity, reason = "two lists of ranges, one per line")]
fn word_ranges(
    removed: &[(usize, &str)],
    added: &[(usize, &str)],
) -> (Vec<Vec<Range<usize>>>, Vec<Vec<Range<usize>>>) {
    let mut old = vec![Vec::new(); removed.len()];
    let mut new = vec![Vec::new(); added.len()];
    if removed.len() != added.len() {
        return (old, new);
    }
    for at in 0..removed.len() {
        let (a, b) = (removed[at].1, added[at].1);
        if a.len() > WORD_LIMIT || b.len() > WORD_LIMIT {
            continue;
        }
        let diff = TextDiff::from_words(a, b);
        let (mut old_at, mut new_at) = (0, 0);
        for change in diff.iter_all_changes() {
            let len = change.value().len();
            match change.tag() {
                ChangeTag::Equal => {
                    old_at += len;
                    new_at += len;
                }
                ChangeTag::Delete => {
                    if !change.value().trim().is_empty() {
                        old[at].push(old_at..old_at + len);
                    }
                    old_at += len;
                }
                ChangeTag::Insert => {
                    if !change.value().trim().is_empty() {
                        new[at].push(new_at..new_at + len);
                    }
                    new_at += len;
                }
            }
        }
    }
    (old, new)
}

fn make_line(
    number: usize,
    sign: Sign,
    text: &str,
    syntax: Option<&Vec<(Range<usize>, HighlightStyle)>>,
    words: &[Range<usize>],
    tokens: &Tokens,
) -> Line {
    let tint = HighlightStyle {
        background_color: Some(match sign {
            Sign::Remove => tokens.sign_remove,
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
    Line {
        number,
        sign,
        text: text.into(),
        highlights,
    }
}

/// A tab is four spaces; the ranges follow.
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

/// The block as the transcript draws it. `on_more` opens the rows folded
/// away.
pub(super) fn render(
    id: impl Into<ElementId>,
    block: &DiffBlock,
    whole: bool,
    tokens: &Tokens,
    mono: &SharedString,
    on_more: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let t = *tokens;
    let (rows, left_out) = block.shown(whole);
    v_flex()
        .id(id)
        .test_support()
        .font_family(mono.clone())
        .text_size(px(12.5))
        .line_height(px(20.))
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(8.))
        .overflow_hidden()
        .children(rows.iter().map(|row| {
            match row {
                DiffRow::Hunk(words) => div()
                    .px(px(12.))
                    .text_color(t.hint)
                    .child(words.clone())
                    .into_any_element(),
                DiffRow::Line(line) => {
                    let (tint, sign_colour) = match line.sign {
                        Sign::Context => (None, t.hint),
                        Sign::Add => (Some(t.diff_add), t.ok),
                        Sign::Remove => (Some(t.diff_remove), t.err),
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
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(sign_colour)
                                .child(line.sign.glyph()),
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
        .when(left_out > 0, |block| {
            block.child(
                div()
                    .id("diff-more")
                    .cursor_pointer()
                    .px(px(12.))
                    .pl(px(60.))
                    .text_color(t.hint)
                    .hover(|row| row.bg(t.raised))
                    .on_click(on_more)
                    .child(format!("⋯ {left_out} more rows")),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(before: Option<&str>, after: &str) -> FileChange {
        FileChange {
            path: "src/keys.rs".to_string(),
            before: before.map(ToString::to_string),
            after: after.to_string(),
        }
    }

    fn block(before: Option<&str>, after: &str) -> DiffBlock {
        DiffBlock::build(
            &change(before, after),
            &HighlightTheme::default_dark(),
            &Tokens::dark(),
        )
    }

    fn lines(block: &DiffBlock) -> Vec<(Sign, usize, String)> {
        block
            .rows
            .iter()
            .filter_map(|row| match row {
                DiffRow::Line(line) => Some((line.sign, line.number, line.text.to_string())),
                DiffRow::Hunk(_) => None,
            })
            .collect()
    }

    const OLD: &str = "fn keys() {\n    let save = hint(\"enter\", \"save\");\n    let skip = hint(\"esc\", \"leave out\");\n    row(&[save, skip])\n}\n";
    const NEW: &str = "fn keys() {\n    let save = hint(\"enter\", \"save\");\n    let skip = hint(\"esc\", \"skip\");\n    row(&[save, skip])\n}\n";

    #[test]
    fn a_changed_line_is_a_removed_row_then_an_added_one_between_its_context() {
        let diff = block(Some(OLD), NEW);
        assert_eq!(
            lines(&diff),
            [
                (Sign::Context, 1, "fn keys() {".to_string()),
                (
                    Sign::Context,
                    2,
                    "    let save = hint(\"enter\", \"save\");".to_string()
                ),
                (
                    Sign::Remove,
                    3,
                    "    let skip = hint(\"esc\", \"leave out\");".to_string()
                ),
                (
                    Sign::Add,
                    3,
                    "    let skip = hint(\"esc\", \"skip\");".to_string()
                ),
                (Sign::Context, 4, "    row(&[save, skip])".to_string()),
                (Sign::Context, 5, "}".to_string()),
            ]
        );
        assert!(matches!(&diff.rows[0], DiffRow::Hunk(words) if words == "⋯ lines 1–5"));
    }

    #[test]
    fn the_words_that_changed_are_tinted_and_the_rest_of_the_row_is_not() {
        let t = Tokens::dark();
        let diff = block(Some(OLD), NEW);
        let tinted = |sign: Sign| -> Vec<String> {
            diff.rows
                .iter()
                .filter_map(|row| match row {
                    DiffRow::Line(line) if line.sign == sign => Some(line),
                    _ => None,
                })
                .flat_map(|line| {
                    line.highlights
                        .iter()
                        .filter(|(_, style)| {
                            style.background_color == Some(t.sign_add)
                                || style.background_color == Some(t.sign_remove)
                        })
                        .map(|(range, _)| line.text[range.clone()].to_string())
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let removed = tinted(Sign::Remove).concat();
        assert!(
            removed.contains("leave") && removed.contains("out"),
            "{removed}"
        );
        assert!(
            !removed.contains("hint"),
            "unchanged words stay as they are"
        );
        assert!(tinted(Sign::Add).concat().contains("skip"));
        assert!(tinted(Sign::Context).is_empty());
    }

    #[test]
    fn the_code_has_syntax_colours_from_the_highlighter() {
        let diff = block(Some(OLD), NEW);
        let DiffRow::Line(first) = &diff.rows[1] else {
            panic!("a line");
        };
        assert!(
            first
                .highlights
                .iter()
                .any(|(range, style)| &first.text[range.clone()] == "fn" && style.color.is_some()),
            "{:?}",
            first.highlights
        );
    }

    #[test]
    fn a_new_file_is_all_added_rows_and_folds_after_twelve() {
        let code = (1..=30).fold(String::new(), |code, n| {
            code + &format!("let n{n} = {n};\n")
        });
        let diff = block(None, &code);
        assert_eq!(diff.rows.len(), 31, "a header and thirty lines");
        let (shown, left_out) = diff.shown(false);
        assert_eq!((shown.len(), left_out), (FOLD_AFTER, 19));
        assert_eq!(diff.shown(true).0.len(), 31);
        assert!(lines(&diff).iter().all(|(sign, ..)| *sign == Sign::Add));
    }

    #[test]
    fn a_short_diff_is_never_folded() {
        let diff = block(Some(OLD), NEW);
        assert_eq!(diff.shown(false).1, 0);
    }

    #[test]
    fn a_removed_tail_is_headed_by_the_old_file_and_tabs_become_spaces() {
        let diff = block(Some("a\nb\nc\n"), "a\n");
        assert!(
            matches!(&diff.rows[0], DiffRow::Hunk(words) if words == "⋯ lines 1–3" || words == "⋯ line 1"),
            "{:?}",
            diff.rows[0]
        );
        let tabbed = block(Some("x\n"), "\tlet a = 1;\n");
        assert!(lines(&tabbed)
            .iter()
            .any(|(_, _, text)| text == "    let a = 1;"));
    }

    #[test]
    fn languages_come_from_the_extension() {
        assert_eq!(language_of("clients/app/src/lib.rs"), "rust");
        assert_eq!(language_of("web/app.TSX"), "tsx");
        assert_eq!(language_of("Makefile"), "text");
    }

    #[test]
    fn only_a_successful_edit_or_write_is_an_edit() {
        let result = serde_json::json!({
            "code": "ok",
            "data": {"path": "a.rs", "before": "x\n", "after": "y\nz\n"}
        })
        .to_string();
        let edit = EditInfo::of("edit", &result).expect("an edit");
        assert_eq!((edit.added, edit.removed), (2, 1));
        assert!(EditInfo::of("read", &result).is_none());
        assert!(EditInfo::of("edit", "{\"error\":\"no\"}").is_none());
    }
}
