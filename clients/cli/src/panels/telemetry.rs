//! The telemetry rows of the logs page (§10 `/telemetry`, Settings › Logs):
//! OpenTelemetry span export, under a `Telemetry` group.
//!
//! Two switches (export, and capturing payloads) and two values: the OTLP
//! endpoint and the experiment id (sent as the `x-mlflow-experiment-id`
//! header; `MLflow`'s OTLP endpoint replies 403 without it). Unlike the
//! logger there is no level: span export is all or nothing. Changes are
//! saved to the Lulu home's `config.yaml` and applied at once
//! (`agent::telemetry::apply_telemetry`, `agent::providers::set_trace_payloads`).

use std::sync::Arc;

use agent::Config;

use super::sheet::{Row, RowId, SheetEvent};
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

/// The rows, each its id and label, in order; `/telemetry` opens on the
/// first.
pub(crate) const ENABLED: RowId = RowId {
    id: "telemetry",
    label: "Export spans",
};
const PAYLOADS: RowId = RowId {
    id: "telemetry-payloads",
    label: "Capture payloads",
};
const ENDPOINT: RowId = RowId {
    id: "telemetry-endpoint",
    label: "Endpoint",
};
const EXPERIMENT: RowId = RowId {
    id: "telemetry-experiment",
    label: "Experiment ID",
};

/// The group the rows sit under.
const GROUP: &str = "Telemetry";

/// What every row without its own says.
const NOTE: &str = "Spans go to an OTLP endpoint; changes apply at once.";

pub(super) fn rows(cfg: &Config) -> Vec<Row> {
    let t = &cfg.telemetry;
    let text = |value: &str| Some(value.to_string()).filter(|value| !value.is_empty());
    vec![
        Row::toggle(ENABLED.id, ENABLED.label, t.enabled()).detail(NOTE),
        Row::toggle(PAYLOADS.id, PAYLOADS.label, t.capture_payloads())
            .describe("Prompts and replies in the spans")
            .detail(NOTE),
        Row::value(
            ENDPOINT.id,
            ENDPOINT.label,
            text(t.endpoint()).as_deref(),
            Unset::NotSet,
        )
        .detail(NOTE),
        Row::value(
            EXPERIMENT.id,
            EXPERIMENT.label,
            text(t.experiment_id()).as_deref(),
            Unset::NotSet,
        )
        .detail("MLflow's OTLP endpoint needs it (the x-mlflow-experiment-id header)."),
    ]
    .into_iter()
    .map(|row| row.in_group(GROUP))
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
        SheetEvent::Toggle(row) if row == ENABLED.id => {
            agent::config_writer::apply_config_change_with(
                cfg,
                global_cfg,
                writer,
                |c| c.telemetry.enabled = Some(!c.telemetry.enabled()),
                |c| agent::telemetry::apply_telemetry(&c.telemetry),
            );
        }
        SheetEvent::Toggle(row) if row == PAYLOADS.id => {
            agent::config_writer::apply_config_change_with(
                cfg,
                global_cfg,
                writer,
                |c| c.telemetry.capture_payloads = Some(!c.telemetry.capture_payloads()),
                |c| agent::providers::set_trace_payloads(c.telemetry.capture_payloads()),
            );
        }
        SheetEvent::Save { row, value } if row == ENDPOINT.id || row == EXPERIMENT.id => {
            let value = value.trim().to_string();
            agent::config_writer::apply_config_change_with(
                cfg,
                global_cfg,
                writer,
                |c| {
                    if row == ENDPOINT.id {
                        c.telemetry.endpoint = Some(value.clone());
                    } else {
                        c.telemetry.experiment_id = Some(value.clone());
                    }
                },
                |c| agent::telemetry::apply_telemetry(&c.telemetry),
            );
        }
        _ => return false,
    }
    true
}
