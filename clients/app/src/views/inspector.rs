//! The context inspector (`app.md` §9.19): the meter's popover, 460 px on
//! the right of the composer in the shared popover shell. A stacked bar of
//! what the next request carries with a legend, what compacting now would
//! fold and free and when autocompaction fires, and three ways on: Compact
//! now, Shed old tool output, Engine and limits…. What it says is
//! `inspector::Inspector`, built from the report `/context` lists; this
//! draws it, asks the agent for it and carries out the buttons.

use std::future::Future;

use agent::model_facts::ModelFacts;
use agent::{AgentOp, ContextBreakdown, StatusRow};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use super::popover::{shell, Side};
use super::{Link, Workspace};
use crate::inspector::{Inspector, Part};
use crate::theme::{mono, tokens, Tokens};

/// The popover's width (§9.19).
const WIDTH: f32 = 460.;
/// The bar's height.
const BAR: f32 = 14.;
/// The most the body shows before it scrolls: the legend, the paragraph and
/// the limits.
const BODY_HEIGHT: f32 = 380.;

/// What the popover holds while it is open.
pub(super) struct Open {
    focus: FocusHandle,
    state: State,
    /// `/model`'s read-only rows of the model in use, under Engine and
    /// limits…
    limits: Vec<StatusRow>,
    show_limits: bool,
    working: Option<Working>,
    said: Option<Said>,
}

enum State {
    Reading,
    Ready(Inspector),
    Failed(String),
}

/// A button's work, in flight.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Working {
    Compacting,
    Shedding,
}

/// What the last button did, in a line under the paragraph.
struct Said {
    words: String,
    failing: bool,
}

/// Send the op `make` builds with a reply channel, and wait for the reply.
fn ask<T: Send + 'static>(
    link: &Link,
    make: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> AgentOp + Send + 'static,
) -> impl Future<Output = Result<T, String>> + Send + 'static {
    let op_tx = link.op_tx.clone();
    let asked = link.bridge.run(async move {
        let (reply, answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(make(reply))
            .await
            .map_err(|_| "the agent stopped".to_string())?;
        answer
            .await
            .map_err(|_| "the agent dropped the reply".to_string())
    });
    async move { asked.await.map_err(|failed| failed.to_string())? }
}

impl Workspace {
    /// What the inspector shows, once the agent's report arrived.
    #[must_use]
    pub fn inspector_shown(&self) -> Option<&Inspector> {
        match &self.inspector.as_ref()?.state {
            State::Ready(ready) => Some(ready),
            State::Reading | State::Failed(_) => None,
        }
    }

    /// Whether the inspector is open.
    #[must_use]
    pub fn inspector_open(&self) -> bool {
        self.inspector.is_some()
    }

    /// A press on the meter: open the inspector, or close it if it is open.
    pub(super) fn toggle_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspector.is_some() {
            self.close_inspector(window, cx);
        } else {
            self.open_inspector(window, cx);
        }
    }

    /// Open the inspector over the composer (the meter, `/context`); it has
    /// the keyboard, and reads the report again from the agent.
    pub fn open_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover(window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.inspector = Some(Open {
            focus,
            state: State::Reading,
            limits: self.limits_rows(),
            show_limits: false,
            working: None,
            said: None,
        });
        self.fetch_context_report(cx);
        cx.notify();
    }

    /// Take the inspector away and give the composer the keyboard back.
    pub(super) fn close_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspector.take().is_some() {
            self.composer
                .editor
                .update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }
    }

    /// Take it away when the text already has the keyboard.
    pub(super) fn close_inspector_keeping_focus(&mut self, cx: &mut Context<Self>) {
        if self.inspector.take().is_some() {
            cx.notify();
        }
    }

    /// `/model`'s read-only rows of the model in use: the engine, each limit
    /// with its source, what a request may take.
    fn limits_rows(&self) -> Vec<StatusRow> {
        self.facts.model_ref().map_or_else(Vec::new, |model| {
            agent::present::model_fact_rows(&ModelFacts::for_model(model, self.facts.config()))
        })
    }

    /// Ask the agent for the report `/context` lists. A window with no agent
    /// is handed one (`show_context_report`).
    pub(super) fn fetch_context_report(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let asked = ask(&link, move |reply| AgentOp::ContextReport {
            session_id,
            reply,
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked.await;
            let _ = this.update(cx, |ws, cx| match outcome {
                Ok(report) => ws.show_context_report(&report, cx),
                Err(why) => ws.context_failed(why, cx),
            });
        })
        .detach();
    }

    /// The agent's report arrived: the meter follows it, and the inspector,
    /// if it is open, shows it.
    pub fn show_context_report(&mut self, report: &ContextBreakdown, cx: &mut Context<Self>) {
        self.facts
            .context_usage(report.used_tokens, report.window_tokens);
        if let Some(open) = self.inspector.as_mut() {
            open.state = State::Ready(Inspector::of(report));
        }
        cx.notify();
    }

    fn context_failed(&mut self, why: String, cx: &mut Context<Self>) {
        if let Some(open) = self.inspector.as_mut() {
            open.state = State::Failed(format!("Context report {why}."));
        }
        cx.notify();
    }

    /// Compact now: the same op as `/compact`. The conversation saved under
    /// the session is summarised in the store; the transcript gets its
    /// `Compacted` notice from the agent's event.
    pub fn compact_now(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.say_result("Compacting is not available here".to_string(), true, cx);
            return;
        };
        if self
            .inspector
            .as_ref()
            .is_some_and(|open| open.working.is_some())
        {
            return;
        }
        self.begin_work(Working::Compacting, cx);
        let session_id = self.current.clone().unwrap_or_default();
        let asked = ask(&link, move |reply| AgentOp::Compact { session_id, reply });
        cx.spawn(async move |this, cx| {
            let outcome = asked.await;
            let _ = this.update(cx, |ws, cx| {
                ws.end_work(cx);
                match outcome {
                    Ok(Ok((before, after))) if before == after => {
                        ws.say_result("Nothing to compact yet".to_string(), false, cx);
                    }
                    Ok(Ok((before, after))) => {
                        ws.say_result(agent::present::compacted(before, after), false, cx);
                    }
                    Ok(Err(why)) | Err(why) => ws.say_result(sentence(&why), true, cx),
                }
                ws.fetch_context_report(cx);
            });
        })
        .detach();
    }

    /// Shed old tool output: every tool result of the saved conversation but
    /// the latest few becomes a stub, as the request cycle does on a
    /// request over the threshold, and the conversation is saved back.
    pub fn shed_old_output(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            self.say_result("Shedding is not available here".to_string(), true, cx);
            return;
        };
        if self
            .inspector
            .as_ref()
            .is_some_and(|open| open.working.is_some())
        {
            return;
        }
        self.begin_work(Working::Shedding, cx);
        let session_id = self.current.clone().unwrap_or_default();
        let asked = ask(&link, move |reply| AgentOp::ShedToolOutput {
            session_id,
            reply,
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked.await;
            let _ = this.update(cx, |ws, cx| {
                ws.end_work(cx);
                match outcome {
                    Ok(Ok(shed)) if shed.sheddable == 0 => {
                        ws.say_result("No old tool output was left to shed".to_string(), false, cx);
                    }
                    Ok(Ok(shed)) => ws.say_result(
                        format!(
                            "Shed {} older {}, about {} freed",
                            shed.sheddable,
                            if shed.sheddable == 1 {
                                "result"
                            } else {
                                "results"
                            },
                            agent::present::tokens(shed.freed_tokens as u64)
                        ),
                        false,
                        cx,
                    ),
                    Ok(Err(why)) | Err(why) => ws.say_result(sentence(&why), true, cx),
                }
                ws.fetch_context_report(cx);
            });
        })
        .detach();
    }

    fn begin_work(&mut self, work: Working, cx: &mut Context<Self>) {
        let waits = self.conversation.running();
        if let Some(open) = self.inspector.as_mut() {
            open.working = Some(work);
            open.said = waits.then(|| Said {
                words: "Waits for the turn to end, then runs".to_string(),
                failing: false,
            });
        }
        cx.notify();
    }

    fn end_work(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = self.inspector.as_mut() {
            open.working = None;
        }
        cx.notify();
    }

    /// Say how a button went: in the inspector, or, with it closed (`/compact`
    /// typed), as a notice above the conversation.
    fn say_result(&mut self, words: String, failing: bool, cx: &mut Context<Self>) {
        match self.inspector.as_mut() {
            Some(open) => open.said = Some(Said { words, failing }),
            None if failing => self.notice(words, cx),
            None => {}
        }
        cx.notify();
    }

    /// A key while the inspector has the keyboard: `esc` closes it, `enter`
    /// is its primary button.
    pub(super) fn inspector_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event.keystroke.key.as_str() {
            "escape" => self.close_inspector(window, cx),
            "enter" => {
                let can = self.inspector.as_ref().is_some_and(
                    |open| matches!(&open.state, State::Ready(ready) if ready.remedies.can_compact),
                );
                if can {
                    self.compact_now(cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toggle_limits(&mut self, cx: &mut Context<Self>) {
        let limits = self.limits_rows();
        if let Some(open) = self.inspector.as_mut() {
            open.show_limits = !open.show_limits;
            open.limits = limits;
        }
        cx.notify();
    }
}

/// A reason as a sentence: capitalised, ending in a full stop.
fn sentence(why: &str) -> String {
    agent::present::sentence(why)
}

/// The inspector over the composer, if it is open.
pub(super) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    let open = ws.inspector.as_ref()?;
    let t = *tokens(cx);
    let ready = match &open.state {
        State::Ready(ready) => Some(ready),
        State::Reading | State::Failed(_) => None,
    };
    let title = h_flex()
        .id("inspector-title")
        .test_support()
        .px(px(14.))
        .py(px(10.))
        .gap(px(10.))
        .items_baseline()
        .border_b_1()
        .border_color(t.line)
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Context"))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(t.hint)
                .child(ready.map_or_else(
                    || "the next request".to_string(),
                    |ready| ready.subtitle.clone(),
                )),
        )
        .when_some(
            ready.and_then(|ready| ready.status.clone()),
            |row, status| {
                let warn = ready.is_some_and(|ready| ready.warn);
                row.child(
                    div()
                        .id("inspector-status")
                        .test_support()
                        .flex_none()
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if warn { t.warn } else { t.muted })
                        .child(status),
                )
            },
        );

    let body = v_flex()
        .id("inspector-body")
        .test_support()
        .px(px(14.))
        .pt(px(12.))
        .pb(px(8.))
        .max_h(px(BODY_HEIGHT))
        .overflow_y_scroll()
        .child(match &open.state {
            State::Reading => note("reading the context…", &t).into_any_element(),
            State::Failed(why) => div()
                .text_color(t.err)
                .child(why.clone())
                .into_any_element(),
            State::Ready(ready) => ready_body(ready, open, &t, cx).into_any_element(),
        });

    Some(
        shell("inspector", WIDTH, Side::Right, &t)
            .test_support()
            .key_context("Inspector")
            .track_focus(&open.focus)
            .on_key_down(cx.listener(|ws, event: &KeyDownEvent, window, cx| {
                ws.inspector_key(event, window, cx);
            }))
            .child(title)
            .child(body)
            .child(foot(ready, open, &t, cx))
            .into_any_element(),
    )
}

fn note(words: &'static str, t: &Tokens) -> impl IntoElement {
    div().py(px(6.)).text_color(t.muted).child(words)
}

/// The bar, the legend, the paragraph, the last button's words and, when
/// asked for, the engine and limits.
fn ready_body(
    ready: &Inspector,
    open: &Open,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let shares = ready.shares();
    let bar = h_flex()
        .id("inspector-bar")
        .test_support()
        .h(px(BAR))
        .w_full()
        .rounded(px(3.))
        .overflow_hidden()
        .bg(t.line)
        // The reply room is the track's own colour, drawn as the empty part
        // of the bar it is held in.
        .children(
            ready
                .segments
                .iter()
                .zip(shares)
                .enumerate()
                .filter(|(_, (segment, share))| segment.part != Part::Reply && *share > 0.)
                .map(|(at, (segment, share))| {
                    fill(
                        div()
                            .id(SharedString::from(format!("inspector-bar-{at}")))
                            .test_support()
                            .h_full()
                            .w(relative(share)),
                        segment.part,
                        t,
                    )
                }),
        );
    let legend = v_flex()
        .id("inspector-legend")
        .test_support()
        .gap(px(6.))
        .mt(px(12.))
        .text_size(px(12.5))
        .children(ready.segments.iter().enumerate().map(|(at, segment)| {
            h_flex()
                .id(SharedString::from(format!("inspector-row-{at}")))
                .test_support()
                .gap(px(10.))
                .child(swatch(segment.part, t))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.))
                        .child(div().child(segment.label.clone()))
                        .children(
                            segment
                                .note
                                .as_ref()
                                .map(|note| div().text_color(t.hint).child(format!("· {note}"))),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .font_family(mono(cx))
                        .text_size(px(12.))
                        .text_color(t.hint)
                        .child(segment.figure()),
                )
        }));
    v_flex()
        .child(bar)
        .child(legend)
        .child(
            div()
                .id("inspector-paragraph")
                .test_support()
                .mt(px(12.))
                .text_size(px(12.))
                .text_color(t.hint)
                .child(ready.paragraph.clone()),
        )
        .children(open.said.as_ref().map(|said| {
            div()
                .id("inspector-said")
                .test_support()
                .mt(px(8.))
                .text_size(px(12.))
                .text_color(if said.failing { t.err } else { t.muted })
                .child(said.words.clone())
        }))
        .when(open.show_limits, |body| body.child(limits(open, t, cx)))
}

/// Engine and limits: `/model`'s read-only rows.
fn limits(open: &Open, t: &Tokens, cx: &mut Context<Workspace>) -> impl IntoElement {
    v_flex()
        .id("inspector-limits")
        .test_support()
        .mt(px(12.))
        .pt(px(10.))
        .gap(px(4.))
        .border_t_1()
        .border_color(t.line)
        .text_size(px(12.))
        .child(
            div()
                .pb(px(2.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.hint)
                .child("Engine and limits"),
        )
        .children(if open.limits.is_empty() {
            vec![div()
                .text_color(t.muted)
                .child("no model yet: choose one on the Model popover")
                .into_any_element()]
        } else {
            open.limits
                .iter()
                .map(|row| {
                    h_flex()
                        .gap(px(10.))
                        .items_baseline()
                        .child(
                            div()
                                .w(px(120.))
                                .flex_none()
                                .text_color(t.muted)
                                .child(row.field.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono(cx))
                                .text_color(t.text)
                                .child(row.value.clone()),
                        )
                        .into_any_element()
                })
                .collect()
        })
}

/// The buttons: Compact now (primary), Shed old tool output, and the link.
fn foot(
    ready: Option<&Inspector>,
    open: &Open,
    t: &Tokens,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let working = open.working;
    let can_compact = ready.is_some_and(|ready| ready.remedies.can_compact) && working.is_none();
    let can_shed = ready.is_some_and(|ready| ready.remedies.can_shed) && working.is_none();
    let shed_words = ready.map_or_else(String::new, |ready| ready.remedies.shed_words.clone());
    h_flex()
        .id("inspector-foot")
        .test_support()
        .px(px(14.))
        .py(px(10.))
        .gap(px(8.))
        .border_t_1()
        .border_color(t.line)
        .child(
            Button::new("inspector-compact")
                .primary()
                .small()
                .label(if working == Some(Working::Compacting) {
                    "Compacting…"
                } else {
                    "Compact now"
                })
                .disabled(!can_compact)
                .on_click(cx.listener(|ws, _, _, cx| ws.compact_now(cx))),
        )
        .child(
            Button::new("inspector-shed")
                .small()
                .label(if working == Some(Working::Shedding) {
                    "Shedding…"
                } else {
                    "Shed old tool output"
                })
                .tooltip(shed_words)
                .disabled(!can_shed)
                .on_click(cx.listener(|ws, _, _, cx| ws.shed_old_output(cx))),
        )
        .child(div().flex_1())
        .child(
            div()
                .id("inspector-limits-link")
                .test_support()
                .text_size(px(12.))
                .text_color(if open.show_limits { t.text } else { t.hint })
                .cursor_pointer()
                .hover(|style| style.text_color(t.text))
                .on_click(cx.listener(|ws, _, _, cx| ws.toggle_limits(cx)))
                .child("Engine and limits…"),
        )
}

/// Paint `element` in a part's colour, in the bar and in its swatch (§4: the
/// segments reuse the typed text's colours).
fn fill<E: gpui_kit::Styled>(element: E, part: Part, t: &Tokens) -> E {
    element.bg(match part {
        Part::Prompt => t.muted,
        Part::Workspace => t.chip_image,
        Part::ToolOutput => t.chip_paste,
        Part::Conversation => t.tag_path,
        Part::Reply => t.line,
    })
}

/// The legend's swatch: filled, except the reply room, which is an outline.
fn swatch(part: Part, t: &Tokens) -> impl IntoElement {
    let swatch = div().flex_none().size(px(10.)).rounded(px(2.));
    if part == Part::Reply {
        swatch.border_1().border_color(t.line)
    } else {
        fill(swatch, part, t)
    }
}
