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
//!
//! Open project (`⌘O`) is the same dialog in its Open mode and opens alone,
//! with no platform chooser over it: Main folder with Choose…, Other folders
//! with Add folder…, then the name, and Open off until a main folder is
//! chosen. Choose… has the keyboard until then, so `⌘O`, `enter`, a folder
//! picked and `enter` is the quick path.

use std::path::PathBuf;

use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::Focusable as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseDownEvent, ParentElement as _, PathPromptOptions, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window,
};

use super::{global_of, Shell};
use crate::directory;
use crate::icons::Chrome;
use crate::project_dialog::Draft;
use crate::settings::ProjectSave;
use crate::theme::{mono, space, tokens, TextRole, Tokens, Type as _};
use crate::views::popover::{overlay, shell as panel, PanelAnchor};
use crate::views::sidebar::corner_button;
use crate::views::transcript::{pill, pill_off};

/// The dialog's width.
const WIDTH: f32 = 480.;

/// Said when Open is pressed with no folder chosen.
const NO_FOLDER_TO_OPEN: &str = "Choose a folder to open.";

/// Which button asked for the folder chooser that is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pick {
    /// Choose…: the main folder of Open project, the one that is opened.
    Main,
    /// Add folder…: another folder (the primary, for a Create project with
    /// none yet).
    Add,
}

/// The dialog while it is up.
pub(super) struct Dialog {
    pub draft: Draft,
    /// Which dialog this is: a folder chooser or a save that answers after
    /// its dialog closed (and perhaps another opened) is not this one's.
    generation: u64,
    /// The name field: what is typed, until a save reads it.
    input: Entity<InputState>,
    /// The folder chooser of Choose… or Add folder… is up.
    choosing: Option<Pick>,
    /// Choose…, which has the keyboard of an Open project with no folder
    /// yet: `enter` asks for the chooser.
    choose: FocusHandle,
    /// A save is on its way to the file.
    saving: bool,
    _events: Subscription,
}

/// The Create project or Edit project dialog while it is up, and how many were
/// opened.
#[derive(Default)]
pub struct ProjectDialog {
    dialog: Option<Dialog>,
    /// How many project dialogs were opened: the next one's generation.
    opened: u64,
}

impl ProjectDialog {
    /// Whether a dialog is up.
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.dialog.is_some()
    }

    /// Put up the dialog of `draft`, with its name field, its Choose… and the
    /// subscription to its field, as the next generation.
    fn put_up(
        &mut self,
        draft: Draft,
        input: Entity<InputState>,
        choose: FocusHandle,
        events: Subscription,
    ) {
        self.opened += 1;
        self.dialog = Some(Dialog {
            draft,
            generation: self.opened,
            input,
            choosing: None,
            choose,
            saving: false,
            _events: events,
        });
    }

    /// The dialog up, for its drawing.
    const fn dialog(&self) -> Option<&Dialog> {
        self.dialog.as_ref()
    }

    /// The dialog goes; whether one was up.
    pub(super) fn close(&mut self) -> bool {
        self.dialog.take().is_some()
    }

    /// What the dialog holds now, while it is up: a test's window reads it.
    #[must_use]
    pub fn draft(&self, cx: &gpui_kit::App) -> Option<Draft> {
        self.dialog.as_ref().map(|dialog| {
            let mut draft = dialog.draft.clone();
            draft.name = dialog.input.read(cx).value().to_string();
            draft
        })
    }

    /// Whether Open project's dialog is up (`⌘O`).
    #[must_use]
    pub fn opening(&self) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.draft.opening)
    }

    /// Whether the platform's folder chooser of the dialog is up.
    #[must_use]
    pub fn choosing(&self) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.choosing.is_some())
    }

    /// Whether the dialog's Choose… button has the keyboard.
    #[must_use]
    pub fn choose_focused(&self, window: &Window) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.choose.is_focused(window))
    }

    /// Whether the dialog's name field has the keyboard.
    #[must_use]
    pub fn name_focused(&self, window: &Window, cx: &gpui_kit::App) -> bool {
        self.dialog
            .as_ref()
            .is_some_and(|dialog| dialog.input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Which dialog is up, for a chooser's answer (`None` with none up).
    #[must_use]
    pub fn generation(&self) -> Option<u64> {
        self.dialog.as_ref().map(|dialog| dialog.generation)
    }

    /// The dialog that is up, if it is the one of `generation`.
    fn of(&mut self, generation: u64) -> Option<&mut Dialog> {
        self.dialog
            .as_mut()
            .filter(|dialog| dialog.generation == generation)
    }

    /// The remove button of the folder at `at` (never the primary's): whether
    /// a dialog was up to take it.
    fn remove_folder(&mut self, at: usize) -> bool {
        let Some(dialog) = self.dialog.as_mut() else {
            return false;
        };
        dialog.draft.remove(at);
        true
    }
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
        let Some(path) = self.lists.groups.get(group).map(|group| group.path.clone()) else {
            return;
        };
        let draft = Draft::of(&global_of(self.env.as_ref()), &path);
        self.open_project_dialog(draft, window, cx);
    }

    /// Edit project for the session in front: its workspace's; with none in
    /// front, Create project.
    pub fn edit_front_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let group = self.sessions.in_front().map(|slot| slot.group);
        match group {
            Some(group) => self.edit_project(group, window, cx),
            None => self.create_project(window, cx),
        }
    }

    /// Put the dialog up over the window with `draft` in it, the name field
    /// holding the keyboard (Choose…, for an Open project with no folder yet,
    /// which has nothing to name). What else is up closes first: one overlay
    /// at a time (§9.12).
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
        });
        let choose = cx.focus_handle();
        if draft.opening && draft.folders.is_empty() {
            window.focus(&choose, cx);
        } else {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        let events = cx.subscribe_in(&input, window, Self::on_project_name);
        self.project_dialog.put_up(draft, input, choose, events);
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

    /// Cancel: the dialog goes and nothing is saved.
    pub fn close_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = window;
        if self.project_dialog.close() {
            self.keyboard.give_back();
            cx.notify();
        }
    }

    /// Choose… (the main folder of Open project) or Add folder…: the
    /// platform's chooser, folders only. One at a time. What it answers goes
    /// to the dialog that asked, or nowhere once that one has closed.
    pub(super) fn choose_project_folder(
        &mut self,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self
            .project_dialog
            .dialog
            .as_mut()
            .filter(|dialog| dialog.choosing.is_none())
        else {
            return;
        };
        dialog.choosing = Some(pick);
        let generation = dialog.generation;
        // The main folder is the one that is opened.
        let prompt = if pick == Pick::Main { "Open" } else { "Add" };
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
        cx.notify();
    }

    /// The chooser of the dialog of `generation` answered `path`: dropped
    /// when that dialog is no longer the one up. Asked by Choose… it is the
    /// main folder; otherwise a folder added.
    pub fn chosen_project_folder(
        &mut self,
        generation: u64,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self.project_dialog.of(generation) else {
            return;
        };
        let pick = dialog.choosing.take();
        match (path, pick) {
            (Some(path), Some(Pick::Main)) => self.set_main_project_folder(path, window, cx),
            (Some(path), _) => self.add_project_folder(path, window, cx),
            (None, _) => cx.notify(),
        }
    }

    /// A folder chosen with Add folder…: the primary when the list is empty.
    pub fn add_project_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_project_folder(false, folder, window, cx);
    }

    /// The folder chosen with Choose…: the main folder of Open project, the
    /// one that is opened; a second choice replaces it.
    pub fn set_main_project_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.put_project_folder(true, folder, window, cx);
    }

    /// Put `folder` in the dialog (`main`: as Choose… does, else as Add
    /// folder… does), the field taking the name the dialog now has. A first
    /// folder in Open project hands the keyboard to the name, where `enter`
    /// opens.
    fn put_project_folder(
        &mut self,
        main: bool,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let global = global_of(self.env.as_ref());
        let Some(dialog) = self.project_dialog.dialog.as_mut() else {
            return;
        };
        let typed = dialog.input.read(cx).value().to_string();
        dialog.draft.name.clone_from(&typed);
        let first = dialog.draft.folders.is_empty() && dialog.draft.opening;
        if main {
            dialog.draft.choose_main(&global, folder);
        } else {
            dialog.draft.add(&global, folder);
        }
        if first {
            dialog.input.update(cx, |state, cx| {
                state.focus(window, cx);
            });
        }
        if dialog.draft.name != typed {
            // The primary named it: the field says so.
            let name = dialog.draft.name.clone();
            dialog
                .input
                .update(cx, |state, cx| state.set_value(name, window, cx));
            if dialog.draft.opening {
                dialog
                    .input
                    .update(cx, |state, cx| state.select_all(window, cx));
            }
        }
        cx.notify();
    }

    /// The remove button of the folder at `at` (never the primary's).
    pub fn remove_project_folder(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.project_dialog.remove_folder(at) {
            cx.notify();
        }
    }

    /// Create or Save: the record goes to the user's config through the
    /// saver, off the window's thread ([`crate::settings::Saver::save_project`]),
    /// and [`Self::project_saved`] takes the answer. A scripted window has no
    /// file: the SDK is asked all the same, at once.
    pub fn save_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let env = self.env.clone();
        let Some(dialog) = self
            .project_dialog
            .dialog
            .as_mut()
            .filter(|dialog| !dialog.saving)
        else {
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
            self.project_dialog.close();
            self.keyboard.give_back();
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
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            if let Some(dialog) = self.project_dialog.of(generation) {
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
        if self.project_dialog.of(generation).is_some() {
            self.project_dialog.close();
            self.keyboard.give_back();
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
            if opens || directory::position(&self.lists.groups, primary).is_none() {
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
        for group in &mut self.lists.groups {
            let project = agent::project::Project::find(&global, &group.path);
            group.name = project.name;
            group.extra = project.folders.len().saturating_sub(1);
        }
    }

    /// Name the workspace of `path` `name`; for a scripted window, whose
    /// workspaces no config names.
    pub fn set_project_name(&mut self, path: &std::path::Path, name: &str) {
        self.lists.group_at(path, self.env.as_ref()).name = name.to_string();
    }

    /// Say the project of the workspace of `path` has `extra` folders besides
    /// the primary; for a scripted window, as [`Self::set_project_name`].
    pub fn set_project_extra(&mut self, path: &std::path::Path, extra: usize) {
        self.lists.group_at(path, self.env.as_ref()).extra = extra;
    }
}

/// The dialog, centred in the window on the scrim every overlay has; a press
/// on the scrim cancels, as `esc` does.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let dialog = shell.project_dialog.dialog()?;
    let t = *tokens(cx);
    let draft = &dialog.draft;
    let form = if draft.opening {
        open_form(shell, window, &t, cx).into_any_element()
    } else {
        create_form(shell, &t, cx).into_any_element()
    };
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
        .child(form)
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
                .child(if draft.can_confirm() {
                    pill("project-save", draft.confirm(), true, &t, {
                        let shell = cx.entity();
                        move |_, window, app| {
                            shell.update(app, |shell, cx| shell.save_project(window, cx));
                        }
                    })
                    .into_any_element()
                } else {
                    pill_off("project-save", draft.confirm(), true, &t).into_any_element()
                }),
        );
    Some(overlay(
        "project",
        PanelAnchor::Centre,
        card,
        &t,
        window,
        cx.listener(|shell, _: &MouseDownEvent, window, cx| {
            shell.close_project_dialog(window, cx);
        }),
    ))
}

/// The Name field and what a refusal said, under it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn name_field(dialog: &Dialog, t: &Tokens) -> impl IntoElement {
    v_flex()
        .gap(px(8.))
        .child(label("Name", t))
        .child(
            div()
                .id("project-name")
                .test_support()
                .child(Input::new(&dialog.input).slot(TextRole::Ui, t)),
        )
        .children(dialog.draft.error.as_ref().map(|why| {
            div()
                .id("project-error")
                .test_support()
                .slot(TextRole::Ui, t)
                .text_color(t.err)
                .child(SharedString::from(why.clone()))
        }))
}

/// A button that asks for the folder chooser as `pick`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn chooser_button(
    id: &'static str,
    words: &'static str,
    pick: Pick,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let shell = cx.entity();
    pill(id, words, false, t, move |_, window, app| {
        shell.update(app, |shell, cx| {
            shell.choose_project_folder(pick, window, cx);
        });
    })
}

/// Create project and Edit project: the name, then the folders, the first
/// the primary.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn create_form(shell: &Shell, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let Some(dialog) = shell.project_dialog.dialog() else {
        return div().into_any_element();
    };
    let home = shell.clock.home();
    let folders: Vec<_> = dialog
        .draft
        .folders
        .iter()
        .enumerate()
        .map(|(at, folder)| {
            let shown = agent::present::folder(folder, home.as_deref());
            folder_row(at, shown, t, cx)
        })
        .collect();
    v_flex()
        .gap(px(8.))
        .p(px(16.))
        .child(name_field(dialog, t))
        .child(div().h(px(4.)))
        .child(label("Folders", t))
        .child(
            v_flex()
                .id("project-folders")
                .test_support()
                .max_h(px(220.))
                .overflow_y_scroll()
                .children(folders),
        )
        .child(h_flex().child(chooser_button(
            "project-add",
            "Add folder…",
            Pick::Add,
            t,
            cx,
        )))
        .into_any_element()
}

/// Open project: the main folder with Choose… (nothing until it is chosen),
/// the other folders with Add folder… (after it), then the name.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn open_form(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let Some(dialog) = shell.project_dialog.dialog() else {
        return div().into_any_element();
    };
    let home = shell.clock.home();
    let draft = &dialog.draft;
    let chosen = !draft.folders.is_empty();
    let others: Vec<_> = draft
        .folders
        .iter()
        .enumerate()
        .skip(1)
        .map(|(at, folder)| {
            let shown = agent::present::folder(folder, home.as_deref());
            folder_row(at, shown, t, cx)
        })
        .collect();
    let add = if chosen {
        chooser_button("project-add", "Add folder…", Pick::Add, t, cx).into_any_element()
    } else {
        pill_off("project-add", "Add folder…", false, t).into_any_element()
    };
    v_flex()
        .gap(px(8.))
        .p(px(16.))
        .child(label("Main folder", t))
        .child(main_row(dialog, home.as_deref(), window, t, cx))
        .child(div().h(px(4.)))
        .child(label("Other folders", t))
        .child(
            v_flex()
                .id("project-folders")
                .test_support()
                .max_h(px(220.))
                .overflow_y_scroll()
                .children(others),
        )
        .child(h_flex().child(add))
        .child(div().h(px(4.)))
        .child(name_field(dialog, t))
        .into_any_element()
}

/// The main folder of Open project in mono, or what is missing, with the
/// button that chooses it. The button has the keyboard until a folder is
/// chosen: `enter` or space asks for the chooser.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn main_row(
    dialog: &Dialog,
    home: Option<&std::path::Path>,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let chosen = dialog.draft.folders.first();
    let focused = dialog.choose.is_focused(window);
    let (words, shown) = chosen.map_or(("Choose…", None), |folder| {
        ("Change…", Some(agent::present::folder(folder, home)))
    });
    let button = chooser_button("project-choose", words, Pick::Main, t, cx);
    h_flex()
        .id("project-main")
        .test_support()
        .h(px(space::control(t.size) + 6.))
        .gap(px(8.))
        .px(px(6.))
        .items_center()
        .child(Chrome::Folder.painted(t.muted))
        .child(match shown {
            Some(shown) => div()
                .id("project-main-folder")
                .test_support()
                .flex_1()
                .min_w_0()
                .truncate()
                .code(TextRole::Ui, t, mono(cx))
                .child(shown)
                .into_any_element(),
            None => div()
                .id("project-main-empty")
                .test_support()
                .flex_1()
                .slot(TextRole::Ui, t)
                .text_color(t.hint)
                .child("No folder chosen")
                .into_any_element(),
        })
        .child(
            div()
                .id("project-choose-focus")
                .flex_none()
                .rounded(px(7.))
                .p(px(1.))
                .when(focused, |ring| ring.bg(t.accent))
                .track_focus(&dialog.choose)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    if stroke.modifiers.modified() {
                        return;
                    }
                    match stroke.key.as_str() {
                        "enter" | "space" => {
                            shell.choose_project_folder(Pick::Main, window, cx);
                        }
                        // Nothing here is a text field to give `esc` to.
                        "escape" => shell.close_project_dialog(window, cx),
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
                .child(button),
        )
}

/// A field's label, in `hint`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn label(words: &'static str, t: &Tokens) -> impl IntoElement {
    div()
        .slot(TextRole::Meta, t)
        .text_color(t.hint)
        .child(words)
}

/// One folder of the list: its path in mono, `primary` after the first and a
/// remove button on each other.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
                .code(TextRole::Ui, t, mono(cx))
                .child(shown),
        )
        .child(if at == 0 {
            div()
                .id("project-primary")
                .test_support()
                .flex_none()
                .slot(TextRole::Meta, t)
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
