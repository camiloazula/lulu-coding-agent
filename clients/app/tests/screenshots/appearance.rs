//! Settings › Appearance (`app.md` §10): the colour mode as three pictures,
//! a preset with its adjustments, a colour typed for the mode on show, the
//! theme copied and imported, the font; and the page's boards.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use crate::Settle as _;
use std::path::Path;
use std::sync::Arc;

use agent::config::{AppearanceSettings, ThemeChoice, ThemePreset};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ClipboardItem, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::nav_sections::NavSection;
use lulu_app::settings::Saver;
use lulu_app::theme::{
    self, derive, presets, space, AppearanceLook, Font, Hex, Refusal, TextRole, TextSize, Tokens,
};
use lulu_app::views::settings::kit::Tone;
use lulu_app::views::settings::{SettingsSheet, Show};

use super::boards::{read, read_end, rows_of, text, Beat};
use super::settings::{
    backend, board_config, frame, open_settings, press, save, type_into, wait_until,
};
use super::{golden, markdown};

#[path = "appearance/page_boards.rs"]
mod page_boards;
#[path = "appearance/picker.rs"]
mod picker;
#[path = "appearance/picker_keys.rs"]
mod picker_keys;
#[path = "appearance/preset.rs"]
mod preset;
#[path = "appearance/size.rs"]
mod size;
pub(crate) use page_boards::*;
pub(crate) use picker::*;
pub(crate) use picker_keys::*;
pub(crate) use preset::*;
pub(crate) use size::*;

/// The page, opened over the board's providers.
fn open(
    cx: &mut HeadlessAppContext,
    dir: &Path,
) -> (WindowHandle<Root>, Entity<SettingsSheet>, Arc<Saver>) {
    let (backend, saver) = backend(&board_config(), dir);
    let (handle, settings) = open_settings(cx, backend, Show::section(NavSection::Appearance));
    frame(cx, handle);
    (handle, settings, saver)
}

fn click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    frame(cx, handle);
}

/// Open the select `id` and take its `n`th item after the chosen one.
fn choose(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str, n: usize) {
    click(cx, handle, id);
    for _ in 0..n {
        press(cx, handle, "down");
    }
    press(cx, handle, "enter");
    frame(cx, handle);
    frame(cx, handle);
}

fn status(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>) -> Option<(Tone, String)> {
    cx.update(|cx| settings.read(cx).status().cloned())
}

/// Wait for the sheet to say `words` (a save says it when the file is written).
fn said(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, words: &str) {
    wait_until(cx, words, |cx| {
        status(cx, settings).is_some_and(|(_, said)| said == words)
    });
}

fn look(cx: &mut HeadlessAppContext) -> AppearanceLook {
    cx.update(|cx| theme::look(cx).clone())
}

fn tokens(cx: &mut HeadlessAppContext) -> Tokens {
    cx.update(|cx| *theme::tokens(cx))
}

fn saved(saver: &Saver) -> Option<AppearanceSettings> {
    saver.config().app.appearance
}

fn value_of(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, id: &str) -> String {
    cx.update(|cx| {
        settings
            .read(cx)
            .input_of(id)
            .expect("the box is drawn")
            .read(cx)
            .value()
            .to_string()
    })
}

fn has(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: &'static str) -> bool {
    cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

/// Put the text size `px` in force over the window that is open, as a choice
/// made while the app runs would, and draw the result.
fn set_size(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, px: u32) {
    cx.update(|cx| {
        let size = TextSize::new(px).expect("a size in range");
        let look = theme::look(cx).clone().with_size(size);
        theme::apply(look, None, cx);
        cx.refresh_windows();
    });
    frame(cx, handle);
    frame(cx, handle);
}

/// Open the select `id` whose chosen item is `from`, move to the item `to` and
/// take it.
fn pick(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: &'static str,
    from: usize,
    to: usize,
) {
    click(cx, handle, id);
    for _ in from..to {
        press(cx, handle, "down");
    }
    for _ in to..from {
        press(cx, handle, "up");
    }
    press(cx, handle, "enter");
    frame(cx, handle);
    frame(cx, handle);
}

/// Press `keys` in the window and let what they asked for settle.
fn chord(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, keys: &str) {
    press(cx, handle, keys);
    cx.settle();
    frame(cx, handle);
    frame(cx, handle);
}

/// What the picker is open on: the colour's name and the colour its handles
/// show.
fn picked(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
) -> Option<(&'static str, Hex)> {
    cx.update(|cx| settings.read(cx).picker_shown())
}

/// The centre of the element `id`, and its bounds' origin and size.
fn centre_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: &'static str,
) -> (
    gpui_kit::Point<gpui_kit::Pixels>,
    gpui_kit::Bounds<gpui_kit::Pixels>,
) {
    cx.update_window(handle.into(), |_, window, _| {
        let found = window.find(id);
        (found.bounds().center(), found.bounds())
    })
    .unwrap()
}

/// The picker panel's height: 12 px of padding twice, the square, the gap, the
/// strip and the border twice.
const PANEL_HEIGHT: f32 = 24. + 144. + 12. + 12. + 2.;

/// What the pointer does in a test, one event at a time.
#[derive(Clone, Copy)]
enum Pointer {
    /// Moves, with the button held or not.
    Move(Option<gpui_kit::MouseButton>),
    Down,
    Up,
}

const HELD: Pointer = Pointer::Move(Some(gpui_kit::MouseButton::Left));
const FREE: Pointer = Pointer::Move(None);

/// Send the window one pointer event `at` a place, and draw: the support's
/// `drag` sends a whole gesture, and a test of a drag looks between its events.
fn pointer(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    at: gpui_kit::Point<gpui_kit::Pixels>,
    what: Pointer,
) {
    use gpui_kit::{
        InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    };
    let event = match what {
        Pointer::Move(pressed_button) => MouseMoveEvent {
            position: at,
            pressed_button,
            modifiers: Modifiers::none(),
        }
        .to_platform_input(),
        Pointer::Down => MouseDownEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
            first_mouse: false,
        }
        .to_platform_input(),
        Pointer::Up => MouseUpEvent {
            button: MouseButton::Left,
            position: at,
            modifiers: Modifiers::none(),
            click_count: 1,
        }
        .to_platform_input(),
    };
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        window.dispatch_event(event, cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// The place `across` and `down` (each 0 to 1, or beyond for outside) a
/// surface's bounds.
fn on(
    surface: gpui_kit::Bounds<gpui_kit::Pixels>,
    across: f32,
    down: f32,
) -> gpui_kit::Point<gpui_kit::Pixels> {
    gpui_kit::point(
        surface.origin.x + surface.size.width * across,
        surface.origin.y + surface.size.height * down,
    )
}

/// Type `text` into the accent box and wait for it to be saved: the colour the
/// picker will be opened on. The foreground is cleared after it (it was not
/// set) so that the status line says something else than the picker's own
/// words, and a test of those can tell them from these.
fn given_accent(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    settings: &Entity<SettingsSheet>,
    text: &str,
) -> Hex {
    type_into(cx, handle, settings, "a.accent", text);
    said(cx, settings, "Accent saved for dark mode.");
    type_into(cx, handle, settings, "a.foreground", "");
    said(cx, settings, "Foreground is Lulu's again in dark mode.");
    Hex::read(text).unwrap()
}

/// The colour the picker is on, which is within a step of one channel of
/// `want` (a place on a surface is a fraction, and a channel rounds): `want`
/// itself is only as exact as the arithmetic that put the pointer there.
fn picked_near(cx: &mut HeadlessAppContext, settings: &Entity<SettingsSheet>, want: Hex) -> Hex {
    picked_as_near(cx, settings, "Accent", want)
}

/// [`picked_near`] for the colour called `name`.
fn picked_as_near(
    cx: &mut HeadlessAppContext,
    settings: &Entity<SettingsSheet>,
    name: &str,
    want: Hex,
) -> Hex {
    let (is, got) = picked(cx, settings).expect("the picker is open");
    assert_eq!(is, name);
    let channels = |hex: Hex| {
        let text = hex.to_string();
        let part = |at: usize| i32::from_str_radix(&text[at..at + 2], 16).unwrap();
        [part(1), part(3), part(5)]
    };
    let (got_at, want_at) = (channels(got), channels(want));
    assert!(
        (0..3).all(|channel| (got_at[channel] - want_at[channel]).abs() <= 1),
        "the picker is on {got}, not {want}"
    );
    got
}

/// What the accent is in dark mode, as the look in force holds it.
fn accent_in_force(cx: &mut HeadlessAppContext) -> Option<Hex> {
    look(cx).adjustment(true).accent
}

/// Every check of the page but its boards.
pub(crate) fn run(context: impl Fn() -> HeadlessAppContext) {
    the_colour_mode_is_three_pictures(context());
    a_preset_applies_and_is_saved(context());
    a_colour_is_typed_for_the_mode_on_show(context());
    a_background_on_the_wrong_side_is_refused(context());
    a_theme_is_copied_and_imported(context());
    the_font_is_saved(context());
    the_accent_select_follows_a_preset_it_crossed(context());
    choosing_the_preset_in_force_keeps_the_adjustments(context());
    custom_left_without_a_colour_puts_the_select_back(context());
    stepping_the_size_leaves_a_custom_accent_being_edited(context());
    at_the_largest_size_a_row_and_an_input_box_hold_their_line(context());
    a_live_size_change_is_measured_again(context());
    a_live_size_change_keeps_the_reader_in_the_row_at_the_top(context());
    the_font_size_is_a_select(context());
    the_text_size_keys_work_over_the_settings_sheet(context());
    the_text_size_keys_work_without_a_sheet(context());
    the_dot_opens_the_picker_on_the_colour_given(context());
    esc_closes_the_picker_before_the_sheet(context());
    a_mode_change_closes_the_picker(context());
    a_drag_previews_live_and_saves_on_release(context());
    a_press_on_the_strip_jumps_the_hue(context());
    a_stepped_pick_is_drawn_stepped(context());
    the_handles_follow_a_colour_typed_in_the_box(context());
    a_pick_in_force_is_saved_when_the_picker_or_the_sheet_goes(context());
    the_arrows_move_the_picker_and_save_on_key_up(context());
    a_background_stops_where_its_mode_stops(context());
    the_panel_hangs_over_its_pill_where_the_window_has_no_room_under(context());
    moving_the_picker_saves_the_pick_in_force(context());
    a_press_in_its_own_box_keeps_the_picker_open(context());
}
