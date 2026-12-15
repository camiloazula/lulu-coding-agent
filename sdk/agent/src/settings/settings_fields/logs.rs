//! The logs page (design spec §10 `/logger`, `/telemetry`, Settings ›
//! Logs): the daily-rotating file logger, then span export under a
//! `Telemetry` group.
//!
//! Changes are saved to the global config and applied live
//! ([`telemetry::apply_logger`], [`telemetry::apply_telemetry`], and
//! [`providers::set_trace_payloads`]), no restart needed. Span export has
//! two switches (export, and capturing payloads) and two values: the OTLP
//! endpoint and the experiment id (sent as the `x-mlflow-experiment-id`
//! header; `MLflow`'s OTLP endpoint replies 403 without it). Unlike the
//! logger there is no level: span export is all or nothing.

use std::sync::Arc;

use config::Config;

use super::FieldId;
use crate::settings::config_writer::{apply_config_change_with, ConfigWriter};

/// The page's title and its note.
pub const TITLE: &str = "Logs";
pub const NOTE: &str = "Changes apply at once, with no restart.";

/// The logging switch; `/logger` opens on it.
pub const LOGGING: FieldId = FieldId {
    id: "logging",
    label: "Logging",
};

/// The group the levels sit under.
pub const LEVEL_GROUP: &str = "Level";

/// Tracing levels offered, least to most verbose, each with what it logs.
pub const LEVELS: &[(&str, &str)] = &[
    ("off", "No logging."),
    ("error", "Errors only."),
    ("warn", "Warnings and errors."),
    ("info", "Normal operational detail. Default."),
    ("debug", "Verbose: span open/close, internals."),
    ("trace", "Everything. Very noisy."),
];

/// What the logging switch says it is. `home` is how the client names the
/// Lulu home (`~/.lulu`).
#[must_use]
pub fn logging_description(home: &str) -> String {
    format!("Daily log files in {home}/logs")
}

/// One level of the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelOption {
    pub name: &'static str,
    pub description: &'static str,
    pub chosen: bool,
}

/// The levels, the one the config has chosen.
#[must_use]
pub fn level_options(cfg: &Config) -> Vec<LevelOption> {
    let level = cfg.logger.level();
    LEVELS
        .iter()
        .map(|(name, description)| LevelOption {
            name,
            description,
            chosen: *name == level,
        })
        .collect()
}

/// Flip the logging switch, applying it at once.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn toggle_logging(cfg: &mut Arc<Config>, global_cfg: &mut Arc<Config>, writer: &ConfigWriter) {
    change_logger(cfg, global_cfg, writer, |c| {
        c.logger.enabled = Some(!c.logger.enabled());
    });
}

/// Choose `level`, applying it at once.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn set_level(
    level: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    change_logger(cfg, global_cfg, writer, |c| {
        c.logger.level = Some(level.to_string());
    });
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn change_logger(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    change: impl Fn(&mut Config),
) {
    apply_config_change_with(
        cfg,
        global_cfg,
        writer,
        change,
        // Swap the file layer so the change takes effect at once.
        |c| telemetry::apply_logger(&c.logger),
    );
}

/// The telemetry rows, each its id and label, in order; `/telemetry` opens
/// on the first.
pub const TELEMETRY_ENABLED: FieldId = FieldId {
    id: "telemetry",
    label: "Export spans",
};
pub const TELEMETRY_PAYLOADS: FieldId = FieldId {
    id: "telemetry-payloads",
    label: "Capture payloads",
};
pub const TELEMETRY_ENDPOINT: FieldId = FieldId {
    id: "telemetry-endpoint",
    label: "Endpoint",
};
pub const TELEMETRY_EXPERIMENT: FieldId = FieldId {
    id: "telemetry-experiment",
    label: "Experiment ID",
};

/// The group the rows sit under.
pub const TELEMETRY_GROUP: &str = "Telemetry";

/// What every row without its own note says.
pub const TELEMETRY_NOTE: &str = "Spans go to an OTLP endpoint; changes apply at once.";
/// What the payloads switch says it is.
pub const PAYLOADS_DESCRIPTION: &str = "Prompts and replies in the spans";
/// The experiment id's note.
pub const EXPERIMENT_NOTE: &str =
    "MLflow's OTLP endpoint needs it (the x-mlflow-experiment-id header).";

/// The telemetry rows as the config has them; a value that is empty is
/// `None` (the page says `not set`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryFields {
    pub enabled: bool,
    pub capture_payloads: bool,
    pub endpoint: Option<String>,
    pub experiment_id: Option<String>,
}

/// The telemetry rows of `cfg`.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn telemetry_fields(cfg: &Config) -> TelemetryFields {
    let text = |value: &str| Some(value.to_string()).filter(|value| !value.is_empty());
    let t = &cfg.telemetry;
    TelemetryFields {
        enabled: t.enabled(),
        capture_payloads: t.capture_payloads(),
        endpoint: text(t.endpoint()),
        experiment_id: text(t.experiment_id()),
    }
}

/// Flip span export, applying it at once.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn toggle_telemetry_enabled(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    apply_config_change_with(
        cfg,
        global_cfg,
        writer,
        |c| c.telemetry.enabled = Some(!c.telemetry.enabled()),
        |c| telemetry::apply_telemetry(&c.telemetry),
    );
}

/// Flip capturing payloads in the spans, applying it at once.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn toggle_capture_payloads(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    apply_config_change_with(
        cfg,
        global_cfg,
        writer,
        |c| c.telemetry.capture_payloads = Some(!c.telemetry.capture_payloads()),
        |c| providers::set_trace_payloads(c.telemetry.capture_payloads()),
    );
}

/// Save the OTLP endpoint, applying it at once.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn set_endpoint(
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    let value = text.trim().to_string();
    apply_config_change_with(
        cfg,
        global_cfg,
        writer,
        |c| c.telemetry.endpoint = Some(value.clone()),
        |c| telemetry::apply_telemetry(&c.telemetry),
    );
}

/// Save the experiment id, applying it at once.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn set_experiment_id(
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    let value = text.trim().to_string();
    apply_config_change_with(
        cfg,
        global_cfg,
        writer,
        |c| c.telemetry.experiment_id = Some(value.clone()),
        |c| telemetry::apply_telemetry(&c.telemetry),
    );
}

#[cfg(test)]
mod tests;
