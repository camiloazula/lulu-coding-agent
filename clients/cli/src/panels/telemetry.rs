//! The telemetry sheet (§10 `/telemetry`): OpenTelemetry span export.
//!
//! Two switches (export, and capturing payloads) and two values: the OTLP
//! endpoint and the experiment id (sent as the `x-mlflow-experiment-id`
//! header; `MLflow`'s OTLP endpoint replies 403 without it). Unlike the
//! logger there is no level: span export is all or nothing. Changes are
//! saved to `~/.lulu/config.yaml` and applied at once
//! (`agent::telemetry::apply_telemetry`, `agent::providers::set_trace_payloads`).

use std::sync::Arc;

use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::config_writer::ConfigWriter;
use crate::format::Unset;

/// The rows' ids, in order.
const ENABLED: &str = "enabled";
const PAYLOADS: &str = "payloads";
const ENDPOINT: &str = "endpoint";
const EXPERIMENT: &str = "experiment";

/// The row labels, in row order.
pub(super) const LABELS: [&str; 4] = ["Enabled", "Capture payloads", "Endpoint", "Experiment ID"];

#[derive(Debug)]
pub(crate) struct TelemetrySheet {
    sheet: Sheet,
}

impl TelemetrySheet {
    pub(crate) fn new(cfg: &Config) -> Self {
        Self {
            sheet: Sheet::new("Telemetry", Scope::Saved, rows(cfg))
                .with_note("Spans go to an OTLP endpoint; changes apply at once."),
        }
    }
}

fn rows(cfg: &Config) -> Vec<Row> {
    let t = &cfg.telemetry;
    let text = |value: &str| Some(value.to_string()).filter(|value| !value.is_empty());
    vec![
        Row::toggle(ENABLED, LABELS[0], t.enabled()).describe("Export spans"),
        Row::toggle(PAYLOADS, LABELS[1], t.capture_payloads())
            .describe("Prompts and replies in the spans"),
        Row::value(
            ENDPOINT,
            LABELS[2],
            text(t.endpoint()).as_deref(),
            Unset::NotSet,
        ),
        Row::value(
            EXPERIMENT,
            LABELS[3],
            text(t.experiment_id()).as_deref(),
            Unset::NotSet,
        )
        .detail("MLflow's OTLP endpoint needs it (the x-mlflow-experiment-id header)."),
    ]
}

impl SheetOwner for TelemetrySheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        self.sheet.set_rows(rows(cfg));
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        match event {
            SheetEvent::Close => return PanelAction::Close,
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
            _ => return PanelAction::None,
        }
        self.sheet.set_rows(rows(cfg));
        PanelAction::None
    }
}
