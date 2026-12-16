//! Every colour the TUI draws with. The design tokens (`palette`) resolve,
//! once, into the [`Theme`] the renderers read through [`theme()`]. Nothing
//! outside this module constructs a `Color::Rgb` or `Color::Indexed`; a test
//! fails if anything does (the screenshot rasteriser is the one exception).

mod colours;
mod detect;
#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use agent::config::DiffPalette;
use ratatui::style::Color;

pub(crate) use detect::{ask_background, detect, TerminalFacts};

/// Declares the tokens once: the [`Token`] enum (the single source of truth
/// for their names) and the [`Theme`] with one resolved colour per token.
macro_rules! tokens {
    ($($field:ident => $variant:ident),* $(,)?) => {
        /// A design token: a role a colour plays, never a colour itself.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Token {
            $($variant),*
        }

        impl Token {
            #[cfg(test)]
            pub(crate) const ALL: [Token; [$(stringify!($variant)),*].len()] =
                [$(Token::$variant),*];

            /// The token's name in the design spec (`docs/design/tui.md` §4).
            #[cfg(test)]
            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Token::$variant => stringify!($field)),*
                }
            }
        }

        /// One colour per token, resolved for the terminal's background,
        /// colour depth and the configured diff palette.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) struct Theme {
            $(pub(crate) $field: Color,)*
            /// The accent's 24-bit value; `None` when nothing is painted.
            accent_rgb: Option<[u8; 3]>,
        }

        impl Theme {
            fn from_fn(colour: impl Fn(Token) -> Color, accent_rgb: Option<[u8; 3]>) -> Self {
                Self {
                    $($field: colour(Token::$variant),)*
                    accent_rgb,
                }
            }

            /// The colour this theme gives `token`.
            pub(crate) const fn get(&self, token: Token) -> Color {
                match token {
                    $(Token::$variant => self.$field),*
                }
            }
        }
    };
}

tokens! {
    bg => Bg,
    surface => Surface,
    raised => Raised,
    line => Line,
    text => Text,
    muted => Muted,
    hint => Hint,
    accent => Accent,
    accent_soft => AccentSoft,
    glint => Glint,
    axon_mid => AxonMid,
    axon_far => AxonFar,
    ok => Ok,
    warn => Warn,
    err => Err,
    mode_manual => ModeManual,
    mode_auto => ModeAuto,
    mode_bypass => ModeBypass,
    tag_path => TagPath,
    chip_image => ChipImage,
    chip_paste => ChipPaste,
    diff_add => DiffAdd,
    diff_del => DiffDel,
    diff_add_word => DiffAddWord,
    diff_del_word => DiffDelWord,
    sign_add => SignAdd,
    sign_del => SignDel,
    syn_keyword => SynKeyword,
    syn_string => SynString,
    syn_number => SynNumber,
    syn_type => SynType,
    syn_function => SynFunction,
    syn_comment => SynComment,
    syn_punct => SynPunct,
}

/// The terminal's background, which picks the dark or the light token set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Background {
    Dark,
    Light,
}

/// How many colours the terminal can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Depth {
    /// 24-bit colour: the tokens' `rgb` values.
    TrueColor,
    /// The xterm 256-colour table: the tokens' `ansi256` values.
    Ansi256,
    /// `NO_COLOR`: nothing is painted; glyphs and words carry every meaning.
    None,
}

impl Theme {
    pub(crate) fn new(mode: Background, depth: Depth, diffs: DiffPalette) -> Self {
        let accent_rgb =
            (depth != Depth::None).then(|| colours::swatch(mode, diffs, Token::Accent).rgb);
        Self::from_fn(
            |token| colours::swatch(mode, diffs, token).resolve(depth),
            accent_rgb,
        )
    }

    /// The accent's 24-bit value at any colour depth, for what takes an rgb
    /// spec rather than a palette colour (the cursor's OSC 12); `None` under
    /// `NO_COLOR`, where nothing is painted.
    pub(crate) const fn accent_rgb(&self) -> Option<[u8; 3]> {
        self.accent_rgb
    }
}

impl Theme {
    /// A box's border in the live area (§4): `hint` for the one box that
    /// has the keyboard, `line` for every other. Accent never borders a box;
    /// the question card's `warn` asks for attention and is not focus.
    pub(crate) const fn border(&self, has_keyboard: bool) -> Color {
        if has_keyboard {
            self.hint
        } else {
            self.line
        }
    }

    /// Whether this theme paints at all: `false` under `NO_COLOR`, where
    /// every token is the terminal's own colour and only glyphs and words
    /// are left to draw with.
    pub(crate) fn paints(&self) -> bool {
        self.accent != Color::Reset
    }
}

impl Default for Theme {
    /// Dark, 24-bit, standard diffs: what a render draws before (or without)
    /// detection, and what the tests draw unless they pick another theme.
    fn default() -> Self {
        Self::new(Background::Dark, Depth::TrueColor, DiffPalette::Standard)
    }
}

static INSTALLED: OnceLock<Theme> = OnceLock::new();

#[cfg(test)]
thread_local! {
    static OVERRIDE: std::cell::Cell<Option<Theme>> = const { std::cell::Cell::new(None) };
}

/// The theme every renderer draws with.
pub(crate) fn theme() -> Theme {
    #[cfg(test)]
    if let Some(theme) = OVERRIDE.with(std::cell::Cell::get) {
        return theme;
    }
    *INSTALLED.get_or_init(Theme::default)
}

/// Fix the theme for the rest of the process. Called once, at start-up,
/// before anything is drawn; a later call is ignored.
pub(crate) fn install(theme: Theme) {
    if INSTALLED.set(theme).is_err() {
        tracing::debug!("theme already installed; keeping the first one");
    }
}

/// Draw with `theme` on this thread while `draw` runs (tests only).
#[cfg(test)]
pub(crate) fn with_theme<R>(theme: Theme, draw: impl FnOnce() -> R) -> R {
    struct Restore(Option<Theme>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|cell| cell.replace(Some(theme))));
    draw()
}
