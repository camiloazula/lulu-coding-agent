//! The helpers the Add menu's checks share: the window's frames, presses
//! and the pointer, what the menu and its submenus show, and their rows.

use super::*;

pub(super) fn frame(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
}

pub(super) fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

pub(super) fn press(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, key: &str) {
    cx.update_window(handle, |_, window, cx| {
        window.press(key, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

pub(super) fn hover(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.hover(id, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Move the pointer to `to`, as a person's hand does: an event per step.
pub(super) fn move_to(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, to: Point<Pixels>) {
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_event(
            gpui_kit::MouseMoveEvent {
                position: to,
                pressed_button: None,
                modifiers: gpui_kit::Modifiers::default(),
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    })
    .unwrap();
}

/// Where `id` is drawn.
pub(super) fn bounds(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    id: &str,
) -> gpui_kit::Bounds<Pixels> {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.find(id).bounds()
    })
    .unwrap()
}

pub(super) fn drawn(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, id: &str) -> bool {
    let id = SharedString::from(id.to_string());
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some()
    })
    .unwrap()
}

/// The submenu that is up, and whether it has the keyboard.
pub(super) fn submenu(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    session_view: &Entity<SessionView>,
) -> Option<(Submenu, bool)> {
    cx.update_window(handle, |_, window, cx| {
        session_view.read(cx).add_submenu(window)
    })
    .unwrap()
}

/// The rows of the menu and of its submenu that show the focus.
pub(super) fn lit(
    cx: &mut HeadlessAppContext,
    session_view: &Entity<SessionView>,
) -> (Option<String>, Option<String>) {
    cx.update(|cx| session_view.read(cx).add_menu_focus())
}

pub(super) fn open(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> bool {
    cx.update(|cx| session_view.read(cx).add_menu_open())
}

/// A plugin row's id: its folder, as the plugins capability finds it.
pub(super) fn plugin_id(name: &str) -> String {
    let entries = lulu_sdk::capabilities::plugins::sheet::entries(
        &board_config(),
        &[std::path::PathBuf::from(WORKSPACE)],
    );
    let entry = entries
        .iter()
        .find(|entry| entry.name == name)
        .expect("the plugin is found");
    format!("plugin:{}", entry.dir.display())
}

/// A plugin's row element in the submenu.
pub(super) fn plugin_row(name: &str) -> String {
    format!("plugins-row-{}", plugin_id(name))
}

/// A skill's row element in the submenu: its id is its root and its name.
pub(super) fn skill_row(name: &str) -> String {
    let config = board_config();
    let folders = [std::path::PathBuf::from(WORKSPACE)];
    let roots = lulu_sdk::capabilities::plugins::session_skill_roots(&config, &folders);
    let entries = capability_skills::sheet::entries(&config, config.profile(), &folders, &roots);
    let entry = entries
        .iter()
        .find(|entry| entry.skill.name == name)
        .expect("the skill is found");
    format!("skills-row-skill:{}", entry.id())
}
