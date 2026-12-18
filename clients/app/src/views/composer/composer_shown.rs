//! The composer's draw (`app.md` §9.1): the box held to the measure, the
//! attachments' row, the `+`, the text with the keys the composer owns, the
//! send button, and the tray under a `line` rule; and the editor's
//! placeholder, kept in step with a question.

use gpui_kit::component::input::{
    Editor, Enter, Escape, IndentInline, MoveDown, MoveUp, OutdentInline, Paste,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, img, px, Context, ExternalPaths, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, TestSupportExt as _, Window,
};

use super::{add_menu, tray, FactBounds};
use crate::composer_draft::{self, Attached, HeldPaste};
use crate::icons::{self, Chrome};
use crate::keymap::COMPOSER;
use crate::theme::{sans, tokens, TextRole, TextSize, Tokens, Type as _};
use crate::views::column::{self, COLUMN_MARGIN};
use crate::views::SessionView;

/// The composer's text: Inter in the `Body` slot, so a row is its line.
fn row(size: TextSize) -> f32 {
    TextRole::Body.line_at(size)
}

/// One character of it, for estimating where a long line wraps: 7.5 px at the
/// default size, in proportion to the text above and below it.
fn char_width(size: TextSize) -> f32 {
    7.5 * TextRole::Body.size_at(size) / TextRole::Body.size_at(TextSize::DEFAULT)
}
/// The text's room beside the box's padding, the `+` and the send button; the
/// column's width (`SessionView::column_width`) is the window less the sidebar and
/// a pane beside it.
const CHROME: f32 = 2. * COLUMN_MARGIN + 106.;
/// The padding gpui-component puts inside an editor (its `Medium` size: 10 px
/// across, 8 px down), which the composer takes back with a negative margin.
const EDITOR_PAD: (f32, f32) = (10., 8.);
/// The most rows the text grows to (§9.1).
const MAX_ROWS: usize = 8;

/// The rows the text takes, estimated from its width: each line wraps every
/// `columns` characters (Geist Mono's advance is 0.6 em).
fn rows_for(text: &str, columns: usize) -> usize {
    let columns = columns.max(1);
    let rows: usize = if text.is_empty() {
        1
    } else {
        text.split('\n')
            .map(|line| line.chars().count().div_ceil(columns).max(1))
            .sum()
    };
    rows.clamp(1, MAX_ROWS)
}

/// What one frame of the composer shows, read after the frame's writes:
/// the tokens, whether the text has the keyboard, what runs or waits, the
/// text's height and the attachments it holds.
pub(in crate::views) struct ComposerShown {
    tokens: Tokens,
    focused: bool,
    pane_waits: bool,
    running: bool,
    waiting: bool,
    height: f32,
    images: Vec<Attached>,
    pastes: Vec<HeldPaste>,
    bounds: FactBounds,
}

impl ComposerShown {
    /// The frame's writes, in the order the draw made them: the colours
    /// after a theme switch, the editor's placeholder, and the `/` and `@`
    /// lists following the caret; then what the frame shows.
    pub(in crate::views) fn of(
        session_view: &mut SessionView,
        window: &mut Window,
        cx: &mut Context<SessionView>,
    ) -> Self {
        let tokens = *tokens(cx);
        // A theme switch repaints the colours the text was given.
        if session_view.composer.dark != tokens.dark {
            session_view.restyle(cx);
        }
        let focused = session_view
            .composer
            .editor
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        // A revert or a commit from the review pane that waits on a question has
        // no turn to stop, and Stop is what cancels it.
        let pane_waits = session_view.pane_run_waits();
        let running =
            session_view.conversation.running() || pane_waits || session_view.shell_running();
        let waiting = session_view.conversation.waiting.is_some();
        sync_editor(session_view, waiting, window, cx);
        // The caret may have moved without the text changing.
        session_view.slash_follow_caret(cx);
        session_view.files_follow(cx);

        let text = session_view.composer.text(cx);
        // The column the box is in.
        let column = session_view.column_width(window.viewport_size().width.as_f32());
        // The box is held to the measure, in the welcome and under the transcript.
        let column = column.min(column::MEASURE + 2. * COLUMN_MARGIN);
        let columns = ((column - CHROME) / char_width(tokens.size)) as usize;
        let height = rows_for(&text, columns) as f32 * row(tokens.size) + 2. + 2. * EDITOR_PAD.1;
        let images: Vec<Attached> = session_view
            .composer
            .held
            .images_in(&text)
            .into_iter()
            .cloned()
            .collect();
        let pastes = session_view.composer.held.pastes_in(&text);
        let bounds = session_view.composer.fact_bounds.clone();
        Self {
            tokens,
            focused,
            pane_waits,
            running,
            waiting,
            height,
            images,
            pastes,
            bounds,
        }
    }

    /// The composer as the frame shows it; it only reads.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(in crate::views) fn draw(
        &self,
        session_view: &SessionView,
        window: &Window,
        cx: &mut Context<SessionView>,
    ) -> impl IntoElement {
        let tokens = self.tokens;
        let bounds = self.bounds.clone();

        column::centred(
            v_flex().px(px(COLUMN_MARGIN)).pb(px(16.)).pt(px(4.)).child(
                v_flex()
                    .id("composer")
                    .test_support()
                    .relative()
                    // Where the box is drawn: the Add menu opens over it.
                    .child(
                        gpui_kit::canvas(
                            move |drawn, _, _| {
                                bounds.borrow_mut().insert(add_menu::COMPOSER_BOX, drawn);
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .bg(tokens.surface)
                    .rounded(px(10.))
                    .border_1()
                    // The one box that has the keyboard draws its border in `hint`.
                    .border_color(if self.focused || session_view.composer.open.is_some() {
                        tokens.hint
                    } else {
                        tokens.line
                    })
                    .drag_over::<ExternalPaths>(move |style, _, _, _| {
                        style.border_color(tokens.hint)
                    })
                    .on_drop(
                        cx.listener(|session_view, paths: &ExternalPaths, window, cx| {
                            session_view.attach_paths(paths.paths(), window, cx);
                        }),
                    )
                    .when(
                        !self.images.is_empty() || !self.pastes.is_empty(),
                        |element| {
                            element.child(attachments(&self.images, &self.pastes, &tokens, cx))
                        },
                    )
                    .child(
                        h_flex()
                            .items_end()
                            .gap(px(10.))
                            .px(px(10.))
                            .py(px(10.))
                            .child(add_menu::button(session_view, &tokens, cx))
                            .child(
                                div()
                                    // The composer's key context (Help's Composer keys).
                                    .key_context(COMPOSER)
                                    .flex_1()
                                    .min_w_0()
                                    .slot(TextRole::Body, &tokens)
                                    .mx(px(-EDITOR_PAD.0))
                                    .my(px(-EDITOR_PAD.1))
                                    // The keys the composer owns, ahead of the editor's.
                                    // `enter` sends: stopped here, so the editor never takes it for a
                                    // newline; `shift+enter` is the editor's own.
                                    .capture_action(cx.listener(
                                        |session_view, action: &Enter, window, cx| {
                                            if session_view.slash_open()
                                                && !action.shift
                                                && !action.secondary
                                            {
                                                session_view.slash_pick(None, window, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.files_open()
                                                && !action.shift
                                                && !action.secondary
                                            {
                                                session_view.files_pick(true, window, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            // `shift+enter` and `⌘⏎` are the editor's own.
                                            if !action.shift && !action.secondary {
                                                session_view.send(window, cx);
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        |session_view, _: &Paste, window, cx| {
                                            if session_view.paste(window, cx) {
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        |session_view, _: &Escape, window, cx| {
                                            if session_view.slash_open() {
                                                session_view.close_slash(cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.files_open() {
                                                session_view.close_files(cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.escape(window, cx) {
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        |session_view, _: &MoveUp, window, cx| {
                                            if session_view.slash_open() {
                                                session_view.slash_move(true, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.files_open() {
                                                session_view.files_move(-1, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.walk_history(true, window, cx) {
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        |session_view, _: &MoveDown, window, cx| {
                                            if session_view.slash_open() {
                                                session_view.slash_move(false, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.files_open() {
                                                session_view.files_move(1, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.walk_history(false, window, cx) {
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        |session_view, _: &OutdentInline, _, cx| {
                                            session_view.cycle_mode(cx);
                                            cx.stop_propagation();
                                        },
                                    ))
                                    .capture_action(cx.listener(
                                        |session_view, _: &IndentInline, window, cx| {
                                            if session_view.slash_open() {
                                                session_view.slash_pick(None, window, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            if session_view.files_open() {
                                                session_view.files_pick(false, window, cx);
                                                cx.stop_propagation();
                                                return;
                                            }
                                            // `tab` indents nothing in a message: in an
                                            // empty session it goes to the chips.
                                            session_view.enter_starters(window, cx);
                                            cx.stop_propagation();
                                        },
                                    ))
                                    .child(
                                        Editor::new(&session_view.composer.editor)
                                            // The editor sets the code face for source; what you type is
                                            // prose, in the body slot (§9.1).
                                            .sans(TextRole::Body, &tokens, sans(cx))
                                            .appearance(false)
                                            .bordered(false)
                                            .disabled(self.waiting)
                                            .h(px(self.height))
                                            .aria_label("Message"),
                                    ),
                            )
                            .child(send_button(
                                &tokens,
                                self.running,
                                self.waiting && !self.pane_waits,
                                cx,
                            )),
                    )
                    .child(div().h(px(1.)).bg(tokens.line))
                    .child(tray::render(session_view, window, cx)),
            ),
        )
    }
}

/// A question says why the text is disabled (the `Editor` element is given the
/// disabled state itself, so nothing writes it per frame); the placeholder
/// otherwise invites. Changed only when it differs, so a frame does not redraw
/// itself.
fn sync_editor(
    session_view: &mut SessionView,
    waiting: bool,
    window: &mut Window,
    cx: &mut Context<SessionView>,
) {
    let editor = session_view.composer.editor.clone();
    let placeholder = editor.read(cx).presentation().placeholder().clone();
    let wanted: SharedString = if waiting {
        "Answer the question above to continue".into()
    } else {
        "Ask Lulu anything, or drop files here".into()
    };
    if placeholder != wanted {
        editor.update(cx, |state, cx| state.set_placeholder(wanted, window, cx));
    }
}

/// The row above the text: a thumbnail for each image and a card for each
/// long paste, each with a remove (§9.1).
fn attachments(
    images: &[Attached],
    pastes: &[HeldPaste],
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let card = |id: SharedString| {
        h_flex()
            .id(id)
            .test_support()
            .gap(px(8.))
            .pr(px(8.))
            .pl(px(4.))
            .py(px(4.))
            .items_center()
            .border_1()
            .border_color(tokens.line)
            .rounded(px(4.))
            .bg(tokens.bg)
            .slot(TextRole::Meta, tokens)
            .text_color(tokens.muted)
    };
    let remove = |chip: String, cx: &mut Context<SessionView>| {
        div()
            .id(SharedString::from(format!("remove-{chip}")))
            .test_support()
            .ml(px(4.))
            .cursor_pointer()
            .text_color(tokens.hint)
            .hover(|style| style.text_color(tokens.text))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new("Remove").build(window, cx)
            })
            // The card opens the image on a press; a press here only removes.
            .on_click(cx.listener(move |session_view, _, window, cx| {
                session_view.remove_chip(&chip, window, cx);
                cx.stop_propagation();
            }))
            .child(Chrome::Remove.icon())
    };
    let mut cards: Vec<gpui_kit::AnyElement> = Vec::new();
    for attached in images {
        let chip = attached.chip();
        let opened = attached.clone();
        cards.push(
            card(SharedString::from(format!("attached-{}", attached.id)))
                .cursor_pointer()
                .hover(|style| style.border_color(tokens.hint))
                .aria_label("Open image")
                .on_click(cx.listener(move |session_view, _, window, cx| {
                    session_view.open_lightbox(&opened, window, cx);
                }))
                .child(
                    img(attached.thumbnail.clone())
                        .w(px(40.))
                        .h(px(28.))
                        .rounded(px(3.))
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    v_flex()
                        .child(div().text_color(tokens.chip_image).child(chip.clone()))
                        .child(
                            div()
                                .slot(TextRole::Meta, tokens)
                                .text_color(tokens.hint)
                                .child(format!(
                                    "{} · {}",
                                    attached.name,
                                    composer_draft::size_words(attached.bytes)
                                )),
                        ),
                )
                .child(remove(chip, cx))
                .into_any_element(),
        );
    }
    for paste in pastes {
        cards.push(
            card(SharedString::from(format!("pasted-{}", paste.id)))
                .child(
                    div()
                        .w(px(40.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .bg(tokens.accent_soft)
                        .text_color(tokens.chip_paste)
                        .child(Chrome::File.icon()),
                )
                .child(
                    v_flex()
                        .child(
                            div()
                                .text_color(tokens.chip_paste)
                                .child(format!("Pasted text #{}", paste.id)),
                        )
                        .child(
                            div()
                                .slot(TextRole::Meta, tokens)
                                .text_color(tokens.hint)
                                .child(format!("{} · {}", paste.size, paste.first_line)),
                        ),
                )
                .child(remove(paste.chip.clone(), cx))
                .into_any_element(),
        );
    }
    h_flex()
        .id("attachments")
        .test_support()
        .gap(px(10.))
        .flex_wrap()
        .px(px(10.))
        .pt(px(10.))
        .children(cards)
}

/// The round `accent` send button with an up arrow; a square Stop while a
/// turn runs; grey under a question (§5).
fn send_button(
    tokens: &Tokens,
    running: bool,
    waiting: bool,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let (chrome, role, label) = icons::send_look(running, waiting);
    let fill = tokens.of(role);
    div()
        .id("send")
        .test_support()
        .flex_none()
        .size(px(30.))
        .rounded_full()
        .bg(fill)
        .flex()
        .items_center()
        .justify_center()
        .child(chrome.painted(tokens.bg))
        // Under a question the button is grey and does nothing: the question
        // is answered on its card, and Stop is not how it ends.
        .when(!waiting, |button| {
            button
                .cursor_pointer()
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
                })
                .on_click(cx.listener(move |session_view, _, window, cx| {
                    if running {
                        // The ladder's order (`esc`): a command going stops
                        // before the turn does.
                        if !session_view.stop_shell(cx) {
                            session_view.stop(cx);
                        }
                    } else {
                        session_view.send(window, cx);
                    }
                }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_takes_one_to_eight_rows_by_its_lines_and_how_they_wrap() {
        assert_eq!(rows_for("", 80), 1);
        assert_eq!(rows_for("short", 80), 1);
        assert_eq!(rows_for("a\nb\nc", 80), 3);
        assert_eq!(rows_for(&"x".repeat(161), 80), 3, "a long line wraps");
        assert_eq!(
            rows_for(&"line\n".repeat(30), 80),
            8,
            "never more than eight"
        );
        assert_eq!(rows_for("a\n", 80), 2, "the empty last line is a row");
    }
}
