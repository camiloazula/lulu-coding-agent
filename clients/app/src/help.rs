//! What the Help sheet lists (`docs/design/app.md` §10): its four sections
//! and their rows, all read from the places that own them: the keymap
//! ([`crate::keymap::BINDINGS`]), the builtin commands
//! (`agent::commands::Builtin`), the tools' own metadata
//! ([`crate::catalog::Catalog`]) and the product's identity. A search narrows the
//! lists of Keys, Commands and What each tool does together; About is not
//! searched.

use agent::commands::Builtin;

use crate::catalog::ToolRow;
use crate::keymap::{self, Act, Binding, Context, BINDINGS};
use crate::menus;

/// The sections on the left of the window, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Keys,
    Commands,
    Tools,
    About,
}

impl Section {
    pub const ALL: [Self; 4] = [Self::Keys, Self::Commands, Self::Tools, Self::About];

    /// The name in the section list.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Keys => "Keys",
            Self::Commands => "Commands",
            Self::Tools => "What each tool does",
            Self::About => "About Lulu",
        }
    }

    /// The line under the list.
    #[must_use]
    pub fn foot(self) -> String {
        let palette = keymap::for_act(Act::Palette).map_or_else(String::new, Binding::label);
        match self {
            Self::Keys => format!(
                "Commands lists each /command with its key and alias. {palette} opens the palette."
            ),
            Self::Commands => {
                format!(
                    "Type a command in the composer, or choose it from the palette on {palette}."
                )
            }
            Self::Tools => {
                "What the agent can do, in the words each tool gives for itself.".to_string()
            }
            Self::About => {
                format!("The licences of the crates this app is built from are in {NOTICES_FILE}, in the repository.")
            }
        }
    }
}

/// Whether every word of `query` is somewhere in `fields`, without case.
#[must_use]
pub fn keeps(query: &str, fields: &[&str]) -> bool {
    let haystack = fields.join(" ").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| haystack.contains(word))
}

/// The Keys section: each context that has a key `query` keeps, with those
/// keys, in the keymap's order.
#[must_use]
pub fn key_groups(query: &str) -> Vec<(Context, Vec<&'static Binding>)> {
    Context::ALL
        .into_iter()
        .filter_map(|context| {
            let keys: Vec<&Binding> = BINDINGS
                .iter()
                .filter(|binding| binding.context == context)
                .filter(|binding| {
                    keeps(
                        query,
                        &[
                            &binding.label(),
                            &binding.word(),
                            binding.detail,
                            context.name(),
                        ],
                    )
                })
                .collect();
            (!keys.is_empty()).then_some((context, keys))
        })
        .collect()
}

/// A row of the Commands section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandRow {
    /// `/model`.
    pub name: String,
    /// What it takes after its name.
    pub usage: Option<&'static str>,
    /// The key that does the same.
    pub key: Option<String>,
    /// `/permissions`, `/session, /sessions`.
    pub aliases: String,
    pub description: &'static str,
}

/// The Commands section: every slash command the window offers that
/// `query` keeps.
#[must_use]
pub fn command_rows(query: &str) -> Vec<CommandRow> {
    menus::commands()
        .map(|builtin: Builtin| CommandRow {
            name: menus::command_name(builtin),
            usage: builtin.usage(),
            key: keymap::command_key(builtin),
            aliases: builtin
                .aliases()
                .iter()
                .map(|alias| format!("/{alias}"))
                .collect::<Vec<_>>()
                .join(", "),
            description: builtin.description(),
        })
        .filter(|row| {
            keeps(
                query,
                &[
                    &row.name,
                    row.usage.unwrap_or_default(),
                    row.key.as_deref().unwrap_or_default(),
                    &row.aliases,
                    row.description,
                ],
            )
        })
        .collect()
}

/// The tools `query` keeps: their label, name or description holds it.
#[must_use]
pub fn tool_rows<'a>(tools: &'a [ToolRow], query: &str) -> Vec<&'a ToolRow> {
    tools
        .iter()
        .filter(|tool| keeps(query, &[&tool.label, &tool.name, &tool.description]))
        .collect()
}

/// The file of third-party notices the app ships with (`just notices`), at
/// the root of the source and next to the licences in a release.
pub const NOTICES_FILE: &str = "THIRD-PARTY-NOTICES-lulu-app.md";

/// Where the notices are in the repository, on its main branch: About opens
/// this address.
#[must_use]
pub fn notices_url() -> String {
    format!("{}/blob/main/{NOTICES_FILE}", env!("CARGO_PKG_REPOSITORY"))
}

/// The identity About shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub name: &'static str,
    pub version: &'static str,
    pub tagline: &'static str,
}

/// The app's name, version and tagline.
#[must_use]
pub fn about() -> About {
    About {
        name: crate::APP_NAME,
        version: env!("CARGO_PKG_VERSION"),
        tagline: agent::present::TAGLINE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_section_lists_every_binding_by_context() {
        let groups = key_groups("");
        let listed: usize = groups.iter().map(|(_, keys)| keys.len()).sum();
        assert_eq!(listed, BINDINGS.len());
        assert_eq!(groups[0].0, Context::Composer);
        assert_eq!(
            groups[0].1[0].label(),
            "enter",
            "the first row of the board"
        );
    }

    /// One query narrows Keys and Commands together: a key by its spelling, a
    /// command by its name, and both by a word they share.
    #[test]
    fn one_query_finds_a_key_and_a_command_together() {
        let open = key_groups("⌘O");
        assert!(
            open.iter()
                .flat_map(|(_, keys)| keys)
                .any(|key| key.label() == "⌘O"),
            "a key is found by its spelling"
        );
        assert!(command_rows("/settings")
            .iter()
            .any(|row| row.name == "/settings"));
        assert!(!key_groups("settings").is_empty());
        assert!(command_rows("settings")
            .iter()
            .any(|row| row.name == "/settings"));
    }

    #[test]
    fn a_query_keeps_the_rows_whose_words_hold_it() {
        let groups = key_groups("review");
        let words: Vec<String> = groups
            .iter()
            .flat_map(|(_, keys)| keys.iter().map(|key| key.word()))
            .collect();
        assert!(words.contains(&"Review pane".to_string()), "{words:?}");
        // A context's name finds its keys.
        assert!(key_groups("palette")
            .iter()
            .any(|(context, _)| *context == Context::Palette));
        assert!(key_groups("zzzz").is_empty());
        assert!(keeps("  ", &["anything"]));
        assert!(keeps("NEW  line", &["⇧enter", "New line"]));
        assert!(!keeps("new tab", &["New line"]));
    }

    #[test]
    fn the_commands_section_lists_each_command_with_its_key_alias_and_description() {
        let rows = command_rows("");
        assert_eq!(rows.len(), menus::commands().count());
        let mode = rows.iter().find(|row| row.name == "/mode").unwrap();
        assert_eq!(mode.key.as_deref(), Some("⇧⇥"));
        assert_eq!(mode.aliases, "/permissions");
        assert_eq!(mode.description, Builtin::Mode.description());
        let sessions = rows.iter().find(|row| row.name == "/resume").unwrap();
        assert_eq!(sessions.aliases, "/session, /sessions");
        assert!(rows.iter().all(|row| row.name != "/expand"));
        assert_eq!(command_rows("help")[0].name, "/keys", "found by its alias");
    }

    #[test]
    fn the_tools_section_filters_by_label_and_description() {
        let tools = vec![
            ToolRow {
                name: "read".to_string(),
                label: "Read".to_string(),
                description: "Read a file".to_string(),
            },
            ToolRow {
                name: "run".to_string(),
                label: "Run".to_string(),
                description: "Run a shell command".to_string(),
            },
        ];
        assert_eq!(tool_rows(&tools, "").len(), 2);
        assert_eq!(tool_rows(&tools, "shell")[0].name, "run");
    }

    /// The notices About opens are the app's own file, at the root of the
    /// repository the address names.
    #[test]
    fn about_opens_the_notices_file_of_the_repository() {
        let url = notices_url();
        assert!(url.starts_with("https://github.com/"), "{url}");
        assert!(
            url.ends_with(&format!("/blob/main/{NOTICES_FILE}")),
            "{url}"
        );
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(root.join(NOTICES_FILE).is_file());
    }

    #[test]
    fn about_carries_the_mark_the_version_and_the_tagline() {
        let about = about();
        assert_eq!(about.name, "Lulu");
        assert_eq!(about.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(about.tagline, "coding agent for local LLMs");
    }

    /// `app.md` §6: every chord of the keymap is an item of the menu bar,
    /// where the system shows its key. (Every row of the keymap is a row of
    /// the drawn Help sheet: `tests/screenshots/palette_help.rs`.)
    #[test]
    fn every_chord_is_an_item_of_the_menu_bar() {
        let in_bar = menus::acts();
        for binding in BINDINGS {
            for chord in binding.chords {
                assert!(
                    in_bar.contains(&chord.act),
                    "{} has no menu item",
                    binding.label()
                );
            }
        }
    }

    /// A command that names a key shows it in Help. (Its key is in the menu
    /// bar through the chord's own item: the test above.)
    #[test]
    fn a_command_with_a_key_shows_it_in_commands() {
        for builtin in menus::commands() {
            if let Some(key) = keymap::command_key(builtin) {
                let row = command_rows("")
                    .into_iter()
                    .find(|row| row.name == menus::command_name(builtin))
                    .unwrap();
                assert_eq!(row.key, Some(key.clone()));
                assert!(
                    BINDINGS.iter().any(|binding| binding.label() == key),
                    "{key} is a row of the keymap"
                );
            }
        }
    }
}
