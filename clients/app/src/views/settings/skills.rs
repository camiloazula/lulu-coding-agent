//! Settings › Skills (`app.md` §10): the skills the session in front finds,
//! managed where the other settings are.
//!
//! Under **Project** and **Global**, one switch row per skill, on or off, a
//! global one too: none is locked. Its note says its trust and its folder
//! (`Asks before it loads · .lulu/skills`), then what can be done with it:
//! **Trust** or **Untrust** for a project skill, **Open in editor** and
//! **Reveal** for any, **Remove…** for one in lulu's own folders, which asks
//! on the row first. Under **Folders**, each folder the session lists: a
//! convention's, or one the user added, has a switch with its words (how many
//! skills it holds, `missing`, `none`) as its note, and a folder the user added
//! a **Remove** button, which asks nothing: no file is touched and the folder
//! can be added back; lulu's own and a plugin's show their words alone. Then
//! **Add folder…**, which opens the system's folder chooser (what a chosen
//! folder comes to is `capability_skills::ops::pick`), and **Reload**. Under
//! **Add a skill**, a name, where it goes (lulu's global folder or the
//! workspace's `.lulu/skills`) and **Create skill**, which writes it and opens
//! its `SKILL.md` in the editor. Every change and its words are the skills
//! capability's (`capability_skills::ops::run`, `capability_skills::sheet`),
//! the terminal's and the editor's too; a change is written to the user's
//! config and the agent rebuilt from it, as every page's is.
//!
//! The skills are read once ([`FoundSkills`]) and kept until the page changes them,
//! the session in front changes, or the page is opened again: discovery reads
//! every `SKILL.md`, too much for each draw.

use std::path::PathBuf;
use std::rc::Rc;

use agent::config::Profile;
use capability_skills::ops::{self, Place, Removal, SkillFormNext};
use capability_skills::sheet::{self, Change, Entry, FolderRow, FOLDERS_GROUP};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, IntoElement as _, ParentElement as _, PathPromptOptions,
    Styled as _, Window,
};
use lulu_sdk::capabilities::plugins::session_skill_roots;

use super::kit::{self, ButtonPurpose, Tone};
use super::SettingsSheet;
use crate::platform::{run, Platform};
use crate::theme::Tokens;

/// The page's headings.
pub const PROJECT: &str = "Project";
pub const GLOBAL: &str = "Global";
pub const FOLDERS: &str = FOLDERS_GROUP;
pub const ADD: &str = "Add a skill";
/// The Add folder row, under Folders: its element, its label and words, and
/// its button, which opens the system's folder chooser (folders only, one),
/// its prompt the chooser's own button.
pub const ADD_FOLDER_ID: &str = "skills-add-folder-row";
pub const ADD_FOLDER_LABEL: &str = "Add folder";
pub const ADD_FOLDER_DESCRIPTION: &str = "Choose a folder to read skills from";
pub const ADD_FOLDER_BUTTON_ID: &str = "skills-add-folder";
pub const ADD_FOLDER_BUTTON: &str = "Add folder…";
const CHOOSER_PROMPT: &str = "Add";
/// The new skill's name field: its label, its note, its element and its key
/// among the sheet's fields (`s.` is this page's).
pub const NAME: &str = "Name";
pub const NAME_NOTE: &str = "Lowercase letters, digits and hyphens: the folder is named after it";
pub const NAME_ID: &str = "skill-new-name";
pub const NAME_KEY: &str = "s.new-name";
/// Where a new skill goes: the choices' element and their words.
pub const WHERE_ID: &str = "skill-where";
pub const WHERE: [(&str, &str); 2] = [
    (
        "Global",
        "Lulu's own folder in your home: every project, always trusted",
    ),
    (
        "Project",
        "This project's .lulu/skills: this project only, trusted to what lulu writes",
    ),
];
/// A skill's row, and a folder's.
pub const SKILL_ID: &str = "skill";
pub const FOLDER_ID: &str = "skill-folder";
/// A switchable folder's switch and a removable folder's Remove, by row.
pub const FOLDER_SWITCH_ID: &str = "skill-folder-switch";
pub const FOLDER_REMOVE_ID: &str = "skill-folder-remove";
/// The Reload row, under Folders.
pub const RELOAD_ID: &str = "skills-reload-row";

/// Where the page reads skills: the session in front's profile and folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillsAt {
    pub profile: Profile,
    pub folders: Vec<PathBuf>,
}

/// What the page lists, read at once: the skills `at` finds under a config,
/// project ones first, and the folders it reads them from.
#[derive(Debug, Clone, Default)]
pub struct FoundSkills {
    pub at: SkillsAt,
    pub skills: Vec<Entry>,
    pub folders: Vec<FolderRow>,
}

impl FoundSkills {
    /// Read the skills and folders `at` finds under `config`.
    #[must_use]
    pub fn read(config: &agent::Config, at: SkillsAt) -> Self {
        let plugin_roots = session_skill_roots(config, &at.folders);
        let skills = sheet::entries(config, at.profile, &at.folders, &plugin_roots);
        let folders = sheet::folder_rows(config, at.profile, &at.folders, &plugin_roots, &skills);
        Self {
            at,
            skills,
            folders,
        }
    }
}

/// The page's own state.
#[derive(Debug, Default)]
pub struct SkillsPageState {
    /// The removal being asked on its skill's row: the skill by its folder.
    removing: Option<Removal>,
    /// A new skill goes in the workspace's folder, not lulu's global one.
    project: bool,
    /// What the page lists, as last read.
    found: Rc<FoundSkills>,
    /// What the page lists was read since anything changed it; until then
    /// the next draw reads it again.
    fresh: bool,
    /// The system's folder chooser of Add folder… is up: one at a time.
    choosing: bool,
}

impl SkillsPageState {
    /// Read the skills again before the next draw.
    pub(super) fn forget(&mut self) {
        self.fresh = false;
    }

    /// What the page lists, as last read: what the sheet's search finds.
    pub(super) fn found(&self) -> &FoundSkills {
        &self.found
    }
}

impl SettingsSheet {
    /// Where the session in front reads skills; with none in front, lulu's
    /// global folder and the configured profile's.
    pub(super) fn skills_at(&self, cx: &gpui_kit::App) -> SkillsAt {
        self.backend
            .workspace
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
            .map_or_else(
                || SkillsAt {
                    profile: self.backend.saver.config().profile(),
                    folders: Vec::new(),
                },
                |session_view| session_view.read(cx).skills_at(),
            )
    }

    /// What the page lists: read again when it went stale or the session in
    /// front reads skills elsewhere, else as last read.
    pub(super) fn skills_found(&mut self, cx: &gpui_kit::App) -> Rc<FoundSkills> {
        let at = self.skills_at(cx);
        if !self.skills.fresh || self.skills.found.at != at {
            self.skills.found = Rc::new(FoundSkills::read(&self.backend.saver.config(), at));
            self.skills.fresh = true;
        }
        Rc::clone(&self.skills.found)
    }

    /// Write `changes` and rebuild the agent, saying `words` once it has.
    fn skills_change(&mut self, changes: &[Change], words: String, cx: &mut Context<Self>) {
        self.backend.saver.with_docs(|cfg, global, writer| {
            agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                for change in changes {
                    change.apply(doc);
                }
            });
        });
        self.skills.forget();
        self.status = None;
        self.saved(Some(words), Vec::new(), cx);
    }

    /// Run `/skills <form>` here (the composer, the palette and the page's own
    /// buttons hand it over), through the skills capability's one flow.
    /// Nothing is written while a key is being saved: the check comes before
    /// a skill is written or removed, not after.
    pub fn skills_command(&mut self, command: ops::Command, cx: &mut Context<Self>) {
        if let Some(step) = self.skills_step(command, cx) {
            self.skills_follow(step, cx);
        }
    }

    /// What the capability says `command` comes to here; `None` for the
    /// sheet's own `Open`, and while a key is being saved.
    fn skills_step(
        &mut self,
        command: ops::Command,
        cx: &mut Context<Self>,
    ) -> Option<SkillFormNext> {
        if matches!(command, ops::Command::Open(_)) || self.refuse_while_busy(cx) {
            return None;
        }
        Some(self.skills_with_place(cx, |place| ops::run(command, place)))
    }

    /// Run `read` against where the session in front reads skills.
    fn skills_with_place<R>(&self, cx: &gpui_kit::App, read: impl FnOnce(&Place<'_>) -> R) -> R {
        let (config, at) = (self.backend.saver.config(), self.skills_at(cx));
        let plugin_roots = session_skill_roots(&config, &at.folders);
        read(&Place {
            config: &config,
            profile: at.profile,
            workspace_dirs: &at.folders,
            plugin_roots: &plugin_roots,
        })
    }

    /// The removal asked on a row was answered Remove.
    fn confirm_removal(&mut self, cx: &mut Context<Self>) {
        let Some(removal) = self.skills.removing.take() else {
            return;
        };
        if self.refuse_while_busy(cx) {
            return;
        }
        let step = self.skills_with_place(cx, |place| removal.confirm(place));
        self.skills_follow(step, cx);
    }

    /// Do what the skills capability says comes next: write and reload (and
    /// open a skill just written), ask on the skill's row (brought into
    /// view), or say why nothing was done.
    fn skills_follow(&mut self, step: SkillFormNext, cx: &mut Context<Self>) {
        match step {
            SkillFormNext::Open(_) => {}
            SkillFormNext::Save(saved) => {
                if let Some(skill_md) = &saved.created {
                    self.open_in_editor(skill_md, cx);
                    self.clear_name_of(skill_md, cx);
                }
                self.skills_change(&saved.changes, saved.words, cx);
            }
            SkillFormNext::Ask(removal) => {
                let found = self.skills_found(cx);
                if let Some(row) = found
                    .skills
                    .iter()
                    .position(|entry| entry.skill.dir == removal.dir)
                {
                    self.aim = Some(kit::SearchAim::new((SKILL_ID, row).into()));
                }
                self.skills.removing = Some(removal);
                cx.notify();
            }
            SkillFormNext::Refuse(words) => self.say(Tone::Err, words, cx),
        }
    }

    /// A skill was written from the Name field: empty it. A name typed for
    /// another skill (`/skills new` from the composer) is kept.
    fn clear_name_of(&mut self, skill_md: &std::path::Path, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get_mut(NAME_KEY) else {
            return;
        };
        let typed = field.state.read(cx).value().trim().to_string();
        let written = skill_md.parent().and_then(std::path::Path::file_name);
        if !typed.is_empty() && written.is_some_and(|name| name == typed.as_str()) {
            field.shown = String::new();
            self.force.insert(NAME_KEY.to_string());
        }
    }

    /// Create the skill the Name field names, where the choice says: the
    /// Create button, and `enter` in the field.
    pub(super) fn create_named(&mut self, cx: &mut Context<Self>) {
        let name = self
            .fields
            .get(NAME_KEY)
            .map(|field| field.state.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let project = self.skills.project;
        self.skills_command(ops::Command::New { name, project }, cx);
    }

    /// Add folder…: the system's chooser, folders only, as Open workspace's.
    /// What it answers goes to [`Self::chosen_skills_folder`], or nowhere
    /// once the sheet is gone.
    fn choose_skills_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.skills.choosing || self.refuse_while_busy(cx) {
            return;
        }
        self.skills.choosing = true;
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(CHOOSER_PROMPT.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let _ = this.update_in(cx, |settings, _, cx| {
                settings.chosen_skills_folder(path, cx);
            });
        })
        .detach();
    }

    /// The chooser answered `path` (`None`: it was dismissed): what the
    /// skills capability says the folder comes to (`ops::pick`), done as any
    /// other change is. Nothing is done while a key is being saved.
    pub fn chosen_skills_folder(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.skills.choosing = false;
        let Some(path) = path else {
            return;
        };
        if self.refuse_while_busy(cx) {
            return;
        }
        let step = self.skills_with_place(cx, |place| ops::pick(&path, place));
        self.skills_follow(step, cx);
    }

    /// Whether the chooser of Add folder… is up, for a test.
    #[must_use]
    pub fn choosing_skills_folder(&self) -> bool {
        self.skills.choosing
    }

    /// Open `skill_md` in the editor Settings names, else the platform's
    /// text editor, as a transcript's link does; say so when nothing opens
    /// it.
    fn open_in_editor(&mut self, skill_md: &std::path::Path, cx: &mut Context<Self>) {
        let editor = crate::settings::Editor::current(cx);
        let opened = Platform::current()
            .edit_file(skill_md, editor.as_deref())
            .is_some_and(|launch| run("a skill", &[launch]));
        if !opened {
            self.say(
                Tone::Err,
                format!(
                    "No editor opened {}; name one in Settings › Editor.",
                    skill_md.display()
                ),
                cx,
            );
        }
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn skills_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = self.skills_found(cx);
        let mut body = vec![kit::note(
            "skills-note",
            "Changes apply from the next turn.",
            Tone::Muted,
            t,
        )];
        for (group, (heading, root, empty)) in [
            (
                PROJECT,
                capability_skills::SkillRoot::Project,
                "No project skills in this project.",
            ),
            (
                GLOBAL,
                capability_skills::SkillRoot::Global,
                "No global skills.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            body.push(kit::heading(heading, t).into_any_element());
            let listed: Vec<AnyElement> = found
                .skills
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.skill.root == root)
                .map(|(at, entry)| self.skill_entry(at, entry, t, cx))
                .collect();
            body.push(if listed.is_empty() {
                kit::note(("skills-none", group), empty, Tone::Hint, t)
            } else {
                kit::rows(listed, t)
            });
        }

        body.push(kit::heading(FOLDERS, t).into_any_element());
        let mut folders: Vec<AnyElement> = found
            .folders
            .iter()
            .enumerate()
            .map(|(row, folder)| self.folder_entry(row, folder, t, cx))
            .collect();
        folders.push(kit::row(
            ADD_FOLDER_ID,
            ADD_FOLDER_LABEL,
            kit::button(
                ADD_FOLDER_BUTTON_ID,
                ADD_FOLDER_BUTTON,
                ButtonPurpose::Plain,
                t,
                cx.listener(|settings, _, window, cx| settings.choose_skills_folder(window, cx)),
            ),
            Some(ADD_FOLDER_DESCRIPTION),
            t,
        ));
        folders.push(kit::row(
            RELOAD_ID,
            sheet::RELOAD_LABEL,
            kit::button(
                "skills-reload",
                sheet::RELOAD_LABEL,
                ButtonPurpose::Plain,
                t,
                cx.listener(|settings, _, _, cx| {
                    if !settings.refuse_while_busy(cx) {
                        settings.skills_change(&[], sheet::REFRESHED.to_string(), cx);
                    }
                }),
            ),
            Some(sheet::RELOAD_DESCRIPTION),
            t,
        ));
        body.push(kit::rows(folders, t));

        body.push(kit::heading(ADD, t).into_any_element());
        let name = self.field(NAME_KEY, "", "review-pr", false, window, cx);
        body.push(kit::field(
            NAME_ID,
            NAME,
            kit::input_box(&name, NAME_ID, t),
            Some((NAME_NOTE.to_string(), Tone::Hint)),
            t,
        ));
        for (at, (label, description)) in WHERE.iter().enumerate() {
            let project = at == 1;
            body.push(kit::choice(
                (WHERE_ID, at),
                label,
                description,
                self.skills.project == project,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.skills.project = project;
                    cx.notify();
                }),
            ));
        }
        body.push(
            div()
                .child(kit::button(
                    "skill-create",
                    "Create skill",
                    ButtonPurpose::Primary,
                    t,
                    cx.listener(|settings, _, _, cx| settings.create_named(cx)),
                ))
                .into_any_element(),
        );
        body.push(kit::note("skills-trust-note", sheet::NOTE, Tone::Hint, t));
        kit::page(&self.scroll, "skills", "Skills", body, t)
    }

    /// A folder's row. One with a switch (a convention's, or one the user
    /// added) has it, its words under its name, and a **Remove** beside it
    /// when the user added it: nothing is asked, no file is touched and the
    /// folder can be added back. Lulu's own folders and a plugin's have their
    /// words alone.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn folder_entry(
        &self,
        row: usize,
        folder: &FolderRow,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(key) = folder.key.clone() else {
            let tone = if folder.exists {
                Tone::Muted
            } else {
                Tone::Hint
            };
            return kit::row(
                (FOLDER_ID, row),
                &folder.label,
                kit::note((FOLDER_ID, row + 1000), folder.words(), tone, t),
                None,
                t,
            );
        };
        let switch = {
            let key = key.clone();
            kit::switch(
                (FOLDER_SWITCH_ID, row),
                folder.on,
                &folder.label,
                t,
                SettingsSheet::on_switch(cx, move |settings, on, cx| {
                    settings.skills_command(
                        ops::Command::FolderSwitch {
                            path: key.clone(),
                            on,
                        },
                        cx,
                    );
                }),
            )
        };
        let mut control = h_flex().gap(px(12.)).items_center();
        if folder.removable() {
            control = control.child(kit::button(
                (FOLDER_REMOVE_ID, row),
                "Remove",
                ButtonPurpose::Plain,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.skills_command(ops::Command::FolderRemove(key.clone()), cx);
                }),
            ));
        }
        kit::row(
            (FOLDER_ID, row),
            &folder.label,
            control.child(switch),
            Some(&folder.words()),
            t,
        )
    }

    /// A skill's row, its note with what can be done to it, and the removal's
    /// question under it while one is asked.
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn skill_entry(
        &self,
        at: usize,
        entry: &Entry,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = entry.skill.name.clone();
        let switch = {
            let name = name.clone();
            kit::switch(
                ("skill-switch", at),
                entry.on,
                &entry.skill.name,
                t,
                SettingsSheet::on_switch(cx, move |settings, on, cx| {
                    settings.skills_command(
                        ops::Command::Switch {
                            name: name.clone(),
                            on,
                        },
                        cx,
                    );
                }),
            )
        };
        let row = kit::row(
            (SKILL_ID, at),
            &entry.skill.name,
            switch,
            Some(&entry.skill.description),
            t,
        );
        let mut actions = h_flex()
            .gap(px(8.))
            .flex_wrap()
            .items_center()
            .child(kit::note(
                ("skill-detail", at),
                entry.detail(),
                Tone::Hint,
                t,
            ));
        if entry.can_trust() {
            let trust = !entry.pinned();
            let label = if trust { "Trust" } else { "Untrust" };
            actions = actions.child(kit::button(
                ("skill-trust", at),
                label,
                ButtonPurpose::Plain,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.skills_command(
                        ops::Command::Trust {
                            name: name.clone(),
                            trust,
                        },
                        cx,
                    );
                }),
            ));
        }
        let skill_md = entry.skill_md();
        actions = actions.child(kit::button(
            ("skill-open", at),
            "Open in editor",
            ButtonPurpose::Plain,
            t,
            cx.listener(move |settings, _, _, cx| settings.open_in_editor(&skill_md, cx)),
        ));
        let folder = entry.skill.dir.clone();
        actions = actions.child(kit::button(
            ("skill-reveal", at),
            "Reveal",
            ButtonPurpose::Plain,
            t,
            cx.listener(move |settings, _, _, cx| {
                let shown = run(
                    "the skill's folder",
                    &[Platform::current().show_folder(&folder)],
                );
                if !shown {
                    settings.say(
                        Tone::Err,
                        format!("Could not show {}.", folder.display()),
                        cx,
                    );
                }
            }),
        ));
        if let Ok(removal) = Removal::of(entry) {
            actions = actions.child(kit::button(
                ("skill-remove", at),
                "Remove…",
                ButtonPurpose::Danger,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.skills.removing = Some(removal.clone());
                    cx.notify();
                }),
            ));
        }
        let asked = self
            .skills
            .removing
            .as_ref()
            .filter(|removal| removal.dir == entry.skill.dir);
        let asking = asked.map(|removal| {
            let keep = removal.dir.clone();
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(kit::note(
                    ("skill-asking", at),
                    removal.question.clone(),
                    Tone::Err,
                    t,
                ))
                .child(kit::button(
                    ("skill-remove-yes", at),
                    "Remove",
                    ButtonPurpose::Danger,
                    t,
                    cx.listener(|settings, _, _, cx| settings.confirm_removal(cx)),
                ))
                .child(kit::button(
                    ("skill-remove-keep", at),
                    "Keep",
                    ButtonPurpose::Plain,
                    t,
                    cx.listener(move |settings, _, _, cx| {
                        if settings
                            .skills
                            .removing
                            .as_ref()
                            .is_some_and(|removal| removal.dir == keep)
                        {
                            settings.skills.removing = None;
                            cx.notify();
                        }
                    }),
                ))
        });
        v_flex()
            .gap(px(6.))
            .child(row)
            .child(actions)
            .children(asking)
            .into_any_element()
    }
}
