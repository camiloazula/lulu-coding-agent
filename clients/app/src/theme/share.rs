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

use super::{presets, Adjust, Font, Hex, Look, Refusal, SYSTEM_FONT_SETTING, UI_FONT};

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
struct Line {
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

impl Look {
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
        let line = Line {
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
        current: &Look,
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
        let line: Line = serde_json::from_str(json).map_err(|_| Refusal::NotATheme)?;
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
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::theme::TextSize;

    fn installed(name: &str) -> bool {
        name == "Avenir Next"
    }

    /// `look` copied and imported again.
    fn round(look: &Look) -> (Look, Option<String>) {
        Look::from_share(&look.share(), &Look::default(), installed).expect("the line imports")
    }

    fn adjusted(preset: ThemePreset) -> Look {
        let hex = |text: &str| Hex::read(text).expect("a colour");
        Look::of(preset)
            .with_font(Font::Family("Avenir Next".into()))
            .with_accent(true, Some(hex("#3d59a1")))
            .with_background(true, Some(hex("#0b0c10")))
            .expect("dark enough")
            .with_foreground(false, Some(hex("#220011")))
    }

    /// A good line's JSON, which a test breaks one part of.
    fn good() -> Value {
        serde_json::from_str(&Look::of(ThemePreset::TokyoNight).share()[PREFIX.len()..])
            .expect("JSON")
    }

    fn line(json: &Value) -> String {
        format!("{PREFIX}{json}")
    }

    #[test]
    fn a_theme_survives_copy_and_import() {
        let mut looks = vec![Look::default(), Look::default().with_font(Font::System)];
        looks.extend(ThemePreset::ALL.map(Look::of));
        looks.extend(ThemePreset::ALL.map(adjusted));
        for look in looks {
            assert_eq!(round(&look), (look.clone(), None), "{}", look.share());
        }
    }

    /// The line is the one the design writes: six colours as chosen, the
    /// font only when it is not Inter, in this order.
    #[test]
    fn the_line_is_the_one_the_design_writes() {
        let look = Look::of(ThemePreset::TokyoNight)
            .with_font(Font::System)
            .with_accent(true, Hex::read("#3d59a1").ok());
        assert_eq!(
            look.share(),
            "lulu-theme-v1:{\"preset\":\"tokyo-night\",\"font\":\"system\",\
             \"dark\":{\"accent\":\"#3d59a1\",\"background\":\"#1a1b26\",\"foreground\":\"#c0caf5\"},\
             \"light\":{\"accent\":\"#2959aa\",\"background\":\"#e6e7ed\",\"foreground\":\"#343b58\"}}"
        );
        assert!(!Look::default().share().contains("font"));
        assert!(Look::default().share().len() < MAX_BYTES / 4);
    }

    /// The text size is the window's, not the theme's: a line never carries
    /// it, and an import leaves the size in force as it is.
    #[test]
    fn a_line_never_carries_the_size_and_an_import_keeps_the_one_in_force() {
        let large = TextSize::new(17).expect("in range");
        for look in [Look::default(), adjusted(ThemePreset::Flexoki)] {
            let share = look.clone().with_size(large).share();
            assert_eq!(share, look.share(), "the size is not in the line");
            assert!(!share.contains("size"), "{share}");
        }
        let share = adjusted(ThemePreset::Flexoki).share();
        let current = Look::default().with_size(large);
        let (look, missing) = Look::from_share(&share, &current, installed).expect("imports");
        assert_eq!((look.size(), missing), (large, None), "the size stays");
        assert_eq!(look.preset(), ThemePreset::Flexoki, "the colours are taken");
        // An import over a default size leaves it default.
        let (look, _) = Look::from_share(&share, &Look::default(), installed).expect("imports");
        assert_eq!(look.size(), TextSize::DEFAULT);
    }

    #[test]
    fn whitespace_round_a_line_is_fine() {
        let share = adjusted(ThemePreset::Flexoki).share();
        for padded in [format!("  {share}\n"), format!("\n\t{share}  \r\n")] {
            assert_eq!(
                Look::from_share(&padded, &Look::default(), installed).map(|(look, _)| look),
                Ok(adjusted(ThemePreset::Flexoki))
            );
        }
    }

    /// A line is taken whole or not at all: each of these changes nothing.
    #[test]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn a_bad_line_changes_nothing() {
        let mut cases: Vec<(&str, String, Refusal)> = vec![
            ("empty", String::new(), Refusal::NotATheme),
            ("blank", " \n ".into(), Refusal::NotATheme),
            ("no prefix", good().to_string(), Refusal::NotATheme),
            (
                "a prefix and no version",
                "lulu-theme-v:{}".into(),
                Refusal::NotATheme,
            ),
            (
                "version zero",
                format!("lulu-theme-v0:{}", good()),
                Refusal::NotATheme,
            ),
            (
                "not a number",
                format!("lulu-theme-vx:{}", good()),
                Refusal::NotATheme,
            ),
            ("no colon", "lulu-theme-v1".into(), Refusal::NotATheme),
            (
                "newer",
                format!("lulu-theme-v2:{}", good()),
                Refusal::NewerTheme(2),
            ),
            (
                "much newer",
                format!("lulu-theme-v17:{}", good()),
                Refusal::NewerTheme(17),
            ),
            (
                "a plus sign",
                format!("lulu-theme-v+1:{}", good()),
                Refusal::NotATheme,
            ),
            (
                "a leading zero",
                format!("lulu-theme-v01:{}", good()),
                Refusal::NotATheme,
            ),
            (
                "a leading zero on a later version",
                format!("lulu-theme-v02:{}", good()),
                Refusal::NotATheme,
            ),
            (
                "a version too long for a number",
                format!("lulu-theme-v99999999999:{}", good()),
                Refusal::NewerTheme(u32::MAX),
            ),
            (
                "not JSON",
                format!("{PREFIX}preset=lulu"),
                Refusal::NotATheme,
            ),
            (
                "truncated",
                {
                    let full = line(&good());
                    full[..full.len() - 3].to_string()
                },
                Refusal::NotATheme,
            ),
            ("a string", format!("{PREFIX}\"x\""), Refusal::NotATheme),
            (
                "too long",
                format!("{PREFIX}{}", " ".repeat(MAX_BYTES) + "{}"),
                Refusal::TooLong,
            ),
        ];
        let broken = |edit: &dyn Fn(&mut Value)| {
            let mut json = good();
            edit(&mut json);
            line(&json)
        };
        let colour = |text: &str| Refusal::NotAColour(text.to_string());
        cases.extend([
            (
                "a key at the top",
                broken(&|j| j["extra"] = json!(1)),
                Refusal::NotATheme,
            ),
            (
                "a key in dark",
                broken(&|j| j["dark"]["extra"] = json!("#000000")),
                Refusal::NotATheme,
            ),
            (
                "a key in light",
                broken(&|j| j["light"]["glint"] = json!("#000000")),
                Refusal::NotATheme,
            ),
            (
                "an unknown preset",
                broken(&|j| j["preset"] = json!("gruvbox")),
                Refusal::NotATheme,
            ),
            (
                "no preset",
                broken(&|j| {
                    j.as_object_mut().unwrap().remove("preset");
                }),
                Refusal::NotATheme,
            ),
            (
                "no light",
                broken(&|j| {
                    j.as_object_mut().unwrap().remove("light");
                }),
                Refusal::NotATheme,
            ),
            (
                "no accent",
                broken(&|j| {
                    j["dark"].as_object_mut().unwrap().remove("accent");
                }),
                Refusal::NotATheme,
            ),
            (
                "a colour that is a number",
                broken(&|j| j["dark"]["accent"] = json!(255)),
                Refusal::NotATheme,
            ),
            (
                "five digits",
                broken(&|j| j["dark"]["accent"] = json!("#12345")),
                colour("#12345"),
            ),
            (
                "not hex",
                broken(&|j| j["light"]["foreground"] = json!("#gggggg")),
                colour("#gggggg"),
            ),
            (
                "a name",
                broken(&|j| j["dark"]["background"] = json!("red")),
                colour("red"),
            ),
            (
                "eight digits",
                broken(&|j| j["dark"]["accent"] = json!("#12345678")),
                colour("#12345678"),
            ),
            (
                "no hash",
                broken(&|j| j["dark"]["accent"] = json!("3d59a1")),
                colour("3d59a1"),
            ),
            (
                "a background too light for dark",
                broken(&|j| j["dark"]["background"] = json!("#ffffff")),
                Refusal::Background { dark: true },
            ),
            (
                "a background too dark for light",
                broken(&|j| j["light"]["background"] = json!("#1a1b26")),
                Refusal::Background { dark: false },
            ),
            (
                "a mid-toned background",
                broken(&|j| j["dark"]["background"] = json!("#777777")),
                Refusal::Background { dark: true },
            ),
        ]);
        for (what, text, refusal) in cases {
            assert_eq!(
                Look::from_share(&text, &Look::default(), installed),
                Err(refusal),
                "{what}"
            );
        }
        // 2,049 bytes of otherwise good line, and exactly 2,048 of it.
        let full = line(&good());
        let pad = |to: usize| {
            format!(
                "{}{}",
                &full[..full.len() - 1],
                " ".repeat(to - full.len()) + "}"
            )
        };
        assert_eq!(pad(MAX_BYTES).len(), MAX_BYTES);
        assert!(Look::from_share(&pad(MAX_BYTES), &Look::default(), installed).is_ok());
        assert_eq!(
            Look::from_share(&pad(MAX_BYTES + 1), &Look::default(), installed),
            Err(Refusal::TooLong)
        );
    }

    /// A font that is not installed does not cost the colours: the font in use
    /// stays and the line says which was named.
    #[test]
    fn a_font_that_is_not_installed_keeps_the_colours() {
        let share = adjusted(ThemePreset::Catppuccin)
            .with_font(Font::Family("Comic Sans".into()))
            .share();
        let current = Look::default().with_font(Font::Family("Avenir Next".into()));
        let (look, missing) = Look::from_share(&share, &current, installed).expect("imports");
        assert_eq!(missing.as_deref(), Some("Comic Sans"));
        assert_eq!(look.font(), current.font(), "the font in use stays");
        assert_eq!(
            look,
            adjusted(ThemePreset::Catppuccin),
            "the colours are taken"
        );
        // A line with no font is Inter, whatever was in use.
        let share = Look::of(ThemePreset::Flexoki).share();
        let (look, missing) = Look::from_share(&share, &current, installed).expect("imports");
        assert_eq!((look.font(), missing), (&Font::Inter, None));
        // Naming Inter or the system's is never missing.
        for (name, font) in [("Inter", Font::Inter), ("system", Font::System)] {
            let mut json = good();
            json["font"] = json!(name);
            let (look, missing) =
                Look::from_share(&line(&json), &current, |_| false).expect("imports");
            assert_eq!((look.font(), missing), (&font, None), "{name}");
        }
    }

    /// A colour equal to the preset's is not held, so a copy of an untouched
    /// look imports as untouched.
    #[test]
    fn an_untouched_preset_imports_untouched() {
        for preset in ThemePreset::ALL {
            let (look, _) = round(&Look::of(preset));
            assert!(!look.is_adjusted(), "{preset:?}");
            assert_eq!(look.settings(), Look::of(preset).settings());
        }
    }
}
