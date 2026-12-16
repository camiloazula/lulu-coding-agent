use agent::capabilities_core::{CapabilityGroup, CapabilityStatus};

use super::AcpState;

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
                let capability = status.capability();
                vec![
                    capability.display_name().to_string(),
                    capability.group().as_str().to_string(),
                    capability_state_label(status).to_string(),
                    capability.description().to_string(),
                ]
            })
            .collect::<Vec<_>>();
        markdown_table(&["Capability", "Group", "State", "Description"], &rows)
    }

    /// `/websearch`: whether web search is on, the one it uses, and every
    /// choice there is (`agent::capability_rows::web_search_members`, as the
    /// TUI's Settings › Integrations › Web search lists them): each plugin that
    /// claims `web_search` and where its claim stands (one command for web
    /// search, never one per plugin). `/websearch <name>` chooses.
    pub(super) fn format_web_search(&self, workspace_dirs: &[std::path::PathBuf]) -> String {
        let cfg = self.current_config();
        let (members, on) =
            agent::capability_rows::web_search_members(&cfg, &self.registry, workspace_dirs);
        let in_use = members.iter().find(|member| member.chosen && on);
        let mut rows = vec![
            vec![
                "web search".to_string(),
                if on { "on" } else { "off" }.to_string(),
            ],
            vec![
                "plugin".to_string(),
                in_use.map_or_else(|| "none".to_string(), |member| member.name.clone()),
            ],
        ];
        for member in members.iter().filter(|member| member.plugin().is_some()) {
            rows.push(vec![member.name.clone(), member.aside()]);
        }
        let mut said = markdown_table(&["Setting", "Value"], &rows);
        if let Some(words) = agent::capability_rows::web_search_notice(&cfg, &members) {
            said.push_str("\n\n");
            said.push_str(&words);
        }
        said.push_str("\n\nChoose one with /websearch <name>.");
        said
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

pub(super) fn empty_label<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() {
        fallback
    } else {
        value
    }
}
