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

mod context_shown;

use std::collections::HashSet;

use agent::model_ops::settings::{self as model_settings, Entered, SamplingField, SavedSampling};
use agent::{AgentOp, Config, ContextBreakdown, ModelRef};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, px, AnyElement, App, Context, ElementId, EntityId, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

pub(super) use self::context_shown::ContextShown;
use super::index::FrontSession as Known;
use super::kit::Tone;
use super::SettingsSheet;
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
    /// The sessions a compaction started from this page still runs for:
    /// their button waits.
    compacting: HashSet<EntityId>,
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
            model_settings::save(
                &Entered {
                    model: &model,
                    label,
                    text,
                    project: &project,
                },
                cfg,
                global,
                writer,
            )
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
    pub(super) fn compact(&mut self, cx: &mut Context<Self>) {
        if self.compacting_here() {
            return;
        }
        let Some(workspace) = self.backend.workspace.clone() else {
            return;
        };
        let id = workspace.entity_id();
        self.context.compacting.insert(id);
        self.say(Tone::Muted, agent::present::COMPACTING_NOW, cx);
        let sheet = cx.entity().downgrade();
        let started = workspace.update(cx, |session_view, cx| {
            session_view.compact_then(cx, move |outcome, app| {
                let _ = sheet.update(app, |settings, cx| {
                    settings.context.compacting.remove(&id);
                    // Said only on the session it ran for: another may have
                    // come to the front under the sheet meanwhile.
                    let followed = settings.backend.workspace.as_ref();
                    if followed.map(|weak| weak.entity_id()) != Some(id) {
                        cx.notify();
                        return;
                    }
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
            self.context.compacting.remove(&id);
            self.say(Tone::Err, agent::present::COMPACT_UNAVAILABLE, cx);
        }
    }

    /// Whether a compaction this page started runs for the session the sheet
    /// follows.
    pub(super) fn compacting_here(&self) -> bool {
        self.backend
            .workspace
            .as_ref()
            .is_some_and(|workspace| self.context.compacting.contains(&workspace.entity_id()))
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
