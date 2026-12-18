//! A look as one line of text (`docs/design/app.md` §4): what Settings ›
//! Appearance copies to the clipboard and imports from it, so a theme can be
//! sent to someone, kept in a note or checked into a dotfiles repository.
//!
//! The line is `lulu-theme-v1:` and one compact JSON object:
//!
//! ```text
//! lulu-theme-v1:{"preset":"tokyo-night","font":"system","dark":{"accent":"#3d59a1","background":"#1a1b26","foreground":"#c0caf5"},"light":{"accent":"#2959aa","background":"#e6e7ed","foreground":"#343b58"}}
//! ```
//!
//! It always holds all six colours as chosen (the preset's where nothing is
//! adjusted), so it gives the same look after a preset's table changes, and a
//! `font` only when it is not Inter. The colour mode (`ui.theme`) is not in
//! it: that is the person's and the system's. Importing fails closed: any
//! part that cannot be used refuses the whole line and nothing changes.

use agent::config::ThemePreset;
use serde::{Deserialize, Serialize};

/// What starts a theme line, up to the version.
pub(super) const STEM: &str = "lulu-theme-v";

/// What starts a theme line this build reads and writes.
pub(super) const PREFIX: &str = "lulu-theme-v1:";

/// The longest line a theme is, in bytes: the six colours, a long family name
/// and a good deal of room, and far under what a clipboard holds.
pub(super) const MAX_BYTES: usize = 2_048;

/// The JSON of a line. An unknown key anywhere refuses the line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SharedThemeLine {
    pub(super) preset: ThemePreset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) font: Option<String>,
    pub(super) dark: Colours,
    pub(super) light: Colours,
}

/// The three colours of one mode, each `#rrggbb`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Colours {
    pub(super) accent: String,
    pub(super) background: String,
    pub(super) foreground: String,
}

#[cfg(test)]
mod tests;
