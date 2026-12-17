//! The Create project, Edit project and Open project dialog's draw: the card
//! on the scrim, its forms and their rows.

use gpui_kit::component::input::{Escape, Input};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::{Dialog, Pick};
use crate::icons::Chrome;
use crate::keymap::KeyName;
use crate::theme::{mono, space, tokens, TextRole, Tokens, Type as _};
use crate::views::composer::popover::{overlay, shell as panel, PanelAnchor};
use crate::views::shell::Shell;
use crate::views::sidebar::corner_button;
use crate::views::transcript::{pill, pill_off};

/// The dialog's width.
const WIDTH: f32 = 480.;

/// The dialog, centred in the window on the scrim every overlay has; a press
/// on the scrim cancels, as `esc` does.
pub(in crate::views::shell) fn render(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let dialog = shell.project_dialog.dialog()?;
    let tokens = *tokens(cx);
    let draft = &dialog.draft;
    let form = if draft.opening {
        open_form(shell, window, &tokens, cx).into_any_element()
    } else {
        create_form(shell, &tokens, cx).into_any_element()
    };
    let card = panel("project-dialog", WIDTH, &tokens)
        .test_support()
        .on_action(cx.listener(|shell, _: &Escape, window, cx| {
            shell.close_project_dialog(window, cx);
        }))
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(tokens.line)
                .strong()
                .child(draft.title()),
        )
        .child(form)
        .child(
            h_flex()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(tokens.line)
                .child(div().flex_1())
                .child(pill("project-cancel", "Cancel", false, &tokens, {
                    let shell = cx.entity();
                    move |_, window, app| {
                        shell.update(app, |shell, cx| shell.close_project_dialog(window, cx));
                    }
                }))
                .child(if draft.can_confirm() {
                    pill("project-save", draft.confirm(), true, &tokens, {
                        let shell = cx.entity();
                        move |_, window, app| {
                            shell.update(app, |shell, cx| shell.save_project(window, cx));
                        }
                    })
                    .into_any_element()
                } else {
                    pill_off("project-save", draft.confirm(), true, &tokens).into_any_element()
                }),
        );
    Some(overlay(
        "project",
        PanelAnchor::Centre,
        card,
        &tokens,
        window,
        cx.listener(|shell, _: &MouseDownEvent, window, cx| {
            shell.close_project_dialog(window, cx);
        }),
    ))
}

/// The Name field and what a refusal said, under it.
fn name_field(dialog: &Dialog, tokens: &Tokens) -> impl IntoElement {
    v_flex()
        .gap(px(8.))
        .child(label("Name", tokens))
        .child(
            div()
                .id("project-name")
                .test_support()
                .child(Input::new(&dialog.input).slot(TextRole::Ui, tokens)),
        )
        .children(dialog.draft.error.as_ref().map(|why| {
            div()
                .id("project-error")
                .test_support()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.err)
                .child(SharedString::from(why.clone()))
        }))
}

/// A button that asks for the folder chooser as `pick`.
fn chooser_button(
    id: &'static str,
    words: &'static str,
    pick: Pick,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let shell = cx.entity();
    pill(id, words, false, tokens, move |_, window, app| {
        shell.update(app, |shell, cx| {
            shell.choose_project_folder(pick, window, cx);
        });
    })
}

/// Create project and Edit project: the name, then the folders, the first
/// the primary.
fn create_form(shell: &Shell, tokens: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let Some(dialog) = shell.project_dialog.dialog() else {
        return div().into_any_element();
    };
    let home = shell.clock.home();
    let folders: Vec<_> = dialog
        .draft
        .folders
        .iter()
        .enumerate()
        .map(|(at, folder)| {
            let shown = agent::present::folder(folder, home.as_deref());
            folder_row(at, shown, tokens, cx)
        })
        .collect();
    v_flex()
        .gap(px(8.))
        .p(px(16.))
        .child(name_field(dialog, tokens))
        .child(div().h(px(4.)))
        .child(label("Folders", tokens))
        .child(
            v_flex()
                .id("project-folders")
                .test_support()
                .max_h(px(220.))
                .overflow_y_scroll()
                .children(folders),
        )
        .child(h_flex().child(chooser_button(
            "project-add",
            "Add folder…",
            Pick::Add,
            tokens,
            cx,
        )))
        .into_any_element()
}

/// Open project: the main folder with Choose… (nothing until it is chosen),
/// the other folders with Add folder… (after it), then the name.
fn open_form(
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let Some(dialog) = shell.project_dialog.dialog() else {
        return div().into_any_element();
    };
    let home = shell.clock.home();
    let draft = &dialog.draft;
    let chosen = !draft.folders.is_empty();
    let others: Vec<_> = draft
        .folders
        .iter()
        .enumerate()
        .skip(1)
        .map(|(at, folder)| {
            let shown = agent::present::folder(folder, home.as_deref());
            folder_row(at, shown, tokens, cx)
        })
        .collect();
    let add = if chosen {
        chooser_button("project-add", "Add folder…", Pick::Add, tokens, cx).into_any_element()
    } else {
        pill_off("project-add", "Add folder…", false, tokens).into_any_element()
    };
    v_flex()
        .gap(px(8.))
        .p(px(16.))
        .child(label("Main folder", tokens))
        .child(main_row(dialog, home.as_deref(), window, tokens, cx))
        .child(div().h(px(4.)))
        .child(label("Other folders", tokens))
        .child(
            v_flex()
                .id("project-folders")
                .test_support()
                .max_h(px(220.))
                .overflow_y_scroll()
                .children(others),
        )
        .child(h_flex().child(add))
        .child(div().h(px(4.)))
        .child(name_field(dialog, tokens))
        .into_any_element()
}

/// The main folder of Open project in mono, or what is missing, with the
/// button that chooses it. The button has the keyboard until a folder is
/// chosen: `enter` or space asks for the chooser.
fn main_row(
    dialog: &Dialog,
    home: Option<&std::path::Path>,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let chosen = dialog.draft.folders.first();
    let focused = dialog.choose.is_focused(window);
    let (words, shown) = chosen.map_or(("Choose…", None), |folder| {
        ("Change…", Some(agent::present::folder(folder, home)))
    });
    let button = chooser_button("project-choose", words, Pick::Main, tokens, cx);
    h_flex()
        .id("project-main")
        .test_support()
        .h(px(space::control(tokens.size) + 6.))
        .gap(px(8.))
        .px(px(6.))
        .items_center()
        .child(Chrome::Folder.painted(tokens.muted))
        .child(match shown {
            Some(shown) => div()
                .id("project-main-folder")
                .test_support()
                .flex_1()
                .min_w_0()
                .truncate()
                .code(TextRole::Ui, tokens, mono(cx))
                .child(shown)
                .into_any_element(),
            None => div()
                .id("project-main-empty")
                .test_support()
                .flex_1()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.hint)
                .child("No folder chosen")
                .into_any_element(),
        })
        .child(
            div()
                .id("project-choose-focus")
                .flex_none()
                .rounded(px(7.))
                .p(px(1.))
                .when(focused, |ring| ring.bg(tokens.accent))
                .track_focus(&dialog.choose)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.modified() {
                        return;
                    }
                    match KeyName::of(stroke) {
                        Some(KeyName::Enter | KeyName::Space) => {
                            shell.choose_project_folder(Pick::Main, window, cx);
                        }
                        // Nothing here is a text field to give `esc` to.
                        Some(KeyName::Escape) => shell.close_project_dialog(window, cx),
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .child(button),
        )
}

/// A field's label, in `hint`.
fn label(words: &'static str, tokens: &Tokens) -> impl IntoElement {
    div()
        .slot(TextRole::Meta, tokens)
        .text_color(tokens.hint)
        .child(words)
}

/// One folder of the list: its path in mono, `primary` after the first and a
/// remove button on each other.
fn folder_row(
    at: usize,
    shown: String,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let shell = cx.entity();
    h_flex()
        .id(("project-folder", at))
        .test_support()
        .aria_label(SharedString::from(shown.clone()))
        .h(px(space::control(tokens.size) + 2.))
        .gap(px(8.))
        .px(px(6.))
        .items_center()
        .child(Chrome::Folder.painted(tokens.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .code(TextRole::Ui, tokens, mono(cx))
                .child(shown),
        )
        .child(if at == 0 {
            div()
                .id("project-primary")
                .test_support()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child("primary")
                .into_any_element()
        } else {
            corner_button(
                "project-remove",
                Chrome::Remove.icon(),
                "Remove folder",
                "Remove folder".to_string(),
                tokens,
                move |_, _, app| {
                    shell.update(app, |shell, cx| shell.remove_project_folder(at, cx));
                },
            )
            .into_any_element()
        })
}
