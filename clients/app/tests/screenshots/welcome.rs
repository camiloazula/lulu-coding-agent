//! The welcome (`docs/design/app.md` §9.16), headless: its setup row and the
//! menu of its workspace button, the menus of the tray and the lists over the
//! composer opening fully with the composer in the middle of the column, and
//! what the row does on a real repository and a real store: choosing another
//! workspace moves the empty session there with what was typed and leaves no
//! stray empty session behind, and ticking Worktree puts the session in a
//! worktree of its own and unticking brings it back to a plain one, leaving
//! the clean worktree removed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::views::{SessionView, Shell, TrayFact};

use super::boards::{capture, has};
use super::cards::{click, press, render, wait_for};
use super::sessions::{folder, rig, session};
use super::worktrees::{fixture, git};
use crate::Settle as _;

#[path = "welcome/menus.rs"]
mod menus;
#[path = "welcome/moves.rs"]
mod moves;
pub(crate) use menus::*;
pub(crate) use moves::*;

/// The id of the row of the workspace menu for the workspace in `folder`.
fn row_of(folder: &Path) -> String {
    format!("popover-row-workspace:{}", folder.display())
}

/// Type `text` into the session in front.
fn type_in(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, text: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.input(text, cx))
        .unwrap();
    render(cx, handle);
}
