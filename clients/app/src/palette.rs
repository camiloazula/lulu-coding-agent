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
use crate::directory::View;
use crate::keymap::{self, Act};
use crate::menus;
use crate::sections::Section;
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
pub enum Group {
    Commands,
    Settings,
    Skills,
    Sessions,
}

impl Group {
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
pub enum Target {
    /// Run the command.
    Command(Builtin),
    /// Run the skill: its name.
    Skill(String),
    /// Open Settings where this shows it.
    Setting(Box<Show>),
    /// Load this session.
    Session(String),
    /// Show this list in the sidebar's column.
    View(View),
    /// Do this item of the window's own (a session in a worktree).
    Act(Act),
}

/// What the palette lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// `⌘K`: every group.
    Everything,
    /// The composer's `/` list: the commands and the skills.
    Commands,
}

/// One thing the palette can list, before a query narrows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub group: Group,
    pub target: Target,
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
    /// starts a word of its own name (after the `Section › `), never by
    /// letters apart, so a short query does not list the whole tail.
    pub tail: bool,
}

/// A row after a query: what to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub group: Group,
    pub target: Target,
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

impl Entry {
    /// A command's row.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn command(builtin: Builtin) -> Self {
        Self {
            group: Group::Commands,
            target: Target::Command(builtin),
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
        if let Target::Session(id) = &self.target {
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
    fn row(&self, hits: Vec<usize>, quote: Option<String>) -> Row {
        let mut description = self.description.clone();
        if !self.aliases.is_empty() && matches!(self.target, Target::Command(_)) {
            let aliases: Vec<String> = self.aliases.iter().map(|a| format!("/{a}")).collect();
            let _ = write!(description, "{FACT_SEPARATOR}alias: {}", aliases.join(", "));
        }
        if let Some(quote) = quote {
            let _ = write!(description, "{FACT_SEPARATOR}\"{quote}\"");
        }
        let completes = matches!(self.target, Target::Command(_) | Target::Skill(_))
            .then(|| format!("{} ", self.label));
        Row {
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
pub fn setting_entries(values: &SettingValues, settings: &[Setting]) -> Vec<Entry> {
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

fn setting_entry(setting: &Setting) -> Entry {
    Entry {
        group: Group::Settings,
        target: Target::Setting(Box::new(setting.show.clone())),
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
/// `Section › Row` the palette lists, matched by the palette's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingHit {
    pub section: Section,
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
    let entries: Vec<Entry> = settings
        .iter()
        .map(|setting| Entry {
            words: setting.description.clone(),
            ..setting_entry(setting)
        })
        .collect();
    let (rows, _) = matching(
        &entries,
        query,
        Scope::Everything,
        |_| String::new(),
        &HashMap::new(),
    );
    let mut hits: Vec<SettingHit> = rows
        .into_iter()
        .filter_map(|row| {
            let Target::Setting(show) = row.target else {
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
    let mut order: Vec<Section> = Vec::new();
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
fn view_entries() -> Vec<Entry> {
    [
        (View::Workspaces, "List each project's sessions"),
        (View::Time, "List every project's sessions by time"),
        (View::Archived, "List the archived sessions, by time"),
    ]
    .into_iter()
    .map(|(view, description)| Entry {
        group: Group::Settings,
        target: Target::View(view),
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
fn act_entries(front_pinned: Option<bool>) -> Vec<Entry> {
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
    .map(|(act, description, words)| Entry {
        group: Group::Settings,
        target: Target::Act(act),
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
) -> Vec<Entry> {
    let mut entries: Vec<Entry> = menus::commands().map(Entry::command).collect();
    entries.extend(setting_entries(values, settings));
    entries.extend(view_entries());
    entries.extend(act_entries(front_pinned));
    entries.extend(catalog.skills.iter().map(|skill| Entry {
        group: Group::Skills,
        target: Target::Skill(skill.name.clone()),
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
        Entry {
            group: Group::Sessions,
            target: Target::Session(meta.id.clone()),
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
    entries: &[Entry],
    query: &str,
    scope: Scope,
    when: impl Fn(&str) -> String,
    quotes: &HashMap<String, String>,
) -> (Vec<Row>, usize) {
    let by_words = scope == Scope::Everything;
    let mut found: Vec<(usize, bool, u8, usize, Row)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            scope == Scope::Everything || matches!(entry.group, Group::Commands | Group::Skills)
        })
        // Archived sessions and the long tail of the settings are out of the
        // palette's list; a query finds them.
        .filter(|(_, entry)| !((entry.archived || entry.tail) && query.trim().is_empty()))
        .filter_map(|(at, entry)| {
            let group = Group::ALL
                .iter()
                .position(|group| *group == entry.group)
                .unwrap_or(Group::ALL.len());
            let (rank, hits, quote) = entry.matched(query, by_words, quotes)?;
            let mut row = entry.row(hits, quote);
            if let Target::Session(id) = &row.target {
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
        if row.group != Group::Sessions {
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use crate::catalog::SkillRow;
    use crate::views::settings::index;

    /// The sheet's index with no provider, server or capability of the
    /// config's own.
    fn settings() -> Vec<Setting> {
        index::settings(
            &agent::Config::default(),
            &agent::Config::default(),
            None,
            &crate::views::settings::skills::Found::default(),
            &crate::views::settings::plugins::Found::default(),
            "~/.lulu",
            index::Front::default(),
        )
    }

    fn session(id: &str, cwd: &str, title: &str, turns: usize) -> SessionMeta {
        SessionMeta {
            id: id.to_string(),
            timestamp: "2026-10-17T10:00:00Z".to_string(),
            model: String::new(),
            cwd: cwd.to_string(),
            turns,
            title: Some(title.to_string()),
            archived: false,
            pinned: None,
        }
    }

    fn board() -> Vec<Entry> {
        let catalog = Catalog {
            skills: vec![
                SkillRow {
                    name: "release-model".to_string(),
                    description: "Take a project to a public release".to_string(),
                    aliases: Vec::new(),
                    usage: None,
                },
                SkillRow {
                    name: "debug".to_string(),
                    description: "Find a fault".to_string(),
                    aliases: Vec::new(),
                    usage: None,
                },
            ],
            tools: Vec::new(),
        };
        let values = SettingValues {
            model: "nemotron-3.5-lightning".to_string(),
            mode: "manual".to_string(),
            reasoning: "Effort: low".to_string(),
            profile: "default".to_string(),
        };
        let sessions = [
            session("a", "/w/lulu-coding-agent", "Chips take syn_* colours", 14),
            session("b", "/w/coco-mcp-inspector", "Refactor the bridge", 8),
            session("c", "/w/x", "Long paste as a chip", 3),
        ];
        entries(&catalog, &values, &settings(), &sessions, None)
    }

    /// What the transcripts hold: the memory capability's search answers it.
    fn quotes() -> HashMap<String, String> {
        HashMap::from([(
            "b".to_string(),
            "…we should move the runtime to its own thread…".to_string(),
        )])
    }

    fn labels(rows: &[Row], group: Group) -> Vec<&str> {
        rows.iter()
            .filter(|row| row.group == group)
            .map(|row| row.label.as_str())
            .collect()
    }

    fn ago(id: &str) -> String {
        format!("when {id}")
    }

    fn find(query: &str, scope: Scope) -> (Vec<Row>, usize) {
        matching(&board(), query, scope, ago, &quotes())
    }

    /// The Palette board: `mo` lists `/mode` and `/model` with their keys,
    /// settings that hold it, a skill, and the sessions whose text does.
    #[test]
    fn mo_lists_what_the_palette_board_shows() {
        let (rows, focus) = find("mo", Scope::Everything);
        // Both start with `mo`, so the table's order (alphabetical) decides,
        // as it does in the terminal's palette; the board lists `/model`
        // first (see app.md §9.13).
        assert_eq!(rows[focus].label, "/mode", "the first row has the focus");
        let commands = labels(&rows, Group::Commands);
        assert_eq!(&commands[..2], ["/mode", "/model"]);
        let mode = rows.iter().find(|row| row.label == "/mode").unwrap();
        assert_eq!(mode.key.as_deref(), Some("⇧⇥"));
        assert!(
            mode.description.ends_with("· alias: /permissions"),
            "{}",
            mode.description
        );
        assert_eq!(
            rows.iter().find(|row| row.label == "/model").unwrap().hits,
            [0, 1, 2],
            "the slash is marked with what was typed"
        );
        let settings = labels(&rows, Group::Settings);
        assert_eq!(settings, ["Defaults › Model", "Permissions › Mode"]);
        assert_eq!(
            rows.iter()
                .find(|row| row.label == "Permissions › Mode")
                .unwrap()
                .value,
            "manual"
        );
        assert_eq!(labels(&rows, Group::Skills), ["/release-model"]);
        let sessions = labels(&rows, Group::Sessions);
        assert_eq!(sessions, ["Refactor the bridge"], "{sessions:?}");
        let bridge = rows
            .iter()
            .find(|row| row.group == Group::Sessions)
            .unwrap();
        assert!(
            bridge
                .description
                .starts_with("coco-mcp-inspector · 8 turns · \"…we should move"),
            "{}",
            bridge.description
        );
        assert_eq!(bridge.value, "when b");
    }

    #[test]
    fn groups_keep_their_order_and_a_name_typed_whole_takes_the_focus() {
        let (rows, focus) = find("", Scope::Everything);
        let order: Vec<Group> = rows
            .iter()
            .map(|row| row.group)
            .fold(Vec::new(), |mut acc, g| {
                if acc.last() != Some(&g) {
                    acc.push(g);
                }
                acc
            });
        assert_eq!(order, Group::ALL);
        assert_eq!(focus, 0);
        let (rows, focus) = find("profile", Scope::Everything);
        assert_eq!(rows[focus].label, "/profile");
        let (rows, focus) = find("/mode", Scope::Everything);
        assert_eq!(rows[focus].label, "/mode", "the exact name beats /model");
        let (rows, focus) = find("permissions", Scope::Everything);
        assert_eq!(rows[focus].label, "/mode", "an alias names it exactly");
    }

    #[test]
    fn the_slash_lists_only_commands_and_skills_and_a_session_shows_five_when_empty() {
        let (rows, _) = find("re", Scope::Commands);
        assert!(rows
            .iter()
            .all(|row| matches!(row.group, Group::Commands | Group::Skills)));
        assert!(rows.iter().any(|row| row.label == "/resume"));
        let many: Vec<SessionMeta> = (0..9)
            .map(|n| session(&format!("s{n}"), "/w", &format!("t{n}"), 1))
            .collect();
        let entries = entries(
            &Catalog::default(),
            &SettingValues::default(),
            &settings(),
            &many,
            None,
        );
        let (rows, _) = matching(&entries, "", Scope::Everything, ago, &HashMap::new());
        assert_eq!(labels(&rows, Group::Sessions).len(), RECENT_SESSIONS);
    }

    #[test]
    fn an_archived_session_is_left_out_of_the_list_and_found_and_marked_by_a_query() {
        let mut away = session("z", "/w/lulu", "Plan the archive", 4);
        away.archived = true;
        let kept = session("y", "/w/lulu", "Plan the sidebar", 2);
        let entries = entries(
            &Catalog::default(),
            &SettingValues::default(),
            &settings(),
            &[away, kept],
            None,
        );
        let (rows, _) = matching(&entries, "", Scope::Everything, ago, &HashMap::new());
        assert_eq!(labels(&rows, Group::Sessions), ["Plan the sidebar"]);
        let (rows, _) = matching(&entries, "plan", Scope::Everything, ago, &HashMap::new());
        assert_eq!(
            labels(&rows, Group::Sessions),
            ["Plan the archive", "Plan the sidebar"]
        );
        let values: Vec<_> = rows
            .iter()
            .filter(|row| row.group == Group::Sessions)
            .map(|row| row.value.as_str())
            .collect();
        assert_eq!(
            values,
            ["when z · archived", "when y"],
            "marked, the other not"
        );
    }

    /// The session in front is pinned or unpinned from the palette once it
    /// is saved: the one row that applies, and none before.
    #[test]
    fn the_session_in_front_is_pinned_and_unpinned_from_the_palette() {
        let sessions = [session("q", "/w/lulu", "Plain one", 2)];
        let acts = |front: Option<bool>| -> Vec<Act> {
            entries(
                &Catalog::default(),
                &SettingValues::default(),
                &settings(),
                &sessions,
                front,
            )
            .into_iter()
            .filter_map(|entry| match entry.target {
                Target::Act(act @ (Act::PinSession | Act::UnpinSession)) => Some(act),
                _ => None,
            })
            .collect()
        };
        assert_eq!(acts(Some(false)), [Act::PinSession]);
        assert_eq!(acts(Some(true)), [Act::UnpinSession]);
        assert!(acts(None).is_empty(), "nothing saved to pin");
        let entries = entries(
            &Catalog::default(),
            &SettingValues::default(),
            &settings(),
            &sessions,
            Some(false),
        );
        let (rows, _) = matching(&entries, "pin", Scope::Everything, ago, &HashMap::new());
        assert!(labels(&rows, Group::Settings).contains(&"Sessions › Pin session"));
        let (rows, _) = matching(&entries, "project", Scope::Everything, ago, &HashMap::new());
        let found = labels(&rows, Group::Settings);
        assert!(found.contains(&"Sessions › Create project"), "{found:?}");
        assert!(found.contains(&"Sessions › Edit project"), "{found:?}");
    }

    #[test]
    fn the_sidebars_views_are_in_the_settings_group() {
        let (rows, _) = find("sidebar", Scope::Everything);
        let views: Vec<_> = rows
            .iter()
            .filter(|row| matches!(row.target, Target::View(_)))
            .map(|row| (row.label.as_str(), row.group))
            .collect();
        assert_eq!(
            views,
            [
                ("Sidebar › By project", Group::Settings),
                ("Sidebar › By time", Group::Settings),
                ("Sidebar › Archived", Group::Settings)
            ]
        );
        let (rows, _) = find("sidebar by time", Scope::Everything);
        assert!(rows
            .iter()
            .any(|row| row.target == Target::View(View::Time)));
        let (rows, _) = find("sidebar archived", Scope::Everything);
        assert!(rows
            .iter()
            .any(|row| row.target == Target::View(View::Archived)));
    }

    #[test]
    fn tab_completes_a_command_or_skill_with_its_slash_and_a_space() {
        let (rows, _) = find("deb", Scope::Everything);
        let debug = rows.iter().find(|row| row.label == "/debug").unwrap();
        assert_eq!(debug.completes.as_deref(), Some("/debug "));
        let setting = find("Permissions", Scope::Everything)
            .0
            .into_iter()
            .find(|row| row.group == Group::Settings)
            .unwrap();
        assert_eq!(setting.completes, None);
    }

    #[test]
    fn a_description_word_finds_a_command_under_the_palette_but_not_under_the_slash() {
        // `/context` is found by a word of its description (`usage`) under
        // the palette only; `/expand` is the terminal's, so nothing lists it.
        let by_word = |scope| {
            find("usage", scope)
                .0
                .iter()
                .any(|row| row.label == "/context")
        };
        assert!(by_word(Scope::Everything));
        assert!(!by_word(Scope::Commands));
        assert!(!find("detail", Scope::Everything)
            .0
            .iter()
            .any(|row| row.label == "/expand"));
    }

    #[test]
    fn the_rest_of_the_sheets_index_is_found_by_a_query_and_never_listed_by_an_empty_one() {
        let (rows, _) = find("", Scope::Everything);
        let listed = labels(&rows, Group::Settings);
        assert!(listed.contains(&"Appearance › Theme"), "{listed:?}");
        assert!(
            !listed.iter().any(|label| label.ends_with("› Sound")),
            "the palette does not grow a long list: {listed:?}"
        );
        // Held whole in a row's `Section › Name`, a tail row is found, and
        // marked; letters apart do not list the tail.
        let (rows, _) = find("sound", Scope::Everything);
        let sound = rows
            .iter()
            .find(|row| row.label == "Editor and notifications › Sound")
            .expect("Sound is found");
        assert_eq!(sound.hits.len(), 5);
        assert!(
            matches!(&sound.target, Target::Setting(show) if show.section == Some(Section::Editor))
        );
        // A provider form's field is a row only where there is a provider
        // whose form draws it.
        let (rows, _) = find("api key", Scope::Everything);
        assert!(!labels(&rows, Group::Settings).contains(&"Providers › API key"));
        let mut config = agent::Config::default();
        config.add_provider(
            agent::ProviderName::new("local").unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                ..Default::default()
            },
        );
        let with_provider = entries(
            &Catalog::default(),
            &SettingValues::default(),
            &index::settings(
                &config,
                &config,
                None,
                &crate::views::settings::skills::Found::default(),
                &crate::views::settings::plugins::Found::default(),
                "~/.lulu",
                index::Front::default(),
            ),
            &[],
            None,
        );
        let (rows, _) = matching(&with_provider, "api key", Scope::Everything, ago, &quotes());
        assert!(labels(&rows, Group::Settings).contains(&"Providers › API key"));
        let (rows, _) = find("sd", Scope::Everything);
        assert!(!labels(&rows, Group::Settings).contains(&"Editor and notifications › Sound"));
    }

    #[test]
    fn a_row_with_a_short_name_is_found_by_its_whole_name() {
        let mut config = agent::Config::default();
        config.capabilities.insert(
            agent::mcp_config::MCP_CAPABILITY.to_string(),
            agent::config::schema::CapabilityEntry {
                enabled: true,
                configurations: HashMap::from([(
                    agent::mcp_config::CONFIG_SERVERS.to_string(),
                    serde_json::json!({ "gh": { "transport": agent::mcp_config::STDIO } }),
                )]),
            },
        );
        let entries = entries(
            &Catalog::default(),
            &SettingValues::default(),
            &index::settings(
                &config,
                &config,
                None,
                &crate::views::settings::skills::Found::default(),
                &crate::views::settings::plugins::Found::default(),
                "~/.lulu",
                index::Front::default(),
            ),
            &[],
            None,
        );
        let found = |query: &str| {
            let (rows, _) = matching(&entries, query, Scope::Everything, ago, &quotes());
            rows.into_iter()
                .filter(|row| matches!(row.target, Target::Setting(_)))
                .map(|row| row.label)
                .collect::<Vec<_>>()
        };
        assert!(
            found("gh").iter().any(|label| label.ends_with("› gh")),
            "{:?}",
            found("gh")
        );
        assert!(found("GH ").iter().any(|label| label.ends_with("› gh")));
        for query in ["e", "pr"] {
            assert!(
                found(query).iter().all(|label| !label.ends_with("› gh")),
                "`{query}` lists a tail row"
            );
        }
        assert!(
            found("g").iter().all(|label| !label.ends_with("› gh")),
            "a part of the name is still under the floor"
        );
    }

    #[test]
    fn a_short_query_lists_none_of_the_tail_and_the_sessions_stay_in_view() {
        let (rows, _) = find("", Scope::Everything);
        let headlines: Vec<String> = labels(&rows, Group::Settings)
            .into_iter()
            .map(str::to_string)
            .collect();
        for query in ["e", "pr", "lo"] {
            let (rows, _) = find(query, Scope::Everything);
            let settings: Vec<&str> = rows
                .iter()
                .filter(|row| matches!(row.target, Target::Setting(_)))
                .map(|row| row.label.as_str())
                .collect();
            assert!(
                settings
                    .iter()
                    .all(|label| headlines.iter().any(|h| h == label)),
                "`{query}` lists a row of the tail: {settings:?}"
            );
        }
        let (rows, _) = find("e", Scope::Everything);
        assert!(
            labels(&rows, Group::Sessions).len() >= 2,
            "the sessions are listed, not pushed out by the index"
        );
        // A section's name does not list its rows; a row's own name does, at
        // the start of a word.
        let (rows, _) = find("telemetry", Scope::Everything);
        let settings = labels(&rows, Group::Settings);
        assert!(
            !settings.contains(&"Logs and telemetry › Endpoint"),
            "`telemetry` is a section's word, not the row's: {settings:?}"
        );
        let (rows, _) = find("log", Scope::Everything);
        let settings = labels(&rows, Group::Settings);
        assert!(
            settings.contains(&"Logs and telemetry › Log files"),
            "{settings:?}"
        );
        assert!(
            !settings.contains(&"Logs and telemetry › Endpoint"),
            "{settings:?}"
        );
        let (rows, _) = find("sound", Scope::Everything);
        assert!(labels(&rows, Group::Settings).contains(&"Editor and notifications › Sound"));
        let (rows, _) = find("files", Scope::Everything);
        assert!(
            labels(&rows, Group::Settings).contains(&"Logs and telemetry › Log files"),
            "a later word of the name starts a word"
        );
    }

    #[test]
    fn the_settings_sheets_search_lists_the_palettes_setting_rows_by_section() {
        assert!(
            find_settings(&settings(), "  ").is_empty(),
            "nothing typed, nothing listed"
        );
        // A row is found by its name: the palette's rules, so `mode` holds
        // in `Model` too.
        let hits = find_settings(&settings(), "mode");
        let found: Vec<(Section, &str)> = hits
            .iter()
            .map(|hit| (hit.section, hit.row.as_str()))
            .collect();
        assert!(found.contains(&(Section::Permissions, "Mode")), "{found:?}");
        assert!(found.contains(&(Section::Defaults, "Model")), "{found:?}");
        let mode = hits.iter().find(|hit| hit.row == "Mode").unwrap();
        assert_eq!(mode.row_hits, [0, 1, 2, 3]);
        assert!(mode.section_hits.is_empty());
        assert!(!mode.description.is_empty());
        // A section's name finds its rows, marked in the section.
        let hits = find_settings(&settings(), "perm");
        assert_eq!(hits[0].section, Section::Permissions);
        assert_eq!(hits[0].section_hits, [0, 1, 2, 3]);
        assert!(hits[0].row_hits.is_empty());
        // Only the sheet's rows: the palette's sidebar views and worktree
        // item are not settings.
        assert!(find_settings(&settings(), "archived").is_empty());
        assert!(find_settings(&settings(), "worktree").is_empty());
        assert!(find_settings(&settings(), "zzzz").is_empty());
        // The sheet holds no values: the palette shows `none` for an empty
        // effort, and the sheet must not find Reasoning by it (letters of
        // `none` found apart in other rows are the palette's rule).
        assert!(find_settings(&settings(), "none")
            .iter()
            .all(|hit| hit.row != "Reasoning"));
    }
}
