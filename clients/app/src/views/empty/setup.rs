//! The welcome's setup row (`app.md` §9.16), above the composer while the
//! session is drawn empty: where the session begins. At the left the
//! **workspace** (its folder in `accent`, its name, a chevron; a press opens
//! the workspace menu, [`crate::tray_popovers::workspaces`]), then its **branch**
//! (read only), and at the right end a **Worktree** checkbox that shows
//! whether the session is in a worktree and moves it into one or back out.
//! The window knows the workspaces and the branch, not the session: it hands
//! them down as a [`Setup`] when they change ([`crate::views::Shell::setup`]), and a
//! choice is asked of the window, which replaces the empty session with
//! another in the place chosen, carrying what was typed.

use std::path::PathBuf;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use crate::icons::{Chrome, Glyph};
use crate::keymap::Act;
use crate::theme::{mono, TextRole, Tokens, Type as _};
use crate::tray_popovers;
use crate::views::column::COLUMN_MARGIN;
use crate::views::composer::TrayFact;
use crate::views::SessionView;

/// How far in from the composer's box the row starts and ends.
pub(in crate::views) const INSET: f32 = 4.;
/// Where the workspace button is drawn, for its menu to hang from.
pub(in crate::views) const FACT: &str = "fact-workspace";
/// The row's height, and what its controls are tall: a hit area of a
/// button's.
const HEIGHT: f32 = 28.;

/// A workspace of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    /// What it says of the project's other folders (`+1 folder`), if it has
    /// any.
    pub extra: Option<String>,
    pub path: PathBuf,
    pub branch: Option<String>,
}

/// Where the session in front could begin, as the window knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    /// Every workspace open in the sidebar, in its order.
    pub folders: Vec<Folder>,
    /// The one the session is listed under, by its place in [`Self::folders`].
    pub at: Option<usize>,
    /// The branch the session is on: its worktree's, else its workspace's.
    pub branch: Option<String>,
    /// The session works in a worktree of its workspace.
    pub tree: bool,
    /// A worktree can be made: the workspace is a repository.
    pub repo: bool,
    /// A move of the session is on its way (a new session is starting in its
    /// place): the row is busy, and its controls wait.
    pub pending: bool,
}

impl Setup {
    /// The workspace the session is in.
    #[must_use]
    pub fn folder(&self) -> Option<&Folder> {
        self.folders.get(self.at?)
    }

    /// The rows of the workspace menu: name, folder and branch of each.
    #[must_use]
    pub fn menu_rows(&self) -> Vec<(String, String, Option<String>)> {
        self.folders
            .iter()
            .map(|folder| {
                (
                    folder.name.clone(),
                    folder.path.to_string_lossy().into_owned(),
                    folder.branch.clone(),
                )
            })
            .collect()
    }
}

impl SessionView {
    /// A row of the workspace menu was chosen: Open project… does what `⌘O`
    /// does, another workspace takes the empty session.
    pub(in crate::views) fn workspace_chosen(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id == tray_popovers::OPEN_FOLDER {
            self.ask_shell(Act::OpenWorkspace, window, cx);
            return;
        }
        // The row names the folder, not its place: the list may have changed
        // since the menu was drawn.
        let Some(folder) = tray_popovers::workspace_of(id).and_then(|path| {
            self.welcome
                .setup()
                .folders
                .iter()
                .find(|folder| folder.path.to_string_lossy() == path)
        }) else {
            return;
        };
        if self
            .welcome
            .setup()
            .folder()
            .is_some_and(|here| here.path == folder.path)
        {
            return;
        }
        let path = folder.path.clone();
        self.move_empty(path, false, window, cx);
    }

    /// The checkbox was pressed: the session goes into a worktree of its
    /// workspace, or, in one, back to a plain session in it.
    fn toggle_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tree = !self.welcome.setup().tree;
        if let Some(path) = self
            .welcome
            .setup()
            .folder()
            .map(|folder| folder.path.clone())
        {
            self.move_empty(path, tree, window, cx);
        }
    }

    /// Ask the window to replace this empty session with one in `path` (a
    /// worktree of it when `tree`), once this update is over: the window
    /// updates the sessions, this one among them. What is written is read
    /// when the new session is there, not now. Nothing while a move is on its
    /// way.
    fn move_empty(
        &mut self,
        path: PathBuf,
        tree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.shell() else {
            return;
        };
        if self.welcome.setup().pending {
            return;
        }
        let me = cx.entity();
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.move_empty(&me, path, tree, window, cx);
            });
        });
    }
}

/// The row, with its controls; none when the window has told the session
/// nothing of where it is (a window of one scripted session).
pub(in crate::views) fn render(
    session_view: &SessionView,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let setup = session_view.welcome().setup();
    let folder = setup.folder()?;
    let tokens = *tokens;
    let workspace = folder_menu(session_view, folder, &tokens, cx);
    let branch = setup.branch.clone().map(|branch| {
        h_flex()
            .id("setup-branch")
            .test_support()
            .gap(px(4.))
            .items_center()
            .min_w_0()
            .code(TextRole::Ui, &tokens, mono(cx))
            .text_color(tokens.muted)
            .aria_label(SharedString::from(branch.clone()))
            .child(Chrome::Branch.painted(tokens.muted))
            .child(div().truncate().child(SharedString::from(branch)))
    });
    let worktree = worktree_switch(setup, &tokens, cx);
    Some(
        h_flex()
            .id("setup")
            .test_support()
            .w_full()
            .px(px(COLUMN_MARGIN))
            .child(
                h_flex()
                    .w_full()
                    .h(px(HEIGHT))
                    .items_center()
                    .gap(px(14.))
                    .slot(TextRole::Ui, &tokens)
                    .text_color(tokens.muted)
                    .child(workspace)
                    .children(branch)
                    .child(div().flex_1())
                    .child(worktree),
            )
            .into_any_element(),
    )
}

/// The folder the session will work in, a button that opens the menu of
/// the window's folders; held, in `hint`, while a move is on its way.
fn folder_menu(
    session_view: &SessionView,
    folder: &Folder,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let tokens = *tokens;
    let open = session_view.composer.open_kind() == Some(TrayFact::Workspace);
    let busy = session_view.welcome().setup().pending;
    let raised = tokens.raised;
    let bounds = session_view.composer.fact_bounds.clone();
    h_flex()
        .id("setup-workspace")
        .test_support()
        .relative()
        // The name gives way (with an ellipsis) before the branch and the
        // box are pushed out of the row.
        .min_w_0()
        .h(px(HEIGHT))
        .ml(px(INSET - 6.))
        .px(px(6.))
        .gap(px(6.))
        .items_center()
        .rounded(px(6.))
        .when(!busy, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(raised))
                // A press that closed the menu does not open it again.
                .on_click(cx.listener(|session_view, _, window, cx| {
                    if session_view.composer.shut_by_press.take() == Some(TrayFact::Workspace) {
                        return;
                    }
                    session_view.open_popover(TrayFact::Workspace, window, cx);
                }))
        })
        .when(open, |button| button.bg(raised))
        .aria_label(SharedString::from(format!("Project {}", folder.name)))
        .aria_expanded(open)
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert(FACT, drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(Chrome::FolderOpen.painted(if busy { tokens.hint } else { tokens.accent }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .strong()
                .text_color(if busy { tokens.hint } else { tokens.text })
                .child(SharedString::from(folder.name.clone())),
        )
        .children(folder.extra.clone().map(|extra| {
            div()
                .id("setup-workspace-extra")
                .test_support()
                .flex_none()
                .text_color(tokens.hint)
                .child(SharedString::from(extra))
        }))
        .child(Glyph::Unfolded.icon(&tokens))
}

/// Whether the session works in a worktree of its own: a box ticked while it
/// does, held while the folder is no repository or a move is on its way.
fn worktree_switch(
    setup: &Setup,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let tokens = *tokens;
    let busy = setup.pending;
    let raised = tokens.raised;
    let can = setup.repo || setup.tree;
    // A move on its way holds the box as a folder that is no repository does.
    let enabled = can && !busy;
    let checked = setup.tree;
    h_flex()
        .id("setup-worktree")
        .test_support()
        .flex_none()
        .h(px(HEIGHT))
        .px(px(6.))
        .mr(px(INSET - 6.))
        .gap(px(8.))
        .items_center()
        .rounded(px(6.))
        .aria_label("Worktree")
        .aria_selected(checked)
        .text_color(if enabled { tokens.muted } else { tokens.hint })
        .when(enabled, |row| {
            row.cursor_pointer()
                .hover(move |row| row.bg(raised))
                .on_click(cx.listener(|session_view, _, window, cx| {
                    session_view.toggle_worktree(window, cx);
                }))
        })
        .when(!can, |row| {
            row.tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(
                    agent::present::WORKTREE_NOT_A_REPOSITORY,
                )
                .build(window, cx)
            })
        })
        .child(
            // The box: a `hint` outline, filled with `accent` and ticked when
            // the session is in a worktree.
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(if checked {
                    tokens.accent
                } else if enabled {
                    tokens.hint
                } else {
                    tokens.line
                })
                .when(checked, |mark| {
                    mark.bg(tokens.accent)
                        .child(Chrome::Checked.painted(tokens.bg))
                }),
        )
        .child("Worktree")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, branch: Option<&str>) -> Folder {
        Folder {
            name: name.to_string(),
            extra: None,
            path: PathBuf::from(format!("/w/{name}")),
            branch: branch.map(str::to_string),
        }
    }

    #[test]
    fn the_setup_names_the_workspace_the_session_is_in() {
        let setup = Setup {
            folders: vec![folder("lulu", Some("main")), folder("coco", None)],
            at: Some(1),
            ..Setup::default()
        };
        assert_eq!(
            setup.folder().map(|chosen| chosen.name.as_str()),
            Some("coco")
        );
        assert_eq!(Setup::default().folder(), None, "told nothing: no row");
        let past = Setup {
            at: Some(5),
            ..setup.clone()
        };
        assert_eq!(past.folder(), None, "a place no workspace holds");
        let rows = setup.menu_rows();
        assert_eq!(
            rows[0],
            (
                "lulu".to_string(),
                "/w/lulu".to_string(),
                Some("main".to_string())
            )
        );
        assert_eq!(rows[1].2, None);
    }
}
