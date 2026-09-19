use serde::Deserialize;

use super::{InstantAnswerData, InstantAnswerKind};

/// The subset of the `DuckDuckGo` Instant Answer JSON we read (the API returns
/// many more fields). Defaults let absent fields deserialize cleanly.
#[derive(Debug, Default, Deserialize)]
pub(super) struct DdgInstant {
    #[serde(rename = "Heading", default)]
    pub(super) heading: String,
    #[serde(rename = "Answer", default)]
    pub(super) answer: String,
    #[serde(rename = "AbstractText", default)]
    pub(super) abstract_text: String,
    #[serde(rename = "AbstractSource", default)]
    pub(super) abstract_source: String,
    #[serde(rename = "AbstractURL", default)]
    pub(super) abstract_url: String,
    #[serde(rename = "Definition", default)]
    pub(super) definition: String,
    #[serde(rename = "DefinitionSource", default)]
    pub(super) definition_source: String,
    #[serde(rename = "DefinitionURL", default)]
    pub(super) definition_url: String,
}

/// Pick the single best instant answer in priority order — direct `Answer`,
/// then encyclopedic `Abstract`, then `Definition` — and attach its source.
/// Everything empty ⇒ `kind: None`, the signal to fall back to `web_search`.
pub(super) fn map_instant(query: String, raw: DdgInstant) -> InstantAnswerData {
    let (answer, kind, source, source_url) = if !raw.answer.trim().is_empty() {
        // Direct answers (calc/conversion/fact) carry no source attribution.
        (
            raw.answer,
            InstantAnswerKind::Answer,
            String::new(),
            String::new(),
        )
    } else if !raw.abstract_text.trim().is_empty() {
        (
            raw.abstract_text,
            InstantAnswerKind::Abstract,
            raw.abstract_source,
            raw.abstract_url,
        )
    } else if !raw.definition.trim().is_empty() {
        (
            raw.definition,
            InstantAnswerKind::Definition,
            raw.definition_source,
            raw.definition_url,
        )
    } else {
        (
            String::new(),
            InstantAnswerKind::None,
            String::new(),
            String::new(),
        )
    };
    InstantAnswerData {
        query,
        heading: raw.heading,
        answer: answer.trim().to_string(),
        kind,
        source,
        source_url,
    }
}
