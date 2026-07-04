//! Submit handler — slash dispatch, !shell-bang, normal chat kick-off.

use std::time::Duration;

use engine::EngineOp;
use model::Part;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::PendingReplySender;
use crate::slash;
use crate::slash::SlashAction;
use crate::turn::TurnBlock;

/// Hard cap on a `!cmd` shell escape so a runaway command (`!sleep 999`,
/// `!cat /dev/zero`) can't tie up the spawned task forever.
const LOCAL_SHELL_TIMEOUT: Duration = Duration::from_mins(2);

/// Spawn a `!cmd` shell escape off the run loop. The command output is
/// delivered back as a `System` block over `local_tx`, which the run loop
/// drains and pushes into scrollback. Running it on a task (rather than
/// awaiting inline) keeps the UI responsive while the command runs.
pub(crate) fn spawn_local_shell(cmd: String, local_tx: &mpsc::UnboundedSender<TurnBlock>) {
    let local_tx = local_tx.clone();
    tokio::spawn(async move {
        let run = tokio::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .output();
        let result_text = match tokio::time::timeout(LOCAL_SHELL_TIMEOUT, run).await {
            Ok(Ok(o)) => {
                let out = String::from_utf8_lossy(&o.stdout).into_owned();
                let err = String::from_utf8_lossy(&o.stderr).into_owned();
                format!("$ {cmd}\n{out}{err}")
            }
            Ok(Err(e)) => format!("$ {cmd}\nError: {e}"),
            Err(_) => format!(
                "$ {cmd}\nError: command timed out after {}s",
                LOCAL_SHELL_TIMEOUT.as_secs()
            ),
        };
        // Receiver gone only if the loop is shutting down — nothing to do.
        let _ = local_tx.send(TurnBlock::System { text: result_text });
    });
}

pub(crate) async fn handle_submit(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    local_tx: &mpsc::UnboundedSender<TurnBlock>,
    pending_tx: &PendingReplySender,
    text: String,
    images: Vec<Part>,
) -> SlashAction {
    let trimmed = text.trim();
    // A leading '/' is a slash command ONLY when its verb is one lulu actually
    // dispatches (`slash::is_known_verb` — the same set as `handle_slash`). This
    // is what lets a dropped/absolute file path (`/Users/me/shot.png`) fall
    // through to normal chat, where `expand_at_refs` inlines it as an image —
    // instead of failing as an "unknown command". We do NOT mutate the paste or
    // auto-`@`-prefix anything (that would silently read files; see git history).
    if let Some(rest) = trimmed.strip_prefix('/') {
        let verb = rest.split_whitespace().next().unwrap_or("");
        if slash::is_known_verb(app, verb) {
            // Echo the typed command as its own turn before dispatching, so the
            // transcript shows the command above its `→` response (matching how
            // `!cmd` and normal prompts echo their input).
            app.pending_blocks
                .push(TurnBlock::UserBar { text: text.clone() });
            return slash::handle_slash(app, op_tx, pending_tx, trimmed).await;
        }
        // Unknown verb → fall through to chat (a path, or a message that just
        // starts with '/').
    }

    // !cmd — run shell command locally. Output goes to scrollback only;
    // we do NOT round-trip through the model. The user typed the command
    // themselves, so it is authorized by definition — no approval gate (a
    // `!cmd` is the user's own action, not a tool call the model proposed).
    // We still spawn it off the run loop so a slow command can't freeze the
    // UI.
    if let Some(cmd) = text.trim().strip_prefix('!') {
        let cmd = cmd.to_string();
        app.pending_blocks
            .push(TurnBlock::UserBar { text: text.clone() });
        spawn_local_shell(cmd, local_tx);
        return SlashAction::Continue;
    }

    // Normal chat: echo the user input as its own block (lands in scrollback
    // immediately), then kick the engine. The model's response blocks will
    // stream into the viewport's active region from here on.
    app.pending_blocks
        .push(TurnBlock::UserBar { text: text.clone() });
    app.start_stream();
    op_tx.send(EngineOp::Chat { text, images }).await.ok();
    SlashAction::Continue
}
