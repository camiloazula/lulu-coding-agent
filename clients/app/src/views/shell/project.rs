//! The Create project and Edit project dialog (`app.md` §9.20), and the
//! names of the workspaces (`docs/design/projects.md`).
//!
//! A workspace in the sidebar is a project: its header says the project's
//! name, the folder's for a folder no project has. The dialog edits the
//! user's record of it, a name and folders with the primary first, and saves
//! it through the SDK (`agent::project::set`) and the saver's config writer,
//! as a provider is saved. A refusal is said under the name, in the SDK's
//! words, and nothing is written. The folders of a session already running
//! were fixed when it started, so the session in front is told the sources
//! reach new sessions.

use std::path::PathBuf;

use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseDownEvent, ParentElement as _, PathPromptOptions, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use super::{global_of, Shell};
use crate::directory;
use crate::icons::Chrome;
use crate::project_dialog::Draft;
use crate::theme::{mono, tokens, Tokens};
use crate::views::popover::{overlay, shell as panel, Place};
use crate::views::sidebar::corner_button;
use crate::views::transcript::pill;

/// The dialog's width.
const WIDTH: f32 = 480.;

/// The dialog while it is up.
pub(super) struct Dialog {
    pub draft: Draft,
    /// The name field: what is typed, until a save reads it.
    input: Entity<InputState>,
    /// The folder chooser of Add folder… is up.
    choosing: bool,
    _events: Subscription,
}

impl Shell {
    /// Create project: the dialog with nothing in it, Add folder… picks the
    /// primary first.
    pub fn create_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_project_dialog(Draft::default(), window, cx);
    }

    /// Edit project… on the header of the workspace at `group`: its record,
    /// or a new one with its folder as the primary.
    pub fn edit_project(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.groups.get(group).map(|group| group.path.clone()) else {
            return;
        };
        let draft = Draft::of(&global_of(self.env.as_ref()), &path);
        self.open_project_dialog(draft, window, cx);
    }

    /// Edit project for the session in front: its workspace's; with none in
    /// front, Create project.
    pub fn edit_front_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let group = self.open.get(self.front).map(|slot| slot.group);
        match group {
            Some(group) => self.edit_project(group, window, cx),
            None => self.create_project(window, cx),
        }
    }

    /// Put the dialog up over the window with `draft` in it, the name field
    /// holding the keyboard.
    pub fn open_project_dialog(
        &mut self,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(draft.name.clone(), window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(&input, window, Self::on_project_name);
        self.project = Some(Dialog {
            draft,
            input,
            choosing: false,
            _events: events,
        });
        cx.notify();
    }

    fn on_project_name(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::PressEnter { .. }) {
            self.save_project(window, cx);
        }
    }

    /// What the dialog holds now, while it is up: a test's window reads it.
    #[must_use]
    pub fn project_draft(&self, cx: &gpui_kit::App) -> Option<Draft> {
        self.project.as_ref().map(|dialog| {
            let mut draft = dialog.draft.clone();
            draft.name = dialog.input.read(cx).value().to_string();
            draft
        })
    }

    /// Cancel: the dialog goes and nothing is saved.
    pub fn close_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if self.project.take().is_some() {
            self.refocus = true;
            cx.notify();
        }
    }

    /// Add folder…: the platform's chooser, folders only, as Open workspace's.
    fn choose_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.project.as_mut().filter(|dialog| !dialog.choosing) else {
            return;
        };
        dialog.choosing = true;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                if let Some(dialog) = shell.project.as_mut() {
                    dialog.choosing = false;
                }
                if let Some(path) = path {
                    shell.add_project_folder(path, window, cx);
                }
            });
        })
        .detach();
    }

    /// A folder chosen with Add folder…: the primary when the list is empty.
    pub fn add_project_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let global = global_of(self.env.as_ref());
        let Some(dialog) = self.project.as_mut() else {
            return;
        };
        let typed = dialog.input.read(cx).value().to_string();
        dialog.draft.name.clone_from(&typed);
        dialog.draft.add(&global, folder);
        if dialog.draft.name != typed {
            // The primary named it: the field says so.
            let name = dialog.draft.name.clone();
            dialog
                .input
                .update(cx, |state, cx| state.set_value(name, window, cx));
        }
        cx.notify();
    }

    /// The remove button of the folder at `at` (never the primary's).
    pub fn remove_project_folder(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(dialog) = self.project.as_mut() {
            dialog.draft.remove(at);
            cx.notify();
        }
    }

    /// Create or Save: the record goes to the user's config through the
    /// writer, the workspace is named again, and the session in front is
    /// told the sources reach new sessions; a primary not in the sidebar is
    /// opened as a workspace. A refusal is said in the dialog, which stays.
    pub fn save_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.project.as_mut() else {
            return;
        };
        dialog.draft.name = dialog.input.read(cx).value().to_string();
        let record = dialog.draft.record();
        let saved = if let Some(env) = &self.env {
            env.saver.save_project(&record).map(|()| env.saver.global())
        } else {
            // A scripted window has no file: the SDK is asked all the same,
            // and its answer names the workspace.
            let mut config = agent::Config::default();
            agent::project::set(&mut config, record.clone()).map(|()| config)
        };
        let global = match saved {
            Ok(global) => global,
            Err(refused) => {
                dialog.draft.refused(&refused);
                cx.notify();
                return;
            }
        };
        self.project = None;
        self.refocus = true;
        if let Some(env) = self.env.clone() {
            let saver = env.saver.clone();
            let flushed = env
                .bridge
                .run(async move { tokio::task::spawn_blocking(move || saver.flush()).await });
            cx.spawn(async move |this, cx| {
                let why = match flushed.await {
                    Ok(Ok(Ok(()))) => return,
                    Ok(Ok(Err(why))) => why,
                    Ok(Err(failed)) => failed.to_string(),
                    Err(failed) => failed.to_string(),
                };
                let _ = this.update(cx, |shell, cx| {
                    shell.say(&format!("Could not save the config: {why}"), cx);
                });
            })
            .detach();
        }
        // The workspace is named again: every one from the user's config, or
        // in a scripted window the one the record is.
        for group in &mut self.groups {
            let project = agent::project::Project::find(&global, &group.path);
            if project.defined || self.env.is_some() {
                group.name = project.name;
            }
        }
        let words: String = agent::present::project_saved(&record.name)
            .chars()
            .filter(|c| !c.is_control())
            .collect();
        self.say(&words, cx);
        if let Some(primary) = record.folders.first() {
            if directory::position(&self.groups, primary).is_none() {
                self.open_workspace(primary.clone(), window, cx);
            }
        }
        self.keep_soon(cx);
        cx.notify();
    }

    /// Name each workspace after its project, as the user's config has it
    /// now: a saved project renames its workspace. A scripted window keeps
    /// the names it was given.
    pub(super) fn name_groups(&mut self) {
        let Some(env) = &self.env else {
            return;
        };
        let global = env.saver.global();
        for group in &mut self.groups {
            group.name = directory::project_name(&global, &group.path);
        }
    }

    /// Name the workspace of `path` `name`; for a scripted window, whose
    /// workspaces no config names.
    pub fn set_project_name(&mut self, path: &std::path::Path, name: &str) {
        self.group_at(path).name = name.to_string();
    }
}

/// The dialog, centred in the window on the scrim every overlay has; a press
/// on the scrim cancels, as `esc` does.
pub(super) fn render(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let dialog = shell.project.as_ref()?;
    let t = *tokens(cx);
    let home = shell.clock.home();
    let draft = &dialog.draft;
    let folders: Vec<_> = draft
        .folders
        .iter()
        .enumerate()
        .map(|(at, folder)| {
            let shown = agent::present::folder(folder, home.as_deref());
            folder_row(at, shown, &t, cx)
        })
        .collect();
    let card = panel("project-dialog", WIDTH, &t)
        .test_support()
        .on_action(cx.listener(|shell, _: &Escape, window, cx| {
            shell.close_project_dialog(window, cx);
        }))
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(t.line)
                .font_weight(FontWeight::SEMIBOLD)
                .child(draft.title()),
        )
        .child(
            v_flex()
                .gap(px(8.))
                .p(px(16.))
                .child(label("Name", &t))
                .child(
                    div()
                        .id("project-name")
                        .test_support()
                        .child(Input::new(&dialog.input).text_size(px(13.))),
                )
                .children(draft.error.as_ref().map(|why| {
                    div()
                        .id("project-error")
                        .test_support()
                        .text_size(px(12.5))
                        .text_color(t.err)
                        .child(SharedString::from(why.clone()))
                }))
                .child(div().h(px(4.)))
                .child(label("Folders", &t))
                .child(
                    v_flex()
                        .id("project-folders")
                        .test_support()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .children(folders),
                )
                .child(
                    h_flex().child(pill("project-add", "Add folder…", false, &t, {
                        let shell = cx.entity();
                        move |_, window, app| {
                            shell.update(app, |shell, cx| shell.choose_project_folder(window, cx));
                        }
                    })),
                ),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .border_t_1()
                .border_color(t.line)
                .child(div().flex_1())
                .child(pill("project-cancel", "Cancel", false, &t, {
                    let shell = cx.entity();
                    move |_, window, app| {
                        shell.update(app, |shell, cx| shell.close_project_dialog(window, cx));
                    }
                }))
                .child(pill("project-save", draft.confirm(), true, &t, {
                    let shell = cx.entity();
                    move |_, window, app| {
                        shell.update(app, |shell, cx| shell.save_project(window, cx));
                    }
                })),
        );
    Some(overlay(
        "project",
        Place::Centre,
        card,
        &t,
        window,
        cx.listener(|shell, _: &MouseDownEvent, window, cx| {
            shell.close_project_dialog(window, cx);
        }),
    ))
}

/// A field's label, in `hint`.
fn label(words: &'static str, t: &Tokens) -> impl IntoElement {
    div().text_size(px(12.)).text_color(t.hint).child(words)
}

/// One folder of the list: its path in mono, `primary` after the first and a
/// remove button on each other.
fn folder_row(at: usize, shown: String, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let shell = cx.entity();
    h_flex()
        .id(("project-folder", at))
        .test_support()
        .aria_label(SharedString::from(shown.clone()))
        .h(px(30.))
        .gap(px(8.))
        .px(px(6.))
        .items_center()
        .child(Chrome::Folder.painted(t.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(mono(cx))
                .text_size(px(12.5))
                .child(shown),
        )
        .child(if at == 0 {
            div()
                .id("project-primary")
                .test_support()
                .flex_none()
                .text_size(px(11.))
                .text_color(t.hint)
                .child("primary")
                .into_any_element()
        } else {
            corner_button(
                "project-remove",
                Chrome::Remove.icon(),
                "Remove folder",
                "Remove folder".to_string(),
                t,
                move |_, _, app| {
                    shell.update(app, |shell, cx| shell.remove_project_folder(at, cx));
                },
            )
            .into_any_element()
        })
}
