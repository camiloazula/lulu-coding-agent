//! The app's views (`app.md` §7). `SessionView` is one open session's: its
//! transcript, and the composer with its tray. The window's root,
//! `shell::Shell`, draws the sidebar running to the top with the window
//! controls, beside the session in front. No header, no status line, no hint
//! row.

mod brand;
mod column;
mod composer;
pub use composer::add_menu::Submenu;
pub use composer::TrayFact;
mod empty;
pub mod help;
mod keycap;
mod lightbox;
pub mod neurons;
pub mod palette;
pub mod pane;
pub mod rail;
pub mod run_line;
mod session;
pub mod settings;
mod shell;
mod sidebar;
mod strip;
mod toast;
pub mod trace;
mod transcript;

pub use empty::setup::{Folder, Setup};
pub use empty::Welcome;
pub use pane::{Pane, ShownFile, StepKey, Tab, MOST_BYTES};
pub use run_line::live_mark;
pub use session::attention::Attention;
pub use session::commands::on_app_action;
pub use session::palette_host::PaletteHost;
pub use session::ticker::Ticker;
pub use session::{Link, SessionView};
pub use shell::{
    Announcements, Dock, Env, FrontHistory, FrontViews, GitReads, OpenSessions, PendingClose,
    ProjectDialog, RowMenus, Rows, Selection, SessionLists, Shell, TopRow,
};
pub use trace::{CentreColumn, TraceState};
pub use transcript::{ScrollerState, TranscriptState};

use session::reserve_session_id;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    TestSupportExt as _, Window,
};

use composer::{files, meter, popover, slash_menu, ComposerShown};

use crate::keymap;
use crate::theme::tokens;

impl Render for SessionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.in_window.mark_drawn();
        // The running line, when it is drawn, says where its mark is as it is
        // laid out.
        self.in_window.clear_slot();
        // What the composer, a key or a press changed is seen as it is drawn.
        self.see_activity();
        transcript::sync_cards(self, window, cx);
        let tokens = *tokens(cx);
        let expanded = self.pane_expanded();
        let beside = self.pane_beside();
        let replaces = self.pane_open() && !beside;
        // The column of every state but the welcome: the pane expanded over
        // the transcript, or the transcript, over the composer.
        // The empty session is the welcome: one block in the middle of the
        // column holds the setup row, the composer and the chips.
        let empty = empty::applies(self);
        // Where the centre column shows neither view, the turn rail is not
        // drawn, and whatever the pointer did on it is over.
        if (empty && !expanded) || replaces {
            self.rail.put_away();
        }
        if !empty && self.welcome.room().focused(window) {
            // The chips went with the first message; the keyboard stays
            // with the composer.
            self.leave_starters(window, cx);
        }
        let centre = div().flex().flex_col().flex_1().min_w_0().h_full();
        let centre = if neurons::shows(self) {
            centre.child(empty::WelcomeShown::of(self, window, cx).draw(self, window, cx))
        } else {
            centre
                .child(if replaces {
                    pane::render(self, window, cx, false).into_any_element()
                } else if self.trace.view() == CentreColumn::Trace {
                    trace::render(self, window, cx).into_any_element()
                } else {
                    transcript::render(self, window, cx).into_any_element()
                })
                .when(!expanded, |centre| {
                    centre.child(ComposerShown::of(self, window, cx).draw(self, window, cx))
                })
        };
        h_flex()
            .id("workspace")
            .test_support()
            .key_context(keymap::WORKSPACE)
            .relative()
            .size_full()
            // The empty session draws no ground: the neurons under it are
            // its ground, in the sidebar's colour (`views::neurons`, mounted
            // by the shell); a session with turns is on `bg`.
            .when(!empty || expanded, |workspace| workspace.bg(tokens.bg))
            .text_color(tokens.text)
            .on_action(cx.listener(Self::on_do))
            .capture_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::drag_pane_edge))
            // A scrub of the turn rail goes on past the rail.
            .on_mouse_move(
                cx.listener(|session_view, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    session_view.rail_scrub(event, cx);
                }),
            )
            .on_mouse_up(
                gpui_kit::MouseButton::Left,
                cx.listener(|session_view, _, _, cx| {
                    session_view.rail.release();
                    session_view.drop_pane_edge(cx);
                }),
            )
            .child(centre)
            .children(beside.then(|| pane::render(self, window, cx, true)))
            .children(pane::commit::render(self, window, cx))
            // The overlays (§9.12), over the conversation and the pane beside
            // it: a popover, the meter's card, the picker and the lightbox are
            // exclusive (each closes the others as it opens), the palette closes
            // them and draws above.
            .children(popover::render(self, window, cx))
            .children(meter::render(self, window, cx))
            .children(files::render(self, window, cx))
            .children(slash_menu::render(self, window, cx))
            .children(lightbox::render(self, window, cx))
            .children(self.palette.shown().cloned())
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
