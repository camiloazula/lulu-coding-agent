//! `/doctor` — a configuration preflight for the active model.
//!
//! Reports the resolved provider / endpoint / sampling / tool-constraining setup
//! and warns about common weak-local-model misconfigurations (strict schema mode
//! that 400s on local servers, no guided decoding, a hot temperature, grounding
//! turned off). Config-only — it does NOT contact the endpoint, so it is instant
//! and never flaky; it answers "is my setup sane before I run?".

use super::sys_msg;
use crate::app::App;

pub(crate) fn doctor(app: &mut App) {
    let cfg = app.config.clone();
    let model_id = app.model_name.clone();
    let (provider, model) = model_id
        .split_once(':')
        .unwrap_or(("anthropic", model_id.as_str()));

    let base_url = cfg.provider_base_url(provider);
    let is_local = base_url.is_some();
    let has_key = cfg.api_key(provider).is_some();
    let settings = cfg.model_settings(&model_id);
    let grounding_on = cfg.capability_enabled("grounding");
    let effort = cfg.thinking_effort(provider);
    let temp = settings
        .temperature
        .unwrap_or(config::AGENT_DEFAULT_TEMPERATURE);

    let mut lines: Vec<String> = vec![
        "# /doctor — configuration check (does not contact the endpoint)".into(),
        String::new(),
        format!("Model:       {model}"),
        format!("Provider:    {provider}"),
        format!(
            "Endpoint:    {}",
            base_url.unwrap_or_else(|| format!("{provider} cloud (default)"))
        ),
        format!("API key:     {}", if has_key { "set" } else { "NOT set" }),
        format!("Temperature: {temp}"),
        format!(
            "max_tokens:  {}",
            match settings.max_tokens {
                Some(m) => m.to_string(),
                None if provider == "openai" && is_local => "8192 (local floor)".into(),
                None => "provider default".into(),
            }
        ),
    ];

    if provider == "openai" {
        let strict = cfg.constrain_tools("openai").unwrap_or(!is_local);
        let guided = cfg.provider_extra_body("openai").is_some();
        lines.push(format!(
            "Strict tools:    {}",
            if strict { "on" } else { "off" }
        ));
        lines.push(format!(
            "Guided decoding: {}",
            if guided { "configured" } else { "none" }
        ));
    }
    lines.push(format!("Reasoning:   {effort}"));
    lines.push(format!(
        "Grounding:   {}",
        if grounding_on { "on" } else { "OFF" }
    ));

    // ── Warnings ──────────────────────────────────────────────────────────────
    let mut warns: Vec<String> = Vec::new();
    if !has_key && !is_local {
        warns.push(format!(
            "No API key for `{provider}` — cloud calls will fail. Set it in /model."
        ));
    }
    if provider == "openai" && is_local {
        if cfg.constrain_tools("openai").unwrap_or(false) {
            warns.push(
                "Local OpenAI endpoint with strict tools ON — some servers 400 on strict \
                 schema mode. If tool calls fail, set constrain_tools=false."
                    .into(),
            );
        }
        if cfg.provider_extra_body("openai").is_none() {
            warns.push(
                "No grammar/guided decoding for a local endpoint — weak models may emit \
                 malformed tool calls. Configure providers.openai.extra_body (e.g. a vLLM \
                 guided_decoding_backend)."
                    .into(),
            );
        }
    }
    if temp > 0.5 {
        warns.push(format!(
            "Temperature {temp} is high for tool/code work — weak models emit more \
             malformed calls above ~0.3."
        ));
    }
    if !grounding_on {
        warns.push(
            "Grounding capability is OFF — read-before-claim, fabricated-claim and \
             execution-feedback guards are inactive. Enable it in /capabilities."
                .into(),
        );
    }

    lines.push(String::new());
    if warns.is_empty() {
        lines.push("No warnings — setup looks sound for this model.".into());
    } else {
        lines.push("Warnings:".into());
        for w in warns {
            lines.push(format!("  ⚠ {w}"));
        }
    }

    sys_msg(app, lines.join("\n"));
}
