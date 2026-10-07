use agent::capabilities_core::{Capability, CapabilityGroup, CapabilityKind, CapabilityStatus};

use super::{AcpState, Config};

impl AcpState {
    pub(super) fn current_model_label(&self) -> String {
        self.current_model()
            .map_or_else(|| "none".to_string(), |model| model.to_string())
    }

    pub(super) fn format_capabilities(&self) -> String {
        let cfg = self.current_config();
        let statuses = agent::capabilities_core::capability_statuses(&cfg, &self.registry);
        // Each capability's own name, group and description, as the TUI's
        // Capabilities tab lists them: by group, then in registration order.
        let mut listed: Vec<&CapabilityStatus> = statuses.iter().collect();
        listed.sort_by_key(|status| {
            let group = status.capability().group();
            CapabilityGroup::ALL
                .iter()
                .position(|candidate| *candidate == group)
        });
        let rows = listed
            .into_iter()
            .map(|status| {
                let cap = status.capability();
                vec![
                    cap.display_name().to_string(),
                    cap.group().as_str().to_string(),
                    capability_state_label(status).to_string(),
                    cap.description().to_string(),
                ]
            })
            .collect::<Vec<_>>();
        markdown_table(&["Capability", "Group", "State", "Description"], &rows)
    }

    pub(super) fn format_browser(&self) -> String {
        let cfg = self.current_config();
        let headless = cfg.capability_config_str("browser", "headless", "true") != "false";
        let window = cfg.capability_config_str("browser", "window", "");
        let chrome = cfg.capability_config_str("browser", "chrome", "");
        format!(
            "{}\n\nConfigure browser settings in the TUI browser panel.",
            markdown_table(
                &["Setting", "Value"],
                &[
                    vec![
                        "enabled".to_string(),
                        enabled_label(&cfg, "browser").to_string()
                    ],
                    vec![
                        "headless".to_string(),
                        if headless { "on" } else { "off" }.to_string(),
                    ],
                    vec![
                        "window".to_string(),
                        empty_label(&window, "default").to_string()
                    ],
                    vec![
                        "chrome".to_string(),
                        empty_label(&chrome, "system default").to_string(),
                    ],
                ],
            )
        )
    }

    /// `/websearch`: whether web search is on, the provider it uses, and
    /// the settings of every provider of the slot the registry holds (one
    /// command for the slot, never one per provider).
    pub(super) fn format_web_search(&self) -> String {
        let cfg = self.current_config();
        let statuses = agent::capabilities_core::capability_statuses(&cfg, &self.registry);
        let providers: Vec<&CapabilityStatus> = statuses
            .iter()
            .filter(|status| status.capability().kind() == CapabilityKind::Slot(WEB_SEARCH))
            .collect();
        let in_use = providers.iter().find(|status| status.selected());
        let mut rows = vec![
            vec![
                "web search".to_string(),
                if in_use.is_some() { "on" } else { "off" }.to_string(),
            ],
            vec![
                "provider".to_string(),
                in_use.map_or_else(
                    || "none".to_string(),
                    |status| status.capability().display_name().to_string(),
                ),
            ],
        ];
        for status in providers {
            let provider = status.capability().display_name().to_string();
            rows.extend(
                capability_setting_rows(&cfg, status.capability().as_ref())
                    .into_iter()
                    .map(|mut row| {
                        row[0] = format!("{provider} {}", row[0]);
                        row
                    }),
            );
        }
        format!(
            "{}\n\nChoose the provider and set its key in the TUI with /websearch.",
            markdown_table(&["Setting", "Value"], &rows)
        )
    }

    /// `/provider`: the configured providers, read-only (an editor has no
    /// sheet to add or remove one; that is the TUI's Providers tab).
    pub(super) fn format_providers(&self) -> String {
        let summaries = agent::present::provider_summaries(&self.current_config());
        if summaries.is_empty() {
            return "No providers yet. Add one in the TUI Providers tab (`/provider`).".to_string();
        }
        let rows: Vec<Vec<String>> = summaries
            .into_iter()
            .map(|provider| {
                vec![
                    provider.name.to_string(),
                    provider.protocol.clone(),
                    provider.endpoint.clone(),
                    provider.engine.clone(),
                    provider.key_words(),
                ]
            })
            .collect();
        format!(
            "{}\n\nAdd, edit or remove providers in the TUI Providers tab (`/provider`).",
            markdown_table(
                &["Provider", "Protocol", "Endpoint", "Engine", "API key"],
                &rows
            )
        )
    }

    pub(super) fn format_logger(&self) -> String {
        let cfg = self.current_config();
        format!(
            "{}\n\nConfigure logger settings in the TUI logger panel.",
            markdown_table(
                &["Setting", "Value"],
                &[
                    vec![
                        "enabled".to_string(),
                        if cfg.logger.enabled() { "on" } else { "off" }.to_string(),
                    ],
                    vec!["level".to_string(), cfg.logger.level().to_string()],
                ],
            )
        )
    }

    pub(super) fn format_telemetry(&self) -> String {
        let cfg = self.current_config();
        format!(
            "{}\n\nConfigure telemetry settings in the TUI telemetry panel.",
            markdown_table(
                &["Setting", "Value"],
                &[
                    vec![
                        "enabled".to_string(),
                        if cfg.telemetry.enabled() { "on" } else { "off" }.to_string(),
                    ],
                    vec![
                        "endpoint".to_string(),
                        empty_label(cfg.telemetry.endpoint(), "not set").to_string(),
                    ],
                    vec![
                        "experiment".to_string(),
                        empty_label(cfg.telemetry.experiment_id(), "not set").to_string(),
                    ],
                    vec![
                        "payloads".to_string(),
                        if cfg.telemetry.capture_payloads() {
                            "on"
                        } else {
                            "off"
                        }
                        .to_string(),
                    ],
                ],
            )
        )
    }
}

pub(super) fn enabled_label(cfg: &Config, capability: &str) -> &'static str {
    if cfg.capability_enabled(capability) {
        "on"
    } else {
        "off"
    }
}

pub(super) fn markdown_table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut lines = vec![
        format!("| {} |", headers.join(" | ")),
        format!("| {} |", vec!["---"; headers.len()].join(" | ")),
    ];
    for row in rows {
        let mut cells = row
            .iter()
            .map(|cell| markdown_cell(cell))
            .collect::<Vec<_>>();
        cells.resize(headers.len(), String::new());
        cells.truncate(headers.len());
        lines.push(format!("| {} |", cells.join(" | ")));
    }
    lines.join("\n")
}

pub(super) fn markdown_cell(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', "<br>")
}

pub(super) fn format_profiles_markdown(current: agent::config::Profile) -> String {
    let rows = agent::config::Profile::ALL
        .into_iter()
        .map(|profile| {
            vec![
                profile.as_str().to_string(),
                if profile == current {
                    "current".to_string()
                } else {
                    "available".to_string()
                },
                profile.description().to_string(),
            ]
        })
        .collect::<Vec<_>>();
    markdown_table(&["Profile", "State", "Description"], &rows)
}

/// The slot whose providers `/websearch` shows.
const WEB_SEARCH: &str = "web-search";

pub(super) fn capability_state_label(status: &CapabilityStatus) -> &'static str {
    if !status.active() {
        "off"
    } else if status.capability().locked() {
        "locked"
    } else if status.selected() {
        "selected"
    } else {
        "on"
    }
}

pub(super) fn capability_setting_rows(cfg: &Config, cap: &dyn Capability) -> Vec<Vec<String>> {
    cap.settings()
        .iter()
        .map(|setting| {
            let configured = cfg
                .capability_config_value(cap.name(), setting.key())
                .and_then(|value| setting.value_text(value));
            let value = if setting.sensitive() {
                if configured.as_deref().is_some_and(|value| !value.is_empty()) {
                    "set".to_string()
                } else {
                    "not set".to_string()
                }
            } else {
                configured
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| format!("default ({})", setting.default().display()))
            };
            vec![setting.label().to_string(), value]
        })
        .collect()
}

pub(super) fn empty_label<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() {
        fallback
    } else {
        value
    }
}
