//! Main run loop: combines the keyboard reader thread, agent events,
//! and a periodic tick into a single `tokio::select!`. Each iteration
//! ends with a scrollback flush + redraw.

use std::io;
use std::ops::ControlFlow;
use std::time::Instant;

use agent::model::Message;
use agent::{AgentEvent, AgentOp};
use anyhow::Result;
use crossterm::event::KeyEvent;
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::App;
use crate::runtime::terminal::{should_repaint_prompt_mark, InlineTerminal};
use crate::scrollback::{pending_lines, print_lines, reflow_now};
use crate::slash::SlashAction;
use crate::tui;

pub(crate) mod agent_events;
mod config_reload;
pub(crate) mod key_action;
pub(crate) mod key_events;
pub(crate) mod pending_reply;
pub(crate) mod senders;
pub(crate) mod submit;
pub(crate) mod viewport;
pub(crate) mod wakes;

use agent_events::{apply_agent_event, settle_agent_gone};
use config_reload::maybe_reload_config;
use key_action::{dispatch_key_action, settle_operation, OperationNotice};
use key_events::press_key;
use pending_reply::{settle_pending_reply, PendingReplyEvent, ReplyLost};
use senders::LoopSenders;
use submit::submit_input;
use viewport::{resize_viewport, schedule_reflow_if_needed};
use wakes::{next_tick, Wake, Wakes};

/// Await a oneshot agent reply without dropping the authoritative receiver.
/// Rebuilds and loads can be deferred behind an in-flight turn or automatic
/// compaction, so a fixed timeout can report failure and then let the agent
/// apply the mutation later, silently diverging UI and agent state. The event
/// loop itself never blocks here (callers spawn this await), and the user can
/// abandon the visible wait with Esc while the receiver remains alive to apply
/// any eventual result.
pub(crate) async fn agent_reply<T>(rx: tokio::sync::oneshot::Receiver<T>) -> Result<T, ReplyLost> {
    rx.await.map_err(|_| ReplyLost)
}

/// The user's typed prompts, chronological, pulled from a loaded session's
/// messages for seeding the input history: the words of each turn as
/// `agent::turn::saved_turn` reads them, never an image or a saved `!cmd` run,
/// and no tool result, assistant or system message. Note a prompt that used
/// `@file` mentions is stored post-expansion, so its recalled form is what was
/// actually sent, not the raw `@` shorthand.
fn session_user_prompts(messages: &[Message]) -> Vec<String> {
    agent::turn::saved_turn::turns(messages)
        .into_iter()
        .filter_map(|turn| {
            let said = turn.said.trim();
            (!said.is_empty()).then(|| said.to_string())
        })
        .collect()
}

pub(crate) fn can_dispatch_queued_turn(app: &App) -> bool {
    !app.turn.is_streaming
        && app.turn.approval_prompt.is_none()
        && app.pending_reply.pending.is_none()
}

/// The TUI's loop: the first frame, then one wake after another until a
/// wake's answer says to stop, or an error.
pub(crate) async fn run_loop(
    terminal: &mut InlineTerminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
) -> Result<()> {
    let (mut wakes, senders) = Wakes::spawn(app, op_tx);

    // Initial draw before any event arrives.
    flush_and_draw(terminal, app)?;

    let mut agent_events_open = true;
    loop {
        let flow = answer_next_wake(
            terminal,
            app,
            &mut wakes,
            &senders,
            event_rx,
            &mut agent_events_open,
        )
        .await?;
        if flow.is_break() {
            return Ok(());
        }
    }
}

/// One turn of the loop: wait for the next wake and run its handler, then
/// what every wake ends with (a queued message sent once the agent is idle,
/// a reflow that is due, the draw). Breaks when the handler or a queued
/// `/quit` says to stop; then nothing after it runs.
async fn answer_next_wake<B>(
    terminal: &mut InlineTerminal<B>,
    app: &mut App,
    wakes: &mut Wakes,
    senders: &LoopSenders,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    agent_events_open: &mut bool,
) -> Result<ControlFlow<()>>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    let tick = next_tick(app, Instant::now());
    let asked_to_trust = app.shows_trust_card();
    let flow = match wakes.next(tick, event_rx, *agent_events_open).await {
        Wake::Key(key) => on_key(terminal, app, senders, key).await?,
        Wake::Paste(pasted) => on_paste(app, pasted),
        Wake::Resize => on_resize(terminal, app, &mut wakes.resizes)?,
        Wake::ShellEnded(ended) => on_shell_end(app, ended, &mut wakes.shell_ends),
        Wake::Notice(result) => on_notice(app, result, &mut wakes.notices),
        Wake::Reply(reply) => on_reply(app, reply, &mut wakes.replies, senders).await,
        Wake::Agent(event) => on_agent_event(app, event, event_rx, agent_events_open).await,
        Wake::Tick => on_tick(app, senders),
        Wake::Closed => ControlFlow::Break(()),
    };
    if flow.is_break() || dispatch_queued(terminal, app, senders).await?.is_break() {
        return Ok(ControlFlow::Break(()));
    }
    reflow_if_due(terminal, app)?;
    flush_and_draw(terminal, app)?;
    // A trust is answered only by a key pressed once its card is on the
    // screen.
    if !asked_to_trust && app.shows_trust_card() {
        wakes.drop_typed_ahead();
    }
    Ok(ControlFlow::Continue(()))
}

/// After a wake, the first message queued behind a turn, once nothing holds
/// it back; a `/quit` among them stops the loop.
async fn dispatch_queued<B>(
    terminal: &mut InlineTerminal<B>,
    app: &mut App,
    senders: &LoopSenders,
) -> Result<ControlFlow<()>>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    // Drain one queued message when the agent has gone idle. The
    // dispatch flips `is_streaming` back on, so subsequent queued
    // messages stay parked until *their* turn (and any tool calls)
    // finish. One pop per loop iteration is enough — the next
    // agent `Done`/`Error` will land here again.
    if can_dispatch_queued_turn(app) {
        if let Some(message) = app.turn.pending_user_msgs.pop_front() {
            match submit_input(app, senders, message.text, message.images).await {
                SlashAction::Continue => {}
                SlashAction::ClearScreen => {
                    terminal.clear_and_anchor_top()?;
                }
                SlashAction::Quit => {
                    senders.op_tx.try_send(AgentOp::Shutdown).ok();
                    return Ok(ControlFlow::Break(()));
                }
            }
        }
    }
    Ok(ControlFlow::Continue(()))
}

/// After a wake, the scrollback rebuilt at the width it now has, when a
/// stream that was resized has ended or a resize's debounce has passed.
fn reflow_if_due<B>(terminal: &mut InlineTerminal<B>, app: &mut App) -> Result<()>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    // Stream-time resize repair: if a resize fired mid-stream we
    // marked the reflow state. Once the agent flips back to idle
    // and the finalized blocks have landed in `transcript_cells`,
    // force one final rebuild so the scrollback reflects the
    // post-stream wrapping instead of whatever partial wraps the
    // live flush emitted at the old width.
    // Scrollback is rebuilt only on the main screen: with the detail
    // view open, both rebuilds wait for it to close, and once it has,
    // the main screen is back before either runs.
    let main_screen = app.detail.is_none();
    if main_screen {
        terminal.leave_alternate_screen()?;
    }
    if main_screen && !app.turn.is_streaming && app.conversation.reflow.take_stream_finish_needed()
    {
        let width = reflow_now(terminal, app)?;
        app.conversation.reflow.mark_reflowed_width(width);
    }

    // If the reflow scheduler's debounce has elapsed, rebuild
    // terminal scrollback from `transcript_cells` before doing the
    // normal resize-then-flush-then-draw dance. `reflow_now` wipes
    // scrollback and re-emits at the current width; the chrome
    // lands wherever `insert_before` placed it after pushing the
    // re-emitted rows (right below the conversation).
    if main_screen && app.conversation.reflow.is_due(Instant::now()) {
        app.conversation.reflow.clear_pending();
        let width = reflow_now(terminal, app)?;
        app.conversation.reflow.mark_reflowed_width(width);
    }
    Ok(())
}

/// A key: the prompt mark repainted when the terminal marked the row, then
/// the key's action. Keys take priority over every other wake.
async fn on_key<B>(
    terminal: &mut InlineTerminal<B>,
    app: &mut App,
    senders: &LoopSenders,
    key: KeyEvent,
) -> Result<ControlFlow<()>>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    let repaint_prompt_mark = should_repaint_prompt_mark(&key);
    let action = press_key(app, key);

    // Terminal.app creates a native row mark as soon as Return,
    // Ctrl+C, or Ctrl+D is pressed, before LULU receives the key.
    // Repaint the current viewport after `press_key` has updated
    // the composer/panel, but before dispatch can insert history
    // or move the viewport. Otherwise the marked input row is
    // stranded inside the new chrome and its [ ] indicators stay
    // visible. Hence the two-stage lifecycle: clear the
    // composer frame first, commit user history afterward.
    // Not on the alternate screen: the detail view has no row
    // mark, and the live area is not there to repaint.
    if repaint_prompt_mark && app.detail.is_none() && !terminal.in_alternate_screen() {
        terminal.clear()?;
        app.refresh_panel();
        terminal.draw(|frame| tui::render(app, frame))?;
    }

    dispatch_key_action(app, senders, terminal, action).await
}

/// Bracketed-paste delivery. Pasted text is dropped into the
/// input buffer as a single block — no per-char palette /
/// history triggers. Paste is accepted during streaming too so
/// the user can compose (or queue) the next message without
/// waiting.
fn on_paste(app: &mut App, pasted: String) -> ControlFlow<()> {
    if app.detail.is_some() {
        // The detail view's only field is its search: a paste
        // types its first line there, or goes nowhere.
        app.paste_detail_search(&pasted);
    } else if app.panel.is_open() {
        // A panel owns the keyboard: route the paste to its edit
        // field (e.g. the provider API-key / base-URL inputs). The
        // call is a no-op for panels with no field or not mid-edit,
        // so the text is swallowed rather than leaking into the chat
        // composer hidden behind the panel.
        app.panel.paste(&pasted);
    } else if app.turn.approval_prompt.is_none() && app.confirmation.is_none() {
        // Swallow pastes while a question is up — the card owns the
        // keyboard and stray text must not leak into input.
        //
        // A pure image-file drop becomes a structured attachment +
        // an `[Image #N]` chip rather than a raw path, and a long text
        // a `[Pasted text #N · …]` chip; anything else (short
        // text, mixed text+path, multi-file) inserts verbatim and, for
        // paths, is still picked up by `@`/bare-path expansion.
        app.paste_into_input(&pasted);
        app.refresh_file_picker();
    }
    ControlFlow::Continue(())
}

/// Terminal resize. Drain any extra resize signals queued
/// during a continuous drag so one redraw covers the whole
/// burst (the `resize_viewport` and the draw after the wake do
/// the actual work — this only coalesces the wakes).
///
/// Width changes also arm the transcript reflow scheduler
/// (see `app::reflow`). The reflow fires from the bottom
/// of the loop once its debounce deadline has passed, so a
/// continuous drag coalesces into one rebuild at the final
/// width instead of one per intermediate size.
fn on_resize<B>(
    terminal: &mut InlineTerminal<B>,
    app: &mut App,
    resizes: &mut mpsc::UnboundedReceiver<()>,
) -> Result<ControlFlow<()>>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    while resizes.try_recv().is_ok() {}
    schedule_reflow_if_needed(terminal, app)?;
    Ok(ControlFlow::Continue(()))
}

/// A spawned `!cmd` shell escape ended: printed now between turns,
/// held in the shell card during one, and asking either way to be
/// saved into the conversation or skipped. Draining
/// extras coalesces a burst.
fn on_shell_end(
    app: &mut App,
    ended: agent::shell::Ended,
    shell_ends: &mut mpsc::UnboundedReceiver<agent::shell::Ended>,
) -> ControlFlow<()> {
    app.shell_run_ended(ended);
    while let Ok(ended) = shell_ends.try_recv() {
        app.shell_run_ended(ended);
    }
    ControlFlow::Continue(())
}

/// A panel-started background operation settled: its notice row, no
/// run's end, so no card and nothing to save.
fn on_notice(
    app: &mut App,
    result: OperationNotice,
    notices: &mut mpsc::UnboundedReceiver<OperationNotice>,
) -> ControlFlow<()> {
    settle_operation(app, result);
    while let Ok(result) = notices.try_recv() {
        settle_operation(app, result);
    }
    ControlFlow::Continue(())
}

/// An agent reply the loop waited on without blocking; a burst is settled
/// in one pass.
async fn on_reply(
    app: &mut App,
    reply: PendingReplyEvent,
    replies: &mut mpsc::UnboundedReceiver<PendingReplyEvent>,
    senders: &LoopSenders,
) -> ControlFlow<()> {
    settle_pending_reply(app, reply, senders).await;
    while let Ok(reply) = replies.try_recv() {
        settle_pending_reply(app, reply, senders).await;
    }
    ControlFlow::Continue(())
}

/// Agent events drive the streaming UI. A closed channel is a
/// terminal agent failure; settle the active row once, then keep
/// the TUI responsive so the error is visible and the user can
/// exit normally.
async fn on_agent_event(
    app: &mut App,
    event: Option<AgentEvent>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    agent_events_open: &mut bool,
) -> ControlFlow<()> {
    if let Some(event) = event {
        apply_agent_event(app, event).await;
        // Drain any additional buffered events in one pass so a
        // burst of deltas renders as a single frame.
        while let Ok(event) = event_rx.try_recv() {
            apply_agent_event(app, event).await;
        }
    } else {
        *agent_events_open = false;
        settle_agent_gone(app);
    }
    ControlFlow::Continue(())
}

/// Tick wakes the render loop so the spinner / elapsed
/// counter stay live during streaming. The input cursor is
/// the terminal's own (placed via `Frame::set_cursor_position`),
/// so it blinks per the terminal's settings and doesn't need
/// a wall-clock toggle here.
///
/// The tick also doubles as a debounced config-file watcher —
/// when the user edits ~/.lulu/config.yaml in an external
/// editor, the agent should pick up the new `api_key` /
/// model / capability settings without a restart. Skipped
/// while streaming so a mid-turn save doesn't tear the
/// bundle out from under the active provider call.
fn on_tick(app: &mut App, senders: &LoopSenders) -> ControlFlow<()> {
    if !app.turn.is_streaming {
        maybe_reload_config(app, &senders.pending_tx);
    }
    ControlFlow::Continue(())
}

/// Print what settled into scrollback, then redraw the live area. The
/// viewport is sized to the live area as the flush leaves it BEFORE anything
/// is printed: chrome that grew (the live line appearing) claims its rows
/// first, so nothing printed lands in rows it would then wipe; a block that
/// left the live area (streamed text whose block closed) gives its rows
/// back first, so it is printed where it was drawn. The sizing reads an open
/// sheet's rows first: a model list that came in makes it taller.
///
/// While the detail view is open it is drawn on the alternate screen instead,
/// and nothing is printed: what settles meanwhile waits, and is printed into
/// scrollback once the view closes and the main screen is back.
fn flush_and_draw<B>(terminal: &mut InlineTerminal<B>, app: &mut App) -> Result<()>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    flush_and_draw_at(terminal, app, Instant::now())
}

/// [`flush_and_draw`] at `now`, which times the terminal's progress bar: the loop
/// passes the clock, a test its own instants.
fn flush_and_draw_at<B>(terminal: &mut InlineTerminal<B>, app: &mut App, now: Instant) -> Result<()>
where
    B: ratatui::backend::Backend<Error = io::Error> + io::Write,
{
    // The terminal's progress bar follows the conversation, in the detail view
    // too: queued here, it leaves with the frame that follows.
    terminal.report_activity(
        app.conversation
            .transcript
            .activity(app.turn.approval_prompt.is_some()),
        now,
    );
    if app.detail.is_some() {
        terminal.show_alternate_screen()?;
        // Fitted to the screen the frame will cover, before it is drawn: a
        // draw only reads.
        let area = terminal.viewport_area();
        app.fit_detail(area.width, area.height);
        terminal.draw(|frame| tui::detail_rows::render(app, frame))?;
        return Ok(());
    }
    terminal.leave_alternate_screen()?;
    let width = terminal
        .size()
        .map_or(80, |size| size.width as usize)
        .max(1);
    let printed = pending_lines(app, width);
    resize_viewport(terminal, app)?;
    print_lines(terminal, printed, width)?;
    // The open sheet's rows follow what changed since the last frame: the
    // config, a model list or a server that came in.
    app.refresh_panel();
    terminal.draw(|frame| tui::render(app, frame))?;
    Ok(())
}

#[cfg(test)]
mod tests;
