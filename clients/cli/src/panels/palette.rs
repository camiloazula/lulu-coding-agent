//! The palette (§9.13): a sheet without a title listing what the input can
//! reach, in four groups: Commands, Settings (every settings row as `Tab ›
//! Row` with its value), Skills and Recent sessions. A fuzzy match narrows
//! it and the typed part is bold ([`fuzzy`]).
//!
//! `ctrl+k` opens it with every group and its own filter
//! ([`PaletteSheet`]). `/` at the start of the input opens the commands
//! and skills, narrowed by what follows the slash while the input keeps
//! the keyboard (`tui::palette` draws it from [`matching`]).

use std::sync::Arc;

use agent::capabilities_core::SessionMeta;
use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::{PanelAction, SettingsTab};
use crate::config_writer::ConfigWriter;
use crate::format::FACT_SEPARATOR;
use crate::slash::Cmd;

pub(crate) mod fuzzy;

/// A command's or skill's row id: the slash, then its name.
const COMMAND: &str = "/";
/// A setting's row id: this, its tab's name, `:`, then its row's id.
const SETTING: &str = "set:";
/// A session's row id: this, then its id.
const SESSION: &str = "session:";
/// The groups, in the order they are listed.
const COMMANDS: &str = "Commands";
const SETTINGS: &str = "Settings";
const SKILLS: &str = "Skills";
const SESSIONS: &str = "Recent sessions";
const GROUPS: [&str; 4] = [COMMANDS, SETTINGS, SKILLS, SESSIONS];
/// How many saved sessions the palette lists.
pub(crate) const RECENT_SESSIONS: usize = 5;
/// The widest a session's title is drawn.
const TITLE_WIDTH: usize = 40;
/// A match in a setting's value or a command's alias ranks below any match
/// in a label.
const ASIDE: u8 = fuzzy::SPREAD + 1;

/// One thing the palette can list, before the query narrows it.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    /// The row as it is listed; its label is what the query matches first.
    row: Row,
    /// A command's other names: a match shows the one it found.
    aliases: Vec<String>,
    /// Also found by a whole match here: a setting's value.
    value: String,
}

impl Entry {
    /// The row this entry lists for `query`, and how well it matched; `None`
    /// when it does not.
    fn matched(&self, query: &str) -> Option<(u8, Row)> {
        if let Some(found) = fuzzy::fuzzy(&self.row.label, query) {
            return Some((found.rank, self.row.clone().matched(found.hits)));
        }
        // A command found by another name shows it: `/keys · /help`.
        for alias in &self.aliases {
            if let Some(found) = fuzzy::fuzzy(alias, query) {
                let label = format!("{} · /{alias}", self.row.label);
                let offset = label.chars().count() - alias.chars().count();
                let mut row = self.row.clone();
                row.label = label;
                let hits = found.hits.iter().map(|at| at + offset).collect();
                return Some((found.rank.max(fuzzy::INSIDE), row.matched(hits)));
            }
        }
        fuzzy::within(&self.value, query).map(|_| (ASIDE, self.row.clone()))
    }
}

/// The commands, then the skills (the commands that are not built in), as
/// the palette lists them; `tab` completes them into the input when
/// `completes`.
pub(crate) fn command_entries(commands: &[Cmd], completes: bool) -> Vec<Entry> {
    let (builtin, skills): (Vec<&Cmd>, Vec<&Cmd>) = commands
        .iter()
        .partition(|command| crate::slash::is_builtin_verb(&command.name));
    let mut entries = Vec::new();
    for (group, commands) in [(COMMANDS, builtin), (SKILLS, skills)] {
        for command in commands {
            let mut row = Row::action(
                &format!("{COMMAND}{}", command.name),
                &format!("/{}", command.name),
                false,
            )
            .describe(&command.description_with_aliases())
            .detail(&command.syntax())
            .in_group(group);
            if completes {
                row = row.completing();
            }
            entries.push(Entry {
                row,
                aliases: command.aliases.clone(),
                value: String::new(),
            });
        }
    }
    entries
}

/// Every settings row, each as `Tab › Row` with its description and value,
/// a link to its tab with it focused.
pub(crate) fn setting_entries(rows: Vec<(SettingsTab, Row)>) -> Vec<Entry> {
    rows.into_iter()
        .map(|(tab, row)| {
            let value = row.value_words();
            let listed = Row::link(
                &format!("{SETTING}{}:{}", tab.name(), row.id),
                &format!(
                    "{} {} {}",
                    tab.name(),
                    crate::glyph::Glyph::Focus.as_str(),
                    row.label
                ),
                &value,
            )
            .describe(&row.description)
            .detail(&row.detail)
            .in_group(SETTINGS);
            Entry {
                row: listed,
                aliases: Vec::new(),
                value,
            }
        })
        .collect()
}

/// The saved sessions, newest first: each loads with `enter`.
pub(crate) fn session_entries(
    sessions: &[SessionMeta],
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Entry> {
    sessions
        .iter()
        .map(|session| {
            let title = session
                .title
                .as_deref()
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .unwrap_or(&session.id);
            let facts = [
                crate::format::since(&session.timestamp, now).unwrap_or_default(),
                turns(session.turns),
            ];
            let facts = facts
                .iter()
                .filter(|fact| !fact.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(FACT_SEPARATOR);
            Entry {
                row: Row::action(
                    &format!("{SESSION}{}", session.id),
                    &crate::ui_text::truncate_to_width(title, TITLE_WIDTH),
                    false,
                )
                .loading()
                .describe(&facts)
                .detail(&session.id)
                .in_group(SESSIONS),
                aliases: Vec::new(),
                value: session.id.clone(),
            }
        })
        .collect()
}

/// `1 turn`, `14 turns`.
pub(crate) fn turns(count: usize) -> String {
    match count {
        1 => "1 turn".to_string(),
        count => format!("{count} turns"),
    }
}

/// The rows `query` keeps, group by group in the palette's order, the best
/// matches first within each; the typed part of each label is bold.
pub(crate) fn matching(entries: &[Entry], query: &str) -> Vec<Row> {
    let mut found: Vec<(usize, u8, usize, Row)> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| {
            let group = GROUPS
                .iter()
                .position(|group| entry.row.group.as_deref() == Some(*group))
                .unwrap_or(GROUPS.len());
            entry
                .matched(query)
                .map(|(rank, row)| (group, rank, at, row))
        })
        .collect();
    found.sort_by_key(|(group, rank, at, _)| (*group, *rank, *at));
    found.into_iter().map(|(_, _, _, row)| row).collect()
}

/// The `ctrl+k` palette: every group, narrowed by its own filter.
#[derive(Debug)]
pub(crate) struct PaletteSheet {
    entries: Vec<Entry>,
    /// The filter's text the rows were last matched against.
    query: String,
    sheet: Sheet,
}

impl PaletteSheet {
    pub(crate) fn new(entries: Vec<Entry>) -> Self {
        let sheet = Sheet::new("", Scope::ReadOnly, matching(&entries, ""))
            .untitled()
            .filtered_by_owner()
            .read_only();
        Self {
            entries,
            query: String::new(),
            sheet,
        }
    }

    /// Match the rows again when the filter changed: the best match gets
    /// the focus.
    fn narrow(&mut self) {
        let query = self.sheet.filter_text().to_string();
        if query == self.query {
            return;
        }
        let rows = matching(&self.entries, &query);
        let first = rows.first().map(|row| row.id.clone());
        self.sheet.set_rows(rows);
        if let Some(id) = first {
            self.sheet.set_focus(&id);
        }
        self.query = query;
    }
}

impl SheetOwner for PaletteSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    /// A paste reaches the filter without a key: match again.
    fn refresh(&mut self, _cfg: &Config, _global_cfg: &Config) {
        self.narrow();
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        _cfg: &mut Arc<Config>,
        _global_cfg: &mut Arc<Config>,
        _writer: &ConfigWriter,
    ) -> PanelAction {
        self.narrow();
        match event {
            SheetEvent::Run(id) if id.starts_with(COMMAND) => PanelAction::RunSlashCommand(id),
            SheetEvent::Run(id) => id
                .strip_prefix(SESSION)
                .map_or(PanelAction::None, |session| {
                    PanelAction::LoadSession(session.to_string())
                }),
            SheetEvent::Open(id) => id
                .strip_prefix(SETTING)
                .and_then(|rest| rest.split_once(':'))
                .and_then(|(tab, row)| {
                    let tab = SettingsTab::ALL.into_iter().find(|t| t.name() == tab)?;
                    Some(PanelAction::OpenSettings {
                        tab,
                        row: row.to_string(),
                    })
                })
                .unwrap_or(PanelAction::None),
            SheetEvent::Complete(id) => PanelAction::CompleteInput(format!("{id} ")),
            SheetEvent::Close => PanelAction::Close,
            _ => PanelAction::None,
        }
    }
}

#[cfg(test)]
mod tests;
