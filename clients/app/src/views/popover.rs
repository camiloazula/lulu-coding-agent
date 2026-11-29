//! The tray's choices as menus over their facts, the model's with a search
//! field, and `/status` and `/clear`'s ask as a popover (`app.md` §9.12):
//! 540 px, `surface`, a `hint` border (it has the keyboard), centred in the
//! window on a scrim, a title row with its scope, rows in groups, a detail
//! line for the focused row and a keys row. What it shows is a
//! `popover::Sheet`; this draws it and turns its keys into answers.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, AnyElement, App, BoxShadow, Context,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::composer::{Open, Which};
use super::Workspace;
use crate::keymap::{Context as KeyContext, BINDINGS, POPOVER_LETTERS};
use crate::popover::{Answer, Kind, Row, Sheet};
use crate::theme::{space, tokens, Slot, Tokens, Type as _};

/// A popover's width.
const WIDTH: f32 = 540.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 340.;

/// The room an overlay leaves between its panel and the window's edges.
pub(super) const MARGIN: f32 = 24.;

/// Where an overlay's panel sits on its scrim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Place {
    /// Centred, both ways: every popover, the inspector, the image lightbox, the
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
pub(super) fn overlay(
    id: &'static str,
    place: Place,
    panel: impl IntoElement,
    t: &Tokens,
    window: &Window,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let seat = div().absolute().flex().justify_center();
    let seat = match place {
        Place::Centre => seat.inset_0().p(px(MARGIN)).items_center(),
        Place::Margin(room) => seat.inset_0().p(px(room)).items_center(),
        Place::Steady(tallest) => {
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
                .bg(t.scrim)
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
pub(super) fn shell(id: &'static str, width: f32, t: &Tokens) -> gpui_kit::Stateful<gpui_kit::Div> {
    v_flex()
        .id(id)
        .w(px(width))
        .max_h_full()
        .bg(t.surface)
        .border_1()
        .border_color(t.hint)
        .rounded(px(10.))
        .shadow(drop_shadow(t))
        .overflow_hidden()
        .occlude()
        .slot(Slot::Ui, t)
}

/// The shadow every overlay's panel casts, the sheet of Settings and Help
/// too.
pub(super) fn drop_shadow(t: &Tokens) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: t.shadow(),
        offset: point(px(0.), px(20.)),
        blur_radius: px(60.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The popover over the session, if one is open.
pub(super) fn render(
    ws: &Workspace,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> Option<AnyElement> {
    let open = ws.composer.open.as_ref()?;
    let t = *tokens(cx);
    if let Some(facts) = menu_fact(open.which) {
        // The first of its facts the tray drew.
        let drawn = ws.composer.fact_bounds.borrow();
        let fact = facts.iter().find(|id| drawn.contains_key(*id)).copied();
        drop(drawn);
        return Some(menu(ws, open, fact, window, &t, cx));
    }
    let sheet = &open.sheet;
    let panel = shell("popover", WIDTH, &t)
        .test_support()
        .key_context("Popover")
        .track_focus(&open.focus)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.popover_key(event, window, cx);
        }))
        .child(title_row(sheet, &t, cx))
        .child(list(open, &t, cx))
        .child(foot(sheet, &t));
    Some(overlay(
        "popover",
        Place::Centre,
        panel,
        &t,
        window,
        cx.listener(|ws, _, window, cx| ws.close_popover(window, cx)),
    ))
}

fn title_row(sheet: &Sheet, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    h_flex()
        .id("popover-title")
        .flex_none()
        .px(px(space::L))
        .py(px(10.))
        .gap(px(10.))
        .border_b_1()
        .border_color(t.line)
        .child(div().strong().child(sheet.title.clone()))
        .child(
            h_flex()
                .flex_1()
                .gap(px(4.))
                .slot(Slot::Meta, t)
                .text_color(t.hint)
                .child(sheet.scope.words()),
        )
        .when_some(sheet.corner.clone(), |el, (label, id)| {
            el.child(
                div()
                    .id("popover-corner")
                    .slot(Slot::Meta, t)
                    .text_color(t.hint)
                    .cursor_pointer()
                    .hover(|style| style.text_color(t.text))
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.answer_popover(Answer::Follow(id.clone()), window, cx);
                    }))
                    .child(label),
            )
        })
}

fn list(open: &Open, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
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
                        .slot(Slot::Meta, t)
                        .strong()
                        .text_color(t.hint)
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
        children.push(item(row, is_focus, t, cx));
    }
    if children.is_empty() {
        children.push(
            div()
                .py(px(10.))
                .text_color(t.muted)
                .child(sheet.empty.clone())
                .into_any_element(),
        );
    }
    v_flex()
        .id("popover-list")
        .test_support()
        .px(px(space::L))
        .pb(px(8.))
        .pt(px(8.))
        .max_h(px(LIST_HEIGHT))
        .flex_shrink(1.)
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&open.scroll)
        .children(children)
}

fn item(row: &Row, focused: bool, t: &Tokens, cx: &mut Context<Workspace>) -> AnyElement {
    let id = row.id.clone();
    let actionable = row.actionable();
    let chosen = matches!(
        row.kind,
        Kind::Choice { chosen: true } | Kind::Toggle { on: true }
    );
    let locked = matches!(row.kind, Kind::Locked);
    let fact = matches!(row.kind, Kind::Fact);
    let value = if locked && row.value.is_empty() {
        "locked".to_string()
    } else {
        row.value.clone()
    };
    let value_colour = if row.failing {
        t.err
    } else if chosen {
        t.ok
    } else {
        t.hint
    };
    // A fact's value is what you came to read.
    let described = if row.failing {
        t.err
    } else if fact {
        t.text
    } else {
        t.muted
    };
    h_flex()
        .id(SharedString::from(format!("popover-row-{}", row.id)))
        .test_support()
        .mx(px(-12.))
        .px(px(12.))
        .py(px(6.))
        .gap(px(10.))
        .rounded(px(4.))
        .when(focused, |el| el.bg(t.raised))
        .when(actionable, |el| {
            el.cursor_pointer()
                .hover(|style| style.bg(t.raised))
                .on_click(
                    cx.listener(move |ws, _, window, cx| ws.click_popover_row(&id, window, cx)),
                )
        })
        .child(
            div()
                .w(px(180.))
                .flex_none()
                .truncate()
                .strong()
                .text_color(if locked { t.muted } else { t.text })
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
                .slot(Slot::Meta, t)
                .text_color(value_colour)
                .when(locked, gpui_kit::Styled::italic)
                .child(value),
        )
        .into_any_element()
}

fn foot(sheet: &Sheet, t: &Tokens) -> impl IntoElement {
    v_flex()
        .id("popover-foot")
        .test_support()
        .flex_none()
        .px(px(space::L))
        .py(px(8.))
        .gap(px(6.))
        .border_t_1()
        .border_color(t.line)
        .slot(Slot::Meta, t)
        .text_color(t.hint)
        .child(
            div()
                .h(px(Slot::Meta.line_at(t.size)))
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
                            .child(div().strong().text_color(t.text).child(binding.label()))
                            .child(binding.word().to_lowercase())
                    }),
            ),
        )
}

/// What a key in a popover asks for, read from the keystroke: the sheet moves
/// or filters itself and the window is handed an answer to carry out.
pub(super) fn answer_of(sheet: &mut Sheet, event: &KeyDownEvent) -> Answer {
    let key = event.keystroke.key.as_str();
    let modifiers = &event.keystroke.modifiers;
    match key {
        "escape" => Answer::Close,
        "up" => {
            sheet.move_focus(-1);
            Answer::None
        }
        "down" => {
            sheet.move_focus(1);
            Answer::None
        }
        "enter" => sheet.enter(),
        "backspace" => {
            sheet.backspace();
            Answer::None
        }
        _ if modifiers.platform || modifiers.control => Answer::None,
        _ => {
            if let Some(chars) = event.keystroke.key_char.as_deref() {
                chars.chars().for_each(|ch| sheet.type_char(ch));
            }
            Answer::None
        }
    }
}

/// The tray facts a menu hangs from, the first the tray draws: its own, else
/// the one beside it (the tray shows no reasoning for a model with none, no
/// provider without a model, and drops the profile when narrow). Every
/// popover the tray opens is a menu over its fact; `/status` and `/clear`
/// are not the tray's and stay centred.
fn menu_fact(which: Which) -> Option<&'static [&'static str]> {
    match which {
        Which::Mode => Some(&["fact-mode"]),
        Which::Provider => Some(&["fact-provider", "fact-model"]),
        Which::Model => Some(&["fact-model"]),
        Which::Effort => Some(&["fact-reasoning", "fact-model"]),
        Which::Profile => Some(&["fact-profile", "fact-mode"]),
        Which::Status | Which::Clear => None,
    }
}

/// How far above its fact a menu opens.
const MENU_GAP: f32 = 6.;
/// The most a menu's list shows before it scrolls.
const MENU_LIST_HEIGHT: f32 = 320.;

/// A menu's width: the model's names are long, a provider's shorter, a
/// fixed choice's a word.
const fn menu_width(which: Which) -> f32 {
    match which {
        Which::Model => 320.,
        Which::Provider => 240.,
        _ => 220.,
    }
}

/// Whether a menu's chosen row is filled with the accent: the provider and
/// model switchers, lists of the user's own (§9.12). A fixed choice is
/// ticked only.
const fn fills_chosen(which: Which) -> bool {
    matches!(which, Which::Model | Which::Provider)
}

/// A popover from the tray as a menu over its fact (`app.md` §9.12): a
/// `surface` sheet with a `line` border; the model's has a search field over
/// its list. A row is the choice's icon where it has one, its name and a
/// tick on the one in use (the switchers fill it with the accent); a group's
/// name over its rows and a rule between groups; a locked row in `hint`
/// with its reason in a tooltip, a provider that does not work in `err`
/// with the alert icon. It has the keyboard (`↑↓`, `⏎`, `esc`, and letters
/// that search the model list or jump elsewhere); a press outside closes it.
fn menu(
    ws: &Workspace,
    open: &Open,
    fact: Option<&'static str>,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let sheet = &open.sheet;
    let focused = sheet.focused().map(|row| row.id.clone());
    let which = open.which;
    let rows = sheet.visible();
    // Headings only where every row has a group: a link set apart under a
    // rule of its own is not a group with a name.
    let headed = rows.iter().all(|row| row.group.is_some());
    let mut children: Vec<AnyElement> = Vec::new();
    let mut group: Option<&str> = None;
    for row in &rows {
        if row.group.as_deref() != group {
            if !children.is_empty() {
                children.push(
                    div()
                        .flex_none()
                        .h(px(1.))
                        .mx(px(4.))
                        .my(px(4.))
                        .bg(t.line)
                        .into_any_element(),
                );
            }
            group = row.group.as_deref();
            // A group of one row that says what its heading says (`Thinking`
            // over `Thinking`) needs no heading.
            let alone = rows
                .iter()
                .filter(|other| other.group.as_deref() == group)
                .count()
                == 1;
            let repeats = group.is_some_and(|heading| heading.eq_ignore_ascii_case(&row.label));
            if let Some(heading) = group.filter(|_| headed && !(alone && repeats)) {
                children.push(
                    div()
                        .flex_none()
                        .px(px(10.))
                        .pt(px(4.))
                        .pb(px(2.))
                        .slot(Slot::Meta, &t)
                        .strong()
                        .text_color(t.hint)
                        .child(heading.to_string())
                        .into_any_element(),
                );
            }
        }
        let is_focus = focused.as_deref() == Some(row.id.as_str());
        if is_focus {
            open.scroll.scroll_to_item(children.len());
        }
        children.push(menu_item(which, row, is_focus, &t, cx));
    }
    if children.is_empty() {
        children.push(
            div()
                .px(px(10.))
                .py(px(8.))
                .text_color(t.muted)
                .child(sheet.empty.clone())
                .into_any_element(),
        );
    }
    // Over its fact, its left edge on the fact's; with none drawn, over the
    // tray's left.
    let at = fact
        .and_then(|fact| ws.composer.fact_bounds.borrow().get(fact).copied())
        .map_or_else(
            || point(px(MARGIN), window.viewport_size().height - px(MARGIN + 40.)),
            |bounds| point(bounds.left(), bounds.top() - px(MENU_GAP)),
        );
    // The list scrolls where the window is shorter than it: the search
    // field and the menu's padding come off the room above the fact.
    let search = if sheet.filterable() {
        space::row(t.size) + 10.
    } else {
        0.
    };
    let room = (at.y.as_f32() - MARGIN - search - 10.).max(space::row(t.size));
    let sheet_el = v_flex()
        .id("popover")
        .test_support()
        .key_context("Popover")
        .track_focus(&open.focus)
        .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
            ws.popover_key(event, window, cx);
        }))
        .w(px(menu_width(which)))
        .p(px(4.))
        .rounded(px(8.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .shadow(vec![BoxShadow {
            color: t.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .slot(Slot::Ui, &t)
        .when(sheet.filterable(), |el| el.child(search_field(sheet, &t)))
        .child(
            v_flex()
                .id("popover-list")
                .test_support()
                .gap(px(1.))
                .max_h(px(MENU_LIST_HEIGHT.min(room)))
                .overflow_y_scroll()
                .track_scroll(&open.scroll)
                .children(children),
        )
        // A press outside closes it; when that press is on its own fact, the
        // fact's click does not open it again.
        .on_mouse_down_out(cx.listener(move |ws, event: &MouseDownEvent, window, cx| {
            let on_fact = ws
                .composer
                .fact_bounds
                .borrow()
                .get(fact.unwrap_or_default())
                .is_some_and(|bounds| bounds.contains(&event.position));
            ws.composer.shut_by_press = on_fact.then_some(which);
            ws.close_popover(window, cx);
        }));
    deferred(
        anchored()
            .position(at)
            .anchor(gpui_kit::Anchor::BottomLeft)
            .child(sheet_el),
    )
    .with_priority(1)
    .into_any_element()
}

/// The search field over the model list: the magnifier in `hint`, what is
/// typed (or `Search models` in `hint`) and a 2 px `accent` caret, over a
/// `line` rule. The menu has the keyboard, so letters land here.
fn search_field(sheet: &Sheet, t: &Tokens) -> impl IntoElement {
    let typed = sheet.filter().to_string();
    let caret = div().flex_none().w(px(2.)).h(px(16.)).bg(t.accent);
    h_flex()
        .id("popover-filter")
        .test_support()
        .flex_none()
        .h(px(space::row(t.size) + 6.))
        .px(px(10.))
        .mb(px(4.))
        .gap(px(8.))
        .items_center()
        .border_b_1()
        .border_color(t.line)
        .child(crate::icons::Chrome::Search.painted(t.hint))
        .child(if typed.is_empty() {
            h_flex()
                .items_center()
                .child(caret)
                .child(div().text_color(t.hint).child("Search models"))
                .into_any_element()
        } else {
            h_flex()
                .items_center()
                .child(div().text_color(t.text).child(typed))
                .child(caret)
                .into_any_element()
        })
}

/// One row of the menu: the choice's icon where it has one, its name, and a
/// tick on the one in use, the switchers' filled with the accent; `raised`
/// under the pointer or the keyboard. A locked row is `hint` and answers
/// nothing; what a row means is its tooltip. A provider that does not work
/// is `err` with the alert icon after its name; the model list's row that
/// says why it lists nothing is its words, `err` with the alert icon when
/// the provider failed, and links to its form.
fn menu_item(
    which: Which,
    row: &Row,
    focused: bool,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let t = *t;
    let id = row.id.clone();
    let actionable = row.actionable();
    let chosen = matches!(
        row.kind,
        Kind::Choice { chosen: true } | Kind::Toggle { on: true }
    );
    let filled = chosen && fills_chosen(which);
    let locked = matches!(row.kind, Kind::Locked);
    let link = matches!(row.kind, Kind::Link);
    let paint = if filled {
        t.bg
    } else if row.failing {
        t.err
    } else if locked || link {
        t.hint
    } else {
        t.text
    };
    // The model list's reason row shows its reason; the provider menu's link
    // shows its name.
    let reason = link && which == Which::Model;
    let words = if reason {
        row.describe.clone()
    } else {
        row.label.clone()
    };
    let icon = match which {
        Which::Mode => capability_permission::Mode::parse(&row.id)
            .map(|mode| crate::icons::Glyph::Mode(mode).icon(&t)),
        Which::Provider if link => Some(crate::icons::Chrome::Settings.painted(t.hint)),
        Which::Model if reason && row.failing => Some(crate::icons::Glyph::Faulty.icon(&t)),
        _ => None,
    };
    let tip: SharedString = if locked && row.describe.is_empty() {
        "locked".into()
    } else if reason {
        row.value.clone().into()
    } else if which == Which::Provider && !row.failing {
        SharedString::default()
    } else {
        row.describe.clone().into()
    };
    let raised = if filled { t.accent } else { t.raised };
    h_flex()
        .id(SharedString::from(format!("popover-row-{}", row.id)))
        .test_support()
        .flex_none()
        .aria_label(SharedString::from(row.label.clone()))
        .aria_expanded(chosen)
        .min_h(px(space::row(t.size)))
        .when(reason, |el| el.py(px(6.)))
        .px(px(10.))
        .gap(px(8.))
        .items_center()
        .rounded(px(5.))
        .text_color(paint)
        .when(filled, |el| el.bg(t.accent))
        .when(focused && !filled, |el| el.bg(t.raised))
        .when(!tip.is_empty(), |el| {
            el.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
        })
        .when(actionable, |el| {
            el.cursor_pointer()
                .hover(move |style| style.bg(raised))
                .on_click(
                    cx.listener(move |ws, _, window, cx| ws.click_popover_row(&id, window, cx)),
                )
        })
        .children(icon)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(6.))
                .items_center()
                // A reason is read whole, so it wraps; a name is one line.
                .child(
                    div()
                        .min_w_0()
                        .when(!reason, gpui_kit::Styled::truncate)
                        .child(words),
                )
                .when(which == Which::Provider && row.failing, |el| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("popover-alert-{}", row.id)))
                            .test_support()
                            .flex()
                            .child(crate::icons::Glyph::Faulty.icon(&t).text_color(paint)),
                    )
                }),
        )
        .when(chosen, |el| {
            el.child(crate::icons::Chrome::Checked.painted(paint))
        })
        .into_any_element()
}
