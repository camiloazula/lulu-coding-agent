//! A popover from the tray drawn as a menu over its fact: its rows, the
//! model list's search field, a row with its icon, words and tail, and the
//! Add menu's submenu beside its row.

use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    anchored, deferred, div, point, px, AnyElement, Context, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use super::super::add_menu::{self, Submenu};
use super::super::{FactBounds, OpenPopover, TrayFact};
use super::hang::{hang, panel, Side};
use super::{MARGIN, MENU_GAP, MENU_INSET, MENU_LIST_HEIGHT};
use crate::popover_rows::{PopoverRow, PopoverRowKind, PopoverSheet};
use crate::theme::{mono, space, Colour, TextRole, Tokens, Type as _};
use crate::tray_popovers;
use crate::views::SessionView;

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

/// What a menu's rows are drawn from, beside each row: the list they are
/// in, the Add menu's submenu that is open, and where the tray's facts and
/// the rows were drawn.
#[derive(Clone, Copy)]
struct MenuShown<'a> {
    list: List,
    sub_open: Option<Submenu>,
    bounds: &'a FactBounds,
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
pub(super) fn menu(
    session_view: &SessionView,
    open: &OpenPopover,
    fact: Option<&'static str>,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = *tokens;
    let sheet = &open.sheet;
    let which = open.which;
    let shown = MenuShown {
        list: List::Menu(which),
        sub_open: open.sub.as_ref().map(|sub| sub.kind),
        bounds: &session_view.composer.fact_bounds,
    };
    let children = rows(&shown, sheet, &open.scroll, &tokens, cx);
    let hang = hang(session_view, open, fact, window, &tokens);
    let (at, side, room) = (hang.at, hang.side, hang.room);
    let sheet_el = panel("popover", menu_width(which), &tokens)
        .test_support()
        .track_focus(&open.focus)
        .on_key_down(
            cx.listener(|session_view, event: &KeyDownEvent, window, cx| {
                session_view.popover_key(event, window, cx);
            }),
        )
        .when(sheet.filterable(), |element| {
            element.child(search_field(sheet, &tokens))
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
            &tokens,
            cx,
        )
    });
    div()
        .absolute()
        .child(menu)
        .children(submenu)
        .into_any_element()
}

/// The rows of a menu's list: a rule between groups, a group's name over
/// its rows where every row has one, the focused row kept in view.
fn rows(
    shown: &MenuShown<'_>,
    sheet: &PopoverSheet,
    scroll: &gpui_kit::ScrollHandle,
    tokens: &Tokens,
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
                        .bg(tokens.line)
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
                        .slot(TextRole::Meta, tokens)
                        .strong()
                        .text_color(tokens.hint)
                        .child(heading.to_string())
                        .into_any_element(),
                );
            }
        }
        let is_focus = focused.as_deref() == Some(row.id.as_str());
        if is_focus {
            scroll.scroll_to_item(children.len());
        }
        children.push(menu_item(shown, row, is_focus, tokens, cx));
    }
    if children.is_empty() {
        children.push(
            div()
                .px(px(10.))
                .py(px(8.))
                .text_color(tokens.muted)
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
fn submenu(
    session_view: &SessionView,
    sub: &add_menu::Sub,
    side: Side,
    window_height: f32,
    tokens: &Tokens,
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
    let room = room.max(space::row(tokens.size));
    let shown = MenuShown {
        list: List::Sub(sub.kind),
        sub_open: None,
        bounds: &session_view.composer.fact_bounds,
    };
    let children = rows(&shown, &sub.sheet, &sub.scroll, tokens, cx);
    let bounds = session_view.composer.fact_bounds.clone();
    let element = panel(sub.kind.element(), SUBMENU_WIDTH, tokens)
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
fn search_field(sheet: &PopoverSheet, tokens: &Tokens) -> impl IntoElement {
    let typed = sheet.filter().to_string();
    let caret = div().flex_none().w(px(2.)).h(px(16.)).bg(tokens.accent);
    h_flex()
        .id("popover-filter")
        .test_support()
        .flex_none()
        .h(px(space::row(tokens.size) + 6.))
        .px(px(10.))
        .mb(px(4.))
        .gap(px(8.))
        .items_center()
        .border_b_1()
        .border_color(tokens.line)
        .child(crate::icons::Chrome::Search.painted(tokens.hint))
        .child(if typed.is_empty() {
            h_flex()
                .items_center()
                .child(caret)
                .child(div().text_color(tokens.hint).child("Search models"))
                .into_any_element()
        } else {
            h_flex()
                .items_center()
                .child(div().text_color(tokens.text).child(typed))
                .child(caret)
                .into_any_element()
        })
}

/// The icon of an Add menu row: the paperclip, the folder, and the
/// Commands, Skills and Plugins sections' own, in the row's colour.
fn add_icon(id: &str, paint: Colour) -> Option<Icon> {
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
fn switch_look(on: bool, tokens: &Tokens) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(28.))
        .h(px(16.))
        .p(px(2.))
        .rounded_full()
        .bg(if on { tokens.ok } else { tokens.hint })
        .when(on, gpui_kit::Styled::justify_end)
        .child(div().size(px(12.)).rounded_full().bg(tokens.bg))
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
fn menu_item(
    shown: &MenuShown<'_>,
    row: &PopoverRow,
    focused: bool,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = *tokens;
    let look = ItemLook::of(shown.list, shown.sub_open, row, focused, &tokens);
    let icon = item_icon(row, &look, &tokens);
    let ground = item_ground(shown.list, row, &look, &tokens, cx);
    let placed = item_place(ground, look.key, shown.bounds)
        .children(icon)
        .child(item_words(row, &look, &tokens));
    item_tail(placed, row, &look, &tokens, cx).into_any_element()
}

/// What a menu's row shows, read from the row and the list it is in.
struct ItemLook {
    /// The fact whose menu the row is in; none in the Add menu's submenu.
    which: Option<TrayFact>,
    focused: bool,
    add: bool,
    workspace: bool,
    /// The Add menu and its submenu show one highlight, the focus, which the
    /// pointer moves; the other menus also light the row under the pointer.
    follows_pointer: bool,
    actionable: bool,
    toggle: bool,
    chosen: bool,
    locked: bool,
    link: bool,
    /// The model list's reason row shows its reason; the provider menu's link
    /// shows its name.
    reason: bool,
    paint: Colour,
    /// A row of the Add menu that opens a submenu.
    opens: Option<Submenu>,
    /// That submenu is up.
    expanded: bool,
    /// Where an Add menu row is drawn: the pointer finds its row by it, and
    /// a submenu opens beside its row.
    key: Option<&'static str>,
}

impl ItemLook {
    /// What `row` shows in `list`, with `sub_open` the submenu that is up.
    fn of(
        list: List,
        sub_open: Option<Submenu>,
        row: &PopoverRow,
        focused: bool,
        tokens: &Tokens,
    ) -> Self {
        let which = match list {
            List::Menu(which) => Some(which),
            List::Sub(_) => None,
        };
        let add = which == Some(TrayFact::Add);
        let locked = matches!(row.kind, PopoverRowKind::Locked);
        let link = matches!(row.kind, PopoverRowKind::Link);
        let opens = add.then(|| Submenu::of_row(&row.id)).flatten();
        Self {
            which,
            focused,
            add,
            workspace: which == Some(TrayFact::Workspace),
            follows_pointer: add || matches!(list, List::Sub(_)),
            actionable: row.actionable(),
            toggle: matches!(row.kind, PopoverRowKind::Toggle { .. }),
            chosen: matches!(
                row.kind,
                PopoverRowKind::Choice { chosen: true } | PopoverRowKind::Toggle { on: true }
            ),
            locked,
            link,
            reason: link && which == Some(TrayFact::Model),
            paint: if row.failing {
                tokens.err
            } else if locked || link {
                tokens.hint
            } else {
                tokens.text
            },
            opens,
            expanded: opens.is_some() && opens == sub_open,
            key: add
                .then(|| add_menu::ROWS.into_iter().find(|key| *key == row.id))
                .flatten(),
        }
    }
}

/// The icon a row starts with, where it has one: a mode's, the gear of a
/// link, the alert of the model list's reason, an Add row's.
fn item_icon(row: &PopoverRow, look: &ItemLook, tokens: &Tokens) -> Option<Icon> {
    match look.which {
        Some(TrayFact::Mode) => capability_permission::Mode::parse(&row.id)
            .map(|mode| crate::icons::Glyph::Mode(mode).icon(tokens)),
        Some(TrayFact::Provider) if look.link => {
            Some(crate::icons::Chrome::Settings.painted(tokens.hint))
        }
        Some(TrayFact::Model) if look.reason && row.failing => {
            Some(crate::icons::Glyph::Faulty.icon(tokens))
        }
        Some(TrayFact::Add) => add_icon(&row.id, look.paint),
        None if look.link => Some(crate::icons::Chrome::Settings.painted(tokens.hint)),
        _ => None,
    }
}

/// What a row's tooltip says: what it means, or why it is locked; none
/// for the empty Add submenus' rows and a provider that works.
fn item_tip(row: &PopoverRow, look: &ItemLook) -> SharedString {
    if row.id == tray_popovers::NO_PLUGINS || row.id == tray_popovers::NO_SKILLS {
        SharedString::default()
    } else if look.locked && row.describe.is_empty() {
        "locked".into()
    } else if look.reason {
        row.value.clone().into()
    } else if look.which == Some(TrayFact::Provider) && !row.failing {
        SharedString::default()
    } else {
        row.describe.clone().into()
    }
}

/// The row's ground: its box, the one highlight (the focus, or the
/// submenu it holds up), its tooltip, and what a press and the pointer do.
fn item_ground(
    list: List,
    row: &PopoverRow,
    look: &ItemLook,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl ParentElement + FluentBuilder + IntoElement {
    let id = row.id.clone();
    let tip = item_tip(row, look);
    let raised = tokens.raised;
    let hover_id = id.clone();
    h_flex()
        .id(SharedString::from(format!("{}-{}", list.prefix(), row.id)))
        .test_support()
        .relative()
        .flex_none()
        .aria_label(SharedString::from(row.label.clone()))
        .aria_expanded(look.chosen || look.expanded)
        .min_h(px(space::row(tokens.size)))
        .when(look.reason, |element| element.py(px(6.)))
        .px(px(10.))
        .gap(px(8.))
        .items_center()
        .rounded(px(5.))
        .text_color(look.paint)
        .when(look.focused || look.expanded, |element| {
            element.bg(tokens.raised)
        })
        .when(!tip.is_empty(), |element| {
            element.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
            })
        })
        .when(look.actionable, |element| {
            element
                .cursor_pointer()
                .when(!look.follows_pointer, |element| {
                    element.hover(move |style| style.bg(raised))
                })
                .on_click(cx.listener(move |session_view, _, window, cx| match list {
                    List::Menu(_) => session_view.click_popover_row(&id, window, cx),
                    List::Sub(_) => session_view.click_submenu_row(&id, window, cx),
                }))
        })
        // The pointer on a submenu row moves its focus.
        .when(matches!(list, List::Sub(_)) && look.actionable, |element| {
            element.on_hover(cx.listener(move |session_view, hovered: &bool, _, cx| {
                if *hovered {
                    session_view.submenu_pointer(&hover_id, cx);
                }
            }))
        })
}

/// Where an Add menu row is drawn, kept under `key` as it is laid out.
fn item_place<E: ParentElement + FluentBuilder>(
    element: E,
    key: Option<&'static str>,
    bounds: &FactBounds,
) -> E {
    element.when_some(key, |element, key| {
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
}

/// The row's words: its name, or the model list's reason, read whole; and
/// the alert after a provider that does not work.
fn item_words(row: &PopoverRow, look: &ItemLook, tokens: &Tokens) -> impl IntoElement {
    let words = if look.reason {
        row.describe.clone()
    } else {
        row.label.clone()
    };
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .items_center()
        // A reason is read whole, so it wraps; a name is one line.
        .child(
            div()
                .min_w_0()
                .when(!look.reason, gpui_kit::Styled::truncate)
                .child(words),
        )
        .when(
            look.which == Some(TrayFact::Provider) && row.failing,
            |element| {
                element.child(
                    div()
                        .id(SharedString::from(format!("popover-alert-{}", row.id)))
                        .test_support()
                        .flex()
                        .child(
                            crate::icons::Glyph::Faulty
                                .icon(tokens)
                                .text_color(look.paint),
                        ),
                )
            },
        )
}

/// What ends the row: the workspace menu's branch and the tick's place, the
/// tick, a toggle's switch, an Add row's key, and the chevron of a row that
/// opens a submenu.
fn item_tail<E: ParentElement + FluentBuilder>(
    element: E,
    row: &PopoverRow,
    look: &ItemLook,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> E {
    element
        // The workspace menu: the branch in mono, then the tick's place, kept
        // by the rows that have none so the branches line up.
        .when(look.workspace && !row.value.is_empty(), |element| {
            let branch = row.id != tray_popovers::OPEN_FOLDER;
            element.child(
                div()
                    .flex_none()
                    .when(branch, |element| {
                        element.code(TextRole::Meta, tokens, mono(cx))
                    })
                    .text_color(tokens.hint)
                    .child(row.value.clone()),
            )
        })
        .when(look.workspace && !look.chosen, |element| {
            element.child(div().flex_none().w(px(14.)).h(px(14.)))
        })
        .when(look.chosen && !look.toggle, |element| {
            element.child(crate::icons::Chrome::Checked.painted(tokens.accent))
        })
        .when(look.toggle, |element| {
            element.child(switch_look(look.chosen, tokens))
        })
        .when(look.add && !row.value.is_empty(), |element| {
            element.child(
                div()
                    .flex_none()
                    .text_color(tokens.hint)
                    .child(row.value.clone()),
            )
        })
        .when(look.opens.is_some(), |element| {
            element.child(crate::icons::Glyph::Folded.icon(tokens))
        })
}
