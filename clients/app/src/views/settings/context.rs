//! Settings › Context (`app.md` §10): what the session in front sends and
//! what it may send. Three blocks.
//!
//! **This session** (only while one is in front) reads what the context
//! meter's card reads (`meter::Card`, from the tray's facts) and, from the
//! agent's own report of the next request (`AgentOp::ContextReport`, the one
//! `/context` shows), what the facts lack: the workspace's share of the
//! system prompt, the turns carried, the plan's rows and what compacting now
//! would free, with a button that runs `/compact` through the window.
//!
//! **Limits for this model** are the context window, the reply room and the
//! thinking budget, the per-model settings the terminal edits under `/model ›
//! Model settings`, written by the same call (`agent::model_ops::settings`)
//! and saved as a box is left. They belong to the model of the session in
//! front, or the default model with none; blank is automatic, and what
//! automatic gives is the box's placeholder and its hint. Stored values, the
//! window's line and the hints are read from the config of the session's own
//! folder (the user's file with that folder's project config over it); a save
//! changes the user's file alone and says when a project's config still wins.
//!
//! **Compaction** is the compaction capability's switch, the Capabilities
//! page's row and the same save.
//!
//! The words are `agent::present`'s. The plan's thresholds are the plan's:
//! nothing here edits them.

use agent::capability_rows::{build_rows, CapabilityRow};
use agent::model_ops::settings::{self as model_settings, SamplingField, SavedSampling};
use agent::{AgentOp, Config, ContextBreakdown, ModelRef};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, App, Context, ElementId, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::index::FrontSession as Known;
use super::kit::{self, ButtonPurpose, Tone};
use super::{SettingsSheet, TextBox};
use crate::request_parts::Card;
use crate::theme::{TextRole, Tokens, Type as _};

/// The compaction capability's name: its row is on this page too.
pub(super) const COMPACTION: &str = "compaction";
/// The id of the compaction capability's switch row.
pub(super) const COMPACTION_ID: &str = "context-compaction";
/// The id of the row that compacts the conversation now.
pub(super) const COMPACT_ID: &str = "context-compact";
/// What the row that compacts the conversation is called, and says.
pub(super) const COMPACT_LABEL: &str = agent::present::COMPACT_ROW;
pub(super) const COMPACT_DESCRIPTION: &str = agent::present::COMPACT_ROW_DESCRIPTION;

/// One limit the page edits: the setting, the id its row has on the page and
/// the key of its text box (`m.` for the model settings' page of the sheet).
#[derive(Debug, Clone, Copy)]
pub(super) struct Limit {
    pub field: SamplingField,
    pub id: &'static str,
    pub key: &'static str,
}

/// The limits, in the order the page draws them.
pub(super) const LIMITS: [Limit; 3] = [
    Limit {
        field: SamplingField::ContextWindow,
        id: "context-window",
        key: "m.context-window",
    },
    Limit {
        field: SamplingField::MaxTokens,
        id: "context-reply",
        key: "m.context-reply",
    },
    Limit {
        field: SamplingField::ReasoningBudget,
        id: "context-thinking",
        key: "m.context-thinking",
    },
];

/// What the report was asked for: it is read again when any of it changes
/// (a turn ended, the conversation was compacted, the window moved).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    session: String,
    used: usize,
    window: usize,
    /// Bumped by a save that rebuilt the agent.
    epoch: u64,
}

/// What the page keeps between draws.
#[derive(Default)]
pub(super) struct ContextPageState {
    /// The agent's last report, and what it was asked under.
    report: Option<(Key, ContextBreakdown)>,
    /// What was last asked, answered or not.
    asked: Option<Key>,
    epoch: u64,
    /// The report was handed in (a scripted window): none is asked for.
    scripted: bool,
    /// What was in front at the last draw: what the search lists follows.
    pub(super) front: Known,
    /// A compaction the page started is running: its button waits.
    compacting: bool,
}

impl ContextPageState {
    /// A change was saved and the agent rebuilt: what it reports may have
    /// changed (the plan follows the limits), so ask again.
    pub(super) fn expire(&mut self) {
        self.epoch += 1;
    }
}

/// What the page reads of the session in front.
struct FrontContext {
    session: String,
    card: Card,
    model: Option<ModelRef>,
    used: usize,
    window: usize,
}

impl SettingsSheet {
    /// The session in front and what its tray says, `None` with none.
    fn front(&self, cx: &App) -> Option<FrontContext> {
        let workspace = self.backend.workspace.as_ref()?;
        workspace
            .read_with(cx, |session_view, _| {
                Some(FrontContext {
                    session: session_view.current.clone()?,
                    card: Card::of(&session_view.facts),
                    model: session_view.facts.model_ref().cloned(),
                    used: session_view.facts.used_tokens(),
                    window: session_view.facts.window_tokens(),
                })
            })
            .ok()
            .flatten()
    }

    /// Note what is in front now: the search lists the rows drawn for it.
    pub(super) fn note_session(&mut self, cx: &App) {
        self.context.front = self
            .backend
            .workspace
            .as_ref()
            .and_then(|workspace| {
                workspace
                    .read_with(cx, |session_view, _| session_view.settings_front())
                    .ok()
            })
            .unwrap_or_default();
    }

    /// The config the session in front runs on: the user's file with its own
    /// folder's project config over it; the saver's merged one with none.
    pub(super) fn session_config(&self) -> Config {
        let saver = &self.backend.saver;
        self.backend
            .op_tx
            .as_ref()
            .map_or_else(|| saver.config(), |op_tx| saver.config_of(op_tx))
    }

    /// What the project config of the session's folder sets for `model`
    /// (the folder of the agent the saver knows; none known, none set).
    fn project_settings(&self, model: &ModelRef) -> agent::config::ModelSettings {
        let saver = &self.backend.saver;
        self.backend
            .op_tx
            .as_ref()
            .and_then(|op_tx| saver.agent(op_tx))
            .map(|own| model_settings::project_settings(&own.folder, model))
            .unwrap_or_default()
    }

    /// Show `report` as the agent's, for a scripted window: none is asked for.
    pub fn set_context_report(&mut self, report: ContextBreakdown, cx: &mut Context<Self>) {
        self.context.report = Some((
            Key {
                session: String::new(),
                used: 0,
                window: 0,
                epoch: 0,
            },
            report,
        ));
        self.context.scripted = true;
        cx.notify();
    }

    /// The agent's report for `front`, asked for again when what it was asked
    /// under changed; the last one stands meanwhile, if it is this session's.
    fn context_report(
        &mut self,
        front: &FrontContext,
        cx: &mut Context<Self>,
    ) -> Option<ContextBreakdown> {
        if !self.context.scripted {
            let key = Key {
                session: front.session.clone(),
                used: front.used,
                window: front.window,
                epoch: self.context.epoch,
            };
            if self.context.asked.as_ref() != Some(&key) {
                self.ask_report(key, cx);
            }
        }
        let scripted = self.context.scripted;
        self.context
            .report
            .as_ref()
            .filter(|(key, _)| scripted || key.session == front.session)
            .map(|(_, report)| report.clone())
    }

    /// Ask the agent for the report of `key`'s session.
    fn ask_report(&mut self, key: Key, cx: &mut Context<Self>) {
        self.context.asked = Some(key.clone());
        let Some(op_tx) = self.backend.op_tx.clone() else {
            return;
        };
        let session_id = key.session.clone();
        let asked = self.backend.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::ContextReport { session_id, reply })
                .await
                .ok()?;
            answer.await.ok()
        });
        cx.spawn(async move |this, cx| {
            let answered = asked.await;
            let _ = this.update(cx, |settings, cx| {
                // An answer to what is no longer the question is dropped.
                if settings.context.asked.as_ref() != Some(&key) {
                    return;
                }
                if let Ok(Some(report)) = answered {
                    settings.context.report = Some((key, report));
                    cx.notify();
                } else {
                    // A failed ask is asked again at the next draw.
                    settings.context.asked = None;
                }
            });
        })
        .detach();
    }

    /// The model the limits are for, and whether it is the session in
    /// front's: else it is the default model.
    fn limits_model(&self, cx: &App) -> Option<(ModelRef, bool)> {
        if let Some(model) = self.front(cx).and_then(|front| front.model) {
            return Some((model, true));
        }
        self.session_config().model.map(|model| (model, false))
    }

    /// A limit's box was left holding `text`: save it as the model's setting
    /// in the user's file, through the call the terminal's Model settings
    /// make, and rebuild the agent. A value that would not be in force says
    /// why and saves nothing; one a project's config overrides says so.
    pub(super) fn save_models_field(&mut self, id: &str, text: &str, cx: &mut Context<Self>) {
        let Some(limit) = LIMITS.into_iter().find(|limit| limit.id == id) else {
            return;
        };
        let Some((model, _)) = self.limits_model(cx) else {
            return;
        };
        let saver = self.backend.saver.clone();
        let label = limit.field.label();
        // The verdict on a project's override is the session's folder's own.
        let project = self.project_settings(&model);
        let saved = saver.with_docs(|cfg, global, writer| {
            model_settings::save(&model, label, text, &project, cfg, global, writer)
        });
        let model_name = model.to_string();
        match saved {
            SavedSampling::Nothing => {}
            SavedSampling::Refused(why) => {
                self.say(
                    Tone::Err,
                    agent::present::setting_refused(limit.field, why),
                    cx,
                );
            }
            SavedSampling::Written => {
                let said = agent::present::limit_saved(limit.field, &model_name, text);
                self.saved(Some(said), Vec::new(), cx);
            }
            SavedSampling::Overridden(project) => {
                let said = agent::present::setting_overridden(limit.field, &model_name, &project);
                self.saved(Some(said), Vec::new(), cx);
            }
        }
    }

    /// `Compact now`: the window's `/compact`; the sheet says how it ended,
    /// and is the only place that does. A press while one runs does nothing.
    fn compact(&mut self, cx: &mut Context<Self>) {
        if self.context.compacting {
            return;
        }
        let Some(workspace) = self.backend.workspace.clone() else {
            return;
        };
        self.context.compacting = true;
        self.say(Tone::Muted, agent::present::COMPACTING_NOW, cx);
        let sheet = cx.entity().downgrade();
        let started = workspace.update(cx, |session_view, cx| {
            session_view.compact_then(cx, move |outcome, app| {
                let _ = sheet.update(app, |settings, cx| {
                    settings.context.compacting = false;
                    settings.context.expire();
                    match outcome {
                        Ok((before, after)) => {
                            settings.say(Tone::Muted, agent::present::compacted(before, after), cx);
                        }
                        Err(why) => settings.say(Tone::Err, why.to_string(), cx),
                    }
                });
            });
        });
        // A window that is gone runs nothing, and says nobody will end it.
        if started.is_err() {
            self.context.compacting = false;
            self.say(Tone::Err, agent::present::COMPACT_UNAVAILABLE, cx);
        }
    }

    pub(super) fn context_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let config = self.session_config();
        let front = self.front(cx);
        let mut body = Vec::new();
        if let Some(front) = &front {
            let report = self.context_report(front, cx);
            body.extend(self.this_session(front, report.as_ref(), &config, tokens, cx));
        }
        let session_model = front.as_ref().and_then(|front| front.model.clone());
        let from_session = session_model.is_some();
        let model = session_model.or_else(|| config.model.clone());
        body.extend(self.limits(model.as_ref(), from_session, &config, tokens, window, cx));
        body.extend(self.compaction_row(&config, tokens, cx));
        kit::page(&self.scroll, "context", "Context", body, tokens)
    }

    /// The first block: the headline, the bar, the parts, the plan and what
    /// compacting does.
    fn this_session(
        &mut self,
        front: &FrontContext,
        report: Option<&ContextBreakdown>,
        cfg: &Config,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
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
        out.push(crate::views::meter::bar(&front.card, tokens, "context-bar").into_any_element());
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
            _ if self.context.compacting => (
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
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn limits(
        &mut self,
        model: Option<&ModelRef>,
        from_session: bool,
        cfg: &Config,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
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
        let stored = cfg.model_settings(model);
        for limit in LIMITS {
            // What blank gives this field, the others as configured.
            let automatic = model_settings::automatic(model, cfg, limit.field);
            let title = limit.field.label();
            let value = limit.field.stored(&stored).unwrap_or_default();
            let placeholder = agent::present::limit_placeholder(limit.field, &automatic);
            let state = self.field(
                TextBox {
                    id: limit.key,
                    value: &value,
                    placeholder: &placeholder,
                    masked: false,
                },
                window,
                cx,
            );
            out.push(kit::field(
                limit.id,
                title,
                kit::input_box_keyed(&state, limit.key, title, tokens),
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
        &mut self,
        cfg: &Config,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(integ) = self.backend.integrations.clone() else {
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

/// A line of small words that says what it holds to a test or a screen
/// reader.
fn line(id: &'static str, words: impl Into<String>, tone: Tone, tokens: &Tokens) -> AnyElement {
    let words: String = words.into();
    div()
        .id(id)
        .test_support()
        .aria_label(words.clone())
        .slot(TextRole::Meta, tokens)
        .text_color(tone.colour(tokens))
        .child(words)
        .into_any_element()
}

/// A block's heading: the page's heading style, but not a row a search takes
/// you to (the rows under it are).
fn group(text: &str, tokens: &Tokens) -> AnyElement {
    div()
        .id((ElementId::from("context-group"), text.to_string()))
        .test_support()
        .pt(px(6.))
        .slot(TextRole::Meta, tokens)
        .strong()
        .text_color(tokens.hint)
        .child(text.to_string())
        .into_any_element()
}

/// `14% used` and `~39.1K / 262K`: the percent strong, as the card's head. An
/// unknown window has no percent: the count takes its place.
fn headline(card: &Card, tokens: &Tokens) -> AnyElement {
    let (figure, right) = match card.percent {
        Some(percent) => (format!("{percent}%"), card.used.clone()),
        None => (card.used.clone(), String::new()),
    };
    h_flex()
        .id("context-headline")
        .test_support()
        .gap(px(8.))
        .items_baseline()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(6.))
                .items_baseline()
                .child(
                    div()
                        .id("context-percent")
                        .test_support()
                        .aria_label(figure.clone())
                        .slot(TextRole::Heading, tokens)
                        .strong()
                        .text_color(if card.warn { tokens.warn } else { tokens.text })
                        .child(figure),
                )
                .children(card.percent.map(|_| {
                    div()
                        .text_color(tokens.muted)
                        .child(agent::present::PERCENT_USED)
                })),
        )
        .child(
            div()
                .id("context-used")
                .test_support()
                .aria_label(right.clone())
                .flex_none()
                .text_color(tokens.text)
                .child(right),
        )
        .into_any_element()
}

/// A read-only row: its name (behind a swatch where it is a part of the
/// request) and the note under it on the left, its value on the right.
fn fact(
    id: impl Into<ElementId>,
    swatch: Option<Hsla>,
    label: &str,
    value: String,
    note: Option<String>,
    tokens: &Tokens,
) -> AnyElement {
    h_flex()
        .id(id)
        .test_support()
        .aria_label(format!("{label}: {value}"))
        .items_center()
        .gap(px(16.))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .children(swatch.map(|colour| {
                            div().flex_none().size(px(10.)).rounded(px(2.)).bg(colour)
                        }))
                        .child(
                            div()
                                .text_color(tokens.text)
                                .strong()
                                .child(label.to_string()),
                        ),
                )
                .children(note.map(|words| {
                    div()
                        .slot(TextRole::Meta, tokens)
                        .text_color(tokens.muted)
                        .child(words)
                })),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(360.))
                .text_right()
                .text_color(tokens.text)
                .child(value),
        )
        .into_any_element()
}
