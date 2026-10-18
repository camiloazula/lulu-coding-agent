//! Closing a session or a workspace (`app.md` §13).
//!
//! A session closes from `⌘W` (once the palette, the inspector, a popover and
//! the pane have nothing open), the `×` on its row, or the menu; a workspace
//! from `⇧⌘W`, the `×` on its header, or the menu. Closing stops the session's
//! agent (`Fleet::close`: the shared MCP and browser capabilities run on for
//! the others) and takes the session out of the window. The session itself is
//! the memory capability's and stays in its history.
//!
//! A turn running or a question waiting asks first, on a card of the window's
//! (not a dialog): the close happens on `⏎`, `⌘W` again or its button, and
//! `esc` or Keep open leaves everything as it was. Nothing answers a waiting
//! question for you: closing stops the turn it belonged to.

use std::fmt::Write as _;
use std::path::PathBuf;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, point, px, BoxShadow, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window,
};

use super::{Shell, Starting};
use crate::directory::State;
use crate::icons::Glyph;
use crate::keymap::Act;
use crate::theme::{tokens, Tokens};
use crate::views::keycap::keycap;
use crate::views::transcript::pill;

/// The card's width.
const WIDTH: f32 = 440.;

/// What is to be closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Closing {
    /// The open session with this key.
    Session(u64),
    /// The workspace of this folder (resolved).
    Workspace(PathBuf),
}

/// A close waiting for your word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ask {
    pub what: Closing,
    pub title: String,
    pub body: String,
    /// What the button that closes says.
    pub yes: &'static str,
}

/// Why a session in `state` cannot just be closed, if it cannot.
fn reason(state: State) -> Option<&'static str> {
    match state {
        State::Waiting => {
            Some("A question is waiting on you; closing stops the turn without answering it.")
        }
        State::Running => Some("A turn is running; closing stops it."),
        State::Idle | State::Stopped | State::Done => None,
    }
}

/// `n` sessions, in words.
fn sessions(n: usize) -> String {
    if n == 1 {
        "1 session".to_string()
    } else {
        format!("{n} sessions")
    }
}

impl Shell {
    /// Whether a close is waiting for your word.
    #[must_use]
    pub fn is_asking_to_close(&self) -> bool {
        self.asking.is_some()
    }

    /// The title and the words of the close waiting for your word.
    #[must_use]
    pub fn close_asked(&self) -> Option<(&str, &str)> {
        self.asking
            .as_ref()
            .map(|ask| (ask.title.as_str(), ask.body.as_str()))
    }

    // -- a session ---------------------------------------------------------

    /// Close the open session `at`: at once when nothing is going on in it,
    /// else after you say so.
    pub fn close_session(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.open.get(at) else {
            return;
        };
        let key = slot.key;
        let state = slot.ws.read(cx).state();
        let Some(why) = reason(state) else {
            self.drop_session(key, window, cx);
            return;
        };
        let title = slot.ws.read(cx).title();
        let ask = Ask {
            what: Closing::Session(key),
            title: format!("Close “{title}”?"),
            body: why.to_string(),
            yes: "Close session",
        };
        self.put_up(ask, window, cx);
    }

    /// `⌘W` with nothing else open: the session in front closes, or, when it
    /// is the only one and has said nothing, the window.
    pub fn close_front_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let alone_and_silent = self.open.len() == 1
            && self.front().is_some_and(|ws| {
                let ws = ws.read(cx);
                ws.is_empty() && ws.current.is_none()
            });
        if alone_and_silent || self.open.is_empty() {
            window.remove_window();
            return;
        }
        self.close_session(self.front, window, cx);
    }

    /// Take the session with this key out of the window and stop its agent.
    fn drop_session(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.slot_of_key(key) else {
            return;
        };
        let group = self.open[at].group;
        let path = self.groups[group].path.clone();
        let stops = self.take_slots(&[at], window, cx);
        self.stop_agents(stops, None, cx);
        // The window is never left with no session while it has a workspace.
        if self.open.is_empty() {
            self.start_empty_in(path, group, window, cx);
        }
        self.after_close(cx);
    }

    // -- a workspace -------------------------------------------------------

    /// Close the workspace listed at `group` and every session open in it:
    /// at once when none is running or waiting, else after you say so.
    pub fn close_workspace(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.groups.get(group) else {
            return;
        };
        let key = found.key.clone();
        let name = found.name();
        let here: Vec<State> = self
            .open
            .iter()
            .filter(|slot| slot.group == group)
            .map(|slot| slot.ws.read(cx).state())
            .collect();
        let busy = here
            .iter()
            .filter(|state| **state == State::Running)
            .count();
        let waiting = here
            .iter()
            .filter(|state| **state == State::Waiting)
            .count();
        if busy + waiting == 0 {
            self.drop_workspace(&key, window, cx);
            return;
        }
        let mut body = format!("{} open in it", sessions(here.len()));
        let parts: Vec<String> = [(busy, "running"), (waiting, "waiting on you")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        let _ = write!(body, " ({}); closing stops their turns.", parts.join(", "));
        let ask = Ask {
            what: Closing::Workspace(key),
            title: format!("Close {name}?"),
            body,
            yes: "Close workspace",
        };
        self.put_up(ask, window, cx);
    }

    /// `⇧⌘W`: the workspace of the session in front.
    pub fn close_front_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slot) = self.open.get(self.front) {
            self.close_workspace(slot.group, window, cx);
        }
    }

    /// Take the workspace with this folder (resolved) out of the sidebar, its
    /// sessions out of the window and its agents stopped; the app forgets it.
    fn drop_workspace(
        &mut self,
        key: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = crate::directory::position_of(&self.groups, key) else {
            return;
        };
        let here: Vec<usize> = self
            .open
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.group == group)
            .map(|(at, _)| at)
            .collect();
        let stops = self.take_slots(&here, window, cx);
        self.groups.remove(group);
        for slot in &mut self.open {
            if slot.group > group {
                slot.group -= 1;
            }
        }
        // A session on its way for this workspace's place, or a later one's,
        // now has another place.
        self.starting = self
            .starting
            .drain()
            .filter_map(|marker| match marker {
                Starting::New(at) if at == group => None,
                Starting::New(at) if at > group => Some(Starting::New(at - 1)),
                other => Some(other),
            })
            .collect();
        self.stop_agents(stops, Some(key.to_path_buf()), cx);
        if self.open.is_empty() {
            match self.groups.first().map(|group| group.path.clone()) {
                Some(path) => self.start_empty_in(path, 0, window, cx),
                None => cx.notify(),
            }
        }
        self.after_close(cx);
    }

    // -- the ask -----------------------------------------------------------

    /// Your word on the close that asked: `true` closes, `false` keeps.
    pub fn answer_close(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.asking.take() else {
            return;
        };
        self.asking_keys = None;
        cx.notify();
        if !close {
            return;
        }
        match ask.what {
            Closing::Session(key) => self.drop_session(key, window, cx),
            Closing::Workspace(path) => self.drop_workspace(&path, window, cx),
        }
    }

    /// Put `ask` up and listen for its keys: `⏎` closes, `esc` keeps. The
    /// field and the composer have these keys for themselves, so they are
    /// taken before they get there, while the ask is up and only then.
    fn put_up(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Self>) {
        let (this, own) = (cx.weak_entity(), window.window_handle());
        self.asking_keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() != own || key.modifiers.modified() {
                return;
            }
            let close = match key.key.as_str() {
                "enter" => true,
                "escape" => false,
                _ => return,
            };
            let _ = this.update(cx, |shell, cx| shell.answer_close(close, window, cx));
            cx.stop_propagation();
        }));
        self.asking = Some(ask);
        cx.notify();
    }

    // -- what closing does ---------------------------------------------------

    /// Remove the open sessions at `places` (ascending) and put another in
    /// front if the one in front went. The agents to stop come back.
    fn take_slots(
        &mut self,
        places: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<tokio::sync::mpsc::Sender<agent::AgentOp>> {
        let front_key = self.open.get(self.front).map(|slot| slot.key);
        let front_group = self.open.get(self.front).map(|slot| slot.group);
        let mut stops = Vec::new();
        let mut gone = Vec::new();
        for &at in places.iter().rev() {
            let slot = self.open.remove(at);
            if let Some(link) = slot.ws.read(cx).link() {
                stops.push(link.op_tx.clone());
            }
            gone.push(slot.key);
        }
        for key in gone {
            self.withdraw(key, cx);
        }
        if self.open.is_empty() {
            self.front = 0;
            return stops;
        }
        // The one in front stays in front, wherever it is now.
        if let Some(at) = front_key.and_then(|key| self.slot_of_key(key)) {
            self.front = at;
        } else {
            // It went: the nearest session of its workspace, else the first.
            let near = front_group
                .and_then(|group| {
                    let before = places.first().copied().unwrap_or(0).min(self.open.len());
                    let same = |at: &usize| self.open[*at].group == group;
                    (0..before)
                        .rev()
                        .find(same)
                        .or_else(|| (before..self.open.len()).find(same))
                })
                .unwrap_or(0);
            self.switch_to(near, window, cx);
        }
        stops
    }

    /// Stop the agents behind `stops` on the bridge's runtime; with `folder`,
    /// forget that workspace's own capabilities after.
    fn stop_agents(
        &mut self,
        stops: Vec<tokio::sync::mpsc::Sender<agent::AgentOp>>,
        folder: Option<PathBuf>,
        _cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let fleet = env.fleet.clone();
        drop(env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            if let Some(folder) = folder {
                fleet.forget_folder(&folder).await;
            }
        }));
    }

    /// An empty session in the workspace `group` at `path`: the window never
    /// has no session while it has a workspace.
    fn start_empty_in(
        &mut self,
        path: PathBuf,
        group: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start(path, Starting::New(group), None, window, cx);
    }

    /// The rest of a close: the badge, the notices of what is left, the
    /// lists, and what the window keeps.
    fn after_close(&mut self, cx: &mut Context<Self>) {
        self.sync_looking(cx);
        self.show_badge(cx);
        self.announce_waiting(cx);
        self.refresh_groups(cx);
        self.keep_soon(cx);
        cx.notify();
    }
}

/// The card, over the top of the window.
pub(super) fn render(shell: &Shell, cx: &mut Context<Shell>) -> Option<impl IntoElement> {
    let ask = shell.asking.clone()?;
    let t = *tokens(cx);
    let entity = cx.entity();
    let (yes, no) = (entity.clone(), entity);
    Some(
        div()
            .id("close-ask-layer")
            .test_support()
            .absolute()
            .top(px(52.))
            .left_0()
            .w_full()
            .flex()
            .justify_center()
            .child(card(&ask, &t, yes, no)),
    )
}

fn card(
    ask: &Ask,
    t: &Tokens,
    yes: gpui_kit::Entity<Shell>,
    no: gpui_kit::Entity<Shell>,
) -> impl IntoElement {
    let paint = Glyph::Waiting.paint(t);
    let close_key = crate::keymap::for_act(Act::CloseTop).map(crate::keymap::Binding::label);
    v_flex()
        .id("close-ask")
        .test_support()
        .occlude()
        .w(px(WIDTH))
        .gap(px(8.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(t.warn)
        .bg(t.surface)
        .shadow(vec![BoxShadow {
            color: t.shadow,
            offset: point(px(0.), px(16.)),
            blur_radius: px(40.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(paint)
                .child(Glyph::Waiting.icon(t))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(ask.title.clone())),
                ),
        )
        .child(
            div()
                .text_size(px(12.5))
                .text_color(t.muted)
                .child(SharedString::from(ask.body.clone())),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(pill("close-ask-yes", ask.yes, true, t, {
                    move |_, window, app| {
                        yes.update(app, |shell, cx| shell.answer_close(true, window, cx));
                    }
                }))
                .child(pill("close-ask-no", "Keep open", false, t, {
                    move |_, window, app| {
                        no.update(app, |shell, cx| shell.answer_close(false, window, cx));
                    }
                }))
                .child(
                    h_flex()
                        .ml_auto()
                        .gap(px(6.))
                        .items_center()
                        .text_size(px(11.))
                        .text_color(t.hint)
                        .child(keycap("⏎", t, false))
                        .children(close_key.is_some().then_some("or"))
                        .children(close_key.map(|key| keycap(key, t, false)))
                        .child("closes")
                        .child(keycap("esc", t, false))
                        .child("keeps"),
                ),
        )
}
