//! The side agent that answers `/aside` (design spec §9.17): `agent::aside`,
//! with the sanitizer on its answer, as every frontend builds it.

use std::sync::Arc;

use agent::capabilities_core::SessionMemory;
use agent::{AgentBuilder, Config, ModelRef};

/// The side agent's builder for `cfg`: the aside's prompt, no tools, and
/// the sanitizer, so the answer is cleaned like a turn's.
fn side_agent(cfg: &Config) -> AgentBuilder {
    agent::aside::builder(cfg, capability_sanitizer::register())
}

/// `/aside`: the conversation saved under `session_id`, a side agent on
/// `model`, its answer (`agent::aside::ask`).
///
/// # Errors
/// No model is selected, the transcript cannot be read, or the run fails.
pub(crate) async fn ask(
    cfg: Arc<Config>,
    model: Option<ModelRef>,
    memory: Arc<dyn SessionMemory>,
    session_id: String,
    question: String,
) -> Result<String, String> {
    agent::aside::ask(side_agent(&cfg), model, memory, &session_id, &question)
        .await
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The TUI's side agent is `agent::aside`'s with one capability, the
    /// sanitizer (`agent::aside`'s tests pin that it offers no tools).
    #[test]
    fn the_side_agent_carries_the_sanitizer() {
        let mut cfg = Config::default();
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .base_url = Some("http://localhost:11434/v1".to_string());
        let model: ModelRef = "openai:test-model".parse().unwrap();

        let bundle = agent::aside::side_agent(side_agent(&cfg), model).expect("builds offline");

        assert_eq!(bundle.capability_count(), 1);
        assert_eq!(
            bundle.config.system_prompt.as_deref(),
            Some(agent::aside::PROMPT)
        );
    }
}
