//! The colours of the neurons behind an empty session (`app.md` §9.16), from
//! the tokens: the cells in `muted` mixed into `sunk`, the ground the welcome
//! has (the sidebar's colour), a signal's glow in
//! `accent` with a `glint` heart (the other way round in a light set, where
//! the paler colour is the glow), and the light on a near cell's membrane in
//! `text` (`surface` in a light set). `views::neurons` paints with them and
//! names no colour of its own.

use gpui_kit::Hsla;

use super::Tokens;

/// The colours the field is painted in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeuronColours {
    bg: Hsla,
    tint: Hsla,
    shine: Hsla,
    halo: Hsla,
    core: Hsla,
    /// Whether the set is dark: light on a light ground is drawn stronger.
    pub dark: bool,
}

impl NeuronColours {
    /// The field's colours in `tokens`.
    #[must_use]
    pub const fn of(tokens: &Tokens) -> Self {
        Self {
            bg: tokens.sunk,
            tint: tokens.muted,
            shine: if tokens.dark {
                tokens.text
            } else {
                tokens.surface
            },
            halo: if tokens.dark {
                tokens.accent
            } else {
                tokens.glint
            },
            core: if tokens.dark {
                tokens.glint
            } else {
                tokens.accent
            },
            dark: tokens.dark,
        }
    }

    /// The ground.
    #[must_use]
    pub const fn ground(self) -> Hsla {
        self.bg
    }

    /// `share` of the cells' colour over the ground, as one solid colour, so
    /// that where fibres cross they are no darker.
    #[must_use]
    pub fn cells(self, share: f32) -> Hsla {
        self.bg.blend(self.tint.opacity(share))
    }

    /// A nucleus, at `share`.
    #[must_use]
    pub fn nucleus(self, share: f32) -> Hsla {
        self.tint.opacity(share)
    }

    /// The light on a membrane, at `share`.
    #[must_use]
    pub fn shine(self, share: f32) -> Hsla {
        self.shine.opacity(share)
    }

    /// The glow round a signal or a lit cell, at `share`.
    #[must_use]
    pub fn halo(self, share: f32) -> Hsla {
        self.halo.opacity(share)
    }

    /// The bright heart of a signal or a lit cell, at `share` (at most whole).
    #[must_use]
    pub fn core(self, share: f32) -> Hsla {
        self.core.opacity(share.min(1.))
    }

    /// The ground laid over the middle of the field, where the welcome's block
    /// is: at 72 %.
    #[must_use]
    pub fn fog(self) -> Hsla {
        self.bg.opacity(0.72)
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn the_cells_are_solid_and_the_light_is_the_accent_in_a_dark_set() {
        let t = Tokens::dark();
        let look = NeuronColours::of(&t);
        assert!((look.cells(0.1).a - 1.).abs() < 1e-6, "solid");
        assert_eq!(look.cells(0.), t.sunk, "the sidebar's colour");
        assert_eq!(look.ground(), t.sunk);
        assert_eq!(look.halo(1.), t.accent);
        assert_eq!(look.core(2.), t.glint);
        assert!((look.fog().a - 0.72).abs() < 1e-6);
    }
}
