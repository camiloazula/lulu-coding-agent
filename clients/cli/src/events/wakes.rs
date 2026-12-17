//! What wakes the run loop besides the agent: keys, pastes and resizes read
//! by a thread of their own, and the ends of the work the loop started off
//! itself (a `!cmd` run, a panel's background operation, an agent reply it
//! waits on without blocking).

use agent::AgentOp;
use crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use tokio::sync::mpsc;

use crate::app::App;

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
