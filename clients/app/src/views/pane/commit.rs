//! The commit dialog (`app.md` §14): a message and the changed files, each
//! checked, over a scrim. Commit runs `git add` and `git commit` on exactly
//! the files checked through the shell backend (`review::commit_command`);
//! the transcript shows it as a `Run` step. The one dialog the design allows
//! beside the platform's own (§12).
//!
//! The message is a plain field. A draft from the aside agent would cost a
//! model call with the diff in it for every dialog opened, so there is none.

use agent::{AgentOp, ShellError};
use gpui_kit::component::input::{Escape, Textarea, TextareaState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Context, Entity, InteractiveElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::actions::{HeldAction, Reviewed};
use super::widgets::{button, ButtonLook};
use super::Tab;
use crate::icons;
use crate::keymap;
use crate::review;
use crate::theme::{mono, tokens, TextRole, Type as _};
use crate::views::composer::popover::{overlay, shell, PanelAnchor};
use crate::views::SessionView;

/// The dialog's width.
const WIDTH: f32 = 520.;

/// The dialog's state.
pub(super) struct Commit {
    pub message: Entity<TextareaState>,
    /// Every changed file, and whether it goes in the commit.
    pub files: Vec<(String, bool)>,
    /// Why the last Commit did not go.
    pub error: Option<String>,
}

impl SessionView {
    /// A held commit commits what the person reviewed: the record is read
    /// again first, and a file the session wrote since drops the commit, which
    /// says so, rather than committing what nobody saw.
    pub(super) fn verify_commit(
        &mut self,
        message: String,
        files: Vec<Reviewed>,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link.clone() else {
            self.notice(
                "Commit dropped: there is no agent to run it".to_string(),
                cx,
            );
            return;
        };
        let Some(session_id) = self.current.clone() else {
            self.notice(
                "Commit dropped: the changes could not be read to check them".to_string(),
                cx,
            );
            return;
        };
        self.pane.changes.set_busy(true);
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::WorkingSet { session_id, reply })
                .await
                .ok()?;
            answer.await.ok()
        });
        cx.spawn(async move |this, cx| {
            let record = asked.await.ok().flatten();
            let _ = this.update(cx, |session_view, cx| {
                session_view.pane.changes.set_busy(false);
                let Some(record) = record else {
                    session_view.notice(
                        "Commit dropped: the changes could not be read to check them".to_string(),
                        cx,
                    );
                    session_view.send_next(cx);
                    return;
                };
                let moved = files.iter().find(|file| !file.holds(&record));
                if let Some(file) = moved {
                    let words = format!(
                        "Commit dropped: {} changed after you asked. Review it and commit again",
                        file.path
                    );
                    session_view.set_changes(record, cx);
                    session_view.notice(words, cx);
                    session_view.send_next(cx);
                } else {
                    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
                    session_view.set_changes(record, cx);
                    session_view.start_commit(&message, &paths, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// `⌘⏎` and Commit N files…: the dialog, with every changed file checked.
    pub(super) fn open_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.changes.rows().is_empty() {
            self.notice("No files changed to commit".to_string(), cx);
            return;
        }
        if self.pane.changes.commit().is_some() {
            return;
        }
        if self.pane_run_blocked() {
            self.notice(self.pane.changes.run_notice().to_string(), cx);
            return;
        }
        // `⌘⏎` is bound in the workspace, so it reaches here with an overlay
        // open: the overlay closes before the dialog takes the keyboard. It
        // stays put when the dialog does not open (the guards above).
        self.close_popover_keeping_focus(cx);
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("Commit message")
        });
        message.update(cx, |state, cx| state.focus(window, cx));
        self.pane.changes.open_commit(message);
        cx.notify();
    }

    /// `⌘⏎`: in the dialog it commits; elsewhere it opens the dialog.
    pub(in crate::views) fn commit_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.changes.commit().is_some() {
            self.submit_commit(cx);
            return;
        }
        self.pane.open = true;
        self.pane.tab = Tab::Changes;
        self.open_commit(window, cx);
    }

    /// Check or uncheck the `n`th file of the dialog.
    pub(super) fn toggle_commit_file(&mut self, n: usize, cx: &mut Context<Self>) {
        self.pane.changes.toggle_commit_file(n);
        cx.notify();
    }

    /// Commit the files checked with the message typed, through the shell
    /// backend: the dialog closes, the transcript shows a `Run` step. During a
    /// model turn the commit is held until the turn ends.
    pub(super) fn submit_commit(&mut self, cx: &mut Context<Self>) {
        let (blocked, why) = (self.pane_run_blocked(), self.pane.changes.run_notice());
        let has_agent = self.link.is_some();
        let Some(commit) = self.pane.changes.commit_mut() else {
            return;
        };
        let message = commit.message.read(cx).value().to_string();
        let paths: Vec<String> = commit
            .files
            .iter()
            .filter(|(_, checked)| *checked)
            .map(|(path, _)| path.clone())
            .collect();
        if message.trim().is_empty() {
            commit.error = Some("Write a commit message".to_string());
            cx.notify();
            return;
        }
        if paths.is_empty() {
            commit.error = Some("Check at least one file".to_string());
            cx.notify();
            return;
        }
        if blocked {
            commit.error = Some(why.to_string());
            cx.notify();
            return;
        }
        if !has_agent {
            commit.error = Some("There is no agent to run it".to_string());
            cx.notify();
            return;
        }
        self.pane.changes.close_commit();
        if self.turn_in_the_way() {
            let files = paths
                .iter()
                .filter_map(|path| {
                    self.pane
                        .changes
                        .rows()
                        .iter()
                        .find(|row| &row.path == path)
                })
                .map(Reviewed::of)
                .collect();
            self.hold(HeldAction::Commit { message, files }, cx);
            return;
        }
        self.start_commit(&message, &paths, cx);
    }

    /// Send the commit of `paths` to the shell backend and show its step.
    fn start_commit(&mut self, message: &str, paths: &[String], cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            cx.notify();
            return;
        };
        let command = review::commit_command(self.folder(), message, paths);
        let shown = review::commit_target(message, paths.len());
        let session_id = self.current.clone().unwrap_or_default();
        let call_id = format!("shell-{}", self.pane.changes.next_run());
        let ask_id = call_id.clone();
        self.pane.changes.set_busy(true);
        self.conversation.window_run(&call_id);
        self.apply_events(vec![review::shell_started(&call_id, &command, &shown)], cx);
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::RunShell {
                    session_id,
                    command,
                    timeout_secs: review::COMMIT_SECONDS,
                    call_id: ask_id,
                    reply,
                })
                .await
                .map_err(|_| ShellError::Denied("the agent stopped".to_string()))?;
            answer
                .await
                .map_err(|_| ShellError::Denied("the agent dropped the reply".to_string()))?
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked
                .await
                .unwrap_or_else(|failed| Err(ShellError::Denied(failed.to_string())));
            let _ = this.update(cx, |session_view, cx| {
                session_view.pane.changes.set_busy(false);
                session_view.apply_events(vec![review::shell_ended(&call_id, outcome)], cx);
            });
            // The commit moved the folder's state (files committed, a commit
            // not pushed): the sidebar reads it again. Told once the session is
            // no longer being updated, which the shell reads; it finds the
            // folder by which session this is.
            let told = this.read_with(cx, |session_view, _| session_view.shell());
            if let Ok(Some(shell)) = told {
                let session = this.entity_id();
                shell.update(cx, |shell, cx| shell.refresh_git_of_session(session, cx));
            }
        })
        .detach();
        cx.notify();
    }
}

/// The dialog over a scrim, while it is open.
pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    let commit = session_view.pane.changes.commit()?;
    let tokens = *tokens(cx);
    let chosen = commit.files.iter().filter(|(_, checked)| *checked).count();
    let title = format!("Commit {chosen} file{}", if chosen == 1 { "" } else { "s" });
    let files = commit
        .files
        .iter()
        .enumerate()
        .map(|(file_index, (path, checked))| {
            let checked = *checked;
            h_flex()
                .id(("commit-file", file_index))
                .test_support()
                .aria_label(path.clone())
                .aria_expanded(checked)
                .items_center()
                .gap(px(10.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(4.))
                .cursor_pointer()
                .code(TextRole::Ui, &tokens, mono(cx))
                .hover(move |row| row.bg(tokens.raised))
                .on_click(cx.listener(move |session_view, _, _, cx| {
                    session_view.toggle_commit_file(file_index, cx);
                }))
                .child(
                    div()
                        .size(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(if checked { tokens.accent } else { tokens.hint })
                        .when(checked, |boxed| boxed.bg(tokens.accent))
                        .when(checked, |boxed| boxed.child(icons::tick(tokens.bg))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if checked { tokens.text } else { tokens.muted })
                        .child(path.clone()),
                )
        });
    let card = shell("commit-dialog", WIDTH, &tokens)
        .test_support()
        // Where `⌘⏎` commits, not the message box's own (`keymap::bind`).
        .key_context(keymap::COMMIT)
        .on_action(cx.listener(|session_view, _: &Escape, window, cx| {
            session_view.close_pane_top(window, cx);
        }))
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(tokens.line)
                .strong()
                .child(title),
        )
        .child(
            v_flex()
                .gap(px(12.))
                .p(px(16.))
                .child(Textarea::new(&commit.message))
                .child(
                    v_flex()
                        .id("commit-files")
                        .test_support()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .children(files),
                )
                .children(commit.error.as_ref().map(|why| {
                    div()
                        .id("commit-error")
                        .test_support()
                        .text_color(tokens.err)
                        .child(why.clone())
                })),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(tokens.line)
                .child(div().flex_1())
                .child(button(
                    "commit-cancel",
                    "Cancel",
                    ButtonLook::Plain,
                    true,
                    &tokens,
                    cx.listener(|session_view, _, window, cx| {
                        session_view.close_pane_top(window, cx);
                    }),
                ))
                .child(button(
                    "commit-go",
                    "Commit",
                    ButtonLook::Primary,
                    chosen > 0,
                    &tokens,
                    cx.listener(|session_view, _, _, cx| session_view.submit_commit(cx)),
                )),
        );
    Some(overlay(
        "commit",
        PanelAnchor::Centre,
        card,
        &tokens,
        window,
        cx.listener(|session_view, _, window, cx| session_view.close_pane_top(window, cx)),
    ))
}
