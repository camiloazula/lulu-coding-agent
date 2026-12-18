//! What one frame of Settings › Skills shows: the skills and folders found,
//! and the Name box of Add a skill; and the page drawn from them.

use std::rc::Rc;

use capability_skills::sheet;
use gpui_kit::component::input::InputState;
use gpui_kit::{div, AnyElement, Context, Entity, IntoElement as _, ParentElement as _, Window};

use super::{
    FoundSkills, ADD, ADD_FOLDER_BUTTON, ADD_FOLDER_BUTTON_ID, ADD_FOLDER_DESCRIPTION,
    ADD_FOLDER_ID, ADD_FOLDER_LABEL, FOLDERS, GLOBAL, NAME, NAME_BOX, NAME_ID, NAME_NOTE, PROJECT,
    RELOAD_ID, WHERE, WHERE_ID,
};
use crate::theme::Tokens;
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::SettingsSheet;

/// What one frame of the Skills page shows.
pub(in crate::views::settings) struct SkillsShown {
    found: Rc<FoundSkills>,
    name: Entity<InputState>,
}

impl SkillsShown {
    /// What the page shows now: what was found (read again if it went
    /// stale), and the Name box.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let found = settings.skills_found(cx);
        let name = settings.field(NAME_BOX, window, cx);
        Self { found, name }
    }

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let found = &self.found;
        let mut body = vec![kit::note(
            "skills-note",
            "Changes apply from the next turn.",
            Tone::Muted,
            tokens,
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
            body.push(kit::heading(heading, tokens).into_any_element());
            let listed: Vec<AnyElement> = found
                .skills
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.skill.root == root)
                .map(|(at, entry)| settings.skill_entry(at, entry, tokens, cx))
                .collect();
            body.push(if listed.is_empty() {
                kit::note(("skills-none", group), empty, Tone::Hint, tokens)
            } else {
                kit::rows(listed, tokens)
            });
        }

        body.push(kit::heading(FOLDERS, tokens).into_any_element());
        let mut folders: Vec<AnyElement> = found
            .folders
            .iter()
            .enumerate()
            .map(|(row, folder)| settings.folder_entry(row, folder, tokens, cx))
            .collect();
        folders.push(kit::row(
            ADD_FOLDER_ID,
            ADD_FOLDER_LABEL,
            kit::button(
                ADD_FOLDER_BUTTON_ID,
                ADD_FOLDER_BUTTON,
                ButtonPurpose::Plain,
                tokens,
                cx.listener(|settings, _, window, cx| settings.choose_skills_folder(window, cx)),
            ),
            Some(ADD_FOLDER_DESCRIPTION),
            tokens,
        ));
        folders.push(kit::row(
            RELOAD_ID,
            sheet::RELOAD_LABEL,
            kit::button(
                "skills-reload",
                sheet::RELOAD_LABEL,
                ButtonPurpose::Plain,
                tokens,
                cx.listener(|settings, _, _, cx| {
                    if !settings.refuse_while_busy(cx) {
                        settings.skills_change(&[], sheet::REFRESHED.to_string(), cx);
                    }
                }),
            ),
            Some(sheet::RELOAD_DESCRIPTION),
            tokens,
        ));
        body.push(kit::rows(folders, tokens));

        body.push(kit::heading(ADD, tokens).into_any_element());
        body.push(kit::field(
            NAME_ID,
            NAME,
            kit::input_box(&self.name, NAME_ID, tokens),
            Some((NAME_NOTE.to_string(), Tone::Hint)),
            tokens,
        ));
        for (at, (label, description)) in WHERE.iter().enumerate() {
            let project = at == 1;
            body.push(kit::choice(
                (WHERE_ID, at),
                label,
                description,
                settings.skills.project == project,
                tokens,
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
                    tokens,
                    cx.listener(|settings, _, _, cx| settings.create_named(cx)),
                ))
                .into_any_element(),
        );
        body.push(kit::note(
            "skills-trust-note",
            sheet::NOTE,
            Tone::Hint,
            tokens,
        ));
        kit::page(&settings.scroll, "skills", "Skills", body, tokens)
    }
}
