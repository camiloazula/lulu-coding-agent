//! What the window keeps between launches (`app.md` §7): its state as last
//! written, the pane as the last launch left it, the window's size, and the
//! write that waits for a burst of changes to end.

use std::path::PathBuf;

use gpui_kit::{Context, Task};

use super::{Env, Shell, KEEP_AFTER};
use crate::views::Tab;
use crate::window_state::WindowState;

/// The window's kept state, and when it is written next.
pub(super) struct Keeper {
    /// The state as it was last read or written.
    kept: WindowState,
    /// The pane as the last launch left it, for the first session adopted.
    pane_to_restore: Option<(bool, Tab)>,
    size: Option<(f32, f32)>,
    /// The write that waits for the changes to settle.
    keeping: Option<Task<()>>,
}

impl Keeper {
    /// What the window starts with: the state the last launch kept.
    pub(super) const fn new(kept: WindowState) -> Self {
        Self {
            size: kept.size,
            pane_to_restore: Some((kept.pane_open, kept.pane_tab)),
            kept,
            keeping: None,
        }
    }

    /// The state as it was last read or written.
    pub(super) const fn kept(&self) -> &WindowState {
        &self.kept
    }

    /// The window's size, as it was last told.
    pub(super) const fn size(&self) -> Option<(f32, f32)> {
        self.size
    }

    /// The window is this size now.
    pub(super) const fn set_size(&mut self, size: (f32, f32)) {
        self.size = Some(size);
    }

    /// The pane's width when the window was last left.
    pub(super) const fn kept_pane_width(&self) -> Option<f32> {
        self.kept.pane_width
    }

    /// The pane as the last launch left it, once: for the first session
    /// adopted.
    pub(super) const fn take_pane(&mut self) -> Option<(bool, Tab)> {
        self.pane_to_restore.take()
    }

    /// Keep the window's state a moment from now (changes come in bursts),
    /// when `env` says where.
    pub(super) fn soon(&mut self, env: Option<&Env>, cx: &mut Context<Shell>) {
        if env.and_then(|env| env.state_path.as_ref()).is_none() {
            return;
        }
        self.keeping = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(KEEP_AFTER).await;
            let _ = this.update(cx, Shell::keep_now);
        }));
    }

    /// The window's state is `state`: written at `path` off the window's
    /// thread when it is not what was kept.
    pub(super) fn write(&mut self, state: WindowState, path: PathBuf, env: Option<&Env>) {
        if state != self.kept {
            // Written off the window's thread: the home may be on a slow
            // volume.
            if let Some(env) = env {
                let (to, what) = (path, state.clone());
                drop(env.bridge.run(async move {
                    let written = tokio::task::spawn_blocking(move || what.save(&to)).await;
                    if let Ok(Err(error)) = written {
                        tracing::warn!(%error, "the app's state was not kept");
                    }
                }));
            }
            self.kept = state;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::Keeper;
    use crate::window_state::WindowState;

    #[test]
    fn the_keeper_hands_the_pane_once_and_keeps_what_it_writes() {
        let kept = WindowState {
            size: Some((800., 600.)),
            pane_width: Some(320.),
            pane_open: true,
            ..WindowState::default()
        };
        let mut keeper = Keeper::new(kept.clone());
        assert_eq!(keeper.size(), Some((800., 600.)));
        assert_eq!(keeper.kept_pane_width(), Some(320.));
        assert_eq!(keeper.take_pane().map(|(open, _)| open), Some(true));
        assert!(keeper.take_pane().is_none(), "for the first session only");
        keeper.set_size((1_000., 700.));
        assert_eq!(keeper.size(), Some((1_000., 700.)));
        let state = WindowState {
            size: keeper.size(),
            ..kept
        };
        // With no env nothing is written to disk, but the state is kept.
        keeper.write(state.clone(), PathBuf::from("/nowhere"), None);
        assert_eq!(keeper.kept(), &state);
    }
}
