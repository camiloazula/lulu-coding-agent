//! The questions the TUI asks: an approval a running
//! turn waits on, and a confirmation before a destructive action.
//! `tui::question_card` draws them as the question card.
//!
//! What an approval is (its choices, the safe one, its title and reason, its
//! preview, what a deny settles) is `agent::question`'s, the same in every
//! frontend. What stays here is what only the terminal does: the keys the
//! choices are bound to, the rows a preview takes, and the diff drawn once
//! per width.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::path::Path;

use agent::question::{PermissionMode, Prompt};
use agent::ToolLabel;
use capability_permission::Mode;
use serde_json::Value;

use crate::app::App;
use crate::keymap::Action;
use crate::turn::diff_render::{self, Diff};

pub(crate) use agent::question::{ApprovalChoice, Preview, COMMAND_ROWS};

/// The card's diff folds after this many rows, so the card, the input and
/// the status row fit an 80 × 24 terminal together.
pub(crate) const DIFF_ROWS: usize = 6;

/// The key action a choice's letter is bound to.
pub(crate) const fn action_of(choice: ApprovalChoice) -> Action {
    match choice {
        ApprovalChoice::AllowOnce => Action::Allow,
        ApprovalChoice::AllowForSession => Action::AllowForSession,
        ApprovalChoice::Deny => Action::Deny,
    }
}

/// The choice a key action picks, if it is one.
pub(crate) fn choice_of(action: Action) -> Option<ApprovalChoice> {
    [
        ApprovalChoice::AllowOnce,
        ApprovalChoice::AllowForSession,
        ApprovalChoice::Deny,
    ]
    .into_iter()
    .find(|choice| action_of(*choice) == action)
}

/// The permission mode, as a question words its reason.
const fn permission_mode(mode: Mode) -> PermissionMode {
    match mode {
        Mode::Manual => PermissionMode::Manual,
        Mode::Auto => PermissionMode::Auto,
        Mode::Bypass => PermissionMode::Bypass,
    }
}

/// An approval the running turn waits on (`AgentEvent::ApprovalRequest`).
#[derive(Debug)]
pub(crate) struct ApprovalPrompt {
    prompt: Prompt,
    preview_rows: usize,
    /// The preview's diff at the width it was drawn for.
    diff: RefCell<Option<(usize, Diff)>>,
}

impl Deref for ApprovalPrompt {
    type Target = Prompt;

    fn deref(&self) -> &Prompt {
        &self.prompt
    }
}

impl DerefMut for ApprovalPrompt {
    fn deref_mut(&mut self) -> &mut Prompt {
        &mut self.prompt
    }
}

impl ApprovalPrompt {
    /// The approval for `tool_name(args)`, its preview read against
    /// `workspace` (an edit's file is read once, here). The call's raw
    /// arguments, forwarded verbatim from the agent, become the preview and
    /// the label.
    pub(crate) fn new(
        approval_id: u64,
        tool_name: String,
        args: Value,
        session_rule: Option<String>,
        workspace: &Path,
    ) -> Self {
        Self::of(Prompt::new(
            approval_id,
            tool_name,
            args,
            session_rule,
            workspace,
        ))
    }

    fn of(prompt: Prompt) -> Self {
        Self {
            preview_rows: rows_of(&prompt.preview),
            prompt,
            diff: RefCell::new(None),
        }
    }

    /// The same approval, for the call `call_id`.
    #[must_use]
    pub(crate) fn with_call_id(mut self, call_id: String) -> Self {
        self.prompt = self.prompt.with_call_id(call_id);
        self
    }

    /// The same approval, with what made the gate judge the call risky: a
    /// row under the command for each.
    #[must_use]
    pub(crate) fn with_findings(mut self, findings: Vec<agent::model::RiskFinding>) -> Self {
        self.prompt = self.prompt.with_findings(findings);
        self.preview_rows = rows_of(&self.prompt.preview) + self.prompt.findings.len();
        self
    }

    /// The same approval, its call named by the label its step row shows.
    #[must_use]
    pub(crate) fn with_label(mut self, label: ToolLabel) -> Self {
        self.prompt = self.prompt.with_label(label);
        self
    }

    /// The approval the agent would send for `tool_name(args)`: the session
    /// rule it names comes from the same `SessionRule`, the preview is read
    /// against the current directory.
    #[cfg(test)]
    pub(crate) fn for_test(approval_id: u64, tool_name: &str, args: Value) -> Self {
        Self::for_test_in(
            approval_id,
            tool_name,
            args,
            &std::env::current_dir().unwrap_or_default(),
        )
    }

    /// [`Self::for_test`] against the directory `cwd`, for a test whose rows
    /// depend on how long the path is (the checkout's own path must not).
    #[cfg(test)]
    pub(crate) fn for_test_in(approval_id: u64, tool_name: &str, args: Value, cwd: &Path) -> Self {
        let session_rule = agent::capabilities_core::SessionRule::for_call(tool_name, &args)
            .map(|rule| rule.words().to_string());
        Self::new(approval_id, tool_name.to_string(), args, session_rule, cwd)
    }

    /// Why Lulu asks, for the title row's right side: the mode that asks.
    pub(crate) fn reason(&self, mode: Mode) -> Option<String> {
        self.prompt.reason(permission_mode(mode))
    }

    /// The preview's diff at `width` (an edit or write only), drawn once
    /// per width: highlighting a file on every frame would be wasted work.
    pub(crate) fn diff(&self, width: usize) -> Option<Diff> {
        let Preview::File {
            path,
            before,
            after,
        } = &self.prompt.preview
        else {
            return None;
        };
        let mut drawn = self.diff.borrow_mut();
        if drawn.as_ref().is_none_or(|(at, _)| *at != width) {
            let diff = diff_render::preview(path, before.as_deref(), after, width, DIFF_ROWS);
            *drawn = Some((width, diff));
        }
        drawn.as_ref().map(|(_, diff)| diff.clone())
    }

    /// The rows the preview takes, whatever the width (rows are cut to
    /// fit, never wrapped).
    pub(crate) const fn preview_rows(&self) -> usize {
        self.preview_rows
    }
}

/// The rows `preview` takes: counted once, as a diff's count needs the diff.
fn rows_of(preview: &Preview) -> usize {
    match preview {
        Preview::Command { lines, .. } => {
            let shown = lines.len().clamp(1, COMMAND_ROWS);
            // The command, `… N more lines` when it is longer, `in <dir>`.
            shown + usize::from(lines.len() > COMMAND_ROWS) + 1
        }
        // The path and counts row, then the diff.
        Preview::File {
            path,
            before,
            after,
        } => {
            1 + diff_render::preview(path, before.as_deref(), after, 80, DIFF_ROWS)
                .rows
                .len()
        }
        Preview::Summary(_) => 1,
    }
}

/// An action waiting on a confirmation: a destructive one (`enter delete ·
/// esc keep`), or a trust (`y trust · esc keep asking`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Confirmation {
    /// `Delete session 3fa2c1`: asked with `?`.
    pub(crate) question: String,
    /// What is being deleted, after the question in `muted`.
    pub(crate) detail: String,
    pub(crate) action: Confirmed,
}

/// What a confirmation does on its yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Confirmed {
    /// Delete the saved session with this id.
    DeleteSession(String),
    /// Delete the worktree `name` of `workspace` with the files in it that are
    /// not committed: asked after a session in it was deleted.
    RemoveWorktree {
        workspace: std::path::PathBuf,
        name: String,
    },
    /// Remove the skill the question named, by its name and its folder, from
    /// lulu's own folder (`/skills remove`).
    RemoveSkill(capability_skills::ops::Removal),
    /// Remove the plugin the question named, by its name and its folder, from
    /// a plugin root (`/plugins remove`).
    RemovePlugin(lulu_sdk::capabilities::plugins::ops::Removal),
    /// Trust the project plugin that was listed, as it was listed
    /// (`/plugins trust`).
    TrustPlugin(lulu_sdk::capabilities::plugins::ops::TrustAsk),
}

impl App {
    /// Whether the card on the screen asks to trust a plugin.
    pub(crate) fn shows_trust_card(&self) -> bool {
        self.turn.approval_prompt.is_none()
            && self.detail.is_none()
            && self
                .confirmation
                .as_ref()
                .is_some_and(|asked| matches!(asked.action, Confirmed::TrustPlugin(_)))
    }
}

#[cfg(test)]
mod tests;
