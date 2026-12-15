//! The palette (§9.13): a sheet listing what the input can
//! reach, in four groups: Commands, Settings (every settings row as `Tab ›
//! Row` with its value), Skills and Recent sessions. A fuzzy match narrows
//! it and the typed part is bold ([`fuzzy`]).
//!
//! `ctrl+k` opens it with every group and its own filter
//! ([`PaletteSheet`]). `/` at the start of the input opens the commands
//! and skills, narrowed by what follows the slash while the input keeps
//! the keyboard (`tui::palette_list` draws it from [`matching`]).

use std::sync::Arc;

use agent::capabilities_core::SessionMeta;
use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner, MAX_LABEL};
use super::{PanelAction, SettingsTab};
use crate::format::FACT_SEPARATOR;
use crate::slash::Cmd;
use agent::commands::fuzzy;
use agent::config_writer::ConfigWriter;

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
/// A match in a setting's value or a command's alias ranks below any match
/// in a label.
const ASIDE: u8 = fuzzy::SPREAD + 1;

/// One thing the palette can list, before the query narrows it.
#[derive(Clone, Debug)]
pub(crate) struct PaletteCandidate {
    /// The row as it is listed; its label is what the query matches first.
    row: Row,
    /// A command's other names: a match shows the one it found.
    aliases: Vec<String>,
    /// Also found by a whole match here: a setting's value.
    value: String,
    /// Also found by a word starting here: in the `ctrl+k` palette, a
    /// command's description and keywords ([`fuzzy::word_start`]).
    words: String,
}

impl PaletteCandidate {
    /// The row this entry lists for `query`, and how well it matched; `None`
    /// when it does not.
    fn matched(&self, query: &str) -> Option<(u8, Row)> {
        // A command matches by its name, typed with or without the slash:
        // `e` starts `/effort` and is only inside `/profile`.
        let lead = usize::from(self.row.id.starts_with(COMMAND) && self.row.label.starts_with('/'));
        let query = if lead > 0 {
            query.trim().trim_start_matches('/')
        } else {
            query
        };
        let name: String = self.row.label.chars().skip(lead).collect();
        if let Some(found) = fuzzy::fuzzy(&name, query) {
            let hits = found.hits.iter().map(|at| at + lead).collect();
            let (label, hits) = self.name_within(0, hits);
            let mut row = self.row.clone();
            row.label = label;
            return Some((found.rank, row.matched(hits)));
        }
        // A command found by another name shows it: `/keys · /help`. It
        // ranks below every match of a name (§9.13: starts with, holds,
        // letters apart, then an alias).
        for alias in &self.aliases {
            if let Some(found) = fuzzy::fuzzy(alias, query) {
                let tail = format!("{FACT_SEPARATOR}/{alias}");
                let (name, _) = self.name_within(crate::ui_text::display_width(&tail), Vec::new());
                let label = format!("{name}{tail}");
                let offset = label.chars().count() - alias.chars().count();
                let mut row = self.row.clone();
                row.label = label;
                let hits = found.hits.iter().map(|at| at + offset).collect();
                return Some((ASIDE, row.matched(hits)));
            }
        }
        let (label, _) = self.name_within(0, Vec::new());
        let mut row = self.row.clone();
        row.label = label;
        fuzzy::within(&self.value, query)
            .or_else(|| fuzzy::word_start(&self.words, query))
            .map(|_| (ASIDE, row))
    }

    /// A command's name with its bold `hits`, cut with `…` to leave `room`
    /// cells of the sheet's label column ([`MAX_LABEL`]), so a long name
    /// never takes its description's place; other labels stay whole.
    fn name_within(&self, room: usize, hits: Vec<usize>) -> (String, Vec<usize>) {
        let label = &self.row.label;
        if !self.row.id.starts_with(COMMAND) {
            return (label.clone(), hits);
        }
        let name = crate::ui_text::truncate_to_width(label, MAX_LABEL.saturating_sub(room).max(1));
        if name == *label {
            return (name, hits);
        }
        let kept = name.chars().count() - 1;
        (name, hits.into_iter().filter(|at| *at < kept).collect())
    }

    /// Whether `query` is this entry's whole name or one of its aliases,
    /// with or without the slash: what the user typed names it exactly.
    fn named(&self, query: &str) -> bool {
        let bare = |name: &str| name.trim().trim_start_matches('/').to_lowercase();
        let query = bare(query);
        !query.is_empty()
            && std::iter::once(&self.row.label)
                .chain(&self.aliases)
                .any(|name| bare(name) == query)
    }
}

/// The commands, then the skills (the commands that are not built in), as
/// the `/` list inside the input box lists them, found by their names; `tab`
/// completes them into the input when `completes`.
pub(crate) fn command_entries(commands: &[Cmd], completes: bool) -> Vec<PaletteCandidate> {
    entries_of(commands, completes, false)
}

/// [`command_entries`] as the `ctrl+k` palette lists them: also found by a
/// word of a command's description or one of its keywords (`detail` finds
/// `/expand`), below every match in a name.
pub(crate) fn palette_command_entries(commands: &[Cmd], completes: bool) -> Vec<PaletteCandidate> {
    entries_of(commands, completes, true)
}

fn entries_of(commands: &[Cmd], completes: bool, by_words: bool) -> Vec<PaletteCandidate> {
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
            .describe(&command.listed_description())
            .detail(&command.syntax())
            .in_group(group);
            if completes {
                row = row.completing();
            }
            entries.push(PaletteCandidate {
                row,
                aliases: command.aliases.clone(),
                value: String::new(),
                words: if by_words {
                    command.search_words()
                } else {
                    String::new()
                },
            });
        }
    }
    entries
}

/// Every settings row, each as `Tab › Row` with its description and value,
/// a link to its tab with it focused.
pub(crate) fn setting_entries(rows: Vec<(SettingsTab, Row)>) -> Vec<PaletteCandidate> {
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
            PaletteCandidate {
                row: listed,
                aliases: Vec::new(),
                value,
                words: String::new(),
            }
        })
        .collect()
}

/// The saved sessions, newest first: each loads with `enter`.
pub(crate) fn session_entries(
    sessions: &[SessionMeta],
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<PaletteCandidate> {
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
            PaletteCandidate {
                row: Row::action(
                    &format!("{SESSION}{}", session.id),
                    &crate::ui_text::truncate_to_width(title, MAX_LABEL),
                    false,
                )
                .loading()
                .describe(&facts)
                .detail(&session.id)
                .in_group(SESSIONS),
                aliases: Vec::new(),
                value: session.id.clone(),
                words: String::new(),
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
pub(crate) fn matching(entries: &[PaletteCandidate], query: &str) -> Vec<Row> {
    matching_focused(entries, query).0
}

/// [`matching`]'s rows, and the index of the one the focus starts on: the
/// first row `query` names exactly, whatever its group, so a typed name
/// runs itself (`/pr` a skill, not `/profile` listed above it); else the
/// first row.
pub(crate) fn matching_focused(entries: &[PaletteCandidate], query: &str) -> (Vec<Row>, usize) {
    let mut found: Vec<(usize, bool, u8, usize, Row)> = entries
        .iter()
        .enumerate()
        .filter_map(|(at, entry)| {
            let group = GROUPS
                .iter()
                .position(|group| entry.row.group.as_deref() == Some(*group))
                .unwrap_or(GROUPS.len());
            entry
                .matched(query)
                .map(|(rank, row)| (group, !entry.named(query), rank, at, row))
        })
        .collect();
    found.sort_by_key(|(group, inexact, rank, at, _)| (*group, *inexact, *rank, *at));
    let first = found
        .iter()
        .position(|(_, inexact, ..)| !inexact)
        .unwrap_or_default();
    (found.into_iter().map(|(.., row)| row).collect(), first)
}

/// The row a list of `len` focuses, `moves` rows away from `first` (the
/// `/` palette's `palette_idx`), kept inside the list.
pub(crate) fn moved_focus(first: usize, moves: i32, len: usize) -> usize {
    let last = i64::try_from(len.saturating_sub(1)).unwrap_or(i64::MAX);
    let at = i64::try_from(first).unwrap_or(i64::MAX) + i64::from(moves);
    usize::try_from(at.clamp(0, last)).unwrap_or_default()
}

/// The `ctrl+k` palette: every group, narrowed by its own filter.
#[derive(Debug)]
pub(crate) struct PaletteSheet {
    entries: Vec<PaletteCandidate>,
    /// The filter's text the rows were last matched against.
    query: String,
    sheet: Sheet,
}

impl PaletteSheet {
    pub(crate) fn new(entries: Vec<PaletteCandidate>) -> Self {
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

    /// Match the rows again when the filter changed: the exact name, else
    /// the best match, gets the focus.
    fn narrow(&mut self) {
        let query = self.sheet.filter_text().to_string();
        if query == self.query {
            return;
        }
        let (rows, first) = matching_focused(&self.entries, &query);
        let first = rows.get(first).map(|row| row.id.clone());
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

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
