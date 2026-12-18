//! A row's menu over the window (`app.md` §7): the sheet [`RowMenus`] holds
//! open, drawn at the point it was asked at and kept inside the window, one
//! line for each of its items.
//!
//! [`RowMenus`]: super::RowMenus

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, point, px, AnyElement, BoxShadow, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use super::{items, menu_height, menu_width, Item, MenuTarget, PADDING};
use crate::icons::Chrome;
use crate::theme::{space, tokens, TextRole, TextSize, Tokens, Type as _};
use crate::views::shell::rows::EDGE;
use crate::views::shell::Shell;

/// Where the menu of `target` is drawn when it was asked to hang at `at` (its
/// top-right corner when `right`): as near as it fits in a window of `bounds`
/// with `EDGE` to spare, its width and height taken at the text `size` now in
/// force (a size changed under an open menu makes it wider and taller, and a
/// menu hung by its right edge keeps that edge).
fn placed(
    at: Point<Pixels>,
    right: bool,
    target: &MenuTarget,
    bounds: Size<Pixels>,
    size: TextSize,
) -> Point<Pixels> {
    let (width, height) = (menu_width(target, size), menu_height(target, size));
    let left = if right { at.x - px(width) } else { at.x };
    point(
        left.min(bounds.width - px(width + EDGE)).max(px(EDGE)),
        at.y.min(bounds.height - px(height + EDGE)).max(px(EDGE)),
    )
}

/// The menu over the window: a sheet at the point it was asked at, kept
/// inside the window.
pub(in crate::views) fn layer(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let menu = shell.menus.menu()?;
    let look = *tokens(cx);
    let at = placed(
        menu.at,
        menu.right,
        &menu.target,
        window.bounds().size,
        look.size,
    );
    let list = items(&menu.target);
    let current = menu.current;
    let mut sheet = v_flex()
        .id("row-menu")
        .test_support()
        .absolute()
        .left(at.x)
        .top(at.y)
        .w(px(menu_width(&menu.target, look.size)))
        .p(px(PADDING))
        .rounded(px(8.))
        .border_1()
        .border_color(look.line)
        .bg(look.surface)
        .shadow(vec![BoxShadow {
            color: look.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .slot(TextRole::Ui, &look);
    for (at, item) in list.iter().copied().enumerate() {
        if item.ends() && at > 0 && !list[at - 1].ends() {
            sheet = sheet.child(
                div()
                    .h(px(1.))
                    .mx(px(4.))
                    .my(px(5.))
                    .bg(look.line)
                    .into_any_element(),
            );
        }
        let checked = item.view() == Some(shell.lists.view());
        let line = MenuLine {
            item,
            label: item.label(&menu.target),
            current: at == current,
            checked,
            why_not: (item == Item::SwitchProject)
                .then(|| menu.target.chip.as_ref().and_then(|chip| chip.why_not))
                .flatten(),
        };
        sheet = sheet.child(menu_item(at, line, &look, cx));
    }
    // A press anywhere else closes it (and goes on to what it pressed).
    Some(
        sheet
            .on_mouse_down_out(cx.listener(|shell, _, _, cx| shell.close_menu(cx)))
            .into_any_element(),
    )
}

/// One line of the menu: its item, its words, and how it is drawn.
struct MenuLine {
    item: Item,
    label: String,
    /// The keyboard is on it.
    current: bool,
    /// It is the view the column shows.
    checked: bool,
    /// It is disabled, for this reason.
    why_not: Option<&'static str>,
}

fn menu_item(
    at: usize,
    line: MenuLine,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let MenuLine {
        item,
        label,
        current,
        checked,
        why_not,
    } = line;
    let (raised, err, muted, text, hint) = (
        tokens.raised,
        tokens.err,
        tokens.muted,
        tokens.text,
        tokens.hint,
    );
    let paint = if why_not.is_some() {
        muted
    } else if item.danger() {
        err
    } else {
        text
    };
    h_flex()
        .id(("menu-item", at))
        .test_support()
        .aria_label(SharedString::from(match why_not {
            Some(why) => format!("{label}, disabled: {why}"),
            None => label.clone(),
        }))
        .h(px(space::control(tokens.size)))
        .px(px(9.))
        .gap(px(9.))
        .items_center()
        .rounded(px(5.))
        .when(why_not.is_none(), gpui_kit::Styled::cursor_pointer)
        .text_color(paint)
        .when(current, |row| row.bg(raised))
        .hover(move |row| row.bg(raised))
        .child(
            item.chrome()
                .painted(if item.danger() { err } else { muted }),
        )
        .child(
            div()
                .id(("menu-words", at))
                .test_support()
                .flex_1()
                .child(label),
        )
        .children(why_not.map(|why| {
            div()
                .id(("menu-why", at))
                .test_support()
                .slot(TextRole::Meta, tokens)
                .text_color(hint)
                .child(why)
        }))
        .when(checked, |row| {
            row.child(Chrome::Checked.painted(tokens.accent))
        })
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.choose(item, window, cx);
        }))
}
