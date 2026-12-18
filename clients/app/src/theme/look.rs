//! The look Settings › Appearance chooses (`app.md` §4): the window's
//! face, the colour preset and the person's adjustments to it in each mode,
//! the colours as the page shows them, and the look as one line of text to
//! share.

use agent::config::{AppearanceSettings, ColourSettings, ThemePreset};
use gpui_kit::{Global, SharedString};

use super::chosen::{SYSTEM_FONT, SYSTEM_FONT_SETTING, UI_FONT};
use super::share::{Colours, SharedThemeLine, MAX_BYTES, PREFIX, STEM};
use super::{derive, presets, Adjust, Hex, ModeColours, Refusal, TextSize, Tokens};

/// The window's face (`app.appearance.font`): Inter, the system's, or an
/// installed family. Code stays in Geist Mono.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Font {
    /// The embedded Inter, unless the person chose another.
    #[default]
    Inter,
    /// The system's interface font.
    System,
    /// An installed family, by name.
    Family(SharedString),
}

impl Font {
    /// The family name GPUI draws with.
    #[must_use]
    pub fn family(&self) -> &str {
        match self {
            Self::Inter => UI_FONT,
            Self::System => SYSTEM_FONT,
            Self::Family(name) => name,
        }
    }
}

/// What Settings › Appearance holds: the colour preset, the person's
/// adjustments to its colours in each mode, the window's face and how large
/// its text is. It is only ever built valid, and kept as a global; [`apply`] puts a new one in force.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppearanceLook {
    pub(super) preset: ThemePreset,
    pub(super) font: Font,
    /// A family the config names that was not installed at start: Inter is
    /// drawn, and the name is written back with the next change until
    /// another font is chosen.
    pub(super) unresolved: Option<String>,
    /// How large the window's text is. Not a colour: a preset, a reset and an
    /// import never change it, and the theme line never carries it.
    pub(super) size: TextSize,
    pub(super) dark: Adjust,
    pub(super) light: Adjust,
}

impl Global for AppearanceLook {}

/// A colour of a look as the page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownColour {
    /// The colour in force.
    pub colour: Hex,
    /// Whether a colour the person gave was stepped to read, so the colour in
    /// force is not what they typed: the field's dot shows the colour drawn.
    pub stepped: bool,
}

/// The three colours a person adjusts, as the mode on show draws them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawnColours {
    /// The accent.
    pub accent: ShownColour,
    /// The background; used as given, never stepped.
    pub background: ShownColour,
    /// The foreground, which is the set's `text`.
    pub foreground: ShownColour,
}

impl AppearanceLook {
    /// `preset`'s own colours in Inter at the default text size: a start
    /// over, nothing adjusted.
    #[must_use]
    pub fn of(preset: ThemePreset) -> Self {
        Self {
            preset,
            ..Self::default()
        }
    }

    /// The same look in `font`.
    #[must_use]
    pub fn with_font(self, font: Font) -> Self {
        Self {
            font,
            unresolved: None,
            ..self
        }
    }

    /// The same look at `size`.
    #[must_use]
    pub fn with_size(self, size: TextSize) -> Self {
        Self { size, ..self }
    }

    /// Start over on `preset`: its own colours in both modes, every
    /// adjustment cleared, the font and the text size kept.
    #[must_use]
    pub fn with_preset(self, preset: ThemePreset) -> Self {
        Self {
            font: self.font,
            unresolved: self.unresolved,
            size: self.size,
            ..Self::of(preset)
        }
    }

    /// The same preset with every adjustment cleared, the font and the text
    /// size kept.
    #[must_use]
    pub fn cleared(self) -> Self {
        let preset = self.preset;
        self.with_preset(preset)
    }

    /// The colour preset.
    #[must_use]
    pub fn preset(&self) -> ThemePreset {
        self.preset
    }

    /// The window's face.
    #[must_use]
    pub fn font(&self) -> &Font {
        &self.font
    }

    /// How large the window's text is.
    #[must_use]
    pub fn size(&self) -> TextSize {
        self.size
    }

    /// What is adjusted in one mode.
    #[must_use]
    pub fn adjustment(&self, dark: bool) -> &Adjust {
        if dark {
            &self.dark
        } else {
            &self.light
        }
    }

    /// Whether any colour of either mode is adjusted: what Reset puts back.
    #[must_use]
    pub fn is_adjusted(&self) -> bool {
        self.dark != Adjust::default() || self.light != Adjust::default()
    }

    /// `change` made to the adjustments of one mode.
    fn adjust(mut self, dark: bool, change: impl FnOnce(&mut Adjust, &ModeColours)) -> Self {
        let own = presets::palette(self.preset, dark);
        let adjust = if dark {
            &mut self.dark
        } else {
            &mut self.light
        };
        change(adjust, &own);
        self
    }

    /// The accent in one mode: `None`, or a value equal to the preset's own,
    /// leaves the preset's. The accent is never refused: it is stepped
    /// to read ([`derive::legible_on`]).
    #[must_use]
    pub fn with_accent(self, dark: bool, accent: Option<Hex>) -> Self {
        self.adjust(dark, |adjust, own| {
            adjust.accent = accent.filter(|accent| *accent != own.accent);
        })
    }

    /// The foreground (the text colour) in one mode, as [`Self::with_accent`].
    #[must_use]
    pub fn with_foreground(self, dark: bool, foreground: Option<Hex>) -> Self {
        self.adjust(dark, |adjust, own| {
            adjust.foreground = foreground.filter(|foreground| *foreground != own.text);
        })
    }

    /// The background in one mode, as [`Self::with_accent`], but refused when
    /// the mode cannot serve it ([`derive::serves`]): the one colour whose
    /// contrast is a refusal.
    pub fn with_background(self, dark: bool, background: Option<Hex>) -> Result<Self, Refusal> {
        if background.is_some_and(|background| !derive::serves(background, dark)) {
            return Err(Refusal::Background { dark });
        }
        Ok(self.adjust(dark, |adjust, own| {
            adjust.background = background.filter(|background| *background != own.bg);
        }))
    }

    /// One of the preset's named accents, in both modes.
    #[must_use]
    pub fn with_named_accent(self, accent: &presets::Accent) -> Self {
        self.with_accent(true, Some(accent.dark))
            .with_accent(false, Some(accent.light))
    }

    /// The palette this look draws in one mode.
    fn palette(&self, dark: bool) -> ModeColours {
        derive::adjusted(
            &presets::palette(self.preset, dark),
            self.adjustment(dark),
            dark,
        )
    }

    /// The token set this look draws in one mode: the preset's table verbatim
    /// where that mode has no adjustment, else [`derive::adjusted`] of it, at
    /// the look's text size.
    #[must_use]
    pub fn tokens(&self, dark: bool) -> Tokens {
        Tokens {
            size: self.size,
            ..Tokens::made(dark, &self.palette(dark))
        }
    }

    /// The three adjustable colours as one mode draws them, and whether each
    /// was stepped from what the person gave.
    #[must_use]
    pub fn drawn(&self, dark: bool) -> DrawnColours {
        let palette = self.palette(dark);
        let adjust = self.adjustment(dark);
        let shown = |given: Option<Hex>, drawn: Hex| ShownColour {
            colour: drawn,
            stepped: given.is_some_and(|given| given != drawn),
        };
        DrawnColours {
            accent: shown(adjust.accent, palette.accent),
            background: shown(None, palette.bg),
            foreground: shown(adjust.foreground, palette.text),
        }
    }

    /// The look `settings` (`app.appearance`) describe, and what was left
    /// out of it, each as a sentence for the log: a font that `installed`
    /// does not find, a colour that is not `#rrggbb` and a background its mode
    /// refuses are dropped, and the preset's own stands. A text size outside
    /// [`TextSize::RANGE`] is taken as the nearest bound. Unset is the default
    /// look.
    #[must_use]
    pub fn read(
        settings: Option<&AppearanceSettings>,
        installed: impl Fn(&str) -> bool,
    ) -> (Self, Vec<String>) {
        let Some(settings) = settings else {
            return (Self::default(), Vec::new());
        };
        let mut left_out = Vec::new();
        let mut unresolved = None;
        let font = match settings.font.as_deref().map(str::trim) {
            None | Some("") => Font::Inter,
            Some(SYSTEM_FONT_SETTING) => Font::System,
            Some(name) if name == UI_FONT => Font::Inter,
            Some(name) if installed(name) => Font::Family(name.to_string().into()),
            Some(name) => {
                left_out.push(format!(
                    "app.appearance.font: `{name}` is not installed, so {UI_FONT} is used"
                ));
                unresolved = Some(name.to_string());
                Font::Inter
            }
        };
        let size = match settings.font_size {
            None => TextSize::DEFAULT,
            Some(px) => {
                let size = TextSize::clamped(px);
                if size.px() != px {
                    left_out.push(format!(
                        "app.appearance.font_size: {px} is outside {} to {}, so {} is used",
                        TextSize::MIN.px(),
                        TextSize::MAX.px(),
                        size.px()
                    ));
                }
                size
            }
        };
        let mut look = Self::of(settings.preset.unwrap_or_default())
            .with_font(font)
            .with_size(size);
        look.unresolved = unresolved;
        for (dark, mode, colours) in [
            (true, "dark", &settings.dark),
            (false, "light", &settings.light),
        ] {
            for (key, text) in [
                ("accent", &colours.accent),
                ("background", &colours.background),
                ("foreground", &colours.foreground),
            ] {
                let Some(text) = text else { continue };
                let taken = Hex::read(text).and_then(|hex| match key {
                    "accent" => Ok(look.clone().with_accent(dark, Some(hex))),
                    "background" => look.clone().with_background(dark, Some(hex)),
                    _ => Ok(look.clone().with_foreground(dark, Some(hex))),
                });
                match taken {
                    Ok(taken) => look = taken,
                    Err(refusal) => left_out.push(format!(
                        "app.appearance.{mode}.{key}: {refusal} The preset's colour is used."
                    )),
                }
            }
        }
        (look, left_out)
    }

    /// What the config holds for this look: [`Self::read`]'s inverse, and
    /// nothing at all for the default look.
    #[must_use]
    pub fn settings(&self) -> Option<AppearanceSettings> {
        let font = match &self.font {
            Font::Inter => self.unresolved.clone(),
            Font::System => Some(SYSTEM_FONT_SETTING.to_string()),
            Font::Family(name) => Some(name.to_string()),
        };
        let colours = |adjust: &Adjust| ColourSettings {
            accent: adjust.accent.map(|hex| hex.to_string()),
            background: adjust.background.map(|hex| hex.to_string()),
            foreground: adjust.foreground.map(|hex| hex.to_string()),
        };
        let settings = AppearanceSettings {
            preset: (self.preset != ThemePreset::default()).then_some(self.preset),
            font,
            font_size: (!self.size.is_default()).then(|| self.size.px()),
            dark: colours(&self.dark),
            light: colours(&self.light),
        };
        (settings != AppearanceSettings::default()).then_some(settings)
    }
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
