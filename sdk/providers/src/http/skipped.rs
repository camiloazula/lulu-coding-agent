use std::collections::BTreeMap;

/// One response's tally of the stream pieces a reader could not use.
///
/// A piece a decoder cannot parse or does not recognise is dropped, but never
/// silently: each one logs a warning naming the provider, the piece's kind and
/// how many of that kind this response has skipped so far. A tool call that
/// arrives in a shape the decoder does not expect then shows up in the normal
/// log instead of vanishing (#38).
pub(crate) struct Skipped {
    provider: &'static str,
    counts: BTreeMap<String, u32>,
}

impl Skipped {
    pub(crate) fn new(provider: &'static str) -> Self {
        Self {
            provider,
            counts: BTreeMap::new(),
        }
    }

    /// Record one skipped piece of `kind` and log it with `reason`.
    pub(crate) fn skip(&mut self, kind: impl Into<String>, reason: &str) {
        let kind = kind.into();
        let count = self.counts.entry(kind.clone()).or_insert(0);
        *count = count.saturating_add(1);
        tracing::warn!(
            provider = self.provider,
            kind = %kind,
            count = *count,
            "skipped a model stream piece: {reason}"
        );
    }

    /// How many pieces of `kind` this response skipped.
    #[cfg(test)]
    pub(crate) fn count(&self, kind: &str) -> u32 {
        self.counts.get(kind).copied().unwrap_or(0)
    }
}

/// Log a stop reason the provider sent that has no exact mapping. The raw value
/// is kept in the warning so an unexpected stop never passes as a normal end.
pub(crate) fn warn_unrecognised_stop(
    provider: &'static str,
    raw: &str,
    mapped: &model::StopReason,
) {
    tracing::warn!(
        provider,
        stop_reason.raw = raw,
        stop_reason = mapped.as_str(),
        "unrecognised stop reason from the model server"
    );
}

/// Record the stop reason exactly as the server sent it on the current span,
/// which is the `gen_ai.call` span while an instrumented model is decoding.
pub(crate) fn record_raw_stop(raw: &str) {
    tracing::Span::current().record(crate::instrumented::RAW_STOP_FIELD, raw);
}

#[cfg(test)]
mod tests {
    use super::Skipped;

    #[test]
    fn counts_are_kept_per_kind() {
        let mut skipped = Skipped::new("test");
        skipped.skip("a", "why");
        skipped.skip("a", "why");
        skipped.skip("b", "why");
        assert_eq!(skipped.count("a"), 2);
        assert_eq!(skipped.count("b"), 1);
        assert_eq!(skipped.count("c"), 0);
    }
}
