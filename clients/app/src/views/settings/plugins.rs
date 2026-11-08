//! Settings › Plugins (`app.md` §10, `plugins.md`): the Agent Plugins the
//! session in front finds, managed where the other settings are.
//!
//! Under **Project** and **Global**, one switch row per plugin, on or off. Its
//! note says its state in the skills sheet's words and its folder
//! (`Asks before it loads · .lulu/plugins`), then what can be done with it:
//! **Trust** or **Untrust** for a project plugin, **Reveal** for any,
//! **Remove…** for one in a plugin folder lulu may remove, which asks on the
//! row first. Under the row, every hook the plugin declares with its matcher,
//! `async` mark, timeout and the result of its last check, every entry the
//! loader refused (in `err`), and its skills and servers by count. Under
//! **Actions**, **Reload**. Every row and every change are the plugins
//! capability's (`capability_plugins::sheet`, `capability_plugins::ops::run`),
//! the terminal's and the editor's too; a change is written to the user's
//! config and the agent rebuilt from it, as every page's is.
//!
//! The plugins are read once ([`Found`]) and kept until the page changes
//! them, the session in front changes, or the page is opened again: discovery
//! reads every manifest, too much for each draw.

use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{px, AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _};
use lulu_sdk::capabilities::plugins::ops::{self, Command, Place, Removal, Step};
use lulu_sdk::capabilities::plugins::sheet::{
    self, Entry, ACTIONS_GROUP, GLOBAL_GROUP, PROJECT_GROUP, RELOAD_DESCRIPTION, RELOAD_LABEL,
};
use lulu_sdk::capabilities::plugins::Scope;

use super::kit::{self, Kind, Tone};
use super::skills::SkillsAt;
use super::SettingsSheet;
use crate::platform::{run, Platform};
use crate::theme::Tokens;

/// The page's headings.
pub const PROJECT: &str = PROJECT_GROUP;
pub const GLOBAL: &str = GLOBAL_GROUP;
pub const ACTIONS: &str = ACTIONS_GROUP;
/// A plugin's row.
pub const PLUGIN_ID: &str = "plugin";
/// The Reload row, under Actions.
pub const RELOAD_ROW_ID: &str = "plugins-reload-row";

/// What the page lists, read at once: the plugins `at` finds under a config,
/// global ones first, as the capability lists them.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub at: SkillsAt,
    pub entries: Vec<Entry>,
}

impl Found {
    /// Read the plugins `at` finds under `config`.
    #[must_use]
    pub fn read(config: &agent::Config, at: SkillsAt) -> Self {
        let entries = sheet::entries(config, &at.folders);
        Self { at, entries }
    }
}

/// The page's own state.
#[derive(Debug, Default)]
pub struct State {
    /// The removal being asked on its plugin's row: the plugin by its folder.
    removing: Option<Removal>,
    /// What the page lists, as last read.
    found: Rc<Found>,
    /// What the page lists was read since anything changed it; until then
    /// the next draw reads it again.
    fresh: bool,
}

impl State {
    /// Read the plugins again before the next draw.
    pub(super) fn forget(&mut self) {
        self.fresh = false;
    }

    /// What the page lists, as last read: what the sheet's search finds.
    pub(super) fn found(&self) -> &Found {
        &self.found
    }
}

impl SettingsSheet {
    /// What the page lists: read again when it went stale or the session in
    /// front reads plugins elsewhere, else as last read.
    pub(super) fn plugins_found(&mut self, cx: &gpui_kit::App) -> Rc<Found> {
        let at = self.skills_at(cx);
        if !self.plugins.fresh || self.plugins.found.at != at {
            self.plugins.found = Rc::new(Found::read(&self.backend.saver.config(), at));
            self.plugins.fresh = true;
        }
        Rc::clone(&self.plugins.found)
    }

    /// Run `/plugins <form>` here (the composer, the palette and the page's
    /// own buttons hand it over), through the plugins capability's one flow.
    /// Nothing is written while a key is being saved.
    pub fn plugins_command(&mut self, command: Command, cx: &mut Context<Self>) {
        if matches!(command, Command::Open(_)) || self.refuse_while_busy(cx) {
            return;
        }
        let (config, at) = (self.backend.saver.config(), self.skills_at(cx));
        let step = ops::run(
            command,
            &Place {
                config: &config,
                profile: at.profile,
                workspace_dirs: &at.folders,
                skill_names: Some(capability_skills::skill_names),
            },
        );
        self.plugins_follow(step, cx);
    }

    /// The removal asked on a row was answered Remove.
    fn confirm_plugin_removal(&mut self, cx: &mut Context<Self>) {
        let Some(removal) = self.plugins.removing.take() else {
            return;
        };
        if self.refuse_while_busy(cx) {
            return;
        }
        let (config, at) = (self.backend.saver.config(), self.skills_at(cx));
        let step = removal.confirm(&Place {
            config: &config,
            profile: at.profile,
            workspace_dirs: &at.folders,
            skill_names: Some(capability_skills::skill_names),
        });
        self.plugins_follow(step, cx);
    }

    /// Do what the plugins capability says comes next: write and reload, ask
    /// on the plugin's row (brought into view), or say why nothing was done.
    fn plugins_follow(&mut self, step: Step, cx: &mut Context<Self>) {
        match step {
            Step::Open(_) => {}
            Step::Save(saved) => {
                self.backend.saver.with_docs(|cfg, global, writer| {
                    agent::config_writer::apply_config_change(cfg, global, writer, |doc| {
                        for change in &saved.changes {
                            change.apply(doc);
                        }
                    });
                });
                self.plugins.forget();
                self.skills.forget();
                self.status = None;
                self.saved(Some(saved.words), Vec::new(), cx);
            }
            Step::Ask(removal) => {
                let found = self.plugins_found(cx);
                if let Some(row) = found
                    .entries
                    .iter()
                    .position(|entry| entry.dir == removal.dir)
                {
                    self.aim = Some(kit::Aim::new((PLUGIN_ID, row).into()));
                }
                self.plugins.removing = Some(removal);
                cx.notify();
            }
            Step::Refuse(words) => self.say(Tone::Err, words, cx),
        }
    }

    pub(super) fn plugins_page(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let found = self.plugins_found(cx);
        let mut body = vec![kit::note(
            "plugins-note",
            "Changes apply from the next turn.",
            Tone::Muted,
            t,
        )];
        for (group, (heading, scope, empty)) in [
            (
                PROJECT,
                Scope::Project,
                "No project plugins in this workspace.",
            ),
            (GLOBAL, Scope::Global, "No global plugins."),
        ]
        .into_iter()
        .enumerate()
        {
            body.push(kit::heading(heading, t).into_any_element());
            let listed: Vec<AnyElement> = found
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.scope == scope)
                .map(|(at, entry)| self.plugin_entry(at, entry, t, cx))
                .collect();
            body.push(if listed.is_empty() {
                kit::note(("plugins-none", group), empty, Tone::Hint, t)
            } else {
                kit::rows(listed, t)
            });
        }

        body.push(kit::heading(ACTIONS, t).into_any_element());
        body.push(kit::rows(
            vec![kit::row(
                RELOAD_ROW_ID,
                RELOAD_LABEL,
                kit::button(
                    "plugins-reload",
                    RELOAD_LABEL,
                    Kind::Plain,
                    t,
                    cx.listener(|settings, _, _, cx| {
                        settings.plugins_command(Command::Reload, cx);
                    }),
                ),
                Some(RELOAD_DESCRIPTION),
                t,
            )],
            t,
        ));
        body.push(kit::note("plugins-trust-note", sheet::NOTE, Tone::Hint, t));
        kit::page(&self.scroll, "plugins", "Plugins", body)
    }

    /// A plugin's row, its note with what can be done to it, the lines under
    /// it, and the removal's question while one is asked.
    fn plugin_entry(
        &self,
        at: usize,
        entry: &Entry,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let control = if entry.can_switch {
            let command = entry.clone();
            kit::switch(
                ("plugin-switch", at),
                entry.on,
                &entry.name,
                t,
                SettingsSheet::on_switch(cx, move |settings, on, cx| {
                    settings.plugins_command(command.switch_command(on), cx);
                }),
            )
        } else {
            gpui_kit::div().into_any_element()
        };
        let row = kit::row(
            (PLUGIN_ID, at),
            &entry.name,
            control,
            (!entry.description.is_empty() && entry.can_switch).then_some(&entry.description[..]),
            t,
        );
        let mut actions = h_flex()
            .gap(px(8.))
            .flex_wrap()
            .items_center()
            .child(kit::note(
                ("plugin-detail", at),
                entry.detail.clone(),
                Tone::Hint,
                t,
            ));
        if let Some(command) = entry.trust_toggle() {
            actions = actions.child(kit::button(
                ("plugin-trust", at),
                entry.trust_label(),
                Kind::Plain,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_command(command.clone(), cx);
                }),
            ));
        }
        let folder = entry.dir.clone();
        actions = actions.child(kit::button(
            ("plugin-reveal", at),
            "Reveal",
            Kind::Plain,
            t,
            cx.listener(move |settings, _, _, cx| {
                let shown = run(
                    "the plugin's folder",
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
        if let Some(command) = entry.remove_command() {
            actions = actions.child(kit::button(
                ("plugin-remove", at),
                "Remove…",
                Kind::Danger,
                t,
                cx.listener(move |settings, _, _, cx| {
                    settings.plugins_command(command.clone(), cx);
                }),
            ));
        }

        // The hooks, the refused entries and the parts, one line each.
        let mut lines = v_flex().gap(px(2.));
        for (k, hook) in entry.hooks.iter().enumerate() {
            lines = lines.child(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + k),
                hook.words(),
                if hook.check.failed() {
                    Tone::Err
                } else {
                    Tone::Muted
                },
                t,
            ));
        }
        for (k, refused) in entry.refused.iter().enumerate() {
            lines = lines.child(kit::note(
                (PLUGIN_HOOK_ID, at * 100 + 50 + k),
                refused.words(),
                Tone::Err,
                t,
            ));
        }
        for (k, line) in entry.server_lines.iter().enumerate() {
            lines = lines.child(kit::note(
                ("plugin-server", at * 100 + k),
                format!("runs {line}"),
                Tone::Muted,
                t,
            ));
        }
        let parts = entry.parts_words();
        if !parts.is_empty() {
            lines = lines.child(kit::note(("plugin-parts", at), parts, Tone::Muted, t));
        }
        for (k, note) in entry.notes.iter().enumerate() {
            lines = lines.child(kit::note(
                ("plugin-finding", at * 100 + k),
                note.clone(),
                Tone::Muted,
                t,
            ));
        }

        let asked = self
            .plugins
            .removing
            .as_ref()
            .filter(|removal| removal.dir == entry.dir);
        let asking = asked.map(|removal| {
            let keep = removal.dir.clone();
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(kit::note(
                    ("plugin-asking", at),
                    removal.question.clone(),
                    Tone::Err,
                    t,
                ))
                .child(kit::button(
                    ("plugin-remove-yes", at),
                    "Remove",
                    Kind::Danger,
                    t,
                    cx.listener(|settings, _, _, cx| settings.confirm_plugin_removal(cx)),
                ))
                .child(kit::button(
                    ("plugin-remove-keep", at),
                    "Keep",
                    Kind::Plain,
                    t,
                    cx.listener(move |settings, _, _, cx| {
                        if settings
                            .plugins
                            .removing
                            .as_ref()
                            .is_some_and(|removal| removal.dir == keep)
                        {
                            settings.plugins.removing = None;
                            cx.notify();
                        }
                    }),
                ))
        });
        v_flex()
            .gap(px(6.))
            .child(row)
            .child(actions)
            .child(lines)
            .children(asking)
            .into_any_element()
    }
}

/// A hook line, a refused entry or a loader finding under a plugin's row.
const PLUGIN_HOOK_ID: &str = "plugin-hook";
