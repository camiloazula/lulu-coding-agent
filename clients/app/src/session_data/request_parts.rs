//! What the context meter's card says (`app.md` §9.19): the percent of the
//! window used, the used count of the window, a bar of the next request's
//! parts and a row for each. The figures are the agent's last
//! `ContextUsage`, the count and its three parts (`agent::ContextSplit`),
//! which add up; the words and the counts' format are `agent::present`'s.
//! Under the parts is one row that opens Settings on the Context page.
//! `views::composer::meter` draws it.

use crate::facts::Facts;
use crate::theme::Role;

/// The card over the meter.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The used share of the window, rounded down as the meter's figure;
    /// `None` when the window is unknown.
    pub percent: Option<u32>,
    /// The used count, approximate, of the window: `~39.1K / 262K`.
    pub used: String,
    /// Past the proactive mark, as the meter is.
    pub warn: bool,
    /// The parts, in the bar's order, left to right.
    pub parts: Vec<RequestPart>,
    /// The words of the row under the parts, which opens Settings on the
    /// Context page.
    pub details: &'static str,
}

/// One part of the next request: its name, its count, its share of the bar
/// and its colour.
#[derive(Debug, Clone, PartialEq)]
pub struct RequestPart {
    pub label: &'static str,
    /// Approximate: `~1.4K`.
    pub tokens: String,
    /// Its share of the bar, 0 to 1: of the window, or of what is used when
    /// the window is unknown. The rest of the bar is the track.
    pub share: f32,
    pub role: Role,
}

impl Card {
    /// The card of the facts' last count.
    #[must_use]
    pub fn of(facts: &Facts) -> Self {
        let split = facts.split();
        let window = facts.window_tokens();
        let whole = if window > 0 { window } else { split.total() };
        let parts = split
            .parts()
            .into_iter()
            .zip([Role::Muted, Role::Ahead, Role::TagPath])
            .map(|((label, tokens), role)| RequestPart {
                label,
                tokens: agent::present::approx_tokens(tokens),
                share: if whole == 0 {
                    0.
                } else {
                    (tokens as f32 / whole as f32).clamp(0., 1.)
                },
                role,
            })
            .collect();
        Self {
            percent: facts.percent(),
            used: agent::present::context_used(facts.used_tokens(), window),
            warn: facts.near_full(),
            parts,
            details: agent::present::CONTEXT_DETAILS,
        }
    }
}

#[cfg(test)]
mod tests {
    use agent::{Config, ContextSplit};

    use super::*;

    /// The reference's figures: 15% of a 262K window, its three parts in
    /// grey, purple and blue, each its share of the window.
    #[test]
    fn the_card_reads_the_count_and_its_parts() {
        let mut facts = Facts::new(Config::default(), None);
        facts.context_usage(
            39_100,
            262_144,
            ContextSplit {
                system: 1_400,
                tools: 7_600,
                messages: 30_100,
            },
        );
        let card = Card::of(&facts);
        assert_eq!(card.percent, Some(14));
        assert_eq!(card.used, "~39.1K / 262K");
        assert!(!card.warn);
        assert_eq!(card.details, "Context details…");
        let rows: Vec<_> = card
            .parts
            .iter()
            .map(|part| (part.label, part.tokens.as_str(), part.role))
            .collect();
        assert_eq!(
            rows,
            [
                ("System prompt", "~1.4K", Role::Muted),
                ("Tool definitions", "~7.6K", Role::Ahead),
                ("Messages", "~30.1K", Role::TagPath),
            ]
        );
        let shares: f32 = card.parts.iter().map(|part| part.share).sum();
        assert!((shares - 39_100. / 262_144.).abs() < 1e-6, "{shares}");
    }

    /// An unknown window has no percent; the bar is what is used, whole.
    #[test]
    fn an_unknown_window_fills_the_bar_with_what_is_used() {
        let mut facts = Facts::new(Config::default(), None);
        facts.context_usage(
            1_000,
            0,
            ContextSplit {
                system: 250,
                tools: 250,
                messages: 500,
            },
        );
        let card = Card::of(&facts);
        assert_eq!(card.percent, None);
        assert_eq!(card.used, "~1K");
        let shares: Vec<f32> = card.parts.iter().map(|part| part.share).collect();
        assert_eq!(shares, [0.25, 0.25, 0.5]);
    }
}
