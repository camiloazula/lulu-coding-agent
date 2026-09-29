//! The telemetry rows of the logs page (§10 `/telemetry`, Settings › Logs):
//! OpenTelemetry span export, under a `Telemetry` group.
//!
//! Two switches (export, and capturing payloads) and two values: the OTLP
//! endpoint and the experiment id (sent as the `x-mlflow-experiment-id`
//! header; `MLflow`'s OTLP endpoint replies 403 without it). Unlike the
//! logger there is no level: span export is all or nothing. Changes are
//! saved to `~/.lulu/config.yaml` and applied at once
//! (`agent::telemetry::apply_telemetry`, `agent::providers::set_trace_payloads`).

use std::sync::Arc;

use agent::Config;

use super::sheet::{Row, SheetEvent};
use crate::config_writer::ConfigWriter;
use crate::format::Unset;

/// The rows' ids, in order; `/telemetry` opens on the first.
pub(crate) const ENABLED: &str = "telemetry";
const PAYLOADS: &str = "telemetry-payloads";
const ENDPOINT: &str = "telemetry-endpoint";
const EXPERIMENT: &str = "telemetry-experiment";

/// The row labels, in row order.
pub(super) const LABELS: [&str; 4] = [
    "Export spans",
    "Capture payloads",
    "Endpoint",
    "Experiment ID",
];

/// The group the rows sit under.
const GROUP: &str = "Telemetry";

/// What every row without its own says.
const NOTE: &str = "Spans go to an OTLP endpoint; changes apply at once.";

pub(super) fn rows(cfg: &Config) -> Vec<Row> {
    let t = &cfg.telemetry;
    let text = |value: &str| Some(value.to_string()).filter(|value| !value.is_empty());
    vec![
        Row::toggle(ENABLED, LABELS[0], t.enabled()).detail(NOTE),
        Row::toggle(PAYLOADS, LABELS[1], t.capture_payloads())
            .describe("Prompts and replies in the spans")
            .detail(NOTE),
        Row::value(
            ENDPOINT,
            LABELS[2],
            text(t.endpoint()).as_deref(),
            Unset::NotSet,
        )
        .detail(NOTE),
        Row::value(
            EXPERIMENT,
            LABELS[3],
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
        SheetEvent::Toggle(row) if row == ENABLED => super::apply_config_change_with(
            cfg,
            global_cfg,
            writer,
            |c| c.telemetry.enabled = Some(!c.telemetry.enabled()),
            |c| agent::telemetry::apply_telemetry(&c.telemetry),
        ),
        SheetEvent::Toggle(row) if row == PAYLOADS => super::apply_config_change_with(
            cfg,
            global_cfg,
            writer,
            |c| c.telemetry.capture_payloads = Some(!c.telemetry.capture_payloads()),
            |c| agent::providers::set_trace_payloads(c.telemetry.capture_payloads()),
        ),
        SheetEvent::Save { row, value } if row == ENDPOINT || row == EXPERIMENT => {
            let value = value.trim().to_string();
            super::apply_config_change_with(
                cfg,
                global_cfg,
                writer,
                |c| {
                    if row == ENDPOINT {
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
