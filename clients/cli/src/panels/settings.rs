//! The settings sheet (§10 `/settings`, [`tabs`]) and its simplest pages
//! (§9.12): the permission mode, the reasoning effort, the profile and the
//! logs. Each builds its rows and answers the sheet's events; the sheet
//! draws them and takes the keys.
//!
//! The mode, effort and profile apply to the session (`enter`), and
//! `ctrl+s` also saves the focused one as the default. The App applies
//! either through the one path that asks the agent, as the typed command
//! does; a sheet never touches that state itself. The logs are saved to the
//! config at once and applied live.

use std::sync::Arc;

use agent::config::{Config, Profile};
use capability_permission::Mode;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use agent::config_writer::ConfigWriter;

mod tabs;

#[cfg(test)]
pub(crate) use tabs::Page;
pub(crate) use tabs::{every_row, SettingsContext, SettingsSheet, SettingsTab};

/// The one-line blurb for a mode (presentation copy only: spelling and order
/// stay owned by the enum). An exhaustive match, so a new mode without a
/// blurb is a compile error rather than a row that never renders.
pub(crate) fn mode_blurb(mode: Mode) -> &'static str {
    match mode {
        Mode::Default => "Confirm every file write/edit and shell command before it runs.",
        Mode::Auto => "A model screens each write/shell call: routine runs, risky asks.",
        Mode::Bypass => "Skip all permission checks. Exercise caution.",
    }
}

/// `/permissions`: the session's permission mode.
#[derive(Debug)]
pub(crate) struct PermissionsSheet {
    sheet: Sheet,
}

impl PermissionsSheet {
    pub(crate) fn new(current: Mode) -> Self {
        let rows = Mode::ALL
            .iter()
            .map(|mode| {
                Row::choice(mode.as_str(), mode.as_str(), *mode == current)
                    .describe(mode_blurb(*mode))
            })
            .collect();
        Self {
            sheet: Sheet::new("Permissions", Scope::Session, rows)
                .saving_default()
                .with_note("shift+tab in the input cycles the mode"),
        }
    }
}

impl SheetOwner for PermissionsSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        let (id, save) = match event {
            SheetEvent::Choose(id) => (id, false),
            SheetEvent::SaveDefault(id) => (id, true),
            SheetEvent::Close => return PanelAction::Close,
            _ => return PanelAction::None,
        };
        Mode::parse(&id).map_or(PanelAction::None, |mode| PanelAction::SetPermissionMode {
            mode,
            save,
        })
    }
}

/// The group heading of the thinking rows.
const THINKING_GROUP: &str = "Thinking";

/// The group heading of the effort levels.
const EFFORT_GROUP: &str = "Effort";

/// What a thinking row's id starts with (`thinking:on`), so it cannot be
/// taken for an effort level.
const THINKING_ID: &str = "thinking:";

/// `/effort` and `/thinking`: the session's reasoning for the active model's
/// provider, in two groups: **Thinking**, `on` or `off` (only where the
/// engine has an independent switch, else a locked row says so), and
/// **Effort**, that provider's own levels, kept while thinking is off. The
/// sheet shows only what is valid for the current model.
#[derive(Debug)]
pub(crate) struct EffortSheet {
    sheet: Sheet,
}

impl EffortSheet {
    pub(crate) fn new(levels: &[&'static str], current: &str) -> Self {
        let rows = levels
            .iter()
            .map(|level| Row::choice(level, level, *level == current).in_group(EFFORT_GROUP))
            .collect();
        let mut sheet = Sheet::new("Effort", Scope::Session, rows)
            .saving_default()
            .with_note(
                "Thinking turns reasoning on or off; effort is how much it reasons, kept \
                 while thinking is off.",
            );
        // The levels are a provider's: without a model there are none.
        sheet.set_empty("no model yet: choose one on the Model tab", false);
        Self { sheet }
    }

    /// This sheet for a model with no effort to offer: a locked row saying why
    /// (`reason.row()`: its engine takes none, or lulu cannot tell which levels
    /// it takes) in place of the levels, so a model is known and the thinking
    /// rows still show. A no-op where there is a reason none.
    pub(crate) fn lacking_effort(mut self, reason: Option<agent::EffortUnavailable>) -> Self {
        if let Some(reason) = reason {
            self.sheet.set_rows(vec![Row::locked("effort", "effort")
                .describe(reason.row())
                .in_group(EFFORT_GROUP)]);
        }
        self
    }

    /// This sheet with its thinking rows: `on` and `off` where the engine has
    /// an independent switch (`state` is the session's, `on` or `off`), a
    /// locked row saying so where it has none (`None`). Without effort
    /// levels there is no model, and nothing is added.
    pub(crate) fn with_thinking(mut self, state: Option<&str>) -> Self {
        if self.sheet.rows().is_empty() {
            return self;
        }
        let mut rows: Vec<Row> = match state {
            Some(state) => ["on", "off"]
                .into_iter()
                .map(|value| {
                    Row::choice(&format!("{THINKING_ID}{value}"), value, value == state)
                        .in_group(THINKING_GROUP)
                })
                .collect(),
            None => vec![Row::locked("thinking", "thinking")
                .describe("this engine has no independent switch")
                .in_group(THINKING_GROUP)],
        };
        rows.extend(self.sheet.rows().iter().cloned());
        self.sheet.set_rows(rows);
        self
    }
}

impl SheetOwner for EffortSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        let (id, save) = match event {
            SheetEvent::Choose(id) => (id, false),
            SheetEvent::SaveDefault(id) => (id, true),
            SheetEvent::Close => return PanelAction::Close,
            _ => return PanelAction::None,
        };
        match id.strip_prefix(THINKING_ID) {
            Some(state) => PanelAction::SetThinking {
                state: state.to_string(),
                save,
            },
            None => PanelAction::SetEffort { level: id, save },
        }
    }
}

/// `/profile`: the session's agent convention profile.
#[derive(Debug)]
pub(crate) struct ProfileSheet {
    sheet: Sheet,
}

/// What the Settings sheet says a profile reads: its guide and skill folders, or
/// that it reads neither (`off`). Pinned by `reads_detail_says_what_off_reads`.
fn reads_detail(profile: Profile) -> String {
    if profile.instruction_files().is_empty() && profile.skill_roots().is_empty() {
        return "Reads no guide and no skills".to_string();
    }
    format!(
        "Reads {} and the skills in {}",
        profile.instruction_files().join(", "),
        profile.skill_roots().join(", ")
    )
}

impl ProfileSheet {
    pub(crate) fn new(active: Profile) -> Self {
        let rows = Profile::ALL
            .iter()
            .map(|profile| {
                Row::choice(profile.as_str(), profile.as_str(), *profile == active)
                    .describe(profile.description())
                    .detail(&reads_detail(*profile))
            })
            .collect();
        Self {
            sheet: Sheet::new("Profile", Scope::Session, rows).saving_default(),
        }
    }
}

impl SheetOwner for ProfileSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        let (id, save) = match event {
            SheetEvent::Choose(id) => (id, false),
            SheetEvent::SaveDefault(id) => (id, true),
            SheetEvent::Close => return PanelAction::Close,
            _ => return PanelAction::None,
        };
        Profile::parse(&id).map_or(PanelAction::None, |profile| PanelAction::SetProfile {
            profile,
            save,
        })
    }
}

/// Tracing levels offered, least to most verbose.
const LEVELS: &[(&str, &str)] = &[
    ("off", "No logging."),
    ("error", "Errors only."),
    ("warn", "Warnings and errors."),
    ("info", "Normal operational detail. Default."),
    ("debug", "Verbose: span open/close, internals."),
    ("trace", "Everything. Very noisy."),
];

/// The logging switch's row id; `/logger` opens on it.
pub(crate) const LOGGING: &str = "logging";

/// Settings › Logs (`/logger`, `/telemetry`): the daily-rotating file
/// logger, then span export ([`super::telemetry`]). Changes are saved to the
/// global config and applied live (`agent::telemetry::apply_logger`), no
/// restart needed.
#[derive(Debug)]
pub(crate) struct LogsSheet {
    sheet: Sheet,
}

impl LogsSheet {
    pub(crate) fn new(cfg: &Config) -> Self {
        let mut sheet = Sheet::new("Logs", Scope::Saved, Self::rows(cfg))
            .with_note("Changes apply at once, with no restart.");
        // Open on the switch, not on the chosen level.
        sheet.set_focus(LOGGING);
        Self { sheet }
    }

    fn rows(cfg: &Config) -> Vec<Row> {
        let level = cfg.logger.level();
        std::iter::once(
            Row::toggle(LOGGING, "Logging", cfg.logger.enabled()).describe(&format!(
                "Daily log files in {}/logs",
                crate::format::lulu_home_label()
            )),
        )
        .chain(LEVELS.iter().map(|(name, description)| {
            Row::choice(name, name, *name == level)
                .describe(description)
                .in_group("Level")
        }))
        .chain(super::telemetry::rows(cfg))
        .collect()
    }
}

impl SheetOwner for LogsSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        self.sheet.set_rows(Self::rows(cfg));
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if super::telemetry::answer(&event, cfg, global_cfg, writer) {
            self.sheet.set_rows(Self::rows(cfg));
            return PanelAction::None;
        }
        let change: Box<dyn Fn(&mut Config)> = match event {
            SheetEvent::Toggle(id) if id == LOGGING => {
                Box::new(|c: &mut Config| c.logger.enabled = Some(!c.logger.enabled()))
            }
            SheetEvent::Choose(level) => {
                Box::new(move |c: &mut Config| c.logger.level = Some(level.clone()))
            }
            SheetEvent::Close => return PanelAction::Close,
            _ => return PanelAction::None,
        };
        agent::config_writer::apply_config_change_with(
            cfg,
            global_cfg,
            writer,
            change,
            // Swap the file layer so the change takes effect at once.
            |c| agent::telemetry::apply_logger(&c.logger),
        );
        self.sheet.set_rows(Self::rows(cfg));
        PanelAction::None
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod reads_detail_tests {
    use super::reads_detail;
    use agent::config::Profile;

    #[test]
    fn reads_detail_says_what_off_reads() {
        assert_eq!(
            reads_detail(Profile::Claude),
            "Reads CLAUDE.md and the skills in .claude/skills"
        );
        assert_eq!(reads_detail(Profile::Off), "Reads no guide and no skills");
    }
}
