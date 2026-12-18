//! The welcome, the empty session (`app.md` §9.16): no version, no tagline, no
//! path. While the session is drawn empty the centre column holds one block,
//! in the middle of it and a little above (the composer is at the bottom in
//! every other state): lulu's **mark** (the outlined neuron, [`super::brand`]),
//! the **setup row** (where the session begins:
//! its workspace, its branch and a worktree, [`super::setup`]), the composer
//! with its tray, and under it the **chip**, when the last session changed
//! files: one click asks for them to be reviewed, and the keyboard reaches it
//! with `tab` from the composer. The first message ends it: the transcript takes the column and
//! the composer goes to the bottom.

use gpui_kit::component::{h_flex, v_flex, Icon};
use gpui_kit::{
    div, px, AnyElement, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

pub(super) mod setup;

use super::column::COLUMN_MARGIN;
use super::composer::ComposerShown;
use super::{brand, SessionView, Setup};
use crate::icons::{Chrome, Glyph};
use crate::keymap::KeyName;
use crate::neuron_field::At;
use crate::starters::{Starter, Starters};
use crate::theme::brand_colours::BrandColours;
use crate::theme::{tokens, TextRole, Tokens, Type as _};

/// How wide the block's composer gets.
pub(super) const WIDTH: f32 = 760.;

/// How far the block sits above the middle of the column, which a block
/// that is centred would look below.
const LIFT: f32 = 48.;

/// How wide the mark above the setup row is.
const MARK_WIDTH: f32 = 56.;

/// The space between the mark and the setup row under it.
const MARK_GAP: f32 = 16.;

/// The height the mark and its gap add to the block.
pub(super) fn mark_room() -> f32 {
    brand::height(MARK_WIDTH) + MARK_GAP
}

/// How much room the block leaves under it in the column. The block is
/// centred in the column minus this, so it sits [`LIFT`] above the middle;
/// the mark is the block's top, so the room under it is what the mark adds
/// again (the block grows upwards and the composer, which is its lower part,
/// stays where it was).
fn room_below() -> f32 {
    2. * LIFT + mark_room()
}

/// Where the middle of the composer is in a column `width` by `height`, in
/// px from its top left corner: the neurons around it fire at its sides and
/// keep the middle quiet. (The block's middle is not the composer's by the
/// difference of what is over it and under it: the setup row, taller than the
/// chip or the none under it, puts the composer half that difference under
/// this; the mark's room is made up in [`room_below`].)
#[must_use]
pub(super) fn composer_middle(width: f32, height: f32) -> At {
    [width / 2., height / 2. - LIFT]
}

/// How far the composer's side is from its middle: the box is [`WIDTH`] wide
/// when the column has room for it and its margins.
#[must_use]
pub(super) fn composer_half(width: f32) -> f32 {
    WIDTH.min((width - 2. * COLUMN_MARGIN).max(0.)) / 2.
}

/// Whether the session is drawn as the empty one: it has said nothing, nothing
/// runs or waits, and nothing else holds the live area. The pane beside does
/// not end it: the welcome keeps the column left of the pane (the pane
/// expanded takes the column's place, [`super::neurons::shows`]).
pub(super) fn applies(session_view: &SessionView) -> bool {
    !session_view.conversation.has_turns()
        && !session_view.conversation.running()
        && session_view.conversation.question.is_none()
        && !session_view.transcript.has_cards()
        && session_view.queued_messages().is_empty()
}

/// The keyboard's place in the room: the starter's focus.
pub(super) struct Room {
    keys: FocusHandle,
}

impl Room {
    pub(super) fn new(cx: &mut Context<SessionView>) -> Self {
        Self {
            keys: cx.focus_handle(),
        }
    }

    /// Whether the starters hold the keyboard.
    pub(super) fn focused(&self, window: &Window) -> bool {
        self.keys.is_focused(window)
    }
}

/// What the empty session offers and where it could begin: its starters,
/// the keyboard's place among them, its setup row's places, and how many
/// times its composer's text changed.
pub struct Welcome {
    /// What the empty session offers (`app.md` §9.16).
    starters: Starters,
    /// The keyboard's place among them.
    room: Room,
    /// Where the window says the session could begin, for its setup row: the
    /// window sets it before this session draws (it cannot read the others
    /// while it draws).
    setup: Setup,
    /// How many times the composer's text has changed: the neurons behind
    /// an empty session light at each (`views::neurons`).
    edits: u64,
}

impl Welcome {
    /// Nothing offered yet, and nowhere told.
    pub(super) fn new(cx: &mut Context<SessionView>) -> Self {
        Self {
            starters: Starters::default(),
            room: Room::new(cx),
            setup: Setup::default(),
            edits: 0,
        }
    }

    /// What the empty session offers.
    #[must_use]
    pub const fn starters(&self) -> &Starters {
        &self.starters
    }

    /// Offer `starters`.
    pub(super) fn set_starters(&mut self, starters: Starters) {
        self.starters = starters;
    }

    /// The keyboard's place among the starters.
    pub(super) const fn room(&self) -> &Room {
        &self.room
    }

    /// Where the window says the session could begin.
    #[must_use]
    pub const fn setup(&self) -> &Setup {
        &self.setup
    }

    /// Take `setup` as where the session could begin; whether it changed, so
    /// the session is drawn again only then.
    pub(in crate::views) fn set_setup(&mut self, setup: Setup) -> bool {
        if self.setup == setup {
            return false;
        }
        self.setup = setup;
        true
    }

    /// How many times the composer's text has changed.
    #[must_use]
    pub const fn edits(&self) -> u64 {
        self.edits
    }

    /// The composer's text changed once more.
    pub(super) const fn count_edit(&mut self) {
        self.edits += 1;
    }
}

impl SessionView {
    /// What the empty session offers, and where it could begin.
    #[must_use]
    pub const fn welcome(&self) -> &Welcome {
        &self.welcome
    }

    /// Give the empty session its starters.
    pub fn set_starters(&mut self, starters: Starters, cx: &mut Context<Self>) {
        self.welcome.set_starters(starters);
        cx.notify();
    }

    /// `tab` in the composer of an empty session goes to the starter.
    pub(super) fn enter_starters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if applies(self) && !self.welcome.starters.chips.is_empty() {
            window.focus(&self.welcome.room.keys, cx);
            cx.notify();
        }
    }

    /// The keyboard goes back to the composer.
    pub(super) fn leave_starters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .editor
            .update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// One chip, by its place: it sends its message.
    fn run_starter(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let starters = &self.welcome.starters;
        if let Some(prompt) = starters.chips.get(at).map(|one| one.prompt.clone()) {
            // The welcome goes with the first message: the keyboard stays
            // with the composer, which goes to the bottom.
            self.leave_starters(window, cx);
            self.start_turn(prompt, cx);
        }
    }

    /// A key while the chip has the keyboard: `enter` runs it, `esc` and `tab`
    /// return to the composer (the chip is under it, so the window's own
    /// `tab`, which moves the focus on, would go elsewhere).
    pub(super) fn starters_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = &event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        match KeyName::of(&event.keystroke) {
            Some(KeyName::Enter) => self.run_starter(0, window, cx),
            Some(KeyName::Escape) => self.leave_starters(window, cx),
            // Under the window's tab stop (`keymap::bind`), which would go on
            // from the chips to whatever follows them.
            Some(KeyName::Tab) => self.leave_starters(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

/// What one frame of the welcome shows, read after the frame's writes: the
/// notices, the chips and the one the keyboard is on, the setup row, and
/// the composer's frame.
pub(super) struct WelcomeShown {
    tokens: Tokens,
    notices: Vec<String>,
    chips: Vec<Starter>,
    lit: Option<usize>,
    setup: Option<AnyElement>,
    composer: ComposerShown,
}

impl WelcomeShown {
    /// What the welcome shows now, read in the order the draw read it; the
    /// setup row is built where it was, and the composer's frame then
    /// writes what it writes ([`ComposerShown::of`]).
    pub(super) fn of(
        session_view: &mut SessionView,
        window: &mut Window,
        cx: &mut Context<SessionView>,
    ) -> Self {
        let tokens = *tokens(cx);
        let notices: Vec<String> = session_view.notices.clone();
        let chips = session_view.welcome().starters().chips.clone();
        // The chip the keyboard is on, while it holds the keyboard.
        let lit = session_view.welcome().room().focused(window).then_some(0);
        let setup = setup::render(session_view, &tokens, cx);
        let composer = ComposerShown::of(session_view, window, cx);
        Self {
            tokens,
            notices,
            chips,
            lit,
            setup,
            composer,
        }
    }

    /// The welcome: the mark, the setup row, the composer and the chips in
    /// one block, in the middle of the centre column and a little above
    /// (`views/mod.rs` builds the column around it); it only reads.
    pub(super) fn draw(
        self,
        session_view: &SessionView,
        window: &Window,
        cx: &mut Context<SessionView>,
    ) -> impl IntoElement {
        let Self {
            tokens,
            notices,
            chips,
            lit,
            setup,
            composer,
        } = self;
        let composer = composer.draw(session_view, window, cx);
        v_flex()
            .id("empty-session")
            .test_support()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .pb(px(room_below()))
            .child(
                v_flex()
                    .id("welcome-block")
                    .test_support()
                    .w_full()
                    .max_w(px(WIDTH + 2. * COLUMN_MARGIN))
                    .children((!notices.is_empty()).then(|| {
                        v_flex()
                            .px(px(COLUMN_MARGIN + setup::INSET))
                            .pb(px(10.))
                            .gap(px(4.))
                            .children(notices.into_iter().map(|text| {
                                h_flex()
                                    .gap(px(8.))
                                    .slot(TextRole::Ui, &tokens)
                                    .text_color(tokens.muted)
                                    .child(Glyph::Notice.icon(&tokens))
                                    .child(text)
                            }))
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_center()
                            .pb(px(MARK_GAP))
                            .child(brand::mark(
                                "welcome-mark",
                                MARK_WIDTH,
                                BrandColours::outlined(tokens.sunk, &tokens),
                            )),
                    )
                    .children(setup)
                    .child(composer)
                    .children((!chips.is_empty()).then(|| {
                        h_flex()
                            .id("starters")
                            .test_support()
                            .key_context("Starters")
                            .track_focus(&session_view.welcome().room().keys)
                            .on_key_down(cx.listener(
                                |session_view, event: &KeyDownEvent, window, cx| {
                                    session_view.starters_key(event, window, cx);
                                },
                            ))
                            .flex_wrap()
                            .justify_center()
                            .px(px(COLUMN_MARGIN))
                            .gap(px(8.))
                            .children(chips.into_iter().enumerate().map(|(at, one)| {
                                chip(
                                    ("starter", at),
                                    Chrome::Begin.painted(tokens.accent),
                                    one.text,
                                    lit == Some(at),
                                    &tokens,
                                )
                                .on_click(cx.listener(move |session_view, _, window, cx| {
                                    session_view.run_starter(at, window, cx);
                                }))
                                .into_any_element()
                            }))
                    })),
            )
    }
}

/// One starter, a chip: content-wide, on `surface` with a `line` border and
/// `raised` under the pointer; the one the keyboard is on has a `hint`
/// border (§4's focus).
fn chip(
    id: impl Into<gpui_kit::ElementId>,
    icon: Icon,
    body: impl IntoElement,
    lit: bool,
    tokens: &Tokens,
) -> impl gpui_kit::StatefulInteractiveElement + IntoElement {
    let raised = tokens.raised;
    h_flex()
        .id(id)
        .test_support()
        .aria_selected(lit)
        .max_w_full()
        .gap(px(8.))
        .items_center()
        .px(px(12.))
        .py(px(6.))
        .rounded(px(16.))
        .border_1()
        .border_color(if lit { tokens.hint } else { tokens.line })
        .bg(if lit { tokens.raised } else { tokens.surface })
        .slot(TextRole::Ui, tokens)
        .text_color(tokens.text)
        .cursor_pointer()
        .hover(move |chip| chip.bg(raised))
        .child(div().flex_none().child(icon))
        .child(div().min_w_0().child(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_composer_is_in_the_middle_of_the_column_a_little_above() {
        let [x, y] = composer_middle(1180., 866.);
        assert!((x - 590.).abs() < f32::EPSILON, "centred across");
        assert!(
            y < 433. && y > 433. - 100.,
            "a little above the middle: {y}"
        );
    }

    #[test]
    fn the_box_is_760_wide_when_the_column_has_room_and_gives_way_when_it_has_not() {
        assert!((composer_half(1180.) - 380.).abs() < f32::EPSILON);
        assert!(
            (composer_half(500.) - 234.).abs() < f32::EPSILON,
            "less its margins"
        );
        assert!(composer_half(10.).abs() < f32::EPSILON);
    }
}
