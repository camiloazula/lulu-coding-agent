//! Settings and Help as a sheet over the window (`app.md` §9.12, §10): one at a
//! time, centred on the overlay every popover shares, with a scrim over the
//! sidebar and the strip. There is only one main window (closing it quits the
//! app), so `⌘,`, the menu bar and the other openers find it, bring it forward
//! and open the sheet on it.
//!
//! The sheet is the window's, not the session's: the shell holds it and draws
//! it, and the front session is told through [`Shell::sheet_open`] so that a
//! question arriving does not take the keyboard from it. The keys are the
//! sheet's own: it is drawn outside the key context of the conversation, so
//! `⌘N`, `⌘O`, `⌘1…9` and the rest of the window's chords are not bound while
//! it is up, and the app's own (`⌘,`, `⌘Q`, `⌘W`, `esc`, the menu bar) still
//! are. A turn goes on underneath.

use std::sync::Arc;

use agent::commands::Builtin;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Escape, Input, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, Global,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, Styled as _,
    Subscription, TestSupportExt as _, WeakEntity, Window,
};

use super::Shell;
use crate::help_sections::HelpSection;
use crate::icons::Chrome;
use crate::keymap::{self, Act, Do, TextStep};
use crate::theme::{self, tokens, TextRole, Tokens, Type as _};
use crate::views::help::HelpSheet;
use crate::views::popover::{drop_shadow, overlay, PanelAnchor};
use crate::views::settings::{self, SettingsBackend, SettingsSheet, Show};
use crate::views::sidebar::corner_button;

/// The sheet's widest.
const WIDTH: f32 = 1040.;
/// The sheet's tallest.
const HEIGHT: f32 = 720.;
/// The room the sheet leaves between itself and the window's edge.
const MARGIN: f32 = 40.;
/// Under this window width the sheet fills the window: no margin, no rounding.
const FILLS_BELOW: f32 = 760.;
/// The section list's width, Settings' and Help's alike.
pub(in crate::views) const SECTIONS_WIDTH: f32 = 220.;
/// Where the close `×` sits, from the sheet's top and right edges.
const CLOSE_INSET: f32 = 12.;

/// The height of the search field at the head of the section list.
const SEARCH_HEIGHT: f32 = 38.;

/// The search field at the head of a sheet's section list (`app.md` §10),
/// Settings' and Help's alike: the palette's filter, a search icon in `hint`
/// and the text at 13 px over a `line` rule. `Search` is its placeholder.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn search_field(
    id: &'static str,
    input: &Entity<InputState>,
    t: &Tokens,
) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .h(px(SEARCH_HEIGHT))
        .px(px(16.))
        .border_b_1()
        .border_color(t.line)
        .child(
            Input::new(input)
                .prefix(Chrome::Search.painted(t.hint))
                .appearance(false)
                .bordered(false)
                .p_0()
                .slot(TextRole::Ui, t),
        )
        .into_any_element()
}

/// A sheet asked its window to take it away: `esc` with nothing left to leave,
/// `⌘W`, the `×` and a press on the scrim all end here.
pub(in crate::views) struct Close;

/// The window the sheets open on: set when the window's shell is made.
#[derive(Clone)]
struct Main {
    window: AnyWindowHandle,
    shell: WeakEntity<Shell>,
}

impl Global for Main {}

/// The sheet on show.
pub(super) struct ShownSheet {
    page: SheetPage,
    /// The page's wish to close; up while the sheet is.
    _closing: Subscription,
}

/// Which page the sheet shows.
enum SheetPage {
    Settings(Entity<SettingsSheet>),
    Help(Entity<HelpSheet>),
}

impl ShownSheet {
    /// The key context of the page, which binds `esc` to the sheet.
    const fn context(&self) -> &'static str {
        match self.page {
            SheetPage::Settings(_) => keymap::SETTINGS,
            SheetPage::Help(_) => keymap::HELP,
        }
    }

    /// `esc`, the page's ladder: what is open in it first, the sheet last.
    fn escape(&self, window: &mut Window, cx: &mut App) {
        match &self.page {
            SheetPage::Settings(settings) => {
                settings.update(cx, |settings, cx| settings.escape(window, cx));
            }
            SheetPage::Help(help) => help.update(cx, |help, cx| help.escape(window, cx)),
        }
    }

    /// Ask the page to close, which leaves a field in hand as `esc` or a click
    /// away does; it answers with [`Close`].
    fn close(&self, window: &mut Window, cx: &mut App) {
        match &self.page {
            SheetPage::Settings(settings) => {
                settings.update(cx, |settings, cx| settings.close(window, cx));
            }
            SheetPage::Help(help) => help.update(cx, HelpSheet::close),
        }
    }

    /// The page is given way to another: a field in hand is saved first.
    fn give_way(&self, window: &mut Window, cx: &mut App) {
        if let SheetPage::Settings(settings) = &self.page {
            settings.update(cx, |settings, cx| settings.leave_for_close(window, cx));
        }
    }

    fn element(&self) -> AnyElement {
        match &self.page {
            SheetPage::Settings(settings) => settings.clone().into_any_element(),
            SheetPage::Help(help) => help.clone().into_any_element(),
        }
    }
}

/// Run `then` with the main window, if there is one.
pub(in crate::views) fn in_main_window(cx: &mut App, then: impl FnOnce(&mut Window, &mut App)) {
    if let Some(main) = cx.try_global::<Main>().cloned() {
        let _ = main.window.update(cx, |_, window, cx| then(window, cx));
    }
}

/// Open the Settings sheet on `show` over the main window, at once. `None`
/// when there is no main window.
pub(in crate::views) fn open_settings(
    backend: SettingsBackend,
    show: Show,
    cx: &mut App,
) -> Option<Entity<SettingsSheet>> {
    let main = cx.try_global::<Main>()?.clone();
    main.window
        .update(cx, |_, window, cx| {
            let made = main.shell.update(cx, |shell, cx| {
                shell.show_settings(backend, &show, window, cx)
            });
            window.activate_window();
            made.ok()
        })
        .ok()
        .flatten()
}

/// Open the Help sheet on `section` over the main window, at once.
pub(in crate::views) fn open_help(section: HelpSection, cx: &mut App) {
    let Some(main) = cx.try_global::<Main>().cloned() else {
        tracing::warn!("Help was asked for before the window opened");
        return;
    };
    let _ = main.window.update(cx, |_, window, cx| {
        let _ = main
            .shell
            .update(cx, |shell, cx| shell.show_help(section, window, cx));
        window.activate_window();
    });
}

/// The Settings sheet, if it is the sheet up.
pub(in crate::views) fn settings_up(cx: &App) -> Option<Entity<SettingsSheet>> {
    let shell = cx.try_global::<Main>()?.shell.upgrade()?;
    shell.read(cx).settings_sheet().cloned()
}

/// The Help sheet, if it is the sheet up.
pub(in crate::views) fn help_up(cx: &App) -> Option<Entity<HelpSheet>> {
    let shell = cx.try_global::<Main>()?.shell.upgrade()?;
    shell.read(cx).help_sheet().cloned()
}

impl Shell {
    /// This window is the one sheets open on.
    pub(super) fn host_sheets(window: &Window, cx: &mut Context<Self>) {
        let shell = cx.weak_entity();
        cx.set_global(Main {
            window: window.window_handle(),
            shell,
        });
    }

    /// A sheet is up. The session in front asks it, so that a question that
    /// arrives does not take the keyboard from the sheet.
    #[must_use]
    pub fn sheet_open(&self) -> bool {
        self.sheet.is_some()
    }

    /// The Settings sheet, when Settings is the sheet up.
    #[must_use]
    pub fn settings_sheet(&self) -> Option<&Entity<SettingsSheet>> {
        match &self.sheet {
            Some(ShownSheet {
                page: SheetPage::Settings(settings),
                ..
            }) => Some(settings),
            _ => None,
        }
    }

    /// The Help sheet, when Help is the sheet up.
    #[must_use]
    pub fn help_sheet(&self) -> Option<&Entity<HelpSheet>> {
        match &self.sheet {
            Some(ShownSheet {
                page: SheetPage::Help(help),
                ..
            }) => Some(help),
            _ => None,
        }
    }

    /// Settings on `show`: shown in the Settings sheet if that is the one up,
    /// else the sheet that is up (Help) gives way to a new one.
    pub(in crate::views) fn show_settings(
        &mut self,
        backend: SettingsBackend,
        show: &Show,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SettingsSheet> {
        if let Some(settings) = self.settings_sheet().cloned() {
            settings.update(cx, |settings, cx| settings.show(show, window, cx));
            return settings;
        }
        self.clear_overlays(window, cx);
        let settings = cx.new(|cx| SettingsSheet::new(backend, show, window, cx));
        let closing = cx.subscribe_in(&settings, window, Self::sheet_closed);
        self.sheet = Some(ShownSheet {
            page: SheetPage::Settings(settings.clone()),
            _closing: closing,
        });
        cx.notify();
        settings
    }

    /// Help on `section`, as [`Self::show_settings`] puts Settings up.
    pub(in crate::views) fn show_help(
        &mut self,
        section: HelpSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(help) = self.help_sheet().cloned() {
            help.update(cx, |help, cx| help.show(section, window, cx));
            return;
        }
        self.clear_overlays(window, cx);
        let help = cx.new(|cx| HelpSheet::new(section, window, cx));
        let closing = cx.subscribe_in(&help, window, Self::sheet_closed);
        self.sheet = Some(ShownSheet {
            page: SheetPage::Help(help),
            _closing: closing,
        });
        cx.notify();
    }

    /// A sheet or the project dialog is about to open, the one place they
    /// come through: overlays show one at a time (§9.12), so what else is up
    /// closes first, as `esc` would close it, and the sheet that is up (Help
    /// for Settings) is replaced, what it holds in hand saved. Left up, a
    /// palette or a menu would be drawn behind with no keyboard when it closed.
    pub(super) fn clear_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = self.sheet.take() {
            sheet.give_way(window, cx);
        }
        self.close_menu(cx);
        self.end_cycle(cx);
        self.finish_rename(false, window, cx);
        // A close that asks is kept, as `esc` keeps it.
        self.answer_close(false, window, cx);
        // The project dialog is cancelled, as `esc` cancels it.
        self.project_dialog.close();
        if let Some(front) = self.sessions.front().cloned() {
            front.update(cx, |session_view, cx| {
                session_view.close_overlays(window, cx);
            });
        }
    }

    /// `⌘=`, `⌘−` and `⌘0`: the text size one step along. With Settings up the
    /// page does it, so its Font size select shows the new size; without, the
    /// look is put in force and written here (a scripted window has no file,
    /// so it is only put in force). At an end it does nothing.
    pub(in crate::views) fn step_text(
        &mut self,
        step: TextStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = self.settings_sheet().cloned() {
            settings.update(cx, |settings, cx| settings.step_size(step, window, cx));
            return;
        }
        let Some(look) = settings::stepped(theme::look(cx), step) else {
            return;
        };
        let Some(env) = self.env.clone() else {
            theme::apply(look, Some(window), cx);
            cx.refresh_windows();
            return;
        };
        settings::put_in_force(look, &env.saver, window, cx);
        let saver = Arc::clone(&env.saver);
        let work = env.bridge.run(async move {
            tokio::task::spawn_blocking(move || saver.flush())
                .await
                .map_err(|failed| failed.to_string())
                .and_then(|flushed| flushed)
        });
        cx.spawn(async move |this, cx| {
            let why = match work.await {
                Ok(Ok(())) => return,
                Ok(Err(why)) => why,
                Err(failed) => failed.to_string(),
            };
            let _ = this.update(cx, |shell, cx| {
                shell.say(&agent::present::config_not_saved(&why), cx);
            });
        })
        .detach();
    }

    /// The `×`, `⌘W` and a press on the scrim: the sheet is asked to close.
    fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = &self.sheet {
            sheet.close(window, cx);
        }
    }

    /// `⌘Q` under the sheet goes through the session in front, which guards a
    /// revert or a commit queued for the end of the turn. The guard speaks in
    /// the session's notice, behind the scrim: with one queued the sheet goes
    /// first, so that the notice is seen. Whether a session took it; with none
    /// the app's own quit does.
    fn quit_under_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let guarded = self
            .sessions
            .front()
            .is_some_and(|front| front.read(cx).queued_run().is_some());
        if guarded {
            self.close_sheet(window, cx);
        }
        self.run(Act::Command(Builtin::Exit), window, cx)
    }

    /// The sheet answered that it is closed: it goes, and the session in front
    /// has the keyboard back. With none in front the shell's own keeps it: the
    /// sheet's search field had it, and a closed field must not.
    fn sheet_closed<T: 'static>(
        &mut self,
        _: &Entity<T>,
        _: &Close,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sheet = None;
        window.focus(self.keyboard.keys(), cx);
        self.keyboard.give_back();
        cx.notify();
    }
}

/// How the sheet sits in a window `window` wide and tall: its width and
/// height, the room round it, and whether its corners are rounded.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fit {
    width: f32,
    height: f32,
    margin: f32,
    rounded: bool,
}

fn fit(window: (f32, f32)) -> Fit {
    if window.0 < FILLS_BELOW {
        return Fit {
            width: window.0,
            height: window.1,
            margin: 0.,
            rounded: false,
        };
    }
    Fit {
        width: WIDTH.min(window.0 - 2. * MARGIN),
        height: HEIGHT.min((window.1 - 2. * MARGIN).max(0.)),
        margin: MARGIN,
        rounded: true,
    }
}

/// The sheet over the window, if one is up.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let sheet = shell.sheet.as_ref()?;
    let t = *tokens(cx);
    let viewport = window.viewport_size();
    let fit = fit((viewport.width.as_f32(), viewport.height.as_f32()));
    let shell_entity = cx.entity();
    let close = corner_button(
        "sheet-close",
        Chrome::ClosePane.icon(),
        "Close",
        "Close".to_string(),
        &t,
        move |_, window, cx| {
            shell_entity.update(cx, |shell, cx| shell.close_sheet(window, cx));
        },
    );
    let panel = div()
        .id("sheet")
        .test_support()
        .relative()
        .w(px(fit.width))
        .h(px(fit.height))
        .bg(t.surface)
        .text_color(t.text)
        .slot(TextRole::Ui, &t)
        .when(fit.rounded, |panel| {
            panel
                .border_1()
                .border_color(t.line)
                .rounded(px(10.))
                .shadow(drop_shadow(&t))
        })
        .overflow_hidden()
        .occlude()
        .key_context(sheet.context())
        // `esc` and `⌘W` are the sheet's whichever page is up: a page with
        // something open in it takes `esc` first.
        .on_action(cx.listener(|shell, _: &Escape, window, cx| {
            if let Some(sheet) = &shell.sheet {
                sheet.escape(window, cx);
            }
        }))
        .on_action(cx.listener(|shell, action: &Do, window, cx| {
            let heard = match action.0 {
                Act::CloseTop => {
                    shell.close_sheet(window, cx);
                    true
                }
                Act::Command(Builtin::Exit) => shell.quit_under_sheet(window, cx),
                Act::TextSize(step) => {
                    shell.step_text(step, window, cx);
                    true
                }
                _ => false,
            };
            if !heard {
                cx.propagate();
            }
        }))
        .child(sheet.element())
        .child(
            div()
                .absolute()
                .top(px(CLOSE_INSET))
                .right(px(CLOSE_INSET))
                .child(close),
        );
    Some(overlay(
        "sheet",
        PanelAnchor::Margin(fit.margin),
        panel,
        &t,
        window,
        cx.listener(|shell, _: &MouseDownEvent, window, cx| shell.close_sheet(window, cx)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_is_centred_at_its_widest_and_never_nearer_than_the_margin() {
        let big = fit((1440., 900.));
        assert_eq!((big.width, big.height), (WIDTH, HEIGHT));
        assert!(big.rounded);
        let snug = fit((1000., 700.));
        assert_eq!((snug.width, snug.height), (920., 620.));
        let tight = fit((760., 500.));
        assert_eq!((tight.width, tight.height), (680., 420.));
        assert_eq!(tight.margin, MARGIN);
    }

    #[test]
    fn under_760_px_the_sheet_fills_the_window() {
        let narrow = fit((759., 600.));
        assert_eq!(
            narrow,
            Fit {
                width: 759.,
                height: 600.,
                margin: 0.,
                rounded: false
            }
        );
        assert!(fit((760., 600.)).rounded, "760 px keeps its margin");
    }
}
