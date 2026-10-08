//! How big a request may be, and where each number came from
//! (`docs/design/engines.md`, "`ModelLimits` and `LimitSource`").
//!
//! One number used to stand for three things: a model's training maximum, the
//! window the server enforces, and what the machine can serve. A model now
//! reports its limits separately, each with the source it came from, and
//! `None` means unknown: a caller must not enforce a guessed limit.

/// Where a limit came from. The variants are listed in precedence order:
/// when two sources give the same limit, the earlier one wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitSource {
    /// Set by the person (`/model` settings, `context_window` / `max_tokens`).
    Configured,
    /// Learned from the server refusing a request for memory: it held less
    /// than its window promised. An input limit, applied by size rather than
    /// by precedence (a smaller limit the server names stays), and forgotten
    /// when the model or its settings change or a larger request succeeds.
    Memory,
    /// Reported by the server as a limit it enforces.
    Engine,
    /// Lulu's built-in table, for a cloud that publishes limits only in its
    /// docs.
    CloudFacts,
    /// Published by a gateway that does not enforce it itself.
    Advertised,
    /// A model's training maximum, used only when nothing better exists.
    TrainingMax,
}

impl LimitSource {
    /// Every source, in precedence order.
    pub const ALL: [Self; 6] = [
        Self::Configured,
        Self::Memory,
        Self::Engine,
        Self::CloudFacts,
        Self::Advertised,
        Self::TrainingMax,
    ];

    /// Its place in [`Self::ALL`]: lower has more authority.
    fn rank(self) -> usize {
        Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(Self::ALL.len())
    }

    /// The source's stable name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Configured => "configured",
            Self::Memory => "memory",
            Self::Engine => "engine",
            Self::CloudFacts => "cloud facts",
            Self::Advertised => "advertised",
            Self::TrainingMax => "training max",
        }
    }
}

/// One limit, in tokens, and where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub tokens: usize,
    pub source: LimitSource,
}

impl Limit {
    #[must_use]
    pub const fn new(tokens: usize, source: LimitSource) -> Self {
        Self { tokens, source }
    }

    /// The limit with more authority: `self`, unless `other` comes from a
    /// source earlier in [`LimitSource::ALL`].
    #[must_use]
    pub fn or_better(self, other: Option<Self>) -> Self {
        match other {
            Some(other) if other.source.rank() < self.source.rank() => other,
            _ => self,
        }
    }
}

/// A model's limits. Each is `None` when unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelLimits {
    /// The enforced window, shared by the prompt and the reply.
    pub window: Option<Limit>,
    /// A separate limit on the prompt alone, where the server has one.
    pub input: Option<Limit>,
    /// The most one reply may generate.
    pub output_cap: Option<Limit>,
    /// The tokens a reply may spend thinking, when the person configured them
    /// (`reasoning_budget`); unknown means the plan's default, a quarter of
    /// the model's output cap.
    pub reasoning_budget: Option<Limit>,
    /// The most the model itself could take, in tokens: carried beside the
    /// window only to say how far it sits below it (never a limit lulu
    /// enforces, and not in the precedence order of [`LimitSource`]). Known
    /// only where an engine's answer names it.
    pub training_max: Option<usize>,
}

impl ModelLimits {
    /// Nothing known.
    pub const UNKNOWN: Self = Self {
        window: None,
        input: None,
        output_cap: None,
        reasoning_budget: None,
        training_max: None,
    };

    /// Only a window, from `source`; a window of `0` is unknown.
    #[must_use]
    pub const fn with_window(tokens: usize, source: LimitSource) -> Self {
        if tokens == 0 {
            return Self::UNKNOWN;
        }
        Self {
            window: Some(Limit::new(tokens, source)),
            input: None,
            output_cap: None,
            reasoning_budget: None,
            training_max: None,
        }
    }

    /// The window in tokens, `0` when unknown: the convention the context
    /// budget (`WindowPlan`) and the capability context still use.
    #[must_use]
    pub fn window_tokens(&self) -> usize {
        self.window.map_or(0, |window| window.tokens)
    }

    /// Each limit from whichever of `self` and `other` has more authority
    /// ([`LimitSource::ALL`] order); a limit only one of them knows is kept.
    #[must_use]
    pub fn merged(self, other: Self) -> Self {
        fn pick(ours: Option<Limit>, theirs: Option<Limit>) -> Option<Limit> {
            match (ours, theirs) {
                (Some(ours), theirs) => Some(ours.or_better(theirs)),
                (None, theirs) => theirs,
            }
        }
        Self {
            window: pick(self.window, other.window),
            input: pick(self.input, other.input),
            output_cap: pick(self.output_cap, other.output_cap),
            reasoning_budget: pick(self.reasoning_budget, other.reasoning_budget),
            training_max: self.training_max.or(other.training_max),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_means_no_window() {
        assert_eq!(ModelLimits::UNKNOWN.window_tokens(), 0);
        assert_eq!(ModelLimits::default(), ModelLimits::UNKNOWN);
        assert_eq!(
            ModelLimits::with_window(8_192, LimitSource::Engine).window_tokens(),
            8_192
        );
    }

    /// The precedence order of the decisions table: configured > engine >
    /// official-cloud facts > advertised > training maximum.
    #[test]
    fn a_limit_from_a_better_source_wins() {
        let order = LimitSource::ALL;
        for (better_at, better) in order.iter().enumerate() {
            for worse in &order[better_at + 1..] {
                let winner = Limit::new(1, *worse).or_better(Some(Limit::new(2, *better)));
                assert_eq!(winner.source, *better, "{better:?} over {worse:?}");
                let winner = Limit::new(2, *better).or_better(Some(Limit::new(1, *worse)));
                assert_eq!(winner.source, *better, "{better:?} over {worse:?}");
            }
        }
    }

    /// The training maximum is no limit and has no source to rank: a newer
    /// reading's wins, and one reading's alone is kept.
    #[test]
    fn merging_carries_the_training_maximum() {
        let maximum = |tokens| ModelLimits {
            training_max: tokens,
            ..ModelLimits::UNKNOWN
        };
        assert_eq!(
            maximum(Some(8_192))
                .merged(maximum(Some(4_096)))
                .training_max,
            Some(8_192)
        );
        assert_eq!(
            maximum(None).merged(maximum(Some(4_096))).training_max,
            Some(4_096)
        );
        assert_eq!(
            maximum(Some(8_192)).merged(maximum(None)).training_max,
            Some(8_192)
        );
        assert_ne!(maximum(Some(1)), ModelLimits::UNKNOWN);
    }

    #[test]
    fn merging_keeps_the_best_of_each_limit() {
        let configured = ModelLimits {
            output_cap: Some(Limit::new(4_096, LimitSource::Configured)),
            ..ModelLimits::with_window(32_768, LimitSource::Configured)
        };
        let engine = ModelLimits {
            input: Some(Limit::new(200_000, LimitSource::Engine)),
            ..ModelLimits::with_window(262_144, LimitSource::Engine)
        };
        let merged = engine.merged(configured);
        assert_eq!(
            merged.window,
            Some(Limit::new(32_768, LimitSource::Configured))
        );
        assert_eq!(merged.input, Some(Limit::new(200_000, LimitSource::Engine)));
        assert_eq!(
            merged.output_cap,
            Some(Limit::new(4_096, LimitSource::Configured))
        );
    }

    #[test]
    fn every_source_has_a_name() {
        for source in LimitSource::ALL {
            assert!(!source.as_str().is_empty());
        }
    }
}
