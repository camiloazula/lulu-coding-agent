//! What one frame of Settings › Context shows: the config, the session in
//! front and the agent's report on it, the model the limits are for and
//! their boxes; and the page drawn from them.

use std::collections::HashMap;

use agent::capability_rows::{build_rows, CapabilityRow};
use agent::model_ops::settings as model_settings;
use agent::{Config, ContextBreakdown, ModelRef};
use gpui_kit::component::input::InputState;
use gpui_kit::{div, AnyElement, Context, Entity, IntoElement as _, Window};

use super::{
    fact, group, headline, line, FrontContext, COMPACTION, COMPACTION_ID, COMPACT_ID,
    COMPACT_LABEL, LIMITS,
};
use crate::theme::Tokens;
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::{SettingsSheet, TextBox};

/// What one frame of the Context page shows.
pub(in crate::views::settings) struct ContextShown {
    config: Config,
    /// The session in front, if any.
    front: Option<FrontContext>,
    /// The agent's report on it, if it is here.
    report: Option<ContextBreakdown>,
    /// The model the limits are for, and whether it is the session in
    /// front's (else it is the default model).
    model: Option<ModelRef>,
    from_session: bool,
    /// The limits' boxes, by their keys.
    boxes: HashMap<&'static str, Entity<InputState>>,
}

impl ContextShown {
    /// What the page shows now: the report asked for again if what it was
    /// asked under changed, and each limit's box brought.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let config = settings.session_config();
        let front = settings.front(cx);
        let report = front
            .as_ref()
            .and_then(|front| settings.context_report(front, cx));
        let session_model = front.as_ref().and_then(|front| front.model.clone());
        let from_session = session_model.is_some();
        let model = session_model.or_else(|| config.model.clone());
        let mut boxes = HashMap::new();
        if let Some(model) = &model {
            let stored = config.model_settings(model);
            for limit in LIMITS {
                // What blank gives this field, the others as configured.
                let automatic = model_settings::automatic(model, &config, limit.field);
                let value = limit.field.stored(&stored).unwrap_or_default();
                let placeholder = agent::present::limit_placeholder(limit.field, &automatic);
                let state = settings.field(
                    TextBox {
                        id: limit.key,
                        value: &value,
                        placeholder: &placeholder,
                        masked: false,
                    },
                    window,
                    cx,
                );
                boxes.insert(limit.key, state);
            }
        }
        Self {
            config,
            front,
            report,
            model,
            from_session,
            boxes,
        }
    }

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let mut body = Vec::new();
        if let Some(front) = &self.front {
            body.extend(self.this_session(front, settings, tokens, cx));
        }
        body.extend(self.limits(tokens));
        body.extend(self.compaction_row(settings, tokens, cx));
        kit::page(&settings.scroll, "context", "Context", body, tokens)
    }

    /// The first block: the headline, the bar, the parts, the plan and what
    /// compacting does.
    fn this_session(
        &self,
        front: &FrontContext,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        let report = self.report.as_ref();
        let cfg = &self.config;
        let mut out = vec![
            group(agent::present::CONTEXT_THIS_SESSION, tokens),
            headline(&front.card, tokens),
        ];
        if let Some(model) = &front.model {
            let facts = agent::model_facts::ModelFacts::for_model(model, cfg);
            out.push(line(
                "context-window-known",
                agent::present::window_line(facts.limits.window),
                Tone::Muted,
                tokens,
            ));
        }
        out.push(
            crate::views::composer::meter::bar(&front.card, tokens, "context-bar")
                .into_any_element(),
        );
        let parts = front.card.parts.iter().enumerate().map(|(at, part)| {
            let note = report.and_then(|report| match at {
                0 => (report.detail.workspace_tokens > 0)
                    .then(|| agent::present::workspace_share(report.detail.workspace_tokens)),
                2 => Some(agent::present::turns_carried(report.detail.turns)),
                _ => None,
            });
            fact(
                ("context-part", at),
                Some(tokens.of(part.role)),
                part.label,
                part.tokens.clone(),
                note,
                tokens,
            )
        });
        out.push(kit::rows(parts.collect(), tokens));
        if let Some(report) = report {
            let plan = agent::present::plan_rows(&report.plan)
                .into_iter()
                .enumerate()
                .map(|(at, row)| {
                    fact(
                        ("context-plan", at),
                        None,
                        &row.field,
                        row.value,
                        None,
                        tokens,
                    )
                });
            out.push(kit::rows(plan.collect(), tokens));
            out.push(line(
                "context-trigger",
                agent::present::compaction_trigger(&report.plan),
                Tone::Muted,
                tokens,
            ));
        }
        // The row is drawn as soon as a session is in front; it says it is
        // reading until the agent's report is here.
        let (words, control) = match report.map(|report| &report.detail.compaction) {
            _ if settings.context.compacting => (
                agent::present::COMPACT_ROW_DESCRIPTION.to_string(),
                kit::note(
                    "context-compacting",
                    agent::present::COMPACTING_NOW,
                    Tone::Hint,
                    tokens,
                ),
            ),
            None => (
                agent::present::READING_REPORT.to_string(),
                div().into_any_element(),
            ),
            Some(Some(estimate)) => (
                agent::present::compaction_preview(estimate),
                kit::button(
                    "context-compact-button",
                    agent::present::COMPACT_NOW,
                    ButtonPurpose::Plain,
                    tokens,
                    cx.listener(|settings, _, _, cx| settings.compact(cx)),
                ),
            ),
            Some(None) => (
                agent::present::NOTHING_TO_COMPACT.to_string(),
                div().into_any_element(),
            ),
        };
        out.push(kit::rows(
            vec![kit::row(
                COMPACT_ID,
                COMPACT_LABEL,
                control,
                Some(&words),
                tokens,
            )],
            tokens,
        ));
        out
    }

    /// The second block: the three limits of `model` as boxes.
    fn limits(&self, tokens: &Tokens) -> Vec<AnyElement> {
        let (model, from_session, cfg) = (self.model.as_ref(), self.from_session, &self.config);
        let mut out = vec![group(agent::present::CONTEXT_LIMITS, tokens)];
        let Some(model) = model else {
            out.push(line(
                "context-no-model",
                agent::present::NO_MODEL_YET,
                Tone::Hint,
                tokens,
            ));
            return out;
        };
        out.push(line(
            "context-limits-note",
            agent::present::limits_note(&model.to_string(), from_session),
            Tone::Muted,
            tokens,
        ));
        for limit in LIMITS {
            // What blank gives this field, the others as configured.
            let automatic = model_settings::automatic(model, cfg, limit.field);
            let title = limit.field.label();
            out.push(kit::field(
                limit.id,
                title,
                kit::input_box_keyed(&self.boxes[limit.key], limit.key, title, tokens),
                Some((
                    agent::present::limit_hint(limit.field, &automatic),
                    Tone::Hint,
                )),
                tokens,
            ));
        }
        out
    }

    /// The third block: the compaction capability's switch, the Capabilities
    /// page's row and the same save. Nothing without the agent's registry.
    fn compaction_row(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> Vec<AnyElement> {
        let cfg = &self.config;
        let Some(integ) = settings.backend.integrations.clone() else {
            return Vec::new();
        };
        let found = build_rows(cfg, &integ.registry)
            .into_iter()
            .find_map(|node| match node {
                CapabilityRow::Capability {
                    level: 0,
                    capability,
                } if capability.id == COMPACTION => Some(capability),
                _ => None,
            });
        let Some(capability) = found else {
            return Vec::new();
        };
        let control = if capability.locked {
            kit::locked_word(tokens)
        } else {
            kit::switch(
                "context-compaction-switch",
                capability.enabled,
                &capability.name,
                tokens,
                SettingsSheet::on_switch(cx, |settings, _, cx| {
                    settings.toggle_cap(COMPACTION, cx);
                }),
            )
        };
        vec![
            group(agent::present::CONTEXT_COMPACTION, tokens),
            kit::rows(
                vec![kit::row(
                    COMPACTION_ID,
                    &capability.name,
                    control,
                    Some(&capability.description),
                    tokens,
                )],
                tokens,
            ),
        ]
    }
}
