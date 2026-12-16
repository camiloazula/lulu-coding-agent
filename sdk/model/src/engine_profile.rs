//! What lulu knows about an engine (`docs/design/engines.md`, "Engine
//! profiles"), and where each fact came from.
//!
//! A profile is a table of facts, one per engine, each tagged [`FactSource`]:
//! measured live, documented (read from the engine's docs or source), or
//! unknown. **Unknown means today's behaviour**: nothing reads an unknown fact
//! to change a request, and no code guesses one. The table itself lives in
//! `providers::engine::engine_profile`; these are its types.

use std::fmt;

/// Where a fact about an engine came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FactSource {
    /// Seen on a running server, recorded in a `live` fixture or the design
    /// doc's measurements.
    Measured,
    /// Read from the engine's docs or source (`docs/design/engines/`), never
    /// run.
    Documented,
    /// Not recorded: lulu behaves as it does for a server it does not know.
    Unknown,
}

impl FactSource {
    /// The words a frontend or a log uses.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Measured => "measured",
            Self::Documented => "documented",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for FactSource {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// One fact, tagged with its source. An unknown fact has no value, so a
/// reader cannot use it without saying what it does when it is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fact<T> {
    Measured(T),
    Documented(T),
    Unknown,
}

impl<T: Copy> Fact<T> {
    /// The value, whatever its source.
    #[must_use]
    pub const fn value(self) -> Option<T> {
        match self {
            Self::Measured(value) | Self::Documented(value) => Some(value),
            Self::Unknown => None,
        }
    }

    /// The value only when it was measured on a live server.
    #[must_use]
    pub const fn measured(self) -> Option<T> {
        match self {
            Self::Measured(value) => Some(value),
            Self::Documented(_) | Self::Unknown => None,
        }
    }
}

impl<T> Fact<T> {
    /// Where the fact came from.
    #[must_use]
    pub const fn source(&self) -> FactSource {
        match self {
            Self::Measured(_) => FactSource::Measured,
            Self::Documented(_) => FactSource::Documented,
            Self::Unknown => FactSource::Unknown,
        }
    }
}

/// What an engine does with a request that does not fit its window (the
/// kinds in `docs/design/engines.md`, "How engines enforce a window").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Enforcement {
    /// Rejects a prompt that alone exceeds the window, up front; the reply
    /// may then run past it.
    RejectsPrompt,
    /// Rejects a request whose prompt plus `max_tokens` exceeds the window.
    RejectsPromptAndReply,
    /// Cuts the oldest part of the prompt to fit instead of rejecting it
    /// (Ollama: a history is cut, but a single message that alone exceeds the
    /// window is refused with a 400 on the llama-server path).
    CutsPrompt,
    /// Enforces no window at all.
    NoLimit,
}

/// Whether an engine drops part of an over-long prompt instead of rejecting
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SilentCut {
    /// Never: an over-long prompt is rejected, or the reply stops.
    Never,
    /// Only when the server or the model is configured so, or the request
    /// does not opt out.
    Configurable,
    /// By default, and the request paths lulu uses cannot opt out (Ollama).
    Always,
}

/// How a request can control an engine's thinking. Each field is a fact
/// about what the engine honours, not a promise that lulu sends it: an
/// adapter writes a setting only from a fact it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThinkingControl {
    /// A request can turn thinking off.
    pub off: Fact<bool>,
    /// A request can cap the tokens thinking may use.
    pub token_limit: Fact<bool>,
    /// The engine honours a reasoning-effort hint.
    pub effort: Fact<bool>,
    /// Thinking can be turned off without touching the effort level the
    /// person chose: a template flag of its own, or a dedicated value of the
    /// effort field (`none`) that the request sends instead of the level.
    /// `off` is not an effort level in lulu's settings either way.
    pub toggle: Fact<bool>,
}

impl ThinkingControl {
    /// Nothing recorded.
    pub const UNKNOWN: Self = Self {
        off: Fact::Unknown,
        token_limit: Fact::Unknown,
        effort: Fact::Unknown,
        toggle: Fact::Unknown,
    };

    /// Whether a request can turn thinking off on its own, apart from the
    /// effort: the engine has an independent toggle and an off switch, both
    /// recorded (measured or documented). Unknown is not an off switch.
    #[must_use]
    pub const fn has_off_switch(&self) -> bool {
        matches!(self.toggle.value(), Some(true)) && matches!(self.off.value(), Some(true))
    }
}

/// What a token costs on an engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TokenCost {
    /// The reply reports a cached prefix (`prompt_tokens_details.cached_tokens`).
    pub reports_cached_tokens: Fact<bool>,
    /// The reported prompt count includes a cached prefix (the cut rules in
    /// `docs/design/engines.md` assume it does).
    pub prompt_count_includes_cache: Fact<bool>,
}

impl TokenCost {
    /// Nothing recorded.
    pub const UNKNOWN: Self = Self {
        reports_cached_tokens: Fact::Unknown,
        prompt_count_includes_cache: Fact::Unknown,
    };
}

/// Everything lulu records about one engine. Built by
/// `providers::engine::engine_profile`; every field says where it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EngineProfile {
    /// What the engine does with a request that does not fit.
    pub enforcement: Fact<Enforcement>,
    /// Whether generation stops at the window (rather than running past it).
    /// Unknown where the engine's rule makes it moot: prompt plus `max_tokens`
    /// must fit, so a reply ends at `max_tokens` (`vLLM`, `SGLang`, `OpenRouter`, `OpenAI`).
    pub stops_at_window: Fact<bool>,
    /// Whether the engine drops part of a long prompt silently.
    pub silent_cut: Fact<SilentCut>,
    /// lulu can count a whole request (messages, tools, template) on the
    /// engine's own endpoint, in a protocol it sends (the adapter's
    /// `count_endpoint`).
    pub counts_requests: Fact<bool>,
    /// What a token costs.
    pub cost: TokenCost,
    /// How a request controls thinking.
    pub thinking: ThinkingControl,
}

impl EngineProfile {
    /// An engine nothing is recorded about: today's behaviour everywhere.
    pub const UNKNOWN: Self = Self {
        enforcement: Fact::Unknown,
        stops_at_window: Fact::Unknown,
        silent_cut: Fact::Unknown,
        counts_requests: Fact::Unknown,
        cost: TokenCost::UNKNOWN,
        thinking: ThinkingControl::UNKNOWN,
    };

    /// Every fact's source, in field order (for a table that wants all of
    /// them, and for tests that every field is tagged).
    #[must_use]
    pub fn sources(&self) -> [FactSource; 10] {
        let Self {
            enforcement,
            stops_at_window,
            silent_cut,
            counts_requests,
            cost:
                TokenCost {
                    reports_cached_tokens,
                    prompt_count_includes_cache,
                },
            thinking:
                ThinkingControl {
                    off,
                    token_limit,
                    effort,
                    toggle,
                },
        } = self;
        [
            enforcement.source(),
            stops_at_window.source(),
            silent_cut.source(),
            counts_requests.source(),
            reports_cached_tokens.source(),
            prompt_count_includes_cache.source(),
            off.source(),
            token_limit.source(),
            effort.source(),
            toggle.source(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_gives_its_value_and_its_source() {
        let measured = Fact::Measured(true);
        let documented = Fact::Documented(false);
        let unknown: Fact<bool> = Fact::Unknown;
        assert_eq!(measured.value(), Some(true));
        assert_eq!(documented.value(), Some(false));
        assert_eq!(unknown.value(), None);
        assert_eq!(measured.measured(), Some(true));
        assert_eq!(documented.measured(), None);
        assert_eq!(unknown.measured(), None);
        assert_eq!(measured.source(), FactSource::Measured);
        assert_eq!(documented.source(), FactSource::Documented);
        assert_eq!(unknown.source(), FactSource::Unknown);
        assert_eq!(FactSource::Documented.to_string(), "documented");
    }

    /// An off switch is both recorded facts: an independent toggle and an off
    /// switch, each measured or documented as true; unknown or false is none.
    #[test]
    fn an_off_switch_needs_the_toggle_and_the_off_both_recorded() {
        let thinking = |off, toggle| ThinkingControl {
            off,
            toggle,
            ..ThinkingControl::UNKNOWN
        };
        assert!(thinking(Fact::Measured(true), Fact::Documented(true)).has_off_switch());
        assert!(!thinking(Fact::Measured(true), Fact::Unknown).has_off_switch());
        assert!(!thinking(Fact::Unknown, Fact::Measured(true)).has_off_switch());
        assert!(!thinking(Fact::Measured(false), Fact::Measured(true)).has_off_switch());
        assert!(!thinking(Fact::Measured(true), Fact::Measured(false)).has_off_switch());
        assert!(!ThinkingControl::UNKNOWN.has_off_switch());
    }

    #[test]
    fn the_unknown_profile_knows_nothing() {
        assert!(EngineProfile::UNKNOWN
            .sources()
            .iter()
            .all(|source| *source == FactSource::Unknown));
    }
}
