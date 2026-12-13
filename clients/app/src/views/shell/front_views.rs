//! The views that follow the session in front, each its own entity mounted
//! cached by the window (`app.md` §5, §7, §9.16): the running line over the
//! centre column, the critter on it, and the neurons under an empty session.

use gpui_kit::{App, AppContext as _, Context, Entity};

use super::super::live_mark::LiveMark;
use super::super::neurons::Neurons;
use super::super::run_line::RunLine;
use super::super::Workspace;
use super::Shell;

/// The three views over and under the session in front.
pub struct FrontViews {
    /// The running line over the centre column (`app.md` §7): a view of its
    /// own, following the session in front, mounted cached over the strip.
    line: Entity<RunLine>,
    /// The critter on the running line (`app.md` §5): a view of its own,
    /// following the session in front, mounted cached over it, so that its
    /// frames draw it and the shell, never the session.
    mark: Entity<LiveMark>,
    /// The neurons under an empty session in front (`app.md` §9.16): a view
    /// of its own, following the session in front, mounted cached under it.
    neurons: Entity<Neurons>,
}

impl FrontViews {
    /// The three views, following nothing yet.
    pub(super) fn new(cx: &mut Context<Shell>) -> Self {
        Self {
            line: cx.new(|_| RunLine::new()),
            mark: cx.new(|_| LiveMark::new()),
            neurons: cx.new(Neurons::new),
        }
    }

    /// The running line over the centre column.
    #[must_use]
    pub const fn run_line(&self) -> &Entity<RunLine> {
        &self.line
    }

    /// The critter on the running line.
    #[must_use]
    pub const fn live_mark(&self) -> &Entity<LiveMark> {
        &self.mark
    }

    /// The neurons under an empty session.
    #[must_use]
    pub const fn neurons(&self) -> &Entity<Neurons> {
        &self.neurons
    }

    /// The three follow `front`, the session in front.
    pub(super) fn follow(&self, front: Option<Entity<Workspace>>, cx: &mut App) {
        self.line
            .update(cx, |line, cx| line.follow(front.clone(), cx));
        self.mark
            .update(cx, |mark, cx| mark.follow(front.clone(), cx));
        self.neurons
            .update(cx, |neurons, cx| neurons.follow(front, cx));
    }
}
