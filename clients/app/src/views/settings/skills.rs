//! Settings › Skills (`app.md` §10, `app-chrome-proposal.md` §3 and §4): the
//! skills the session in front finds, managed where the other settings are.
//!
//! Under **Project** and **Global**, one switch row per skill, on or off, a
//! global one too: none is locked. Its note says its trust and its folder
//! (`Asks before it loads · .lulu/skills`), then what can be done with it:
//! **Trust** or **Untrust** for a project skill, **Open in editor** and
//! **Reveal** for any, **Remove…** for one in lulu's own folders, which asks
//! on the row first. Under **Folders**, each folder the session's profile
//! reads, with how many skills it holds, and **Reload**. Under **Add a
//! skill**, a name, where it goes (lulu's global folder or the workspace's
//! `.lulu/skills`) and **Create skill**, which writes it and opens its
//! `SKILL.md` in the editor. Every change and its words are the skills
//! capability's (`capability_skills::ops`, `capability_skills::sheet`), the
//! terminal's too; a change is written to the user's config and the agent
//! rebuilt from it, as every page's is.

use std::path::PathBuf;

use agent::config::Profile;
use capability_skills::ops;
use capability_skills::sheet::{self, Change, Entry, FOLDERS_GROUP};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window,
};

use super::kit::{self, Kind, Tone};
use super::SettingsSheet;
use crate::platform::{run, Platform};
use crate::theme::Tokens;

/// The page's headings.
pub const PROJECT: &str = "Project";
pub const GLOBAL: &str = "Global";
pub const FOLDERS: &str = FOLDERS_GROUP;
pub const ADD: &str = "Add a skill";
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
        "This workspace's .lulu/skills: this project only, trusted to what lulu writes",
    ),
];
/// A skill's row, and a folder's.
pub const SKILL_ID: &str = "skill";
pub const FOLDER_ID: &str = "skill-folder";
/// The Reload row, under Folders.
pub const RELOAD_ID: &str = "skills-reload-row";

/// Where the page reads skills: the session in front's profile and folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillsAt {
    pub profile: Profile,
    pub folders: Vec<PathBuf>,
}

/// The skills `at` finds under `config`, project ones first.
#[must_use]
pub fn entries(config: &agent::Config, at: &SkillsAt) -> Vec<Entry> {
    sheet::entries(config, at.profile, &at.folders)
}

/// The page's own state.
#[derive(Debug, Default)]
pub struct State {
    /// The skill whose removal is being asked on its row.
    removing: Option<String>,
    /// A new skill goes in the workspace's folder, not lulu's global one.
    project: bool,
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
                |ws| ws.read(cx).skills_at(),
            )
    }

    /// Write `changes` and rebuild the agent, saying `words` once it has.
    fn skills_change(&mut self, changes: Vec<Change>, words: String, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        self.backend.saver.with_docs(|cfg, global, writer| {
            agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                for change in &changes {
                    change.apply(doc);
                }
            });
        });
        self.status = None;
        self.saved(Some(words), Vec::new(), cx);
    }

    /// An operation's outcome: its changes written, or its refusal said.
    fn skills_outcome(
        &mut self,
        outcome: Result<(Vec<Change>, String), String>,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Ok((changes, words)) => self.skills_change(changes, words, cx),
            Err(words) => self.say(Tone::Err, words, cx),
        }
    }

    /// Run `/skills <form>` here (the composer and the palette hand it over):
    /// a removal asks on the skill's row, the rest act at once.
    pub fn skills_command(&mut self, command: ops::Command, cx: &mut Context<Self>) {
        let found = entries(&self.backend.saver.config(), &self.skills_at(cx));
        let outcome = match command {
            ops::Command::Open(_) => return,
            ops::Command::Usage => Err(ops::USAGE.to_string()),
            ops::Command::Remove(name) => match sheet::find(&found, &name) {
                Some(entry) if entry.removable() => {
                    self.skills.removing = Some(name);
                    cx.notify();
                    return;
                }
                _ => ops::remove(&name, &found).map(|removed| (removed.changes, String::new())),
            },
            ops::Command::New { name, project } => {
                self.create_skill(&name, project, cx);
                return;
            }
            ops::Command::Trust { name, trust } => {
                ops::trust(&name, trust, &found).map(|(change, words)| (vec![change], words))
            }
            ops::Command::Switch { name, on } => {
                ops::switch(&name, on, &found).map(|(change, words)| (vec![change], words))
            }
        };
        self.skills_outcome(outcome, cx);
    }

    /// Write a new skill and open its `SKILL.md` in the editor.
    fn create_skill(&mut self, name: &str, project: bool, cx: &mut Context<Self>) {
        let at = self.skills_at(cx);
        let found = entries(&self.backend.saver.config(), &at);
        match ops::create(name.trim(), project, &at.folders, &found) {
            Ok(created) => {
                open_in_editor(&created.skill_md, cx);
                self.force.insert(NAME_KEY.to_string());
                if let Some(field) = self.fields.get_mut(NAME_KEY) {
                    field.shown = String::new();
                }
                let words = created.words();
                self.skills_change(created.pin.into_iter().collect(), words, cx);
            }
            Err(words) => self.say(Tone::Err, words, cx),
        }
    }

    pub(super) fn skills_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let at = self.skills_at(cx);
        let found = entries(&self.backend.saver.config(), &at);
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
                "No project skills in this workspace.",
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
        let folders: Vec<AnyElement> = sheet::folder_rows(at.profile, &at.folders, &found)
            .into_iter()
            .enumerate()
            .map(|(row, folder)| {
                let tone = if folder.exists {
                    Tone::Muted
                } else {
                    Tone::Hint
                };
                kit::row(
                    (FOLDER_ID, row),
                    &folder.label,
                    kit::note((FOLDER_ID, row + 1000), folder.words(), tone, t),
                    None,
                    t,
                )
            })
            .collect();
        let mut folders = folders;
        folders.push(kit::row(
            RELOAD_ID,
            sheet::RELOAD_LABEL,
            kit::button(
                "skills-reload",
                sheet::RELOAD_LABEL,
                Kind::Plain,
                t,
                cx.listener(|settings, _, _, cx| {
                    settings.skills_change(Vec::new(), sheet::REFRESHED.to_string(), cx);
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
            kit::input_box(&name, NAME_ID),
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
                    Kind::Primary,
                    t,
                    cx.listener(move |settings, _, _, cx| {
                        let name = settings
                            .fields
                            .get(NAME_KEY)
                            .map(|field| field.state.read(cx).value().to_string())
                            .unwrap_or_default();
                        let project = settings.skills.project;
                        settings.create_skill(&name, project, cx);
                    }),
                ))
                .into_any_element(),
        );
        body.push(kit::note("skills-trust-note", sheet::NOTE, Tone::Hint, t));
        kit::page(&self.scroll, "skills", "Skills", body)
    }

    /// A skill's row, its note with what can be done to it, and the removal's
    /// question under it while one is asked.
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
            let name = name.clone();
            actions = actions.child(kit::button(
                ("skill-trust", at),
                label,
                Kind::Plain,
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
            Kind::Plain,
            t,
            move |_, _, cx| open_in_editor(&skill_md, cx),
        ));
        let folder = entry.skill.dir.clone();
        actions = actions.child(kit::button(
            ("skill-reveal", at),
            "Reveal",
            Kind::Plain,
            t,
            move |_, _, _| {
                run(
                    "the skill's folder",
                    &[Platform::current().show_folder(&folder)],
                );
            },
        ));
        if entry.removable() {
            let name = name.clone();
            actions = actions.child(kit::button(
                ("skill-remove", at),
                "Remove…",
                Kind::Danger,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.skills.removing = Some(name.clone());
                    cx.notify();
                }),
            ));
        }
        let asking = (self.skills.removing.as_deref() == Some(name.as_str())).then(|| {
            let (remove, keep) = (name.clone(), name.clone());
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(kit::note(
                    ("skill-asking", at),
                    ops::remove_question(&name),
                    Tone::Err,
                    t,
                ))
                .child(kit::button(
                    ("skill-remove-yes", at),
                    "Remove",
                    Kind::Danger,
                    t,
                    cx.listener(move |settings, _, _, cx| {
                        settings.skills.removing = None;
                        let at = settings.skills_at(cx);
                        let found = entries(&settings.backend.saver.config(), &at);
                        let outcome = ops::remove(&remove, &found).map(|removed| {
                            let words = removed.words();
                            (removed.changes, words)
                        });
                        settings.skills_outcome(outcome, cx);
                    }),
                ))
                .child(kit::button(
                    ("skill-remove-keep", at),
                    "Keep",
                    Kind::Plain,
                    t,
                    cx.listener(move |settings, _, _, cx| {
                        if settings.skills.removing.as_deref() == Some(keep.as_str()) {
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

/// Open `skill_md` in the editor Settings names, else the platform's text
/// editor, as a transcript's link does.
fn open_in_editor(skill_md: &std::path::Path, cx: &gpui_kit::App) {
    let editor = crate::settings::Editor::current(cx);
    if let Some(launch) = Platform::current().edit_file(skill_md, editor.as_deref()) {
        run("a skill", &[launch]);
    }
}
