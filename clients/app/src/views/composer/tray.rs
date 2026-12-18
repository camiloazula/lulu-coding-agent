//! The tray (`app.md` §7): inside the composer's box under the text and a
//! `line` rule, the facts of the TUI's status row on the left — the mode as
//! its icon and word in its token, the provider and the model with a rule
//! between, the reasoning behind its brain icon, the profile — and on the
//! right the meter with its figure. Every fact is live
//! (`Facts`) and a press opens its popover
//! (§9.12). The provider and the model are capped ([`PROVIDER_WIDEST`],
//! [`MODEL_WIDEST`]) and cut with an ellipsis, so at the default size a long id does
//! not push the reasoning or the profile out of the row. The transient words (`press esc
//! again to clear`, `enter queues while the turn runs`) take the left side
//! for the moment they apply.
//!
//! What a choice in a fact's popover changes is here too: the mode, the
//! profile, the effort, thinking and the model, each taken by the session
//! and saved as the default.

use agent::config::Profile;
use agent::op_loop::RebuildError;
use agent::{AgentOp, SessionSettingError};
use capability_permission::{Mode, PermissionConfigExt as _};
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, TestSupportExt as _, Window,
};

use super::{FactBounds, TrayFact};
use crate::bridge::ChangeError;
use crate::icons::{self, Chrome, Glyph, PageIcon};
use crate::nav_sections::NavSection;
use crate::session_data::facts::Facts;
use crate::theme::{tokens, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// The centre column under this width drops the profile from the tray, and
/// under [`NARROW`] shortens the model to its short name (§7).
const COMPACT: f32 = 760.;
const NARROW: f32 = 620.;

/// The widest the tray draws the model's fact, its chevron included (§7): a
/// longer id is cut with an ellipsis, and the fact's tooltip holds it whole.
/// Some thirty characters of 13 px `Ui` text, a `vendor/model-size` id whole;
/// with the provider at its widest, the mode, the reasoning and the profile,
/// the facts fit the composer at the 760 px measure.
const MODEL_WIDEST: f32 = 220.;
/// The widest the tray draws the provider's fact, the alert and the chevron
/// included: some eighteen characters, a provider's name whole.
const PROVIDER_WIDEST: f32 = 140.;
/// How much faster the model gives way than the provider, as flex shrink
/// weights (scaled by width), in a row still too narrow for both at their
/// widest; every other fact keeps its width.
const MODEL_GIVES: f32 = 4.;
/// A fact's padding on each side.
const FACT_PAD: f32 = 6.;
/// The gap between a name and the icons after it.
const NAME_GAP: f32 = 4.;
/// What a name keeps when its fact has given way all it can: the ellipsis and
/// a letter.
const NAME_LEAST: f32 = 18.;

/// Words the tray shows for a moment, and which saying they are.
#[derive(Default)]
pub(in crate::views) struct TrayWords {
    /// The words, and the saying they are.
    say: Option<(String, u64)>,
    /// How many sayings there were.
    said: u64,
}

impl TrayWords {
    /// The words the tray shows now.
    pub(in crate::views) fn words(&self) -> Option<&str> {
        self.say.as_ref().map(|(words, _)| words.as_str())
    }

    /// Show `words`; which saying they are.
    pub(in crate::views) fn say(&mut self, words: String) -> u64 {
        self.said += 1;
        let at = self.said;
        self.say = Some((words, at));
        at
    }

    /// The saying `at` is over: its words go, unless another replaced them.
    /// Whether they went.
    pub(in crate::views) fn unsay(&mut self, at: u64) -> bool {
        if self.say.as_ref().is_some_and(|(_, said)| *said == at) {
            self.say = None;
            return true;
        }
        false
    }
}

impl SessionView {
    // -- what a choice does ---------------------------------------------

    /// The permission mode: this session takes it at once, and it is saved as
    /// the default, so a new session starts in it. A choice that works says
    /// nothing: the tray's fact moving is the answer.
    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        self.change_setting(capability_permission::MODE_SETTING, mode.as_str(), cx);
        self.save_default(move |cfg| cfg.set_permission_mode(mode.as_str()), cx);
    }

    /// The profile: this session takes it, and it is saved as the default.
    pub fn set_profile(&mut self, profile: Profile, cx: &mut Context<Self>) {
        self.change_setting(agent::PROFILE_SETTING, profile.as_str(), cx);
        self.save_default(move |cfg| cfg.set_profile(profile), cx);
    }

    /// The effort for the model's provider: this session takes it, and it is
    /// saved as that provider's default.
    pub(super) fn set_effort(&mut self, level: String, cx: &mut Context<Self>) {
        let Some(provider) = self.facts.model_ref().map(|model| model.provider.clone()) else {
            return;
        };
        self.change_setting(agent::EFFORT_SETTING, &level, cx);
        self.save_default(move |cfg| cfg.set_effort(&provider, &level), cx);
    }

    /// Thinking `on` or `off` for the model's provider: this session takes
    /// it, and it is saved as that provider's default.
    pub(super) fn set_thinking(&mut self, state: String, cx: &mut Context<Self>) {
        let Some(provider) = self.facts.model_ref().map(|model| model.provider.clone()) else {
            return;
        };
        self.change_setting(agent::THINKING_SETTING, &state, cx);
        self.save_default(move |cfg| cfg.set_thinking(&provider, &state), cx);
    }

    /// Change the session's live setting `name` to `value`: the tray shows it
    /// at once, and the agent applies it from the next request (the next tool
    /// call for the mode), mid-turn included. A refusal puts the old value
    /// back and says why.
    fn change_setting(&mut self, name: &'static str, value: &str, cx: &mut Context<Self>) {
        let previous = self.facts.chosen_value(name);
        self.facts.setting_changed(name, value);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let session = self.session(&link, cx);
        let op_tx = link.op_tx.clone();
        let value = value.to_string();
        cx.spawn(async move |this, cx| {
            let outcome: Result<String, ChangeError<SessionSettingError>> = async {
                let session_id = session.await.map_err(ChangeError::Session)?;
                link.bridge
                    .run(async move {
                        let (reply, answer) = tokio::sync::oneshot::channel();
                        op_tx
                            .send(AgentOp::SetSessionSetting {
                                session_id,
                                name: name.to_string(),
                                value,
                                reply,
                            })
                            .await
                            .map_err(|_| ChangeError::NotRunning)?;
                        answer
                            .await
                            .map_err(|_| ChangeError::NoAnswer)?
                            .map_err(ChangeError::Op)
                    })
                    .await
                    .map_err(ChangeError::Bridge)?
            }
            .await;
            let _ = this.update(cx, |session_view, cx| match outcome {
                Ok(canonical) => {
                    session_view.facts.setting_changed(name, &canonical);
                    cx.notify();
                }
                Err(why) => session_view.setting_refused(name, previous, why.to_string(), cx),
            });
        })
        .detach();
    }

    fn setting_refused(
        &mut self,
        name: &str,
        previous: Option<String>,
        why: String,
        cx: &mut Context<Self>,
    ) {
        self.facts.restore_value(name, previous);
        self.say(format!("{why}; the setting is unchanged."), cx);
    }

    /// Make a change the default: the user's config file is written (off this
    /// thread) and every running agent is handed the new config, each its own
    /// folder's (`Saver::config_in`), so a new session in any of them starts
    /// with it. A session that chose its own value keeps it.
    pub(in crate::views) fn save_default(
        &mut self,
        change: impl Fn(&mut agent::Config) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link.clone() else {
            self.facts.change_config(|cfg| change(cfg));
            return;
        };
        let started_in = link.saver.change(change);
        let config = link
            .saver
            .agent(&link.op_tx)
            .map_or(started_in, |own| link.saver.config_in(&own.folder));
        self.facts.set_config(config.clone());
        let others: Vec<_> = link
            .saver
            .other_agents(&link.op_tx)
            .into_iter()
            .map(|other| {
                let cfg = link.saver.config_in(&other.folder);
                (other, cfg)
            })
            .collect();
        let op_tx = link.op_tx.clone();
        let session_id = self.current.clone().unwrap_or_default();
        let saver = link.saver.clone();
        let written = link.bridge.run(async move {
            let _ = op_tx
                .send(AgentOp::RefreshConfig {
                    cfg: config,
                    session_id,
                })
                .await;
            for (other, cfg) in others {
                let _ = other
                    .op_tx
                    .send(AgentOp::RefreshConfig {
                        cfg,
                        session_id: other.session,
                    })
                    .await;
            }
            tokio::task::spawn_blocking(move || saver.flush())
                .await
                .map_err(crate::settings::SaveError::from)?
                .map_err(crate::settings::SaveError::from)
        });
        cx.spawn(async move |this, cx| {
            let outcome = written.await;
            let failure = match outcome {
                Ok(Ok(())) => return,
                Ok(Err(why)) => why.to_string(),
                Err(failed) => failed.to_string(),
            };
            let _ = this.update(cx, |session_view, cx| {
                session_view.say(format!("Could not save the default: {failure}"), cx);
            });
        })
        .detach();
    }

    /// Swap the agent to `model` (the next request is made against it) and
    /// make it the default, so a new session starts on it. The tray follows
    /// when the agent confirms.
    pub fn set_model(&mut self, model: agent::ModelRef, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.facts.set_model(model.clone());
            self.facts
                .change_config(|cfg| cfg.model = Some(model.clone()));
            cx.notify();
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let config = link.saver.config();
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run({
            let model = model.clone();
            async move {
                let (reply, answer) = tokio::sync::oneshot::channel();
                op_tx
                    .send(AgentOp::SetModel {
                        model,
                        cfg: Some(config),
                        session_id,
                        reply,
                    })
                    .await
                    .map_err(|_| ChangeError::NotRunning)?;
                answer
                    .await
                    .map_err(|_| ChangeError::NoAnswer)?
                    .map_err(ChangeError::<RebuildError>::Op)
            }
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked.await;
            let _ = this.update(cx, |session_view, cx| match outcome {
                Ok(Ok(resolved)) => {
                    let adopted = resolved.unwrap_or(model);
                    session_view.facts.set_model(adopted.clone());
                    session_view.check_provider(cx);
                    session_view.save_default(move |cfg| cfg.model = Some(adopted.clone()), cx);
                    cx.notify();
                }
                Ok(Err(why)) => session_view.say(format!("Model change: {why}"), cx),
                Err(failed) => session_view.say(format!("Model change: {failed}"), cx),
            });
        })
        .detach();
    }
}

/// The narrowest a name's fact gives way to, with `marks` icons after the
/// name (the chevron, and the alert of a provider that does not work): the
/// icons stay whole, after the ellipsis and a letter.
fn least(marks: u8) -> f32 {
    2. * FACT_PAD + NAME_LEAST + f32::from(marks) * (NAME_GAP + icons::SIZE)
}

pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> impl IntoElement {
    let tokens = *tokens(cx);
    let facts = &session_view.facts;
    // The centre column: the window less the sidebar and a pane beside it.
    let centre = session_view.column_width(window.viewport_size().width.as_f32());
    let open = session_view.composer.open_kind();

    let left: AnyElement = match session_view.composer.transient(session_view, cx) {
        Some(words) => div()
            .id("transient")
            .test_support()
            .px(px(6.))
            .text_color(tokens.muted)
            .child(words)
            .into_any_element(),
        None => facts_row(session_view, &tokens, centre, open, cx),
    };

    let near_full = facts.near_full();
    // The pill: the ring and the percent. A press opens its card
    // (`views::composer::meter`), which hangs from where it was drawn.
    let bounds = session_view.composer.fact_bounds.clone();
    let meter = h_flex()
        .id("meter")
        .test_support()
        .relative()
        .flex_none()
        .gap(px(6.))
        .px(px(6.))
        .py(px(3.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|style| style.bg(tokens.raised))
        .when(session_view.meter_card_open(), |meter| {
            meter.bg(tokens.raised)
        })
        .on_click(
            cx.listener(|session_view, _, window, cx| session_view.toggle_meter_card(window, cx)),
        )
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert("meter", drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(icons::meter(&tokens, facts.fraction(), near_full))
        .when_some(facts.percent(), |meter, percent| {
            meter.child(
                div()
                    .text_color(if near_full { tokens.warn } else { tokens.muted })
                    .child(format!("{percent}%")),
            )
        });

    h_flex()
        .id("tray")
        .test_support()
        .h(px(34.))
        .px(px(8.))
        .gap(px(8.))
        .slot(TextRole::Ui, &tokens)
        .child(h_flex().flex_1().min_w_0().overflow_hidden().child(left))
        .child(meter)
}

/// The facts on the left, each a button that opens its popover: the mode,
/// then the provider and the model with a rule between them, each with the
/// chevron of a menu, then the reasoning behind its brain icon and the
/// profile. A provider that does not work is `err` with the alert icon, and
/// its tooltip says why; otherwise its tooltip is its name, and the model's
/// its whole id, which the fact may cut. Only the model and the provider
/// give way in a row too narrow for every fact.
fn facts_row(
    session_view: &SessionView,
    tokens: &Tokens,
    centre: f32,
    open: Option<TrayFact>,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let facts = &session_view.facts;
    let bounds = session_view.composer.fact_bounds.clone();
    let row = FactRow {
        open,
        bounds: &bounds,
        tokens,
    };
    let mut items: Vec<AnyElement> = vec![mode_fact(facts, &row, cx)];
    items.extend(provider_facts(facts, &row, cx));
    items.push(model_fact(facts, centre, &row, cx));
    let reasoning = facts.reasoning_brief();
    if !reasoning.is_empty() {
        items.push(reasoning_fact(facts, reasoning, &row, cx));
    }
    if centre >= COMPACT {
        items.push(profile_fact(facts, &row, cx));
    }
    // `min_w_0`, so the row is held to the tray's left side and the model and
    // the provider give way inside it, not the facts after them.
    h_flex()
        .min_w_0()
        .gap(px(4.))
        .items_center()
        .children(items)
        .into_any_element()
}

/// What every fact of the row is drawn with: the popover open, where the
/// facts are drawn, and the tokens.
struct FactRow<'a> {
    open: Option<TrayFact>,
    bounds: &'a FactBounds,
    tokens: &'a Tokens,
}

impl FactRow<'_> {
    /// One fact of the row as a button (`fact`).
    fn fact(
        &self,
        id: &'static str,
        which: TrayFact,
        cx: &mut Context<SessionView>,
    ) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement {
        fact(id, which, self.open, self.bounds, self.tokens, cx)
    }
}

/// The chevron of a fact that opens a menu.
fn chevron(tokens: &Tokens) -> AnyElement {
    Glyph::Unfolded.icon(tokens).into_any_element()
}

/// The mode, in its colour and behind its icon.
fn mode_fact(facts: &Facts, row: &FactRow, cx: &mut Context<SessionView>) -> AnyElement {
    let tokens = row.tokens;
    let mode = facts.mode();
    let mode_glyph = Glyph::Mode(mode);
    let mode_colour = mode_glyph.paint(tokens);
    row.fact("fact-mode", TrayFact::Mode, cx)
        .text_color(mode_colour)
        .gap(px(5.))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Cycle mode").build(window, cx)
        })
        .child(mode_glyph.icon(tokens))
        .child(mode.title())
        .into_any_element()
}

/// The provider and the rule after it; with no provider, none, and no place
/// for its menu to hang from.
fn provider_facts(facts: &Facts, row: &FactRow, cx: &mut Context<SessionView>) -> Vec<AnyElement> {
    let tokens = row.tokens;
    let Some(provider) = facts.provider().cloned() else {
        row.bounds.borrow_mut().remove("fact-provider");
        return Vec::new();
    };
    let problem = facts
        .provider_problem(&provider)
        .map(|problem| problem.summary);
    let failing = problem.is_some();
    let name = provider.as_str().to_string();
    // Why it does not work, else its name whole.
    let tip = problem.unwrap_or_else(|| name.clone());
    let fact = row
        .fact("fact-provider", TrayFact::Provider, cx)
        .flex_shrink(1.)
        .min_w(px(least(if failing { 2 } else { 1 })))
        .max_w(px(PROVIDER_WIDEST))
        .gap(px(NAME_GAP))
        .text_color(if failing { tokens.err } else { tokens.text })
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(div().min_w_0().truncate().child(name))
        .when(failing, |element| {
            element.child(
                div()
                    .id("fact-provider-alert")
                    .test_support()
                    .flex()
                    .flex_none()
                    .child(Glyph::Faulty.icon(tokens)),
            )
        })
        .child(chevron(tokens))
        .into_any_element();
    let divider = div()
        .id("fact-divider")
        .test_support()
        .flex_none()
        .w(px(1.))
        .h(px(16.))
        .mx(px(2.))
        .bg(tokens.hint)
        .into_any_element();
    vec![fact, divider]
}

/// The model, by its short name in a narrow column, and whole in its
/// tooltip.
fn model_fact(
    facts: &Facts,
    centre: f32,
    row: &FactRow,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let whole_model = facts.model();
    let model = if centre < NARROW {
        agent::present::short_model_name(&whole_model).to_string()
    } else {
        whole_model.clone()
    };
    row.fact("fact-model", TrayFact::Model, cx)
        .flex_shrink(MODEL_GIVES)
        .min_w(px(least(1)))
        .max_w(px(MODEL_WIDEST))
        .gap(px(NAME_GAP))
        .text_color(row.tokens.text)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(whole_model.clone()).build(window, cx)
        })
        .child(div().min_w_0().truncate().child(model))
        .child(chevron(row.tokens))
        .into_any_element()
}

/// Before the tray is drawn in a column `centre` wide: a fact it will not
/// draw has no place for a menu to hang from. Only the facts' row draws
/// the facts, so nothing is taken out while words stand in its place.
pub(super) fn forget_undrawn_facts(session_view: &SessionView, centre: f32, cx: &gpui_kit::App) {
    if session_view.composer.transient(session_view, cx).is_some() {
        return;
    }
    let bounds = &session_view.composer.fact_bounds;
    if session_view.facts.reasoning_brief().is_empty() {
        bounds.borrow_mut().remove("fact-reasoning");
    }
    if centre < COMPACT {
        bounds.borrow_mut().remove("fact-profile");
    }
}

/// The reasoning behind its brain icon, its sentence in its tooltip.
fn reasoning_fact(
    facts: &Facts,
    reasoning: String,
    row: &FactRow,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let tokens = row.tokens;
    let sentence = facts.reasoning();
    row.fact("fact-reasoning", TrayFact::Effort, cx)
        .gap(px(5.))
        .text_color(tokens.muted)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(sentence.clone()).build(window, cx)
        })
        .child(Chrome::Effort.painted(tokens.muted))
        .child(reasoning)
        .into_any_element()
}

/// The profile, behind the Profiles section's icon, and what it reads as
/// its tooltip.
fn profile_fact(facts: &Facts, row: &FactRow, cx: &mut Context<SessionView>) -> AnyElement {
    let tokens = row.tokens;
    let profile = facts.profile();
    let profile_tip = format!(
        "Profile{}{}",
        agent::present::FACT_SEPARATOR,
        agent::choices::profile_reads(profile)
    );
    row.fact("fact-profile", TrayFact::Profile, cx)
        .gap(px(5.))
        .text_color(tokens.muted)
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(profile_tip.clone()).build(window, cx)
        })
        .child(PageIcon::Settings(NavSection::Profiles).painted(tokens.muted))
        .child(profile.title())
        .into_any_element()
}

/// One fact as a button: `raised` while its popover is open or the pointer
/// is over it, as wide as what it holds (`flex_none`: a fact that gives way
/// says so). Where it is drawn is kept in `bounds`, for a menu to hang
/// from it. A press that closed its own menu does not open it again.
fn fact(
    id: &'static str,
    which: TrayFact,
    open: Option<TrayFact>,
    bounds: &FactBounds,
    tokens: &Tokens,
    cx: &mut Context<SessionView>,
) -> impl StatefulInteractiveElement + ParentElement + Styled + IntoElement {
    let pressed = open == Some(which);
    let raised = tokens.raised;
    let bounds = bounds.clone();
    h_flex()
        .id(id)
        .test_support()
        .relative()
        .flex_none()
        .px(px(FACT_PAD))
        .py(px(3.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |style| style.bg(raised))
        .when(pressed, |element| element.bg(tokens.raised))
        .on_click(cx.listener(move |session_view, _, window, cx| {
            if session_view.composer.shut_by_press.take() == Some(which) {
                return;
            }
            session_view.open_popover(which, window, cx);
        }))
        .child(
            gpui_kit::canvas(
                move |drawn, _, _| {
                    bounds.borrow_mut().insert(id, drawn);
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
}

#[cfg(test)]
mod tests {
    use super::{least, MODEL_WIDEST, NAME_LEAST, PROVIDER_WIDEST};
    use crate::icons;

    /// A fact that gives way all it can keeps its icons whole, after the
    /// ellipsis and a letter, and is still narrower than its cap, so the cap
    /// is what a long name meets first.
    #[test]
    fn a_name_gives_way_down_to_its_icons_and_a_letter() {
        assert_eq!(least(1), 12. + NAME_LEAST + 4. + icons::SIZE);
        assert_eq!(least(2) - least(1), 4. + icons::SIZE, "the alert's room");
        assert!(least(1) < MODEL_WIDEST);
        assert!(least(2) < PROVIDER_WIDEST, "a failing provider too");
    }
}
