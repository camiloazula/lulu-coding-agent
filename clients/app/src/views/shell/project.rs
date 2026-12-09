//! The Create project, Edit project and Open project dialog (`app.md`
//! §9.20), and the names of the workspaces (`docs/design/projects.md`).
//!
//! A workspace in the sidebar is a project: its header says the project's
//! name, the folder's for a folder no project has. The dialog edits the
//! user's record of it, a name and folders with the primary first, and saves
//! it through the SDK (`agent::project::set`) and the saver's config writer,
//! as a provider is saved, off the window's thread. A refusal is said under
//! the name, in the SDK's words, and nothing is written. The folders of a
//! session already running were fixed when it started, so when the folders
//! changed the session in front is told they reach new sessions.

use std::path::PathBuf;

use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    MouseDownEvent, ParentElement as _, PathPromptOptions, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use super::{global_of, Shell};
use crate::directory;
use crate::icons::Chrome;
use crate::project_dialog::Draft;
use crate::settings::ProjectSave;
use crate::theme::{mono, space, tokens, Slot, Tokens, Type as _};
use crate::views::popover::{overlay, shell as panel, Place};
use crate::views::sidebar::corner_button;
use crate::views::transcript::pill;

/// The dialog's width.
const WIDTH: f32 = 480.;

/// Said when Open is pressed with no folder chosen.
const NO_FOLDER_TO_OPEN: &str = "Choose a folder to open.";

/// The dialog while it is up.
pub(super) struct Dialog {
    pub draft: Draft,
    /// Which dialog this is: a folder chooser or a save that answers after
    /// its dialog closed (and perhaps another opened) is not this one's.
    generation: u64,
    /// The name field: what is typed, until a save reads it.
    input: Entity<InputState>,
    /// The folder chooser of Add folder… is up.
    choosing: bool,
    /// A save is on its way to the file.
    saving: bool,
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
    /// holding the keyboard. What else is up closes first: one overlay at a
    /// time (§9.12).
    pub fn open_project_dialog(
        &mut self,
        draft: Draft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_overlays(window, cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| {
            state.set_value(draft.name.clone(), window, cx);
            state.select_all(window, cx);
            state.focus(window, cx);
        });
        let events = cx.subscribe_in(&input, window, Self::on_project_name);
        self.project_dialogs += 1;
        self.project = Some(Dialog {
            draft,
            generation: self.project_dialogs,
            input,
            choosing: false,
            saving: false,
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

    /// Whether Open project's dialog is up (`⌘O`).
    #[must_use]
    pub fn opening_project(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|dialog| dialog.draft.opening)
    }

    /// Whether the dialog's name field has the keyboard.
    #[must_use]
    pub fn project_name_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.project
            .as_ref()
            .is_some_and(|dialog| dialog.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Cancel: the dialog goes and nothing is saved.
    pub fn close_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if self.project.take().is_some() {
            self.refocus = true;
            cx.notify();
        }
    }

    /// The dialog that is up, if it is the one of `generation`.
    fn project_of(&mut self, generation: u64) -> Option<&mut Dialog> {
        self.project
            .as_mut()
            .filter(|dialog| dialog.generation == generation)
    }

    /// Add folder…: the platform's chooser, folders only, as Open workspace's.
    /// What it answers goes to the dialog that asked, or nowhere once that
    /// one has closed.
    pub(super) fn choose_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.project.as_mut().filter(|dialog| !dialog.choosing) else {
            return;
        };
        dialog.choosing = true;
        let generation = dialog.generation;
        // The first folder is the one that is opened.
        let prompt = if dialog.draft.folders.is_empty() && dialog.draft.opening {
            "Open"
        } else {
            "Add"
        };
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.chosen_project_folder(generation, path, window, cx);
            });
        })
        .detach();
    }

    /// The chooser of the dialog of `generation` answered `path`: dropped
    /// when that dialog is no longer the one up.
    pub fn chosen_project_folder(
        &mut self,
        generation: u64,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.project_of(generation) else {
            return;
        };
        dialog.choosing = false;
        if let Some(path) = path {
            self.add_project_folder(path, window, cx);
        }
    }

    /// Which dialog is up, for a chooser's answer (`None` with none up).
    #[must_use]
    pub fn project_generation(&self) -> Option<u64> {
        self.project.as_ref().map(|dialog| dialog.generation)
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
    /// saver, off the window's thread ([`crate::settings::Saver::save_project`]),
    /// and [`Self::project_saved`] takes the answer. A scripted window has no
    /// file: the SDK is asked all the same, at once.
    pub fn save_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env.clone();
        let Some(dialog) = self.project.as_mut().filter(|dialog| !dialog.saving) else {
            return;
        };
        dialog.draft.name = dialog.input.read(cx).value().to_string();
        let opens = dialog.draft.opening;
        // Open project with no primary has nothing to open.
        if opens && dialog.draft.folders.is_empty() {
            dialog.draft.error = Some(NO_FOLDER_TO_OPEN.to_string());
            cx.notify();
            return;
        }
        // A folder opened as it is stays an implicit project: nothing is
        // written, the folder is only added to the sidebar.
        if !dialog.draft.writes_record() {
            let primary = dialog.draft.folders[0].clone();
            self.project = None;
            self.refocus = true;
            self.open_workspace(primary, window, cx);
            cx.notify();
            return;
        }
        let (record, generation) = (dialog.draft.record(), dialog.generation);
        let changed = dialog.draft.folders_changed();
        let Some(env) = env else {
            let mut config = agent::Config::default();
            let saved = agent::project::set(&mut config, record.clone())
                .map(|()| config)
                .map_err(ProjectSave::Refused);
            self.project_saved(generation, &record, (changed, opens), saved, window, cx);
            return;
        };
        dialog.saving = true;
        let saver = env.saver.clone();
        let job = env.bridge.run({
            let record = record.clone();
            async move { tokio::task::spawn_blocking(move || saver.save_project(&record)).await }
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = match job.await {
                Ok(Ok(saved)) => saved,
                Ok(Err(failed)) => Err(ProjectSave::NotWritten(failed.to_string())),
                Err(failed) => Err(ProjectSave::NotWritten(failed.to_string())),
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.project_saved(generation, &record, (changed, opens), saved, window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// A save of `record` from the dialog of `generation` answered. Refused,
    /// the dialog says why and stays (or, gone meanwhile, the session in
    /// front says it). Saved, the dialog goes, the workspaces are named
    /// again, the session in front is told the folders reach new sessions
    /// when they `changed`, and a primary not in the sidebar is opened (the
    /// dialog of Open project, `opens`, brings its primary to the front
    /// whether it was in the sidebar or not).
    fn project_saved(
        &mut self,
        generation: u64,
        record: &agent::config::ProjectConfig,
        (changed, opens): (bool, bool),
        saved: Result<agent::Config, ProjectSave>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(why) = saved {
            if let Some(dialog) = self.project_of(generation) {
                dialog.saving = false;
                dialog.draft.refused(&why);
            } else {
                let words: String = why
                    .to_string()
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect();
                self.say(&words, cx);
            }
            cx.notify();
            return;
        }
        if self.project_of(generation).is_some() {
            self.project = None;
            self.refocus = true;
        }
        if self.env.is_some() {
            self.name_groups();
        } else if let Some(primary) = record.folders.first() {
            // A scripted window's names are its own: the saved one is named.
            self.set_project_name(primary, record.name.trim());
            self.set_project_extra(primary, record.folders.len() - 1);
        }
        if changed {
            self.say(&agent::present::project_saved(&record.name), cx);
        }
        if let Some(primary) = record.folders.first() {
            if opens || directory::position(&self.groups, primary).is_none() {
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
            let project = agent::project::Project::find(&global, &group.path);
            group.name = project.name;
            group.extra = project.folders.len().saturating_sub(1);
        }
    }

    /// Name the workspace of `path` `name`; for a scripted window, whose
    /// workspaces no config names.
    pub fn set_project_name(&mut self, path: &std::path::Path, name: &str) {
        self.group_at(path).name = name.to_string();
    }

    /// Say the project of the workspace of `path` has `extra` folders besides
    /// the primary; for a scripted window, as [`Self::set_project_name`].
    pub fn set_project_extra(&mut self, path: &std::path::Path, extra: usize) {
        self.group_at(path).extra = extra;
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
                .strong()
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
                        .child(Input::new(&dialog.input).slot(Slot::Ui, &t)),
                )
                .children(draft.error.as_ref().map(|why| {
                    div()
                        .id("project-error")
                        .test_support()
                        .slot(Slot::Ui, &t)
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
                    h_flex().child(pill("project-add", add_label(draft), false, &t, {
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

/// What the button that picks a folder says: the first folder of Open
/// project is the one to open.
fn add_label(draft: &Draft) -> &'static str {
    if draft.opening && draft.folders.is_empty() {
        "Choose folder…"
    } else {
        "Add folder…"
    }
}

/// A field's label, in `hint`.
fn label(words: &'static str, t: &Tokens) -> impl IntoElement {
    div().slot(Slot::Meta, t).text_color(t.hint).child(words)
}

/// One folder of the list: its path in mono, `primary` after the first and a
/// remove button on each other.
fn folder_row(at: usize, shown: String, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let shell = cx.entity();
    h_flex()
        .id(("project-folder", at))
        .test_support()
        .aria_label(SharedString::from(shown.clone()))
        .h(px(space::control(t.size) + 2.))
        .gap(px(8.))
        .px(px(6.))
        .items_center()
        .child(Chrome::Folder.painted(t.muted))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .code(Slot::Ui, t, mono(cx))
                .child(shown),
        )
        .child(if at == 0 {
            div()
                .id("project-primary")
                .test_support()
                .flex_none()
                .slot(Slot::Meta, t)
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
