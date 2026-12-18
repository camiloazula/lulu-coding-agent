//! The Changes tab (`app.md` §14): a row per file the session's tools wrote
//! (a chevron, `M`, `A` or `D`, the path, `+N −M`, and a `…` menu), each
//! opening its own diff against its base under it, any number open at once.
//! The `…` menu holds what is done to one file (Open in editor, Revert file…,
//! Copy path); the toolbar over the list holds what is done to them all
//! (Revert all…, Commit N files…). A revert asks first, at the top.

use std::rc::Rc;

use agent::capabilities_core::ChangeKind;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, Anchor, AnyElement, BoxShadow, Context,
    InteractiveElement as _, IntoElement as _, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::actions::Queued;
use super::revert::Asking;
use super::widgets::{button, tool, ButtonLook, ToolState};
use super::Compared;
use crate::icons::{Chrome, Glyph};
use crate::review::ChangeRow;
use crate::theme::{highlight_theme, mono, space, TextRole, Tokens, Type as _};
use crate::views::transcript::{render_diff, DiffBlock};
use crate::views::SessionView;

use agent::turn::diff::Extent;

/// The menu's width.
const MENU_WIDTH: f32 = 180.;

/// The tab's body: the question of a revert, then the files.
pub(super) fn tab(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let rows = session_view.pane.changes.rows().to_vec();
    if rows.is_empty() {
        return super::empty(
            "No files changed. The files this session's tools write or edit are listed here.",
            tokens,
        );
    }
    let chosen = session_view.pane.changes.chosen().map(str::to_string);
    let mono = mono(cx);
    let words = session_view.pane.filter_words().map(str::to_string);
    let mut list = v_flex().id("changes").test_support().gap(px(2.));
    let mut shown = 0;
    // A row keeps its place in the whole list as its id, so a filter never
    // renames a row.
    for (row_index, row) in rows.iter().enumerate() {
        if words
            .as_deref()
            .is_some_and(|words| !matches(&row.path, words))
        {
            continue;
        }
        shown += 1;
        let open = session_view.pane.changes.is_expanded(&row.path);
        let current = chosen.as_deref() == Some(row.path.as_str());
        list = list.child(file_row(row_index, row, open, current, tokens, cx));
        if open {
            let diff: AnyElement = match session_view.pane.changes.diff(&row.path) {
                Some(compared) => {
                    let block = drawn(compared, tokens, cx);
                    div()
                        .pl(px(22.))
                        .pb(px(8.))
                        .child(render_diff(
                            ("pane-diff", row_index),
                            &block,
                            tokens,
                            &mono,
                            |_, _, _| {},
                        ))
                        .into_any_element()
                }
                None => div()
                    .pl(px(30.))
                    .py(px(6.))
                    .text_color(tokens.hint)
                    .child("Reading…")
                    .into_any_element(),
            };
            list = list.child(diff);
        }
    }
    if shown == 0 {
        list = list.child(
            div()
                .id("changes-none")
                .test_support()
                .px(px(6.))
                .py(px(8.))
                .text_color(tokens.muted)
                .child(format!(
                    "No changed file matches “{}”.",
                    words.as_deref().unwrap_or_default()
                )),
        );
    }

    div()
        .flex_1()
        .min_h_0()
        .child(
            div()
                .id("pane-body")
                .test_support()
                .size_full()
                .overflow_y_scroll()
                .px(px(space::LARGE))
                .py(px(space::SMALL))
                .children(question(session_view, tokens, cx))
                .child(list),
        )
        .children(menu(session_view, tokens, cx))
        .into_any_element()
}

/// Whether `path` holds `words`, as the sessions' search matches: case
/// apart, every word somewhere in it.
fn matches(path: &str, words: &str) -> bool {
    let path = path.to_lowercase();
    words
        .split_whitespace()
        .all(|word| path.contains(&word.to_lowercase()))
}

/// The toolbar on this tab: the filter of the files (drawn as the sessions'
/// search, with `2 of 5` at its end while it holds words), then Revert all…
/// and Commit N files…, or what each waits for while one is queued for the
/// end of the turn. Those two act on every file, the filter or not.
pub(super) fn toolbar_buttons(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Vec<AnyElement> {
    let count = session_view.pane.changes.rows().len();
    if count == 0 {
        return Vec::new();
    }
    let field = session_view
        .pane
        .filter
        .as_ref()
        .map(|filter| (&filter.input, filter.query.as_str()))
        .map_or_else(
            || div().flex_1().into_any_element(),
            |(input, query)| {
                let place = session_view.pane.filter_words().map(|words| {
                    let shown = session_view
                        .pane
                        .changes
                        .rows()
                        .iter()
                        .filter(|row| matches(&row.path, words))
                        .count();
                    format!("{shown} of {count}")
                });
                super::widgets::search_box(
                    super::widgets::Named {
                        id: "changes-filter",
                        place_id: "changes-place",
                        label: "Filter files",
                    },
                    input,
                    query.to_string(),
                    place,
                    tokens,
                    cx.listener(
                        |session_view, _: &gpui_kit::component::input::Escape, window, cx| {
                            session_view.pane.clear_filter(window, cx);
                        },
                    ),
                )
            },
        );
    let busy = session_view.pane_run_blocked();
    let queued = session_view.pane.changes.queued();
    let revert_label = if queued.is_some_and(Queued::is_revert) {
        "Revert queued"
    } else {
        "Revert all…"
    };
    let commit_label = if queued.is_some_and(|queued| !queued.is_revert()) {
        "Commit queued".to_string()
    } else {
        format!("Commit {count} file{}…", if count == 1 { "" } else { "s" })
    };
    // Icon buttons, as the Steps toolbar's; the words are their tooltips and
    // accessible labels. A button whose action is queued for the end of the
    // turn is drawn held.
    let revert_held = queued.is_some_and(Queued::is_revert);
    let commit_held = queued.is_some_and(|queued| !queued.is_revert());
    vec![
        field,
        tool(
            "revert-all",
            Chrome::Revert,
            revert_label,
            ToolState {
                enabled: !busy,
                on: revert_held,
            },
            tokens,
            cx.listener(|session_view, _, _, cx| session_view.ask_revert_all(cx)),
        ),
        tool(
            "commit",
            Chrome::Commit,
            commit_label,
            ToolState {
                enabled: !busy,
                on: commit_held,
            },
            tokens,
            cx.listener(|session_view, _, window, cx| session_view.open_commit(window, cx)),
        ),
    ]
}

/// One file: a chevron that says whether its diff is open, its letter in its
/// colour, its path, its counts, and its `…` menu. A press on it opens or
/// shuts its diff.
fn file_row(
    row_index: usize,
    row: &ChangeRow,
    open: bool,
    current: bool,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = *tokens;
    let colour = match row.kind {
        ChangeKind::Modified => tokens.warn,
        ChangeKind::Added => tokens.ok,
        ChangeKind::Deleted => tokens.err,
    };
    let (path, menu_path) = (row.path.clone(), row.path.clone());
    h_flex()
        .id(("change", row_index))
        .test_support()
        .aria_label(row.path.clone())
        .aria_value(format!("{} {}", row.letter, row.counts()))
        .aria_expanded(open)
        .items_center()
        .gap(px(8.))
        .px(px(6.))
        .h(px(space::row(tokens.size)))
        .rounded(px(4.))
        .cursor_pointer()
        .code(TextRole::Ui, &tokens, mono(cx))
        .hover(move |row| row.bg(tokens.raised))
        .when(current, |row| row.bg(tokens.raised))
        .on_click(cx.listener(move |session_view, _, _, cx| session_view.toggle_file(&path, cx)))
        .child(if open {
            Glyph::Unfolded.icon(&tokens)
        } else {
            Glyph::Folded.icon(&tokens)
        })
        .child(
            div()
                .w(px(12.))
                .flex_none()
                .strong()
                .text_color(colour)
                .child(row.letter.to_string()),
        )
        .child(div().flex_1().min_w_0().truncate().child(row.path.clone()))
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.))
                .text_color(tokens.hint)
                .child(div().text_color(tokens.ok).child(format!("+{}", row.added)))
                .when(row.kind != ChangeKind::Added, |counts| {
                    counts.child(
                        div()
                            .text_color(tokens.err)
                            .child(format!("−{}", row.removed)),
                    )
                }),
        )
        .child(
            div()
                .id(("change-menu", row_index))
                .test_support()
                .aria_label("More actions")
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(4.))
                .text_color(tokens.muted)
                .hover(move |button| button.bg(tokens.surface).text_color(tokens.text))
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new("More actions").build(window, cx)
                })
                // The menu hangs from the button: its top right corner under
                // the button's.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(
                        move |session_view, event: &gpui_kit::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let at = point(event.position.x + px(12.), event.position.y + px(14.));
                            session_view.open_file_menu(&menu_path, Some(at), cx);
                        },
                    ),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(Chrome::More.icon()),
        )
        .into_any_element()
}

/// A file's diff for the theme in force, built once.
fn drawn(compared: &Compared, tokens: &Tokens, cx: &Context<SessionView>) -> Rc<DiffBlock> {
    if let Some((dark, block)) = &*compared.drawn.borrow() {
        if *dark == tokens.dark {
            return block.clone();
        }
    }
    let block = Rc::new(DiffBlock::build(
        &compared.change,
        Extent::Whole,
        &highlight_theme(cx),
        tokens,
    ));
    *compared.drawn.borrow_mut() = Some((tokens.dark, block.clone()));
    block
}

/// The question of a revert, over the list: what it puts back, what it would
/// also discard, and its two buttons.
fn question(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let asking = session_view.pane.changes.asking()?;
    let tokens = *tokens;
    let kind_of = |path: &str| {
        session_view
            .pane
            .changes
            .rows()
            .iter()
            .find(|row| row.path == path)
            .map(|row| row.kind)
    };
    let discards = |path: &str| {
        session_view
            .pane
            .changes
            .diff(path)
            .and_then(|compared| crate::review::discards(compared.outside))
    };
    let (words, confirm, warnings): (String, String, Vec<String>) = match asking {
        Asking::File(path) => {
            let created = kind_of(path) == Some(ChangeKind::Added);
            let words = if created {
                format!("Remove {path}? The session created it.")
            } else {
                format!("Put {path} back to what the session first saw?")
            };
            let confirm = if created {
                "Remove file"
            } else {
                "Revert file"
            };
            (
                words,
                confirm.to_string(),
                discards(path).into_iter().collect(),
            )
        }
        Asking::All => {
            let count = session_view.pane.changes.rows().len();
            let words = format!(
                "Put {count} file{} back to what the session first saw? The files it created are removed.",
                if count == 1 { "" } else { "s" }
            );
            let warnings = session_view
                .pane
                .changes
                .rows()
                .iter()
                .filter_map(|row| discards(&row.path).map(|words| format!("{}: {words}", row.path)))
                .collect();
            (words, "Revert all".to_string(), warnings)
        }
    };
    Some(
        v_flex()
            .id("revert-ask")
            .test_support()
            .gap(px(10.))
            .mb(px(10.))
            .p(px(12.))
            .rounded(px(6.))
            .border_1()
            .border_color(tokens.warn)
            .bg(tokens.surface)
            .child(div().text_color(tokens.text).child(words))
            .children((!warnings.is_empty()).then(|| {
                v_flex()
                    .id("revert-discards")
                    .test_support()
                    .gap(px(4.))
                    .text_color(tokens.warn)
                    .children(warnings.into_iter().map(|words| div().child(words)))
            }))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(button(
                        "revert-confirm",
                        confirm,
                        ButtonLook::Danger,
                        true,
                        &tokens,
                        cx.listener(|session_view, _, _, cx| session_view.revert_asked(cx)),
                    ))
                    .child(button(
                        "revert-cancel",
                        "Cancel",
                        ButtonLook::Plain,
                        true,
                        &tokens,
                        cx.listener(|session_view, _, _, cx| {
                            session_view.pane.changes.close_asking();
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element(),
    )
}

/// How a row of the `…` menu is offered: plainly, as a change that
/// discards work (in `err`), or not at all (in `hint`, taking no click).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    Plain,
    Danger,
    Off,
}

/// The `…` menu of a file, over the window: Open in editor (not for a file
/// the session deleted), Revert file… (or `Revert queued`) and Copy path.
fn menu(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let (path, at) = session_view.pane.changes.menu().cloned()?;
    let tokens = *tokens;
    let kind = session_view
        .pane
        .changes
        .rows()
        .iter()
        .find(|row| row.path == path)
        .map(|row| row.kind)?;
    let busy = session_view.pane_run_blocked();
    let revert_label = if session_view
        .pane
        .changes
        .queued()
        .is_some_and(Queued::is_revert)
    {
        "Revert queued"
    } else if kind == ChangeKind::Added {
        "Remove file…"
    } else {
        "Revert file…"
    };
    let item = |id: &'static str,
                chrome: Chrome,
                label: &'static str,
                offer: Offer,
                on: fn(&mut SessionView, &mut Window, &mut Context<SessionView>)| {
        let enabled = offer != Offer::Off;
        let paint = match offer {
            Offer::Off => tokens.hint,
            Offer::Danger => tokens.err,
            Offer::Plain => tokens.text,
        };
        h_flex()
            .id(id)
            .test_support()
            .aria_label(label)
            .h(px(space::control(tokens.size)))
            .px(px(space::SMALL))
            .gap(px(space::SMALL))
            .items_center()
            .rounded(px(5.))
            .text_color(paint)
            .child(chrome.painted(if enabled { tokens.muted } else { tokens.hint }))
            .child(label)
            .when(enabled, |row| {
                row.cursor_pointer()
                    .hover(move |row| row.bg(tokens.raised))
                    .on_click(cx.listener(move |session_view, _, window, cx| {
                        cx.stop_propagation();
                        session_view.pane.changes.close_menu();
                        on(session_view, window, cx);
                    }))
            })
    };
    let sheet = v_flex()
        .id("change-menu-sheet")
        .test_support()
        .w(px(MENU_WIDTH))
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .shadow(vec![BoxShadow {
            color: tokens.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .slot(TextRole::Ui, &tokens)
        .child(item(
            "open-in-editor",
            Chrome::OpenInEditor,
            "Open in editor",
            if kind == ChangeKind::Deleted {
                Offer::Off
            } else {
                Offer::Plain
            },
            |session_view, _, cx| session_view.open_chosen(cx),
        ))
        .child(item(
            "revert-file",
            Chrome::Revert,
            revert_label,
            if busy { Offer::Off } else { Offer::Danger },
            |session_view, _, cx| session_view.ask_revert(cx),
        ))
        .child(item(
            "copy-path",
            Chrome::Copy,
            "Copy path",
            Offer::Plain,
            |session_view, _, cx| session_view.copy_chosen_path(cx),
        ))
        .on_mouse_down_out(cx.listener(|session_view, _, _, cx| session_view.close_file_menu(cx)));
    Some(
        deferred(
            anchored()
                .position(at)
                .anchor(Anchor::TopRight)
                .child(sheet),
        )
        .with_priority(1)
        .into_any_element(),
    )
}
