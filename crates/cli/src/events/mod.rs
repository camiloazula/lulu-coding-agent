//! Main run loop: combines the keyboard reader thread, engine events,
//! and a periodic tick into a single `tokio::select!`. Each iteration
//! ends with a scrollback flush + redraw.

use std::io;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use engine::{EngineEvent, EngineOp};
use model::{Message, Part, Role};
use ratatui::{backend::CrosstermBackend, layout::Rect};
use tokio::sync::mpsc;

use crate::app::App;
use crate::runtime::terminal::Terminal;
use crate::scrollback::{flush_pending, reflow_now};
use crate::slash::{sys_msg, SlashAction};
use crate::tui;

#[path = "engine.rs"]
pub(crate) mod engine_events;
pub(crate) mod key_action;
pub(crate) mod keys;
pub(crate) mod pending_reply;
pub(crate) mod submit;

use engine_events::handle_engine_event;
use key_action::dispatch_key_action;
use keys::handle_key;
use pending_reply::handle_pending_reply;
use submit::handle_submit;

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

/// Sample the terminal's current size, record it on the reflow
/// scheduler, and arm a pending rebuild when the width changed (or the
/// height grew enough to expose rows the previous wrapping never
/// covered). Called on every resize event so a continuous drag coalesces
/// into a single rebuild at the final size — `ReflowState::schedule`
/// always pushes the deadline forward to "now + debounce".
fn schedule_reflow_if_needed(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let size = terminal.size()?;
    let observation = app.reflow.note_width(size.width);
    if observation.initialized {
        // First-ever sample. There's nothing emitted at a different
        // width to rebuild, and the scheduler has already pinned
        // `last_reflow_width` to this value.
        return Ok(());
    }
    if !observation.changed && !app.reflow.reflow_needed_for_width(size.width) {
        return Ok(());
    }
    if app.is_streaming {
        // A reflow that races a streaming turn could push the partial
        // markdown into scrollback at the wrong width. Mark stream-time
        // so the stream-end path forces one final pass once the
        // finalized blocks have landed in `transcript_cells`.
        app.reflow.mark_stream_time();
    }
    app.reflow.schedule(Some(size.width));
    Ok(())
}

/// Compute the desired inline-viewport height for this frame and pick a y.
///
/// Anchor rule: **keep the current top** whenever the chrome still fits
/// in the new screen. The chrome floats right below the conversation
/// because `insert_before` advances `viewport.y` by exactly the number
/// of rows it pushes above the viewport — so the input sits where the
/// last emitted history line left it, not pinned to the screen edge.
///
/// Only when the top would push the chrome off-screen do we anchor to
/// the bottom (shrink case). Growing the screen leaves the chrome at
/// its current `y` even if that's now mid-screen; the user can see the
/// blank rows below if they want a roomier prompt, and any subsequent
/// `insert_before` will fill that space naturally.
///
/// Terminal-screen resizes route through `reanchor_for_resize`, which
/// wipes everything from the higher of the two viewport tops down to
/// the fresh screen bottom and forces a full repaint. Stable-screen
/// viewport changes go through `set_viewport_area`, which invalidates
/// the previous buffer on every actual rect change so leftover chrome
/// rules from a prior position can't survive as ghosts.
fn resize_viewport(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &App,
) -> io::Result<()> {
    let prev_screen = terminal.last_known_screen_size();
    let screen = terminal.size()?;
    let screen_changed = screen != prev_screen;
    let h = desired_chrome_height(app, screen.width)
        .min(screen.height)
        .max(1);
    let current = terminal.viewport_area();
    let top = current.y;
    let y = if top.saturating_add(h) <= screen.height {
        top
    } else {
        screen.height.saturating_sub(h)
    };
    let area = Rect::new(0, y, screen.width, h);
    if screen_changed {
        terminal.reanchor_for_resize(area)?;
    } else {
        terminal.set_viewport_area(area);
    }
    Ok(())
}

fn desired_chrome_height(app: &App, width: u16) -> u16 {
    // Single source of truth for chrome math — `tui::render` reads the
    // same struct to lay out chunks inside the viewport we size here. The
    // composer's height depends on how many visual rows it soft-wraps to at
    // this width, so the viewport grows/shrinks in lock-step with the input.
    tui::compute_chrome(app, tui::input::visual_row_count(app, width)).total
}

/// Poll the user-global config file's mtime; on advance, reload from
/// disk and ship the fresh config to the engine. This is the "external
/// editor" half of the TUI↔YAML sync — the TUI half already pushes via
/// `PanelAction::ReloadConfig` on every save it makes itself.
///
/// Bug-shaped detail: TUI-initiated saves also bump the mtime, which
/// would cause a redundant rebuild every time the user toggles a
/// setting. TUI saves flush the single writer and call `record_config_mtime`,
/// so this watcher usually sees a baseline that already matches.
async fn maybe_reload_config(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &pending_reply::PendingReplySender,
) {
    let path = config::user_config_path();
    let Some(current) = crate::app::file_mtime(&path) else {
        return;
    };
    let baseline = app.config_mtime;
    if baseline == Some(current) {
        return;
    }
    // Seed the baseline on first observation without firing a reload —
    // otherwise launching against a pre-existing config file would
    // trigger an immediate bundle rebuild for no reason.
    if baseline.is_none() {
        app.config_mtime = Some(current);
        return;
    }
    app.config_mtime = Some(current);
    // `try_load_config_pair` reads several files synchronously (global +
    // project YAML, SYSTEM_INSTRUCTIONS.md / SYSTEM_PROMPT.md) and returns
    // both views from that one pass, so the merged and global snapshots can't
    // straddle a concurrent write. Run it on the blocking pool so the
    // multi-file read doesn't stall the reactor — and every other UI/engine
    // event multiplexed onto this loop — while the disk is slow (M6).
    let Ok(loaded) = tokio::task::spawn_blocking(config::try_load_config_pair).await else {
        // The blocking task only fails if it panics; skip this reload cycle.
        return;
    };
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            // The error names the offending file (global vs project config).
            sys_msg(app, format!("Config reload skipped: {error}."));
            return;
        }
    };
    // Semantic guard on top of parse-strictness: an empty or gutted file is
    // still VALID yaml (every field is optional), and hot-swapping it would
    // silently drop every configured provider — the running engine then 401s
    // with "no API key". Keep the working in-memory config instead; a restart
    // (or re-adding a provider) accepts the file if the wipe was deliberate.
    if !app.config.providers.is_empty() && loaded.merged.providers.is_empty() {
        sys_msg(
            app,
            format!(
                "Config reload skipped: {} would remove every configured provider; \
                 keeping the current config (restart lulu to accept it).",
                config::user_config_path().display()
            ),
        );
        return;
    }
    let fresh = loaded.merged;
    app.config = std::sync::Arc::new(fresh.clone());
    app.global_config = std::sync::Arc::new(loaded.global);
    // Refresh live capability state now that `app.config` points at the
    // freshly loaded file. `model_name` is resynced from the engine's reload
    // reply.
    app.resync_from_config();
    pending_reply::start_config_reload(app, op_tx, pending_tx, fresh, true).await;
}

#[cfg(test)]
mod tests {
    use super::session_user_prompts;
    use model::{Message, Part, Role};

    fn msg(role: Role, parts: Vec<Part>) -> Message {
        Message { role, parts }
    }

    fn text(s: &str) -> Part {
        Part::Text { content: s.into() }
    }

    #[test]
    fn extracts_user_prompts_in_order_skipping_non_user_and_tool_results() {
        let messages = vec![
            msg(
                Role::System,
                vec![text("you are LULU - Local Coding Agent")],
            ),
            msg(Role::User, vec![text("first prompt")]),
            msg(Role::Assistant, vec![text("a reply")]),
            // Tool-result turn: User role but a ToolResult part, no Text → skip.
            msg(
                Role::User,
                vec![Part::ToolResult {
                    call_id: "c1".into(),
                    content: "tool output".into(),
                }],
            ),
            msg(Role::User, vec![text("  second prompt  ")]),
        ];
        assert_eq!(
            session_user_prompts(&messages),
            vec!["first prompt".to_string(), "second prompt".to_string()],
        );
    }

    #[test]
    fn keeps_only_text_from_a_mixed_user_message() {
        // A prompt with an attached image: keep the typed text, drop the image.
        let messages = vec![msg(
            Role::User,
            vec![
                text("look at this"),
                Part::Image {
                    media_type: "image/png".into(),
                    data: "base64".into(),
                },
            ],
        )];
        assert_eq!(session_user_prompts(&messages), vec!["look at this"]);
    }
}
