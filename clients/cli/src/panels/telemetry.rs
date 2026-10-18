//! The telemetry rows of the logs page (§10 `/telemetry`, Settings › Logs):
//! OpenTelemetry span export, under a `Telemetry` group.
//!
//! Two switches (export, and capturing payloads) and two values: the OTLP
//! endpoint and the experiment id. Changes are saved to the Lulu home's
//! `config.yaml` and applied at once. The rows, their words and the changes
//! are `agent::settings_fields::logs`'s, the same the app's window uses.

use std::sync::Arc;

use agent::settings_fields::logs::{
    self, telemetry_fields, EXPERIMENT_NOTE, PAYLOADS_DESCRIPTION, TELEMETRY_ENABLED,
    TELEMETRY_ENDPOINT, TELEMETRY_EXPERIMENT, TELEMETRY_GROUP, TELEMETRY_NOTE, TELEMETRY_PAYLOADS,
};
use agent::Config;

use super::sheet::{Row, SheetEvent};
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

pub(super) fn rows(cfg: &Config) -> Vec<Row> {
    let fields = telemetry_fields(cfg);
    vec![
        Row::toggle(
            TELEMETRY_ENABLED.id,
            TELEMETRY_ENABLED.label,
            fields.enabled,
        )
        .detail(TELEMETRY_NOTE),
        Row::toggle(
            TELEMETRY_PAYLOADS.id,
            TELEMETRY_PAYLOADS.label,
            fields.capture_payloads,
        )
        .describe(PAYLOADS_DESCRIPTION)
        .detail(TELEMETRY_NOTE),
        Row::value(
            TELEMETRY_ENDPOINT.id,
            TELEMETRY_ENDPOINT.label,
            fields.endpoint.as_deref(),
            Unset::NotSet,
        )
        .detail(TELEMETRY_NOTE),
        Row::value(
            TELEMETRY_EXPERIMENT.id,
            TELEMETRY_EXPERIMENT.label,
            fields.experiment_id.as_deref(),
            Unset::NotSet,
        )
        .detail(EXPERIMENT_NOTE),
    ]
    .into_iter()
    .map(|row| row.in_group(TELEMETRY_GROUP))
    .collect()
}

/// Answer `event` when it is a telemetry row's: save and apply the change.
/// Whether it was one.
pub(super) fn answer(
    event: &SheetEvent,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> bool {
    match event {
        SheetEvent::Toggle(row) if row == TELEMETRY_ENABLED.id => {
            logs::toggle_telemetry_enabled(cfg, global_cfg, writer);
        }
        SheetEvent::Toggle(row) if row == TELEMETRY_PAYLOADS.id => {
            logs::toggle_capture_payloads(cfg, global_cfg, writer);
        }
        SheetEvent::Save { row, value } if row == TELEMETRY_ENDPOINT.id => {
            logs::set_endpoint(value, cfg, global_cfg, writer);
        }
        SheetEvent::Save { row, value } if row == TELEMETRY_EXPERIMENT.id => {
            logs::set_experiment_id(value, cfg, global_cfg, writer);
        }
        _ => return false,
    }
    true
}
