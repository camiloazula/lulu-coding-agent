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
pub enum HelpSection {
    Keys,
    Commands,
    Tools,
    About,
}

impl HelpSection {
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
mod tests;
