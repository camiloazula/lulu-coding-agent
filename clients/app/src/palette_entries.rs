//! What the palette lists and how a query narrows it (`docs/design/app.md`
//! §9.13, `tui.md` §9.13): four groups in a fixed order, Commands, Settings,
//! Skills and Sessions across every workspace, a fuzzy match within each
//! (`agent::commands::fuzzy`: starts with, holds, letters apart, then an
//! alias, a value, or a word of a description), the typed letters marked,
//! and a name typed whole taking the focus.
//!
//! This module is the rows and their order; `views::palette` draws them.

use std::fmt::Write as _;

use agent::commands::{fuzzy, Builtin};
use agent::present::FACT_SEPARATOR;

use std::collections::HashMap;

use agent::capabilities_core::SessionMeta;

use crate::catalog::Catalog;
use crate::directory::SidebarList;
use crate::keymap::{self, Act};
use crate::menus;
use crate::nav_sections::NavSection;
use crate::views::settings::index::Setting;
use crate::views::settings::Show;

/// How many sessions an empty query lists.
pub const RECENT_SESSIONS: usize = 5;
/// How many sessions a query finds, at most.
pub const FOUND_SESSIONS: usize = 8;
/// A match in a value, an alias or a quote ranks below any match in a name.
const ASIDE: u8 = fuzzy::SPREAD + 1;

/// The palette's groups, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteGroup {
    Commands,
    Settings,
    Skills,
    Sessions,
}

impl PaletteGroup {
    pub const ALL: [Self; 4] = [Self::Commands, Self::Settings, Self::Skills, Self::Sessions];

    /// The heading above its rows.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Commands => "Commands",
            Self::Settings => "Settings",
            Self::Skills => "Skills",
            Self::Sessions => "Sessions",
        }
    }
}

/// What `enter` does with a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteTarget {
    /// Run the command.
    Command(Builtin),
    /// Run the skill: its name.
    Skill(String),
    /// Open Settings where this shows it.
    Setting(Box<Show>),
    /// Load this session.
    Session(String),
    /// Show this list in the sidebar's column.
    View(SidebarList),
    /// Do this item of the window's own (a session in a worktree).
    Act(Act),
}

/// What the palette lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteScope {
    /// `⌘K`: every group.
    Everything,
    /// The composer's `/` list: the commands and the skills.
    Commands,
}

/// One thing the palette can list, before a query narrows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteEntry {
    pub group: PaletteGroup,
    pub target: PaletteTarget,
    /// The row's name, as listed: `/model`, `Permissions › Mode`, a title.
    pub label: String,
    /// The key beside a command's name.
    pub key: Option<String>,
    /// What it is, before an alias or a quote.
    pub description: String,
    /// The command's other names.
    pub aliases: Vec<String>,
    /// Shown at the right; also found by a whole match.
    pub value: String,
    /// Also found by a word starting here (`⌘K` only): a command's
    /// description and keywords.
    pub words: String,
    /// A session that is archived: found by a query and marked, never listed
    /// by an empty one.
    pub archived: bool,
    /// A row of the long tail of a group (a setting the Settings sheet holds
    /// beyond its section's headline): never listed by an empty query, and
    /// found only by a query of [`TAIL_QUERY_LEAST`] characters or more that
    /// starts a word of its own name (after the `NavSection › `), never by
    /// letters apart, so a short query does not list the whole tail.
    pub tail: bool,
}

/// A row after a query: what to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteRow {
    pub group: PaletteGroup,
    pub target: PaletteTarget,
    pub label: String,
    /// The characters of [`Self::label`] the query matched.
    pub hits: Vec<usize>,
    pub key: Option<String>,
    /// The description, with the alias or the quote at its end.
    pub description: String,
    pub value: String,
    /// What `tab` puts in the composer: a command or skill, with its slash.
    pub completes: Option<String>,
}

impl PaletteEntry {
    /// A command's row.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn command(builtin: Builtin) -> Self {
        Self {
            group: PaletteGroup::Commands,
            target: PaletteTarget::Command(builtin),
            label: menus::command_name(builtin),
            key: keymap::command_key(builtin),
            description: builtin.description().to_string(),
            aliases: builtin.aliases().iter().map(|a| (*a).to_string()).collect(),
            value: String::new(),
            words: format!("{} {}", builtin.description(), builtin.keywords().join(" ")),
            archived: false,
            tail: false,
        }
    }

    fn name_start(&self) -> usize {
        usize::from(self.label.starts_with('/'))
    }

    /// How well `query` found this entry, the characters of its label it
    /// found, and a quote when the text of a session held it; `None` when
    /// it did not.
    fn matched(
        &self,
        query: &str,
        by_words: bool,
        quotes: &HashMap<String, String>,
    ) -> Option<(u8, Vec<usize>, Option<String>)> {
        let lead = self.name_start();
        let query = if lead > 0 {
            query.trim().trim_start_matches('/')
        } else {
            query
        };
        let name: String = self.label.chars().skip(lead).collect();
        if self.tail {
            return self
                .tail_match(query)
                .map(|(rank, hits)| (rank, hits, None));
        }
        if let Some(found) = fuzzy::fuzzy(&name, query) {
            // The slash is part of what was typed, so it is marked too.
            let mut hits: Vec<usize> = found.hits.iter().map(|at| at + lead).collect();
            if lead > 0 && !hits.is_empty() {
                hits.insert(0, 0);
            }
            return Some((found.rank, hits, None));
        }
        if self
            .aliases
            .iter()
            .any(|alias| fuzzy::fuzzy(alias, query).is_some())
        {
            return Some((ASIDE, Vec::new(), None));
        }
        // A session whose transcript holds the query, with the words around it.
        if let PaletteTarget::Session(id) = &self.target {
            if let Some(quote) = quotes.get(id) {
                return Some((ASIDE, Vec::new(), Some(quote.clone())));
            }
        }
        (fuzzy::within(&self.value, query).is_some()
            || (by_words && fuzzy::word_start(&self.words, query).is_some()))
        .then_some((ASIDE, Vec::new(), None))
    }

    /// How a tail row is found: `query` starts a word of the row's own name,
    /// not of its section's, and is long enough not to list a section, unless
    /// it is the row's whole name (a server called `gh` is found by `gh`).
    fn tail_match(&self, query: &str) -> Option<(u8, Vec<usize>)> {
        let (section, name) = self.label.split_once(JOINT)?;
        let whole = query.trim().to_lowercase() == name.trim().to_lowercase();
        if query.trim().chars().count() < TAIL_QUERY_LEAST && !whole {
            return None;
        }
        let found = fuzzy::word_start(name, query)?;
        let joint = section.chars().count() + LABEL_JOINT;
        Some((
            found.rank,
            found.hits.into_iter().map(|at| at + joint).collect(),
        ))
    }

    /// Whether `query` is this entry's whole name or one of its aliases,
    /// with or without the slash.
    fn named(&self, query: &str) -> bool {
        let bare = |name: &str| name.trim().trim_start_matches('/').to_lowercase();
        let query = bare(query);
        !query.is_empty()
            && std::iter::once(&self.label)
                .chain(&self.aliases)
                .any(|name| bare(name) == query)
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn row(&self, hits: Vec<usize>, quote: Option<String>) -> PaletteRow {
        let mut description = self.description.clone();
        if !self.aliases.is_empty() && matches!(self.target, PaletteTarget::Command(_)) {
            let aliases: Vec<String> = self.aliases.iter().map(|a| format!("/{a}")).collect();
            let _ = write!(description, "{FACT_SEPARATOR}alias: {}", aliases.join(", "));
        }
        if let Some(quote) = quote {
            let _ = write!(description, "{FACT_SEPARATOR}\"{quote}\"");
        }
        let completes = matches!(
            self.target,
            PaletteTarget::Command(_) | PaletteTarget::Skill(_)
        )
        .then(|| format!("{} ", self.label));
        PaletteRow {
            group: self.group,
            target: self.target.clone(),
            label: self.label.clone(),
            hits,
            key: self.key.clone(),
            description,
            value: self.value.clone(),
            completes,
        }
    }
}

/// The values the settings group shows, read from the tray's facts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingValues {
    pub model: String,
    pub mode: String,
    pub reasoning: String,
    pub profile: String,
}

/// The Settings group: the rows of the Settings sheet's index
/// (`views::settings::index`). With an empty filter the palette lists each
/// section's headline row, with the value it holds where the tray knows it;
/// with text in it, it finds the rest of the index as well, by a query of
/// three characters or more that starts a word of a row's own name.
#[must_use]
pub fn setting_entries(values: &SettingValues, settings: &[Setting]) -> Vec<PaletteEntry> {
    settings
        .iter()
        .map(|setting| {
            let mut entry = setting_entry(setting);
            match setting.listed {
                Some(value) => entry.value = value(values),
                None => entry.tail = true,
            }
            entry
        })
        .collect()
}

fn setting_entry(setting: &Setting) -> PaletteEntry {
    PaletteEntry {
        group: PaletteGroup::Settings,
        target: PaletteTarget::Setting(Box::new(setting.show.clone())),
        label: format!("{}{JOINT}{}", setting.section.name(), setting.name),
        key: None,
        description: setting.description.clone(),
        aliases: Vec::new(),
        value: String::new(),
        words: String::new(),
        archived: false,
        tail: false,
    }
}

/// What the label of a setting puts between its section and its row.
const JOINT: &str = " › ";

/// [`JOINT`] in characters.
const LABEL_JOINT: usize = 3;

/// The fewest characters a query has to find a row of the tail by its name:
/// `e` and `pr` are the start of too many to be an answer. A query that is the
/// row's whole name needs no more.
pub const TAIL_QUERY_LEAST: usize = 3;

/// A setting the Settings sheet's search found (`app.md` §10): the same
/// `NavSection › PaletteRow` the palette lists, matched by the palette's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingHit {
    pub section: NavSection,
    pub row: String,
    pub description: String,
    /// Where `enter` takes the sheet.
    pub show: Show,
    /// The characters of the section's name the query matched.
    pub section_hits: Vec<usize>,
    /// The characters of the row's name the query matched.
    pub row_hits: Vec<usize>,
}

/// The settings among `settings` that `query` finds, the palette's way
/// (`matching`: letters apart included, and a word of the description): best
/// match first, the rows of one section together, the sections in the order
/// their best row came. Nothing for an empty query. The sheet holds no value
/// to match, only names and descriptions.
#[must_use]
pub fn find_settings(settings: &[Setting], query: &str) -> Vec<SettingHit> {
    if query.trim().is_empty() {
        return Vec::new();
    }
    let entries: Vec<PaletteEntry> = settings
        .iter()
        .map(|setting| PaletteEntry {
            words: setting.description.clone(),
            ..setting_entry(setting)
        })
        .collect();
    let (rows, _) = matching(
        &entries,
        query,
        PaletteScope::Everything,
        |_| String::new(),
        &HashMap::new(),
    );
    let mut hits: Vec<SettingHit> = rows
        .into_iter()
        .filter_map(|row| {
            let PaletteTarget::Setting(show) = row.target else {
                return None;
            };
            let show = *show;
            let section = show.section?;
            let joint = section.name().chars().count() + LABEL_JOINT;
            let section_hits = row.hits.iter().copied().filter(|at| *at < joint).collect();
            let row_hits = row
                .hits
                .iter()
                .filter_map(|at| at.checked_sub(joint))
                .collect();
            Some(SettingHit {
                section,
                row: row.label.chars().skip(joint).collect(),
                description: row.description,
                show,
                section_hits,
                row_hits,
            })
        })
        .collect();
    let mut order: Vec<NavSection> = Vec::new();
    for hit in &hits {
        if !order.contains(&hit.section) {
            order.push(hit.section);
        }
    }
    // Stable: within a section the best match stays first.
    hits.sort_by_key(|hit| order.iter().position(|section| *section == hit.section));
    hits
}

/// The sidebar's views as the Settings group lists them, `Sidebar › Archived`.
fn view_entries() -> Vec<PaletteEntry> {
    [
        (SidebarList::Workspaces, "List each project's sessions"),
        (SidebarList::Time, "List every project's sessions by time"),
        (SidebarList::Archived, "List the archived sessions, by time"),
    ]
    .into_iter()
    .map(|(view, description)| PaletteEntry {
        group: PaletteGroup::Settings,
        target: PaletteTarget::View(view),
        label: format!("Sidebar › {}", view.words()),
        key: None,
        description: description.to_string(),
        aliases: Vec::new(),
        value: String::new(),
        words: String::new(),
        archived: false,
        tail: false,
    })
    .collect()
}

/// The window's own items the palette offers beside the settings, `Sessions ›
/// New session in a worktree`, with the key the menu bar shows, and for the
/// session in front once it is saved (`front_pinned` says whether it is
/// pinned) `Sessions › Pin session` or `Sessions › Unpin session`.
fn act_entries(front_pinned: Option<bool>) -> Vec<PaletteEntry> {
    let pin = front_pinned.map(|pinned| {
        if pinned {
            (
                Act::UnpinSession,
                "Take the pin of this session off",
                "pin unpin pinned sidebar",
            )
        } else {
            (
                Act::PinSession,
                "Keep this session in the sidebar's Pinned section",
                "pin pinned favourite sidebar keep",
            )
        }
    });
    [
        (
            Act::NewWorktreeSession,
            "Start a session in a checkout and a branch of its own",
            "worktree branch isolated parallel",
        ),
        (
            Act::TraceView,
            "Show the session as a graph of what ran, or the chat again",
            "trace graph nodes calls requests timeline view chat",
        ),
        (
            Act::CreateProject,
            "Name a project and the folders its sessions work in",
            "project folders sources new",
        ),
        (
            Act::EditProject,
            "The name and folders of this project",
            "project folders sources rename",
        ),
    ]
    .into_iter()
    .chain(pin)
    .map(|(act, description, words)| PaletteEntry {
        group: PaletteGroup::Settings,
        target: PaletteTarget::Act(act),
        label: format!("Sessions › {}", act.name()),
        key: keymap::for_act(act).map(keymap::Binding::label),
        description: description.to_string(),
        aliases: Vec::new(),
        value: String::new(),
        words: words.to_string(),
        archived: false,
        tail: false,
    })
    .collect()
}

/// Every entry the palette can list: the commands the window offers, the
/// settings (and the sidebar's views), the window's own items (Pin or Unpin
/// for the session in front once it is saved: `front_pinned` says whether it
/// is pinned, `None` before), the skills, and the saved sessions of every
/// workspace, the archived ones included: a query finds them and marks them,
/// an empty one lists the others.
#[must_use]
pub fn entries(
    catalog: &Catalog,
    values: &SettingValues,
    settings: &[Setting],
    sessions: &[SessionMeta],
    front_pinned: Option<bool>,
) -> Vec<PaletteEntry> {
    let mut entries: Vec<PaletteEntry> = menus::commands().map(PaletteEntry::command).collect();
    entries.extend(setting_entries(values, settings));
    entries.extend(view_entries());
    entries.extend(act_entries(front_pinned));
    entries.extend(catalog.skills.iter().map(|skill| PaletteEntry {
        group: PaletteGroup::Skills,
        target: PaletteTarget::Skill(skill.name.clone()),
        label: format!("/{}", skill.name),
        key: None,
        description: skill.description.clone(),
        aliases: skill.aliases.clone(),
        value: String::new(),
        words: skill.description.clone(),
        archived: false,
        tail: false,
    }));
    entries.extend(sessions.iter().map(|meta| {
        let title = meta
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(&meta.id);
        let folder = std::path::Path::new(&meta.cwd).file_name().map_or_else(
            || meta.cwd.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        let turns = match meta.turns {
            1 => "1 turn".to_string(),
            n => format!("{n} turns"),
        };
        PaletteEntry {
            group: PaletteGroup::Sessions,
            target: PaletteTarget::Session(meta.id.clone()),
            label: title.to_string(),
            key: None,
            description: format!("{folder}{FACT_SEPARATOR}{turns}"),
            aliases: Vec::new(),
            value: String::new(),
            words: String::new(),
            archived: meta.archived,
            tail: false,
        }
    }));
    entries
}

/// The rows `query` keeps, group by group in the palette's order, the best
/// matches first within each; and the index of the row the focus starts on:
/// the first one `query` names exactly, else the first.
///
/// `when` gives a session's right-hand value (how long ago it was last
/// used), so this stays free of the clock.
#[must_use]
#[expect(
    clippy::implicit_hasher,
    reason = "the app's own maps, built with the default hasher"
)]
pub fn matching(
    entries: &[PaletteEntry],
    query: &str,
    scope: PaletteScope,
    when: impl Fn(&str) -> String,
    quotes: &HashMap<String, String>,
) -> (Vec<PaletteRow>, usize) {
    let by_words = scope == PaletteScope::Everything;
    let mut found: Vec<(usize, bool, u8, usize, PaletteRow)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            scope == PaletteScope::Everything
                || matches!(entry.group, PaletteGroup::Commands | PaletteGroup::Skills)
        })
        // Archived sessions and the long tail of the settings are out of the
        // palette's list; a query finds them.
        .filter(|(_, entry)| !((entry.archived || entry.tail) && query.trim().is_empty()))
        .filter_map(|(at, entry)| {
            let group = PaletteGroup::ALL
                .iter()
                .position(|group| *group == entry.group)
                .unwrap_or(PaletteGroup::ALL.len());
            let (rank, hits, quote) = entry.matched(query, by_words, quotes)?;
            let mut row = entry.row(hits, quote);
            if let PaletteTarget::Session(id) = &row.target {
                row.value = when(id);
                if entry.archived {
                    row.value = format!("{} · archived", row.value);
                }
            }
            Some((group, !entry.named(query), rank, at, row))
        })
        .collect();
    found.sort_by_key(|(group, inexact, rank, at, _)| (*group, *inexact, *rank, *at));
    // A query lists only so many sessions: the newest few when it is empty.
    let limit = if query.trim().is_empty() {
        RECENT_SESSIONS
    } else {
        FOUND_SESSIONS
    };
    let mut sessions = 0;
    found.retain(|(.., row)| {
        if row.group != PaletteGroup::Sessions {
            return true;
        }
        sessions += 1;
        sessions <= limit
    });
    let first = found
        .iter()
        .position(|(_, inexact, ..)| !inexact)
        .unwrap_or_default();
    (found.into_iter().map(|(.., row)| row).collect(), first)
}

#[cfg(test)]
mod tests;
