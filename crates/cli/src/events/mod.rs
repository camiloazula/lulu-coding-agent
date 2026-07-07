//! Main run loop: combines the keyboard reader thread, engine events,
//! and a periodic tick into a single `tokio::select!`. Each iteration
//! ends with a scrollback flush + redraw.

use std::io;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use engine::{EngineEvent, EngineOp};
use model::{Message, Part, Role};
use ratatui::backend::CrosstermBackend;
use tokio::sync::mpsc;

use crate::app::App;
use crate::runtime::terminal::Terminal;
use crate::scrollback::{flush_pending, reflow_now};
use crate::slash::SlashAction;
use crate::tui;

mod config_reload;
#[path = "engine.rs"]
pub(crate) mod engine_events;
pub(crate) mod key_action;
pub(crate) mod keys;
pub(crate) mod pending_reply;
pub(crate) mod submit;
mod viewport;

use config_reload::maybe_reload_config;
use engine_events::handle_engine_event;
use key_action::dispatch_key_action;
use keys::handle_key;
use pending_reply::handle_pending_reply;
use submit::handle_submit;
use viewport::{resize_viewport, schedule_reflow_if_needed};

/// Upper bound on how long we block the run loop waiting for an engine
/// reply to a config round-trip (SetModel/ReloadConfig). The
/// engine just rebuilds its agent bundle, which is fast; the timeout only
/// exists so a wedged engine can't freeze the UI indefinitely.
const ENGINE_REPLY_TIMEOUT: Duration = Duration::from_secs(15);

/// Await a oneshot engine reply, distinguishing a dropped sender ("aborted")
/// from the engine never answering ("timed out"). The inner reply payload is
/// returned untouched so callers keep their own success/error handling.
/// Shared with the slash-command handlers so they get the same wedge
/// protection panel handlers have. Calibrated for *fast* round-trips (bundle
/// rebuild, session load) — not the multi-second `/compact` LLM summary,
/// which keeps its own un-timed await.
pub(crate) async fn engine_reply<T>(
    rx: tokio::sync::oneshot::Receiver<T>,
) -> Result<T, &'static str> {
    match tokio::time::timeout(ENGINE_REPLY_TIMEOUT, rx).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(_)) => Err("aborted"),
        Err(_) => Err("timed out"),
    }
}

/// The user's typed prompts, chronological, pulled from a loaded session's
/// messages for seeding the input history. Only `User` messages carrying `Text`
/// count: tool-result turns are also `User` role but carry `ToolResult` parts
/// (no `Text`), and assistant/system messages are skipped. Note a prompt that
/// used `@file` mentions is stored post-expansion, so its recalled form is what
/// was actually sent, not the raw `@` shorthand.
fn session_user_prompts(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .filter(|m| m.role == Role::User)
        .filter_map(|m| {
            let text: String = m
                .parts
                .iter()
                .filter_map(|p| match p {
                    Part::Text { content } => Some(content.as_ref()),
                    _ => None,
                })
                .collect();
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
        .collect()
}

pub(crate) async fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    event_rx: &mut mpsc::Receiver<EngineEvent>,
) -> Result<()> {
    // Spawn a dedicated keyboard reader thread that forwards key events into
    // the async loop via an unbounded channel. crossterm's `event::read` is
    // blocking, so polling it inline would either spin (small timeouts) or
    // freeze the UI when waiting on engine events (large timeouts). A blocked
    // OS thread is the cheapest, most reliable bridge.
    let (key_tx, mut key_rx) = mpsc::unbounded_channel::<KeyEvent>();
    let (paste_tx, mut paste_rx) = mpsc::unbounded_channel::<String>();
    let (resize_tx, mut resize_rx) = mpsc::unbounded_channel::<()>();
    // Output from spawned `!cmd` shell escapes flows back here so the loop
    // can push it into scrollback without the command blocking the loop.
    let (local_tx, mut local_rx) = mpsc::unbounded_channel::<crate::turn::TurnBlock>();
    let (pending_tx, mut pending_rx) =
        mpsc::unbounded_channel::<pending_reply::PendingReplyEvent>();
    let _key_thread = std::thread::spawn(move || {
        loop {
            match event::read() {
                Ok(Event::Key(k)) => {
                    // Filter to Press events only. Without this, terminals
                    // that report Press+Release (kitty protocol, modern
                    // Windows consoles) fire each handler twice, which makes
                    // Esc immediately re-clear what we just cleared, etc.
                    if (k.kind == KeyEventKind::Press || k.kind == KeyEventKind::Repeat)
                        && key_tx.send(k).is_err()
                    {
                        break;
                    }
                }
                Ok(Event::Paste(s)) => {
                    // Bracketed-paste delivery: the terminal wraps the
                    // pasted block in ESC[200~/ESC[201~ and crossterm
                    // hands us the inner text as one event, bypassing
                    // per-key processing (no slash-palette trigger, no
                    // history capture).
                    if paste_tx.send(s).is_err() {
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
    resize_viewport(terminal, app)?;
    flush_pending(terminal, app)?;
    terminal.draw(|f| tui::render(app, f))?;

    loop {
        // Streaming wants a fast tick (≈12 fps) so the spinner and elapsed
        // counter feel alive. Otherwise stay slow to keep CPU near zero.
        // A pending reflow takes precedence: if its debounce deadline is
        // sooner than the default, shrink the tick to wake at the
        // deadline so the rebuild fires without waiting up to 500ms.
        let default_tick_ms: u64 = if app.is_streaming { 80 } else { 500 };
        let tick_ms = if let Some(deadline) = app.reflow.pending_until() {
            let now = std::time::Instant::now();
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
                let action = handle_key(app, key);
                if dispatch_key_action(app, op_tx, &local_tx, &pending_tx, terminal, action)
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
            Some(s) = paste_rx.recv() => {
                if app.panel.is_open() {
                    // A panel owns the keyboard: route the paste to its edit
                    // field (e.g. the provider API-key / base-URL inputs). The
                    // call is a no-op for panels with no field or not mid-edit,
                    // so the text is swallowed rather than leaking into the chat
                    // composer hidden behind the panel.
                    app.panel.paste(&s);
                } else if app.approval_prompt.is_none() {
                    // Swallow pastes while an approval prompt is up — the prompt
                    // owns the keyboard and stray text must not leak into input.
                    //
                    // A pure image-file drop becomes a structured attachment +
                    // an `[Image #N]` chip rather than a raw path; anything else
                    // (text, mixed text+path, multi-file) inserts verbatim and,
                    // for paths, is still picked up by `@`/bare-path expansion.
                    match app.try_attach_dropped_image(&s) {
                        Some(chip) => app.insert_str(&chip),
                        None => app.insert_str(&s),
                    }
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

            // Output from a spawned `!cmd` shell escape. Push it straight
            // into scrollback; draining extras coalesces a burst.
            Some(block) = local_rx.recv() => {
                app.pending_blocks.push(block);
                while let Ok(block) = local_rx.try_recv() {
                    app.pending_blocks.push(block);
                }
            }

            Some(reply) = pending_rx.recv() => {
                handle_pending_reply(app, reply);
                while let Ok(reply) = pending_rx.try_recv() {
                    handle_pending_reply(app, reply);
                }
            }

            // Engine events drive the streaming UI.
            Some(ev) = event_rx.recv() => {
                handle_engine_event(app, ev).await;
                // Drain any additional buffered events in one pass so a
                // burst of deltas renders as a single frame.
                while let Ok(ev) = event_rx.try_recv() {
                    handle_engine_event(app, ev).await;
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
            // editor, the engine should pick up the new api_key /
            // model / capability settings without a restart. Skipped
            // while streaming so a mid-turn save doesn't tear the
            // bundle out from under the active provider call.
            () = &mut tick => {
                if !app.is_streaming {
                    maybe_reload_config(app, op_tx, &pending_tx).await;
                }
            }

            else => return Ok(()),
        }

        // Drain one queued message when the engine has gone idle. The
        // dispatch flips `is_streaming` back on, so subsequent queued
        // messages stay parked until *their* turn (and any tool calls)
        // finish. One pop per loop iteration is enough — the next
        // engine `Done`/`Error` will land here again.
        if !app.is_streaming && app.approval_prompt.is_none() {
            if let Some(msg) = app.pending_user_msgs.pop_front() {
                match handle_submit(app, op_tx, &local_tx, &pending_tx, msg.text, msg.images).await
                {
                    SlashAction::Continue => {}
                    SlashAction::ClearScreen => {
                        terminal.clear_and_anchor_top()?;
                    }
                    SlashAction::Quit => {
                        op_tx.send(EngineOp::Shutdown).await.ok();
                        return Ok(());
                    }
                }
            }
        }

        // Stream-time resize repair: if a resize fired mid-stream we
        // marked the reflow state. Once the engine flips back to idle
        // and the finalized blocks have landed in `transcript_cells`,
        // force one final rebuild so the scrollback reflects the
        // post-stream wrapping instead of whatever partial wraps the
        // live flush emitted at the old width.
        if !app.is_streaming && app.reflow.take_stream_finish_needed() {
            let width = reflow_now(terminal, app)?;
            app.reflow.mark_reflowed_width(width);
        }

        // If the reflow scheduler's debounce has elapsed, rebuild
        // terminal scrollback from `transcript_cells` before doing the
        // normal resize-then-flush-then-draw dance. `reflow_now` wipes
        // scrollback and re-emits at the current width; the chrome
        // lands wherever `insert_before` placed it after pushing the
        // re-emitted rows (right below the conversation).
        if app.reflow.is_due(std::time::Instant::now()) {
            app.reflow.clear_pending();
            let width = reflow_now(terminal, app)?;
            app.reflow.mark_reflowed_width(width);
        }

        // Size the viewport BEFORE pushing scrollback. If chrome grew this
        // tick (e.g. is_streaming just flipped true and the working bar
        // appeared), `set_viewport_area` claims rows that were scrollback
        // and wipes them. If we flushed first, the freshly-inserted user
        // bar / vspace would land in exactly those rows and get wiped.
        resize_viewport(terminal, app)?;
        flush_pending(terminal, app)?;
        terminal.draw(|f| tui::render(app, f))?;
    }
}

#[cfg(test)]
mod tests;
