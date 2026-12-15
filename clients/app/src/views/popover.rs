//! The tray's choices as menus over their facts, the model's with a search
//! field, and `/status` and `/clear`'s ask as a popover (`app.md` §9.12):
//! 540 px, `surface`, a `hint` border (it has the keyboard), centred in the
//! window on a scrim, a title row with its scope, rows in groups, a detail
//! line for the focused row and a keys row. What it shows is a
//! `popover::PopoverSheet`; this draws it and turns its keys into answers.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, deferred, div, point, px, AnyElement, App, BoxShadow, Context,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::add_menu::{self, Submenu};
use super::composer::{FactBounds, OpenPopover, TrayFact};
use super::SessionView;
use crate::keymap::{Context as KeyContext, BINDINGS, POPOVER_LETTERS};
use crate::popover_rows::{Answer, PopoverRow, PopoverRowKind, PopoverSheet};
use crate::theme::{mono, space, tokens, TextRole, Tokens, Type as _};
use crate::tray_popovers;

/// A popover's width.
const WIDTH: f32 = 540.;
/// The most the list shows before it scrolls.
const LIST_HEIGHT: f32 = 340.;

/// The room an overlay leaves between its panel and the window's edges.
pub(super) const MARGIN: f32 = 24.;

/// Where an overlay's panel sits on its scrim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum PanelAnchor {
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn overlay(
    id: &'static str,
    place: PanelAnchor,
    panel: impl IntoElement,
    t: &Tokens,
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        .slot(TextRole::Ui, t)
}

/// The shadow every overlay's panel casts, the sheet of Settings and Help
/// too.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let open = session_view.composer.open.as_ref()?;
    let t = *tokens(cx);
    if let Some(facts) = menu_fact(open.which) {
        // The first of its facts the tray drew.
        let drawn = session_view.composer.fact_bounds.borrow();
        let fact = facts.iter().find(|id| drawn.contains_key(*id)).copied();
        drop(drawn);
        return Some(menu(session_view, open, fact, window, &t, cx));
    }
    let sheet = &open.sheet;
    let panel = shell("popover", WIDTH, &t)
        .test_support()
        .key_context("Popover")
        .track_focus(&open.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.popover_key(event, window, cx);
            }),
        )
        .child(title_row(sheet, &t, cx))
        .child(list(open, &t, cx))
        .child(foot(sheet, &t));
    Some(overlay(
        "popover",
        PanelAnchor::Centre,
        panel,
        &t,
        window,
        cx.listener(|session_view, _, window, cx| session_view.close_popover(window, cx)),
    ))
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn title_row(sheet: &PopoverSheet, t: &Tokens, cx: &mut Context<SessionView>) -> impl IntoElement {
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
                .slot(TextRole::Meta, t)
                .text_color(t.hint)
                .child(sheet.scope.words()),
        )
        .when_some(sheet.corner.clone(), |element, (label, id)| {
            element.child(
                div()
                    .id("popover-corner")
                    .slot(TextRole::Meta, t)
                    .text_color(t.hint)
                    .cursor_pointer()
                    .hover(|style| style.text_color(t.text))
                    .on_click(cx.listener(move |session_view, _, window, cx| {
                        session_view.answer_popover(Answer::Follow(id.clone()), window, cx);
                    }))
                    .child(label),
            )
        })
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn list(open: &OpenPopover, t: &Tokens, cx: &mut Context<SessionView>) -> impl IntoElement {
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
                        .slot(TextRole::Meta, t)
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

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn item(row: &PopoverRow, focused: bool, t: &Tokens, cx: &mut Context<SessionView>) -> AnyElement {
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
        .when(focused, |element| element.bg(t.raised))
        .when(actionable, |element| {
            element
                .cursor_pointer()
                .hover(|style| style.bg(t.raised))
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
                .slot(TextRole::Meta, t)
                .text_color(value_colour)
                .when(locked, gpui_kit::Styled::italic)
                .child(value),
        )
        .into_any_element()
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn foot(sheet: &PopoverSheet, t: &Tokens) -> impl IntoElement {
    v_flex()
        .id("popover-foot")
        .test_support()
        .flex_none()
        .px(px(space::L))
        .py(px(8.))
        .gap(px(6.))
        .border_t_1()
        .border_color(t.line)
        .slot(TextRole::Meta, t)
        .text_color(t.hint)
        .child(
            div()
                .h(px(TextRole::Meta.line_at(t.size)))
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
pub(super) fn answer_of(sheet: &mut PopoverSheet, event: &KeyDownEvent) -> Answer {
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
        TrayFact::Workspace => Some(&[super::setup::FACT]),
        TrayFact::Status | TrayFact::Clear => None,
    }
}

/// How far from its fact a menu opens.
const MENU_GAP: f32 = 6.;
/// The most a menu's list shows before it scrolls.
const MENU_LIST_HEIGHT: f32 = 320.;
/// A menu's padding and border, which the submenu clears to sit beside it.
const MENU_INSET: f32 = 5.;
/// The Plugins submenu's width.
const SUBMENU_WIDTH: f32 = 240.;

/// A menu's width: the model's names are long, a provider's shorter, a
/// fixed choice's a word; the Add menu's rows carry a key too.
const fn menu_width(which: TrayFact) -> f32 {
    match which {
        TrayFact::Model => 320.,
        TrayFact::Add => 260.,
        TrayFact::Workspace => 300.,
        TrayFact::Provider => 240.,
        _ => 220.,
    }
}

/// Which list a row is drawn in: a menu, or the Add menu's submenu.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Menu(TrayFact),
    Sub(Submenu),
}

impl List {
    /// What a row's id is drawn under, for a test to find.
    const fn prefix(self) -> &'static str {
        match self {
            Self::Menu(_) => "popover-row",
            Self::Sub(kind) => kind.row_prefix(),
        }
    }
}

/// A popover from the tray as a menu over its fact (`app.md` §9.12): a
/// `surface` sheet with a `line` border; the model's has a search field over
/// its list. A row is the choice's icon where it has one, its name and a
/// tick on the one in use; a group's name over its rows and a rule between
/// groups; a locked row in `hint` with its reason in a tooltip, a provider
/// that does not work in `err` with the alert icon. It has the keyboard
/// (`↑↓`, `⏎`, `esc`, and letters that search the model list or jump
/// elsewhere); a press outside closes it.
/// The Add menu's Plugins submenu is drawn beside its row.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn menu(
    session_view: &SessionView,
    open: &OpenPopover,
    fact: Option<&'static str>,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let t = *t;
    let sheet = &open.sheet;
    let which = open.which;
    let children = rows(
        List::Menu(which),
        sheet,
        &open.scroll,
        open.sub.as_ref().map(|sub| sub.kind),
        &session_view.composer.fact_bounds,
        &t,
        cx,
    );
    let hang = hang(session_view, open, fact, window, &t);
    let (at, side, room) = (hang.at, hang.side, hang.room);
    let sheet_el = panel("popover", menu_width(which), &t)
        .test_support()
        .track_focus(&open.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.popover_key(event, window, cx);
            }),
        )
        .when(sheet.filterable(), |element| {
            element.child(search_field(sheet, &t))
        })
        // The pointer over the Add menu moves its one highlight and opens or
        // keeps its submenu.
        .when(which == TrayFact::Add, |element| {
            element.on_mouse_move(cx.listener(
                |session_view, event: &gpui_kit::MouseMoveEvent, window, cx| {
                    session_view.add_pointer(event.position, window, cx);
                },
            ))
        })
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
        // fact's click does not open it again. A press on its submenu is
        // the submenu's.
        .on_mouse_down_out(
            cx.listener(move |session_view, event: &MouseDownEvent, window, cx| {
                let drawn = session_view.composer.fact_bounds.borrow();
                let on_fact = drawn
                    .get(fact.unwrap_or_default())
                    .is_some_and(|bounds| bounds.contains(&event.position));
                let on_submenu = session_view
                    .composer
                    .open
                    .as_ref()
                    .is_some_and(|open| open.sub.is_some())
                    && drawn
                        .get(add_menu::SUBMENU)
                        .is_some_and(|bounds| bounds.contains(&event.position));
                drop(drawn);
                if on_submenu {
                    return;
                }
                session_view.composer.shut_by_press = on_fact.then_some(which);
                session_view.close_popover(window, cx);
            }),
        );
    let menu = deferred(
        anchored()
            .position(at)
            .anchor(side.anchor(gpui_kit::Anchor::BottomLeft))
            .child(sheet_el),
    )
    .with_priority(1);
    let submenu = open.sub.as_ref().and_then(|sub| {
        submenu(
            session_view,
            sub,
            side,
            window.viewport_size().height.as_f32(),
            &t,
            cx,
        )
    });
    div()
        .absolute()
        .child(menu)
        .children(submenu)
        .into_any_element()
}

/// Which side of what it hangs from a menu opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// Over it, rising: the tray's menus, with the conversation above.
    Above,
    /// Under it, dropping.
    Below,
}

impl Side {
    /// The side of the room there is to open on: above when what is wanted
    /// fits there or there is no less room than below, else below. `above` and
    /// `below` are the room each side leaves, `wanted` what the menu is tall
    /// when whole.
    pub(super) fn of(above: f32, below: f32, wanted: f32) -> Self {
        if above >= wanted || above >= below {
            Self::Above
        } else {
            Self::Below
        }
    }

    /// `above`'s anchor, the corner of a menu that sits on its point, turned
    /// to the corner a menu dropping from it sits on.
    pub(super) fn anchor(self, above: gpui_kit::Anchor) -> gpui_kit::Anchor {
        match (self, above) {
            (Self::Above, anchor) => anchor,
            (Self::Below, gpui_kit::Anchor::BottomLeft) => gpui_kit::Anchor::TopLeft,
            (Self::Below, gpui_kit::Anchor::BottomRight) => gpui_kit::Anchor::TopRight,
            (Self::Below, anchor) => anchor,
        }
    }
}

/// Where a menu hangs: the point its corner sits on, the side of it it
/// opens on, and how tall its list may be there before it scrolls.
struct Hang {
    at: gpui_kit::Point<gpui_kit::Pixels>,
    side: Side,
    room: f32,
}

/// The height the menu's rows come to when whole, to the cap: a list whose
/// length is not known yet (the model list, still loading) is taken as tall as
/// it gets, so the menu does not change sides as it fills.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn natural_height(sheet: &PopoverSheet, t: &Tokens) -> f32 {
    if sheet.filterable() {
        return MENU_LIST_HEIGHT;
    }
    let rows = sheet.visible();
    let headed = rows.iter().all(|row| row.group.is_some());
    let row = space::row(t.size) + 1.;
    let mut total = 0.;
    let mut group = None;
    for one in &rows {
        if one.group.as_deref() != group {
            group = one.group.as_deref();
            if total > 0. {
                total += 10.;
            }
            if headed && group.is_some() {
                total += 22.;
            }
        }
        total += row;
    }
    total.min(MENU_LIST_HEIGHT)
}

/// Where `open`'s menu hangs, from its fact, its left edge on the fact's; with
/// none drawn, over the tray's left. The Add menu's `+` is inside the
/// composer's box, so the menu stands over (or under) the box, not the `+`,
/// and never covers its edge. It opens above unless that would cut it and
/// there is more room below: the composer is not always at the bottom of the
/// window (`app.md` §9.16).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn hang(
    session_view: &SessionView,
    open: &OpenPopover,
    fact: Option<&'static str>,
    window: &Window,
    t: &Tokens,
) -> Hang {
    let drawn = session_view.composer.fact_bounds.borrow();
    let over = match open.which {
        TrayFact::Add => drawn.get(add_menu::COMPOSER_BOX).copied(),
        _ => None,
    };
    let found = fact.and_then(|fact| drawn.get(fact).copied());
    drop(drawn);
    let height = window.viewport_size().height.as_f32();
    let (left, top, bottom) = if let Some(bounds) = found {
        let edge = over.unwrap_or(bounds);
        (bounds.left(), edge.top().as_f32(), edge.bottom().as_f32())
    } else {
        let top = height - MARGIN - 40.;
        (px(MARGIN), top + MENU_GAP, top + MENU_GAP)
    };
    // The list scrolls where the window is shorter than it: the search field
    // and the menu's padding come off the room.
    let search = if open.sheet.filterable() {
        space::row(t.size) + 10.
    } else {
        0.
    };
    let above = top - MENU_GAP - MARGIN - search - 10.;
    let below = height - bottom - MENU_GAP - MARGIN - search - 10.;
    let side = Side::of(above, below, natural_height(&open.sheet, t));
    let (y, room) = match side {
        Side::Above => (top - MENU_GAP, above),
        Side::Below => (bottom + MENU_GAP, below),
    };
    Hang {
        at: point(left, px(y)),
        side,
        room: room.max(space::row(t.size)),
    }
}

/// A menu's sheet: `surface`, a `line` border, 8 px radius and a shadow, the
/// keyboard's key context; it occludes what is under it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn panel(id: &'static str, width: f32, t: &Tokens) -> gpui_kit::Stateful<gpui_kit::Div> {
    v_flex()
        .id(id)
        .key_context("Popover")
        .w(px(width))
        .p(px(MENU_INSET - 1.))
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
        .slot(TextRole::Ui, t)
}

/// The rows of a menu's list: a rule between groups, a group's name over
/// its rows where every row has one, the focused row kept in view.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn rows(
    list: List,
    sheet: &PopoverSheet,
    scroll: &gpui_kit::ScrollHandle,
    sub_open: Option<Submenu>,
    bounds: &FactBounds,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> Vec<AnyElement> {
    let focused = sheet.shown_focus().map(|row| row.id.clone());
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
                        .slot(TextRole::Meta, t)
                        .strong()
                        .text_color(t.hint)
                        .child(heading.to_string())
                        .into_any_element(),
                );
            }
        }
        let is_focus = focused.as_deref() == Some(row.id.as_str());
        if is_focus {
            scroll.scroll_to_item(children.len());
        }
        children.push(menu_item(list, row, is_focus, sub_open, bounds, t, cx));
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
    children
}

/// The Add menu's submenu (§9.1), Skills' or Plugins': the menu's shape, beside
/// its row, its bottom on the row's and its left past the menu's edge, so it
/// rises over the conversation as the menu does. A switch for each skill or
/// plugin, then `Manage…` behind the gear under a rule. It has the keyboard
/// when `enter`, `→` or a press opened it (`←` and `esc` give it back), not
/// when the pointer did.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn submenu(
    session_view: &SessionView,
    sub: &add_menu::Sub,
    side: Side,
    window_height: f32,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let row = session_view
        .composer
        .fact_bounds
        .borrow()
        .get(sub.kind.row())
        .copied()?;
    let x = row.right() + px(MENU_INSET + MENU_GAP);
    // Its bottom on the row's where the menu rises, its top on the row's
    // where the menu drops.
    let (at, room) = match side {
        Side::Above => {
            let at = point(x, row.bottom() + px(MENU_INSET));
            (at, at.y.as_f32() - MARGIN - 10.)
        }
        Side::Below => {
            let at = point(x, row.top() - px(MENU_INSET));
            (at, window_height - at.y.as_f32() - MARGIN - 10.)
        }
    };
    let room = room.max(space::row(t.size));
    let children = rows(
        List::Sub(sub.kind),
        &sub.sheet,
        &sub.scroll,
        None,
        &session_view.composer.fact_bounds,
        t,
        cx,
    );
    let bounds = session_view.composer.fact_bounds.clone();
    let element = panel(sub.kind.element(), SUBMENU_WIDTH, t)
        .test_support()
        .relative()
        .track_focus(&sub.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.submenu_key(event, window, cx);
            }),
        )
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert(add_menu::SUBMENU, drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(
            v_flex()
                .id("submenu-list")
                .test_support()
                .gap(px(1.))
                .max_h(px(MENU_LIST_HEIGHT.min(room)))
                .overflow_y_scroll()
                .track_scroll(&sub.scroll)
                .children(children),
        );
    Some(
        deferred(
            anchored()
                .position(at)
                .anchor(side.anchor(gpui_kit::Anchor::BottomLeft))
                .child(element),
        )
        .with_priority(2)
        .into_any_element(),
    )
}

/// The search field over the model list: the magnifier in `hint`, what is
/// typed (or `Search models` in `hint`) and a 2 px `accent` caret, over a
/// `line` rule. The menu has the keyboard, so letters land here.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn search_field(sheet: &PopoverSheet, t: &Tokens) -> impl IntoElement {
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

/// The icon of an Add menu row: the paperclip, the folder, and the
/// Commands, Skills and Plugins sections' own, in the row's colour.
fn add_icon(id: &str, paint: crate::theme::Colour) -> Option<gpui_kit::component::Icon> {
    use crate::icons::{Chrome, PageIcon};
    use crate::nav_sections::NavSection;
    match id {
        tray_popovers::ADD_FILES => Some(Chrome::Attach.painted(paint)),
        tray_popovers::ADD_FOLDER => Some(Chrome::Folder.painted(paint)),
        tray_popovers::ADD_COMMANDS => {
            Some(PageIcon::Help(crate::help_sections::HelpSection::Commands).painted(paint))
        }
        tray_popovers::ADD_SKILLS => Some(PageIcon::Settings(NavSection::Skills).painted(paint)),
        tray_popovers::ADD_PLUGINS => Some(PageIcon::Settings(NavSection::Plugins).painted(paint)),
        _ => None,
    }
}

/// A switch in the submenu, drawn as Settings' small one (its track `ok`
/// when on, `hint` when off, so it shows on a `raised` row too, its thumb
/// the background's colour) but answering nothing itself: a press on its
/// row flips it, so the menu keeps the keyboard.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn switch_look(on: bool, t: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(28.))
        .h(px(16.))
        .p(px(2.))
        .rounded_full()
        .bg(if on { t.ok } else { t.hint })
        .when(on, gpui_kit::Styled::justify_end)
        .child(div().size(px(12.)).rounded_full().bg(t.bg))
}

/// One row of the menu: the choice's icon where it has one, its name, and
/// an `accent` tick on the one in use, as every menu draws it; `raised` under
/// the pointer or the keyboard. A locked row is `hint` and answers nothing;
/// what a row means is its tooltip. A provider that does not work is `err`
/// with the alert icon after its name; the model list's row that says why it
/// lists nothing is its words, `err` with the alert icon when the provider
/// failed, and links to its form. The Add menu's rows have their icon and,
/// on the right, their key or the submenu's chevron, and its one highlight
/// is its focus, which the pointer moves (`add_pointer`); the submenu's rows
/// a switch, its link the gear.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn menu_item(
    list: List,
    row: &PopoverRow,
    focused: bool,
    sub_open: Option<Submenu>,
    bounds: &FactBounds,
    t: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let t = *t;
    let id = row.id.clone();
    let which = match list {
        List::Menu(which) => Some(which),
        List::Sub(_) => None,
    };
    let add = which == Some(TrayFact::Add);
    let workspace = which == Some(TrayFact::Workspace);
    // The Add menu and its submenu show one highlight, the focus, which the
    // pointer moves; the other menus also light the row under the pointer.
    let follows_pointer = add || matches!(list, List::Sub(_));
    let actionable = row.actionable();
    let toggle = matches!(row.kind, PopoverRowKind::Toggle { .. });
    let chosen = matches!(
        row.kind,
        PopoverRowKind::Choice { chosen: true } | PopoverRowKind::Toggle { on: true }
    );
    let locked = matches!(row.kind, PopoverRowKind::Locked);
    let link = matches!(row.kind, PopoverRowKind::Link);
    let paint = if row.failing {
        t.err
    } else if locked || link {
        t.hint
    } else {
        t.text
    };
    // The model list's reason row shows its reason; the provider menu's link
    // shows its name.
    let reason = link && which == Some(TrayFact::Model);
    let words = if reason {
        row.describe.clone()
    } else {
        row.label.clone()
    };
    let icon = match which {
        Some(TrayFact::Mode) => capability_permission::Mode::parse(&row.id)
            .map(|mode| crate::icons::Glyph::Mode(mode).icon(&t)),
        Some(TrayFact::Provider) if link => Some(crate::icons::Chrome::Settings.painted(t.hint)),
        Some(TrayFact::Model) if reason && row.failing => {
            Some(crate::icons::Glyph::Faulty.icon(&t))
        }
        Some(TrayFact::Add) => add_icon(&row.id, paint),
        None if link => Some(crate::icons::Chrome::Settings.painted(t.hint)),
        _ => None,
    };
    let tip: SharedString =
        if row.id == tray_popovers::NO_PLUGINS || row.id == tray_popovers::NO_SKILLS {
            SharedString::default()
        } else if locked && row.describe.is_empty() {
            "locked".into()
        } else if reason {
            row.value.clone().into()
        } else if which == Some(TrayFact::Provider) && !row.failing {
            SharedString::default()
        } else {
            row.describe.clone().into()
        };
    let raised = t.raised;
    // A row of the Add menu that opens a submenu, and whether that one is up.
    let opens = add.then(|| Submenu::of_row(&row.id)).flatten();
    let expanded = opens.is_some() && opens == sub_open;
    // Where an Add menu row is drawn: the pointer finds its row by it, and
    // a submenu opens beside its row.
    let key = add
        .then(|| add_menu::ROWS.into_iter().find(|key| *key == row.id))
        .flatten();
    let hover_id = id.clone();
    h_flex()
        .id(SharedString::from(format!("{}-{}", list.prefix(), row.id)))
        .test_support()
        .relative()
        .flex_none()
        .aria_label(SharedString::from(row.label.clone()))
        .aria_expanded(chosen || expanded)
        .min_h(px(space::row(t.size)))
        .when(reason, |element| element.py(px(6.)))
        .px(px(10.))
        .gap(px(8.))
        .items_center()
        .rounded(px(5.))
        .text_color(paint)
        .when(focused || expanded, |element| element.bg(t.raised))
        .when(!tip.is_empty(), |element| {
            element.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
        })
        .when(actionable, |element| {
            element
                .cursor_pointer()
                .when(!follows_pointer, |element| {
                    element.hover(move |style| style.bg(raised))
                })
                .on_click(cx.listener(move |session_view, _, window, cx| match list {
                    List::Menu(_) => session_view.click_popover_row(&id, window, cx),
                    List::Sub(_) => session_view.click_submenu_row(&id, window, cx),
                }))
        })
        // The pointer on a submenu row moves its focus.
        .when(matches!(list, List::Sub(_)) && actionable, |element| {
            element.on_hover(cx.listener(move |session_view, hovered: &bool, _, cx| {
                if *hovered {
                    session_view.submenu_pointer(&hover_id, cx);
                }
            }))
        })
        .when_some(key, |element, key| {
            let bounds = bounds.clone();
            element.child(
                gpui_kit::canvas(
                    move |drawn, _, _| {
                        bounds.borrow_mut().insert(key, drawn);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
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
                .when(
                    which == Some(TrayFact::Provider) && row.failing,
                    |element| {
                        element.child(
                            div()
                                .id(SharedString::from(format!("popover-alert-{}", row.id)))
                                .test_support()
                                .flex()
                                .child(crate::icons::Glyph::Faulty.icon(&t).text_color(paint)),
                        )
                    },
                ),
        )
        // The workspace menu: the branch in mono, then the tick's place, kept
        // by the rows that have none so the branches line up.
        .when(workspace && !row.value.is_empty(), |element| {
            let branch = row.id != tray_popovers::OPEN_FOLDER;
            element.child(
                div()
                    .flex_none()
                    .when(branch, |element| element.code(TextRole::Meta, &t, mono(cx)))
                    .text_color(t.hint)
                    .child(row.value.clone()),
            )
        })
        .when(workspace && !chosen, |element| {
            element.child(div().flex_none().w(px(14.)).h(px(14.)))
        })
        .when(chosen && !toggle, |element| {
            element.child(crate::icons::Chrome::Checked.painted(t.accent))
        })
        .when(toggle, |element| element.child(switch_look(chosen, &t)))
        .when(add && !row.value.is_empty(), |element| {
            element.child(
                div()
                    .flex_none()
                    .text_color(t.hint)
                    .child(row.value.clone()),
            )
        })
        .when(opens.is_some(), |element| {
            element.child(crate::icons::Glyph::Folded.icon(&t))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_opens_above_unless_that_cuts_it_and_there_is_more_room_below() {
        // Room for it above: above, whatever is below.
        assert_eq!(Side::of(400., 600., 300.), Side::Above);
        // Cut above, more room below: below.
        assert_eq!(Side::of(150., 400., 300.), Side::Below);
        // Cut on both sides: where there is more room (it scrolls there).
        assert_eq!(Side::of(150., 100., 300.), Side::Above);
        assert_eq!(Side::of(100., 150., 300.), Side::Below);
        // The tray at the bottom of a window: nothing below, always above.
        assert_eq!(Side::of(80., 0., 300.), Side::Above);
    }

    #[test]
    fn a_menu_dropping_sits_on_its_point_by_its_top_corner() {
        use gpui_kit::Anchor;
        assert_eq!(Side::Above.anchor(Anchor::BottomLeft), Anchor::BottomLeft);
        assert_eq!(Side::Below.anchor(Anchor::BottomLeft), Anchor::TopLeft);
        assert_eq!(Side::Below.anchor(Anchor::BottomRight), Anchor::TopRight);
    }
}
