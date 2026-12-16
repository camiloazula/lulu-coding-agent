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

use super::{presets, Adjust, AppearanceLook, Font, Hex, Refusal, SYSTEM_FONT_SETTING, UI_FONT};

/// What starts a theme line, up to the version.
const STEM: &str = "lulu-theme-v";

/// What starts a theme line this build reads and writes.
const PREFIX: &str = "lulu-theme-v1:";

/// The longest line a theme is, in bytes: the six colours, a long family name
/// and a good deal of room, and far under what a clipboard holds.
const MAX_BYTES: usize = 2_048;

/// The JSON of a line. An unknown key anywhere refuses the line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedThemeLine {
    preset: ThemePreset,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    font: Option<String>,
    dark: Colours,
    light: Colours,
}

/// The three colours of one mode, each `#rrggbb`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Colours {
    accent: String,
    background: String,
    foreground: String,
}

impl AppearanceLook {
    /// This look as a line of text: [`Self::from_share`]'s input.
    #[must_use]
    pub fn share(&self) -> String {
        let colours = |dark: bool| {
            let own = presets::palette(self.preset, dark);
            let adjust = self.adjustment(dark);
            Colours {
                accent: adjust.accent.unwrap_or(own.accent).to_string(),
                background: adjust.background.unwrap_or(own.bg).to_string(),
                foreground: adjust.foreground.unwrap_or(own.text).to_string(),
            }
        };
        let font = match &self.font {
            Font::Inter => None,
            Font::System => Some(SYSTEM_FONT_SETTING.to_string()),
            Font::Family(name) => Some(name.to_string()),
        };
        let line = SharedThemeLine {
            preset: self.preset,
            font,
            dark: colours(true),
            light: colours(false),
        };
        match serde_json::to_string(&line) {
            Ok(json) => format!("{PREFIX}{json}"),
            // A struct of strings and one enum has no way to fail.
            Err(_) => unreachable!("a theme line is plain JSON"),
        }
    }

    /// The look a line of text describes, or why it is not one. The second
    /// value is the font the line names that `installed` does not find: the
    /// colours are taken all the same and the font of `current` (the look in
    /// force) stays. The text size is never in a line: it is `current`'s. A line
    /// that names no font is Inter.
    ///
    /// Text is trimmed, then it must be at most [`MAX_BYTES`], start with
    /// `lulu-theme-v1:` and be JSON of exactly the keys of a line. Any colour
    /// that is not `#rrggbb`, any background its mode refuses, any preset it
    /// does not know refuses the whole line.
    pub fn from_share(
        text: &str,
        current: &AppearanceLook,
        installed: impl Fn(&str) -> bool,
    ) -> Result<(Self, Option<String>), Refusal> {
        let text = text.trim();
        if text.len() > MAX_BYTES {
            return Err(Refusal::TooLong);
        }
        let Some(rest) = text.strip_prefix(STEM) else {
            return Err(Refusal::NotATheme);
        };
        let (version, json) = rest.split_once(':').ok_or(Refusal::NotATheme)?;
        // The version is plain digits with no leading zero (not `+1`, not
        // `01`); one too long for a number is a later version all the same.
        let plain = !version.is_empty()
            && version.bytes().all(|digit| digit.is_ascii_digit())
            && !(version.len() > 1 && version.starts_with('0'));
        if !plain {
            return Err(Refusal::NotATheme);
        }
        match version.parse::<u32>().unwrap_or(u32::MAX) {
            1 => {}
            0 => return Err(Refusal::NotATheme),
            newer => return Err(Refusal::NewerTheme(newer)),
        }
        let line: SharedThemeLine = serde_json::from_str(json).map_err(|_| Refusal::NotATheme)?;
        let mut look = Self::of(line.preset);
        for (dark, colours) in [(true, &line.dark), (false, &line.light)] {
            let adjust = Adjust {
                accent: Some(Hex::read(&colours.accent)?),
                background: Some(Hex::read(&colours.background)?),
                foreground: Some(Hex::read(&colours.foreground)?),
            };
            look = look
                .with_accent(dark, adjust.accent)
                .with_foreground(dark, adjust.foreground)
                .with_background(dark, adjust.background)?;
        }
        let (font, missing) = match line.font.as_deref().map(str::trim) {
            None | Some("" | UI_FONT) => (Font::Inter, None),
            Some(SYSTEM_FONT_SETTING) => (Font::System, None),
            Some(name) if installed(name) => (Font::Family(name.to_string().into()), None),
            Some(name) => (current.font().clone(), Some(name.to_string())),
        };
        Ok((look.with_font(font).with_size(current.size()), missing))
    }
}

#[cfg(test)]
mod tests;
