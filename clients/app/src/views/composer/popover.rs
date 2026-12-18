//! The tray's choices as menus over their facts, the model's with a search
//! field, and `/status` and `/clear`'s ask as a popover (`app.md` §9.12):
//! 540 px, `surface`, a `hint` border (it has the keyboard), centred in the
//! window on a scrim, a title row with its scope, rows in groups, a detail
//! line for the focused row and a keys row. What it shows is a
//! `popover::PopoverSheet`; this draws it and turns its keys into answers.
//! A tray fact's menu is drawn in [`menu`], from where [`hang`] puts it.

mod hang;
mod menu;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, AnyElement, App, BoxShadow, Context,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::add_menu;
use super::{OpenPopover, TrayFact};
use crate::keymap::{popover_key, Context as KeyContext, PopoverKey, BINDINGS, POPOVER_LETTERS};
use crate::popover_rows::{Answer, PopoverRow, PopoverRowKind, PopoverSheet};
use crate::theme::{space, tokens, TextRole, Tokens, Type as _};
use crate::views::SessionView;
pub(in crate::views) use hang::Side;
use menu::menu;

/// A popover's width.
const WIDTH: f32 = 540.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 340.;

/// The room an overlay leaves between its panel and the window's edges.
pub(in crate::views) const MARGIN: f32 = 24.;

/// Where an overlay's panel sits on its scrim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::views) enum PanelAnchor {
    /// Centred, both ways: every popover, the image lightbox, the
    /// file dialog and the commit dialog.
    Centre,
    /// Centred across, and down as if it were this tall, its tallest: the
    /// palette, whose list shrinks as you type, so it is in the middle when
    /// it opens and its filter does not move as the list below it shrinks.
    Steady(f32),
    /// Centred, both ways, with this much room round it, none at all when
    /// it is none: the sheet of Settings and Help, which fills a narrow
    /// window.
    Margin(f32),
}

/// The shell every overlay shares (`app.md` §9.12): a scrim over the whole
/// window, the sidebar and the strip too, and `panel` on it at `place`,
/// wherever in the window the overlay is drawn from. The panel is `surface`
/// with a `hint` border (it has the keyboard), rounded, shadowed; centred it
/// is never taller than the window less a margin, and its list is the part
/// that scrolls. The scrim blocks what is under it, and a press on it is
/// `close`. The caller adds the panel's key context, its focus and its rows.
pub(in crate::views) fn overlay(
    id: &'static str,
    place: PanelAnchor,
    panel: impl IntoElement,
    tokens: &Tokens,
    window: &Window,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let seat = div().absolute().flex().justify_center();
    let seat = match place {
        PanelAnchor::Centre => seat.inset_0().p(px(MARGIN)).items_center(),
        PanelAnchor::Margin(room) => seat.inset_0().p(px(room)).items_center(),
        PanelAnchor::Steady(tallest) => {
            let top = (window.viewport_size().height.as_f32() - tallest) / 2.;
            seat.top(px(top.max(MARGIN))).left_0().right_0()
        }
    };
    let layer = div()
        .id(SharedString::from(format!("{id}-overlay")))
        .test_support()
        .relative()
        .w(window.viewport_size().width)
        .h(window.viewport_size().height)
        .child(
            div()
                .id(SharedString::from(format!("{id}-scrim")))
                .test_support()
                .absolute()
                .inset_0()
                .bg(tokens.scrim)
                // Nothing under the scrim is pressed through it: a press on
                // the tray where a fact is closes the overlay and goes no
                // further.
                .occlude()
                .on_mouse_down(MouseButton::Left, close),
        )
        .child(seat.child(panel));
    // Deferred, so it is drawn above everything else in the window, and
    // anchored at the window's corner, so it covers the window whichever
    // view draws it.
    deferred(anchored().position(point(px(0.), px(0.))).child(layer)).into_any_element()
}

/// The panel of an overlay: a column `width` wide that gives way, list
/// first, when the workspace is shorter than its rows.
pub(in crate::views) fn shell(
    id: &'static str,
    width: f32,
    tokens: &Tokens,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    v_flex()
        .id(id)
        .w(px(width))
        .max_h_full()
        .bg(tokens.surface)
        .border_1()
        .border_color(tokens.hint)
        .rounded(px(10.))
        .shadow(drop_shadow(tokens))
        .overflow_hidden()
        .occlude()
        .slot(TextRole::Ui, tokens)
}

/// The shadow every overlay's panel casts, the sheet of Settings and Help
/// too.
pub(in crate::views) fn drop_shadow(tokens: &Tokens) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: tokens.shadow(),
        offset: point(px(0.), px(20.)),
        blur_radius: px(60.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The popover over the session, if one is open.
pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let open = session_view.composer.open.as_ref()?;
    let tokens = *tokens(cx);
    if let Some(facts) = menu_fact(open.which) {
        // The first of its facts the tray drew.
        let drawn = session_view.composer.fact_bounds.borrow();
        let fact = facts.iter().find(|id| drawn.contains_key(*id)).copied();
        drop(drawn);
        return Some(menu(session_view, open, fact, window, &tokens, cx));
    }
    let sheet = &open.sheet;
    let panel = shell("popover", WIDTH, &tokens)
        .test_support()
        .key_context("Popover")
        .track_focus(&open.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.popover_key(event, window, cx);
            }),
        )
        .child(title_row(sheet, &tokens, cx))
        .child(list(open, &tokens, cx))
        .child(foot(sheet, &tokens));
    Some(overlay(
        "popover",
        PanelAnchor::Centre,
        panel,
        &tokens,
        window,
        cx.listener(|session_view, _, window, cx| session_view.close_popover(window, cx)),
    ))
}

fn title_row(
    sheet: &PopoverSheet,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    h_flex()
        .id("popover-title")
        .flex_none()
        .px(px(space::LARGE))
        .py(px(10.))
        .gap(px(10.))
        .border_b_1()
        .border_color(tokens.line)
        .child(div().strong().child(sheet.title.clone()))
        .child(
            h_flex()
                .flex_1()
                .gap(px(4.))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child(sheet.scope.words()),
        )
        .when_some(sheet.corner.clone(), |element, (label, id)| {
            element.child(
                div()
                    .id("popover-corner")
                    .slot(TextRole::Meta, tokens)
                    .text_color(tokens.hint)
                    .cursor_pointer()
                    .hover(|style| style.text_color(tokens.text))
                    .on_click(cx.listener(move |session_view, _, window, cx| {
                        session_view.answer_popover(Answer::Follow(id.clone()), window, cx);
                    }))
                    .child(label),
            )
        })
}

fn list(open: &OpenPopover, tokens: &Tokens, cx: &mut Context<SessionView>) -> impl IntoElement {
    let sheet = &open.sheet;
    let focused = sheet.focused().map(|row| row.id.clone());
    let mut children: Vec<AnyElement> = Vec::new();
    let mut group: Option<&str> = None;
    for row in sheet.visible() {
        if row.group.as_deref() != group {
            group = row.group.as_deref();
            if let Some(heading) = group {
                children.push(
                    div()
                        .pt(px(10.))
                        .pb(px(4.))
                        .slot(TextRole::Meta, tokens)
                        .strong()
                        .text_color(tokens.hint)
                        .child(heading.to_string())
                        .into_any_element(),
                );
            }
        }
        let at = children.len();
        let is_focus = focused.as_deref() == Some(row.id.as_str());
        if is_focus {
            open.scroll.scroll_to_item(at);
        }
        children.push(item(row, is_focus, tokens, cx));
    }
    if children.is_empty() {
        children.push(
            div()
                .py(px(10.))
                .text_color(tokens.muted)
                .child(sheet.empty.clone())
                .into_any_element(),
        );
    }
    v_flex()
        .id("popover-list")
        .test_support()
        .px(px(space::LARGE))
        .pb(px(8.))
        .pt(px(8.))
        .max_h(px(LIST_HEIGHT))
        .flex_shrink(1.)
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&open.scroll)
        .children(children)
}

fn item(
    row: &PopoverRow,
    focused: bool,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let id = row.id.clone();
    let actionable = row.actionable();
    let chosen = matches!(
        row.kind,
        PopoverRowKind::Choice { chosen: true } | PopoverRowKind::Toggle { on: true }
    );
    let locked = matches!(row.kind, PopoverRowKind::Locked);
    let fact = matches!(row.kind, PopoverRowKind::Fact);
    let value = if locked && row.value.is_empty() {
        "locked".to_string()
    } else {
        row.value.clone()
    };
    let value_colour = if row.failing {
        tokens.err
    } else if chosen {
        tokens.ok
    } else {
        tokens.hint
    };
    // A fact's value is what you came to read.
    let described = if row.failing {
        tokens.err
    } else if fact {
        tokens.text
    } else {
        tokens.muted
    };
    h_flex()
        .id(SharedString::from(format!("popover-row-{}", row.id)))
        .test_support()
        .mx(px(-12.))
        .px(px(12.))
        .py(px(6.))
        .gap(px(10.))
        .rounded(px(4.))
        .when(focused, |element| element.bg(tokens.raised))
        .when(actionable, |element| {
            element
                .cursor_pointer()
                .hover(|style| style.bg(tokens.raised))
                .on_click(cx.listener(move |session_view, _, window, cx| {
                    session_view.click_popover_row(&id, window, cx);
                }))
        })
        .child(
            div()
                .w(px(180.))
                .flex_none()
                .truncate()
                .strong()
                .text_color(if locked { tokens.muted } else { tokens.text })
                .child(row.label.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                // A reason and a fact are read whole, so they wrap; the rest
                // is one line.
                .when(!row.failing && !fact, gpui_kit::Styled::truncate)
                .text_color(described)
                .child(row.describe.clone()),
        )
        .child(
            div()
                .flex_none()
                .slot(TextRole::Meta, tokens)
                .text_color(value_colour)
                .when(locked, gpui_kit::Styled::italic)
                .child(value),
        )
        .into_any_element()
}

fn foot(sheet: &PopoverSheet, tokens: &Tokens) -> impl IntoElement {
    v_flex()
        .id("popover-foot")
        .test_support()
        .flex_none()
        .px(px(space::LARGE))
        .py(px(8.))
        .gap(px(6.))
        .border_t_1()
        .border_color(tokens.line)
        .slot(TextRole::Meta, tokens)
        .text_color(tokens.hint)
        .child(
            div()
                .h(px(TextRole::Meta.line_at(tokens.size)))
                .truncate()
                .child(sheet.detail().map(ToString::to_string).unwrap_or_default()),
        )
        .child(
            // The keys row is the keymap's Popover rows.
            h_flex().gap(px(14.)).children(
                BINDINGS
                    .iter()
                    .filter(|binding| binding.context == KeyContext::Popover)
                    .filter(|binding| binding.word != POPOVER_LETTERS)
                    .map(|binding| {
                        h_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .strong()
                                    .text_color(tokens.text)
                                    .child(binding.label()),
                            )
                            .child(binding.word().to_lowercase())
                    }),
            ),
        )
}

/// What a key in a popover asks for, read from the keystroke: the sheet moves
/// or filters itself and the window is handed an answer to carry out.
pub(in crate::views) fn answer_of(sheet: &mut PopoverSheet, event: &KeyDownEvent) -> Answer {
    match popover_key(&event.keystroke) {
        Some(PopoverKey::Escape) => Answer::Close,
        Some(PopoverKey::Up) => {
            sheet.move_focus(-1);
            Answer::None
        }
        Some(PopoverKey::Down) => {
            sheet.move_focus(1);
            Answer::None
        }
        Some(PopoverKey::Enter) => sheet.enter(),
        Some(PopoverKey::Backspace) => {
            sheet.backspace();
            Answer::None
        }
        Some(PopoverKey::Typed(chars)) => {
            chars.chars().for_each(|ch| sheet.type_char(ch));
            Answer::None
        }
        None => Answer::None,
    }
}

/// The tray facts a menu hangs from, the first the tray draws: its own, else
/// the one beside it (the tray shows no reasoning for a model with none, no
/// provider without a model, and drops the profile when narrow). Every
/// popover the tray opens is a menu over its fact, and the composer's Add
/// menu over its `+`; `/status` and `/clear` are not the tray's and stay
/// centred.
fn menu_fact(which: TrayFact) -> Option<&'static [&'static str]> {
    match which {
        TrayFact::Mode => Some(&["fact-mode"]),
        TrayFact::Provider => Some(&["fact-provider", "fact-model"]),
        TrayFact::Model => Some(&["fact-model"]),
        TrayFact::Effort => Some(&["fact-reasoning", "fact-model"]),
        TrayFact::Profile => Some(&["fact-profile", "fact-mode"]),
        TrayFact::Add => Some(&[add_menu::BUTTON]),
        TrayFact::Workspace => Some(&[crate::views::empty::setup::FACT]),
        TrayFact::Status | TrayFact::Clear => None,
    }
}

/// How far from its fact a menu opens.
const MENU_GAP: f32 = 6.;
/// The most a menu's list shows before it scrolls.
const MENU_LIST_HEIGHT: f32 = 320.;
/// A menu's padding and border, which the submenu clears to sit beside it.
const MENU_INSET: f32 = 5.;
