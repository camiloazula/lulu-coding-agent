//! What wakes the run loop besides the agent: keys, pastes and resizes read
//! by a thread of their own, and the ends of the work the loop started off
//! itself (a `!cmd` run, a panel's background operation, an agent reply it
//! waits on without blocking).

use std::time::{Duration, Instant};

use agent::{AgentEvent, AgentOp};
use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use tokio::sync::mpsc;

use crate::app::App;
use crate::tui;

use super::key_action::OperationNotice;
use super::pending_reply;
use super::senders::LoopSenders;

/// The receiving ends of what wakes the loop, and the thread that reads the
/// terminal's input. Dropped, the receivers end that thread at its next
/// event.
pub(crate) struct Wakes {
    pub(crate) keys: mpsc::UnboundedReceiver<KeyEvent>,
    pub(crate) pastes: mpsc::UnboundedReceiver<String>,
    pub(crate) resizes: mpsc::UnboundedReceiver<()>,
    pub(crate) shell_ends: mpsc::UnboundedReceiver<agent::shell::Ended>,
    pub(crate) notices: mpsc::UnboundedReceiver<OperationNotice>,
    pub(crate) replies: mpsc::UnboundedReceiver<pending_reply::PendingReplyEvent>,
    _key_thread: std::thread::JoinHandle<()>,
}

impl Wakes {
    /// The channels, the key thread, and the senders the loop's handlers
    /// send on, with `op_tx` among them.
    pub(crate) fn spawn(app: &App, op_tx: &mpsc::Sender<AgentOp>) -> (Self, LoopSenders) {
        // Spawn a dedicated keyboard reader thread that forwards key events into
        // the async loop via an unbounded channel. crossterm's `event::read` is
        // blocking, so polling it inline would either spin (small timeouts) or
        // freeze the UI when waiting on agent events (large timeouts). A blocked
        // OS thread is the cheapest, most reliable bridge.
        let (key_tx, key_rx) = mpsc::unbounded_channel::<KeyEvent>();
        let (paste_tx, paste_rx) = mpsc::unbounded_channel::<String>();
        let (resize_tx, resize_rx) = mpsc::unbounded_channel::<()>();
        // Output from spawned `!cmd` shell escapes flows back here so the loop
        // can push it into scrollback without the command blocking the loop.
        let (local_tx, local_rx) = mpsc::unbounded_channel::<agent::shell::Ended>();
        // How a panel-started background operation (an MCP reload or
        // disconnect) settled: a notice row, none of the `!cmd` runs'.
        let (notice_tx, notice_rx) = mpsc::unbounded_channel::<OperationNotice>();
        let (pending_tx, pending_rx) =
            mpsc::unbounded_channel::<pending_reply::PendingReplyEvent>();
        // The keyring answers a read or a write of a server's key on a thread of
        // its own; the loop wakes to draw what the open sheet shows of it.
        let woken = pending_tx.clone();
        app.settings.config_writer.server_keys().on_change(move || {
            let _ = woken.send(pending_reply::PendingReplyEvent::server_keys(None));
        });
        let key_thread = std::thread::spawn(move || {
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
        let senders = LoopSenders {
            op_tx: op_tx.clone(),
            local_tx,
            notice_tx,
            pending_tx,
        };
        let wakes = Self {
            keys: key_rx,
            pastes: paste_rx,
            resizes: resize_rx,
            shell_ends: local_rx,
            notices: notice_rx,
            replies: pending_rx,
            _key_thread: key_thread,
        };
        (wakes, senders)
    }
}

/// What woke the loop, one variant per arm of [`Wakes::next`]'s `select!`.
pub(crate) enum Wake {
    Key(KeyEvent),
    Paste(String),
    Resize,
    ShellEnded(agent::shell::Ended),
    Notice(OperationNotice),
    Reply(pending_reply::PendingReplyEvent),
    /// The agent's next event, or `None`: its channel closed.
    Agent(Option<AgentEvent>),
    Tick,
    /// Every arm disabled: the loop ends.
    Closed,
}

impl Wakes {
    /// Drop the keys read and not yet taken: they were typed before what is
    /// on the screen now was there to answer.
    pub(crate) fn drop_typed_ahead(&mut self) {
        while self.keys.try_recv().is_ok() {}
    }

    /// The next wake, waiting at most `tick`. Biased, in this order: keys
    /// first, so the UI feels responsive, then pastes, resizes, the ends of
    /// work started off the loop, the agent's events while its channel is
    /// open (`agent_events_open`), and the tick. Only the first of a burst
    /// is taken here: its handler drains the rest.
    pub(crate) async fn next(
        &mut self,
        tick: Duration,
        event_rx: &mut mpsc::Receiver<AgentEvent>,
        agent_events_open: bool,
    ) -> Wake {
        let tick = tokio::time::sleep(tick);
        tokio::pin!(tick);

        tokio::select! {
            biased;

            Some(key) = self.keys.recv() => Wake::Key(key),
            Some(pasted) = self.pastes.recv() => Wake::Paste(pasted),
            Some(()) = self.resizes.recv() => Wake::Resize,
            Some(ended) = self.shell_ends.recv() => Wake::ShellEnded(ended),
            Some(result) = self.notices.recv() => Wake::Notice(result),
            Some(reply) = self.replies.recv() => Wake::Reply(reply),
            event = event_rx.recv(), if agent_events_open => Wake::Agent(event),
            () = &mut tick => Wake::Tick,
            else => Wake::Closed,
        }
    }
}

/// How long the loop may sleep at `now` before it wakes to draw. Streaming
/// wants a fast tick (≈12 fps) so the spinner and elapsed counter feel
/// alive; otherwise it stays slow to keep CPU near zero. A pending reflow
/// takes precedence: if its debounce deadline is sooner than the default,
/// the tick shrinks to wake at the deadline so the rebuild fires without
/// waiting up to 500ms.
pub(crate) fn next_tick(app: &App, now: Instant) -> Duration {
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
        if deadline <= now {
            0
        } else {
            let until = deadline.duration_since(now).as_millis() as u64;
            until.min(default_tick_ms).max(1)
        }
    } else {
        default_tick_ms
    };
    Duration::from_millis(tick_ms)
}

/// The ends a test feeds the loop's own inputs through, in place of the
/// terminal's reader thread.
#[cfg(test)]
pub(crate) struct WakeFeed {
    pub(crate) keys: mpsc::UnboundedSender<KeyEvent>,
    pub(crate) pastes: mpsc::UnboundedSender<String>,
    pub(crate) resizes: mpsc::UnboundedSender<()>,
}

#[cfg(test)]
impl Wakes {
    /// Wakes made of plain channels, with no thread reading the terminal:
    /// a test sends keys, pastes and resizes through the [`WakeFeed`].
    pub(crate) fn plain(op_tx: &mpsc::Sender<AgentOp>) -> (Self, LoopSenders, WakeFeed) {
        let (key_tx, keys) = mpsc::unbounded_channel();
        let (paste_tx, pastes) = mpsc::unbounded_channel();
        let (resize_tx, resizes) = mpsc::unbounded_channel();
        let (local_tx, shell_ends) = mpsc::unbounded_channel();
        let (notice_tx, notices) = mpsc::unbounded_channel();
        let (pending_tx, replies) = mpsc::unbounded_channel();
        let wakes = Self {
            keys,
            pastes,
            resizes,
            shell_ends,
            notices,
            replies,
            _key_thread: std::thread::spawn(|| {}),
        };
        let senders = LoopSenders {
            op_tx: op_tx.clone(),
            local_tx,
            notice_tx,
            pending_tx,
        };
        let feed = WakeFeed {
            keys: key_tx,
            pastes: paste_tx,
            resizes: resize_tx,
        };
        (wakes, senders, feed)
    }
}

#[cfg(test)]
mod tests;
