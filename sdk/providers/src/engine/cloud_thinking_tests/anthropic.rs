//! Anthropic's model list, read once, decides per model: the thinking field
//! for Haiku, the effort control for Sonnet, today's request for Opus and
//! a model not listed.

use super::*;

/// Anthropic: its model list says Haiku 4.5 takes the `enabled` thinking
/// type and Opus 5.5 does not (it thinks always, and answers 400 to a
/// `disabled` or `enabled` field). Once the list is read, Haiku is told to
/// stop thinking and how much it may use; Opus gets today's request.
#[tokio::test]
async fn anthropic_writes_the_field_only_for_a_model_that_lists_the_capability() {
    let cloud = AnthropicCloud::serve().await;
    unknown_before_the_list_is_read(&cloud).await;

    for id in [HAIKU, OPUS] {
        read_engine_limits(BackendProtocol::Anthropic, &cloud.base, &cloud.key, id)
            .await
            .expect("listed on the first page");
    }

    let haiku = cloud.model(HAIKU);
    haiku_is_told_to_stop_and_how_much_it_may_use(&cloud, &haiku).await;
    sonnet_keeps_its_effort_control(&cloud).await;
    opus_and_an_unlisted_model_get_todays_request(&cloud).await;
    the_published_effort_levels(&cloud, &haiku).await;
}

/// The loopback Anthropic cloud the test reads its model list from and
/// sends its requests to, detected as the official cloud.
struct AnthropicCloud {
    base: String,
    key: SecretString,
    requests: Requests,
}

impl AnthropicCloud {
    async fn serve() -> Self {
        let key = SecretString::from("k");
        let (base, requests) = serve(
            vec![
                ("/v1/models", fixture("anthropic/models.json")),
                ("/v1/messages", ANTHROPIC_SSE.to_string()),
            ],
            "",
        )
        .await;
        ensure_detected(
            BackendProtocol::Anthropic,
            &base,
            &key,
            EngineChoice::Auto,
            true,
        )
        .await;
        Self {
            base,
            key,
            requests,
        }
    }

    fn model(&self, id: &str) -> AnthropicModel {
        AnthropicProvider::with_base_url_and_official_cloud(&self.base, "k", true).model(id)
    }

    /// The one body `model` sends for `reasoning` (see [`sent`]).
    async fn sent(&self, model: &AnthropicModel, reasoning: Option<Reasoning>) -> Value {
        sent(model, &self.requests, "/v1/messages", reasoning).await
    }
}

/// The list has not been read: both models are unknown, today's request.
async fn unknown_before_the_list_is_read(cloud: &AnthropicCloud) {
    for id in [HAIKU, OPUS] {
        assert!(
            !cloud.model(id).engine_profile().thinking.has_off_switch(),
            "{id}"
        );
        for reasoning in [Reasoning::Off, Reasoning::capped(4_096)] {
            let body = cloud.sent(&cloud.model(id), Some(reasoning)).await;
            assert!(
                body.get("thinking").is_none(),
                "{id} before the read: {body}"
            );
        }
    }
}

/// Haiku lists the `enabled` type: it can be told to stop, and how much it
/// may think.
async fn haiku_is_told_to_stop_and_how_much_it_may_use(
    cloud: &AnthropicCloud,
    haiku: &AnthropicModel,
) {
    let profile = haiku.engine_profile();
    assert!(profile.thinking.has_off_switch());
    assert_eq!(profile.thinking.token_limit.value(), Some(true));
    assert_eq!(
        profile.thinking.off.source(),
        model::FactSource::Documented,
        "the API's published answer, not a live run"
    );
    let off = cloud.sent(haiku, Some(Reasoning::Off)).await;
    assert_eq!(off["thinking"], json!({"type": "disabled"}));
    assert!(off.get("output_config").is_none(), "no effort with it");
    let capped = cloud.sent(haiku, Some(Reasoning::capped(4_096))).await;
    assert_eq!(
        capped["thinking"],
        json!({"type": "enabled", "budget_tokens": 4_096})
    );
    // Never under the API's minimum or at `max_tokens`: today's request.
    for tokens in [10, 9_000] {
        let body = cloud.sent(haiku, Some(Reasoning::capped(tokens))).await;
        assert!(body.get("thinking").is_none(), "{tokens}: {body}");
    }
    // An effort level is today's `output_config.effort`, and no thinking.
    let effort = cloud
        .sent(haiku, Some(Reasoning::Effort("low".into())))
        .await;
    assert!(effort.get("thinking").is_none());
}

/// Sonnet lists an effort control.
async fn sonnet_keeps_its_effort_control(cloud: &AnthropicCloud) {
    // A model that lists an effort control keeps it as its knob: it can be
    // told to stop thinking, but takes no cap, so a `Capped` request is
    // today's and its effort level is sent as before.
    let sonnet = cloud.model("claude-sonnet-4-6");
    read_engine_limits(
        BackendProtocol::Anthropic,
        &cloud.base,
        &cloud.key,
        "claude-sonnet-4-6",
    )
    .await
    .expect("listed");
    let profile = sonnet.engine_profile();
    assert!(profile.thinking.has_off_switch());
    assert_eq!(profile.thinking.token_limit.value(), Some(false));
    let off = cloud.sent(&sonnet, Some(Reasoning::Off)).await;
    assert_eq!(off["thinking"], json!({"type": "disabled"}));
    let baseline = cloud.sent(&sonnet, None).await;
    let capped = cloud.sent(&sonnet, Some(Reasoning::capped(4_096))).await;
    assert_eq!(capped, baseline);
    let effort = cloud
        .sent(&sonnet, Some(Reasoning::Effort("high".into())))
        .await;
    assert_eq!(effort["output_config"], json!({"effort": "high"}));
    assert!(effort.get("thinking").is_none());
}

/// Opus lists neither, and another model is not listed.
async fn opus_and_an_unlisted_model_get_todays_request(cloud: &AnthropicCloud) {
    let opus = cloud.model(OPUS);
    let profile = opus.engine_profile();
    assert!(!profile.thinking.has_off_switch());
    assert_eq!(profile.thinking.token_limit.value(), Some(false));
    let baseline = cloud.sent(&opus, None).await;
    for reasoning in [Reasoning::Off, Reasoning::capped(4_096)] {
        let body = cloud.sent(&opus, Some(reasoning.clone())).await;
        assert_eq!(body, baseline, "{reasoning:?}: today's request");
    }
    // A model the list does not name, and one on another endpoint, stay as
    // they were.
    let unlisted = cloud.model("claude-unlisted");
    assert!(!unlisted.engine_profile().thinking.has_off_switch());
    let body = cloud.sent(&unlisted, Some(Reasoning::Off)).await;
    assert!(body.get("thinking").is_none());
}

/// What the list says of effort levels.
async fn the_published_effort_levels(cloud: &AnthropicCloud, haiku: &AnthropicModel) {
    // The effort levels the list published, per model: all five for
    // the models that list them, none for Haiku (which lists effort as
    // unsupported, so it is sent no level), and nothing known for a model
    // the list does not name.
    let levels =
        |id: &str| crate::engine::listed_effort_levels(BackendProtocol::Anthropic, &cloud.base, id);
    let all = vec!["low", "medium", "high", "xhigh", "max"];
    assert_eq!(levels("claude-sonnet-4-6"), Some(all.clone()));
    assert_eq!(levels(OPUS), Some(all));
    assert_eq!(levels(HAIKU), Some(Vec::new()));
    assert_eq!(levels("claude-unlisted"), None);
    let haiku_effort = cloud
        .sent(haiku, Some(Reasoning::Effort("low".into())))
        .await;
    assert!(
        haiku_effort.get("output_config").is_none(),
        "a model that takes no effort is sent none: {haiku_effort}"
    );
}
