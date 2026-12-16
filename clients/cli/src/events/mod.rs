//! Main run loop: combines the keyboard reader thread, agent events,
//! and a periodic tick into a single `tokio::select!`. Each iteration
//! ends with a scrollback flush + redraw.

use std::io;
use std::time::{Duration, Instant};

use agent::model::Message;
use agent::{AgentEvent, AgentOp};
use anyhow::Result;
use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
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
pub(crate) mod submit;
pub(crate) mod viewport;

use agent_events::{apply_agent_event, settle_agent_gone};
use config_reload::maybe_reload_config;
use key_action::{dispatch_key_action, settle_operation, OperationNotice};
use key_events::press_key;
use pending_reply::{settle_pending_reply, ReplyLost};
use submit::submit_input;
use viewport::{resize_viewport, schedule_reflow_if_needed};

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
/// `agent::turn::saved_turn` reads them, never an image or a saved `!cmd` run
/// (§9.18), and no tool result, assistant or system message. Note a prompt
/// that used `@file` mentions is stored post-expansion, so its recalled form
/// is what was actually sent, not the raw `@` shorthand.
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

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) async fn run_loop(
    terminal: &mut InlineTerminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
) -> Result<()> {
    // Spawn a dedicated keyboard reader thread that forwards key events into
    // the async loop via an unbounded channel. crossterm's `event::read` is
    // blocking, so polling it inline would either spin (small timeouts) or
    // freeze the UI when waiting on agent events (large timeouts). A blocked
    // OS thread is the cheapest, most reliable bridge.
    let (key_tx, mut key_rx) = mpsc::unbounded_channel::<KeyEvent>();
    let (paste_tx, mut paste_rx) = mpsc::unbounded_channel::<String>();
    let (resize_tx, mut resize_rx) = mpsc::unbounded_channel::<()>();
    // Output from spawned `!cmd` shell escapes flows back here so the loop
    // can push it into scrollback without the command blocking the loop.
    let (local_tx, mut local_rx) = mpsc::unbounded_channel::<agent::shell::Ended>();
    // How a panel-started background operation (an MCP reload or
    // disconnect) settled: a notice row, none of the `!cmd` runs'.
    let (notice_tx, mut notice_rx) = mpsc::unbounded_channel::<OperationNotice>();
    let (pending_tx, mut pending_rx) =
        mpsc::unbounded_channel::<pending_reply::PendingReplyEvent>();
    // The keyring answers a read or a write of a server's key on a thread of
    // its own; the loop wakes to draw what the open sheet shows of it.
    let woken = pending_tx.clone();
    app.settings.config_writer.server_keys().on_change(move || {
        let _ = woken.send(pending_reply::PendingReplyEvent::server_keys(None));
    });
    let _key_thread = std::thread::spawn(move || {
        loop {
            match event::read() {
                Ok(Event::Key(key_event)) => {
                    // Filter to Press events only. Without this, terminals
                    // that report Press+Release (kitty protocol, modern
                    // Windows consoles) fire each handler twice, which makes
                    // Esc immediately re-clear what we just cleared, etc.
                    if (key_event.kind == KeyEventKind::Press
                        || key_event.kind == KeyEventKind::Repeat)
                        && key_tx
                            .send(crate::keymap::with_caps_lock(key_event))
                            .is_err()
                    {
                        break;
                    }
                }
                Ok(Event::Paste(pasted)) => {
                    // Bracketed-paste delivery: the terminal wraps the
                    // pasted block in ESC[200~/ESC[201~ and crossterm
                    // hands us the inner text as one event, bypassing
                    // per-key processing (no slash-palette trigger, no
                    // history capture).
                    if paste_tx.send(pasted).is_err() {
                        break;
                    }
                }
                Ok(Event::Resize(_, _)) => {
                    // Wake the select loop so it can re-anchor the inline
                    // viewport against the new screen size and redraw.
                    // Without this, a resize only takes effect on the next
                    // tick (up to 500ms idle), and rows abandoned by the
                    // viewport top moving up keep their stale chrome
                    // (orange `❯` ghosts, doubled status bar).
                    //
                    // Payload is `()` — `resize_viewport` re-queries the
                    // real size at draw time, so the dimensions in the
                    // event would be redundant.
                    if resize_tx.send(()).is_err() {
                        break;
                    }
                }
                Ok(_) => continue,
                Err(_) => break,
            }
        }
    });

    // Initial draw before any event arrives.
    flush_and_draw(terminal, app)?;

    let mut agent_events_open = true;
    loop {
        // Streaming wants a fast tick (≈12 fps) so the spinner and elapsed
        // counter feel alive. Otherwise stay slow to keep CPU near zero.
        // A pending reflow takes precedence: if its debounce deadline is
        // sooner than the default, shrink the tick to wake at the
        // deadline so the rebuild fires without waiting up to 500ms.
        let default_tick_ms: u64 = if app.turn.is_streaming {
            tui::FRAME_MS
        } else {
            500
        };
        // The detail view holds a reflow back until it closes: its deadline
        // must not spin the loop meanwhile.
        let reflow_deadline = app
            .conversation
            .reflow
            .pending_until()
            .filter(|_| app.detail.is_none());
        let tick_ms = if let Some(deadline) = reflow_deadline {
            let now = Instant::now();
            if deadline <= now {
                0
            } else {
                let until = deadline.duration_since(now).as_millis() as u64;
                until.min(default_tick_ms).max(1)
            }
        } else {
            default_tick_ms
        };
        let tick = tokio::time::sleep(Duration::from_millis(tick_ms));
        tokio::pin!(tick);

        tokio::select! {
            biased;

            // Keyboard events take priority — UI must feel responsive.
            Some(key) = key_rx.recv() => {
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
                    terminal.draw(|frame| tui::render(app, frame))?;
                }

                if dispatch_key_action(app, op_tx, &local_tx, &notice_tx, &pending_tx, terminal, action)
                    .await?
                    .is_break()
                {
                    return Ok(());
                }
            }

            // Bracketed-paste delivery. Pasted text is dropped into the
            // input buffer as a single block — no per-char palette /
            // history triggers. Paste is accepted during streaming too so
            // the user can compose (or queue) the next message without
            // waiting.
            Some(pasted) = paste_rx.recv() => {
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
                    // a `[Pasted text #N · …]` chip (§9.1); anything else (short
                    // text, mixed text+path, multi-file) inserts verbatim and, for
                    // paths, is still picked up by `@`/bare-path expansion.
                    app.paste_into_input(&pasted);
                    app.refresh_file_picker();
                }
            }

            // Terminal resize. Drain any extra resize signals queued
            // during a continuous drag so one redraw covers the whole
            // burst (the bottom-of-loop `resize_viewport` + `draw` does
            // the actual work — this arm just wakes the select).
            //
            // Width changes also arm the transcript reflow scheduler
            // (see `app::reflow`). The reflow fires from the bottom
            // of the loop once its debounce deadline has passed, so a
            // continuous drag coalesces into one rebuild at the final
            // width instead of one per intermediate size.
            Some(()) = resize_rx.recv() => {
                while resize_rx.try_recv().is_ok() {}
                schedule_reflow_if_needed(terminal, app)?;
            }

            // A spawned `!cmd` shell escape ended: printed now between turns,
            // held in the shell card during one, and asking either way to be
            // saved into the conversation or skipped (§9.18). Draining
            // extras coalesces a burst.
            Some(ended) = local_rx.recv() => {
                app.shell_run_ended(ended);
                while let Ok(ended) = local_rx.try_recv() {
                    app.shell_run_ended(ended);
                }
            }

            // A panel-started background operation settled: its notice row, no
            // run's end, so no card and nothing to save.
            Some(result) = notice_rx.recv() => {
                settle_operation(app, result);
                while let Ok(result) = notice_rx.try_recv() {
                    settle_operation(app, result);
                }
            }

            Some(reply) = pending_rx.recv() => {
                settle_pending_reply(app, reply, op_tx, &pending_tx).await;
                while let Ok(reply) = pending_rx.try_recv() {
                    settle_pending_reply(app, reply, op_tx, &pending_tx).await;
                }
            }

            // Agent events drive the streaming UI. A closed channel is a
            // terminal agent failure; settle the active row once, then keep
            // the TUI responsive so the error is visible and the user can
            // exit normally.
            event = event_rx.recv(), if agent_events_open => {
                if let Some(event) = event {
                    apply_agent_event(app, event).await;
                    // Drain any additional buffered events in one pass so a
                    // burst of deltas renders as a single frame.
                    while let Ok(event) = event_rx.try_recv() {
                        apply_agent_event(app, event).await;
                    }
                } else {
                    agent_events_open = false;
                    settle_agent_gone(app);
                }
            }

            // Tick wakes the render loop so the spinner / elapsed
            // counter stay live during streaming. The input cursor is
            // the terminal's own (placed via `Frame::set_cursor_position`),
            // so it blinks per the terminal's settings and doesn't need
            // a wall-clock toggle here.
            //
            // The tick also doubles as a debounced config-file watcher —
            // when the user edits ~/.lulu/config.yaml in an external
            // editor, the agent should pick up the new api_key /
            // model / capability settings without a restart. Skipped
            // while streaming so a mid-turn save doesn't tear the
            // bundle out from under the active provider call.
            () = &mut tick => {
                if !app.turn.is_streaming {
                    maybe_reload_config(app, &pending_tx);
                }
            }

            else => return Ok(()),
        }

        // Drain one queued message when the agent has gone idle. The
        // dispatch flips `is_streaming` back on, so subsequent queued
        // messages stay parked until *their* turn (and any tool calls)
        // finish. One pop per loop iteration is enough — the next
        // agent `Done`/`Error` will land here again.
        if can_dispatch_queued_turn(app) {
            if let Some(message) = app.turn.pending_user_msgs.pop_front() {
                match submit_input(
                    app,
                    op_tx,
                    &local_tx,
                    &pending_tx,
                    message.text,
                    message.images,
                )
                .await
                {
                    SlashAction::Continue => {}
                    SlashAction::ClearScreen => {
                        terminal.clear_and_anchor_top()?;
                    }
                    SlashAction::Quit => {
                        op_tx.try_send(AgentOp::Shutdown).ok();
                        return Ok(());
                    }
                }
            }
        }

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
        if main_screen
            && !app.turn.is_streaming
            && app.conversation.reflow.take_stream_finish_needed()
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

        flush_and_draw(terminal, app)?;
    }
}

/// Print what settled into scrollback, then redraw the live area. The
/// viewport is sized to the live area as the flush leaves it BEFORE anything
/// is printed: chrome that grew (the live line appearing) claims its rows
/// first, so nothing printed lands in rows it would then wipe; a block that
/// left the live area (streamed text whose block closed, §9.8) gives its rows
/// back first, so it is printed where it was drawn. The sizing reads an open
/// sheet's rows first: a model list that came in makes it taller.
///
/// While the detail view is open it is drawn on the alternate screen instead
/// (§2, §9.15), and nothing is printed: what settles meanwhile waits, and is
/// printed into scrollback once the view closes and the main screen is back.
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
    terminal.draw(|frame| tui::render(app, frame))?;
    Ok(())
}

#[cfg(test)]
mod tests;
