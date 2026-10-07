//! The questions the TUI asks (design spec §9.11): an approval a running
//! turn waits on, and a confirmation before a destructive action.
//! `tui::question` draws them as the question card.

use std::cell::RefCell;
use std::path::Path;

use agent::capabilities_core::ToolIdentity;
use agent::{ApprovalAnswer, ToolLabel};
use capability_permission::Mode;
use serde_json::Value;

use crate::keymap::Action;
use crate::turn::diff_render::{self, Diff};
use crate::turn::step::Verb;

/// The largest file a preview reads to show an edit's diff.
const PREVIEW_MAX_BYTES: u64 = 1024 * 1024;
/// A command shows at most this many lines in its preview.
pub(crate) const COMMAND_ROWS: usize = 3;
/// The card's diff folds after this many rows, so the card, the input and
/// the status line fit an 80 × 24 terminal together.
pub(crate) const DIFF_ROWS: usize = 6;

/// One choice of an approval, in the card's order (§9.11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// `Allow once` (`y`).
    AllowOnce,
    /// `Allow <program> for this session` (`a`).
    AllowForSession,
    /// `Deny, and tell Lulu why` (`n`): the call is denied and the turn
    /// stops, so the input is yours to say why; your next message resumes.
    Deny,
}

impl Choice {
    /// The action the choice's letter is bound to.
    pub(crate) const fn action(self) -> Action {
        match self {
            Self::AllowOnce => Action::Allow,
            Self::AllowForSession => Action::AllowForSession,
            Self::Deny => Action::Deny,
        }
    }

    /// The choice an action picks, if it is one.
    pub(crate) fn of(action: Action) -> Option<Self> {
        [Self::AllowOnce, Self::AllowForSession, Self::Deny]
            .into_iter()
            .find(|choice| choice.action() == action)
    }

    /// What the agent is told.
    pub(crate) const fn answer(self) -> ApprovalAnswer {
        match self {
            Self::AllowOnce => ApprovalAnswer::AllowOnce,
            Self::AllowForSession => ApprovalAnswer::AllowForSession,
            Self::Deny => ApprovalAnswer::Deny,
        }
    }
}

/// What an approval shows of the call it asks about.
#[derive(Debug)]
pub(crate) enum Preview {
    /// A command: its lines, and the folder it runs in (`~/…`).
    Command { lines: Vec<String>, dir: String },
    /// An edit or write: the file now (`None`: the call creates it) and the
    /// file after the call.
    File {
        path: String,
        before: Option<String>,
        after: String,
    },
    /// One line summing the call up.
    Summary(String),
}

/// An approval the running turn waits on (`AgentEvent::ApprovalRequest`).
#[derive(Debug)]
pub(crate) struct ApprovalPrompt {
    pub(crate) approval_id: u64,
    pub(crate) tool_name: String,
    /// What `Allow … for this session` covers (`cargo test`); `None`: that
    /// choice is not offered.
    pub(crate) session_rule: Option<String>,
    /// The call as its step row says it (§9.6): the label the tool declared
    /// on `ToolStart` when the TUI has it ([`Self::with_label`]), else a
    /// canonical tool's own or the name made readable.
    pub(crate) label: ToolLabel,
    /// The call's arguments, as the agent sent them: a step settled from
    /// the card (a deny before the call's start arrived) is drawn from them.
    pub(crate) args: Value,
    /// The call this card gates (`ApprovalRequest::call_id`): a deny settles
    /// its step at once ([`Self::with_call_id`]).
    pub(crate) call_id: Option<String>,
    pub(crate) preview: Preview,
    preview_rows: usize,
    /// The focused choice's index in [`Self::choices`].
    focus: usize,
    /// The preview's diff at the width it was drawn for.
    diff: RefCell<Option<(usize, Diff)>>,
}

impl ApprovalPrompt {
    /// The approval for `tool_name(args)`, its preview read against
    /// `workspace` (an edit's file is read once, here). The call's raw
    /// arguments, forwarded verbatim from the agent, become the preview and
    /// the label; the CLI owns that.
    pub(crate) fn new(
        approval_id: u64,
        tool_name: String,
        args: Value,
        session_rule: Option<String>,
        workspace: &Path,
    ) -> Self {
        let preview = preview(&tool_name, &args, workspace);
        Self {
            approval_id,
            label: agent::capabilities_core::tool_label(&tool_name, &args),
            tool_name,
            session_rule,
            preview_rows: rows_of(&preview),
            preview,
            args,
            call_id: None,
            focus: 0,
            diff: RefCell::new(None),
        }
    }

    /// The same approval, for the call `call_id`.
    #[must_use]
    pub(crate) fn with_call_id(mut self, call_id: String) -> Self {
        self.call_id = Some(call_id);
        self
    }

    /// The same approval, its call named by the label its step row shows.
    #[must_use]
    pub(crate) fn with_label(mut self, label: ToolLabel) -> Self {
        self.label = label;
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

    /// The choices, in order: `Allow … for this session` only when a rule
    /// can cover the call.
    pub(crate) fn choices(&self) -> Vec<Choice> {
        let mut choices = vec![Choice::AllowOnce];
        if self.session_rule.is_some() {
            choices.push(Choice::AllowForSession);
        }
        choices.push(Choice::Deny);
        choices
    }

    pub(crate) fn focused(&self) -> Choice {
        let choices = self.choices();
        choices[self.focus.min(choices.len() - 1)]
    }

    /// Move the focus up or down, stopping at the ends.
    pub(crate) fn move_focus(&mut self, down: bool) {
        let last = self.choices().len() - 1;
        self.focus = if down {
            (self.focus + 1).min(last)
        } else {
            self.focus.saturating_sub(1)
        };
    }

    /// The card's title (design spec §9.11): `Run a command?`, `Edit a file?`,
    /// `Create a file?`, `Use a skill?`, else the step's own words as a
    /// question (`Fetch docs.rs/ratatui?`, `Describe shot.png?`).
    pub(crate) fn title(&self) -> String {
        let writes_over = matches!(
            self.preview,
            Preview::File {
                before: Some(_),
                ..
            }
        );
        if self.is_skill() {
            return "Use a skill?".to_string();
        }
        match Verb::of(&self.tool_name) {
            Some(Verb::Run) => "Run a command?".to_string(),
            Some(Verb::Edit) => "Edit a file?".to_string(),
            Some(Verb::Create) if writes_over => "Edit a file?".to_string(),
            Some(Verb::Create) => "Create a file?".to_string(),
            // Any other tool asks in its step's own words: `Describe
            // shot.png?`, `Search issues github: lulu?`.
            _ => format!("{}?", self.label.text()),
        }
    }

    /// The skills capability's trust prompt, asked through the approval
    /// channel as a `use_skill` call.
    fn is_skill(&self) -> bool {
        ToolIdentity::parse(&self.tool_name) == Some(ToolIdentity::UseSkill)
    }

    /// Why Lulu asks, for the title row's right side: the mode that asks.
    pub(crate) fn reason(&self, mode: Mode) -> Option<String> {
        if self.is_skill() {
            return Some("project skills ask before they run".to_string());
        }
        let what = match Verb::of(&self.tool_name) {
            Some(Verb::Run) => "commands",
            Some(Verb::Edit | Verb::Create) => "edits",
            _ => "this tool",
        };
        match mode {
            Mode::Default => Some(format!("default mode asks before {what}")),
            Mode::Auto => Some("auto mode did not clear this".to_string()),
            Mode::Bypass => None,
        }
    }

    /// The preview's diff at `width` (an edit or write only), drawn once
    /// per width: highlighting a file on every frame would be wasted work.
    pub(crate) fn diff(&self, width: usize) -> Option<Diff> {
        let Preview::File {
            path,
            before,
            after,
        } = &self.preview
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

/// What the card previews of `tool_name(args)`.
fn preview(tool_name: &str, args: &Value, workspace: &Path) -> Preview {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let summary = || Preview::Summary(crate::turn::render::approval_summary(tool_name, args));
    match ToolIdentity::parse(tool_name) {
        Some(ToolIdentity::Bash) => Preview::Command {
            lines: text("command")
                .unwrap_or("")
                .lines()
                .map(str::to_string)
                .collect(),
            dir: crate::format::home(workspace, std::env::home_dir().as_deref()),
        },
        Some(identity @ (ToolIdentity::Edit | ToolIdentity::Write)) => {
            let Some(path) = text("path") else {
                return summary();
            };
            let file = workspace.join(path);
            let now = read_small(&file);
            let change = if identity == ToolIdentity::Edit {
                edited(now, text("old_str"), text("new_str"))
            } else {
                written(&file, now, text("content"))
            };
            match change {
                Some((before, after)) => Preview::File {
                    path: path.to_string(),
                    before,
                    after,
                },
                None => summary(),
            }
        }
        _ => summary(),
    }
}

/// The file's text, when it is small enough to preview.
fn read_small(file: &Path) -> Option<String> {
    let size = std::fs::metadata(file).ok()?.len();
    (size <= PREVIEW_MAX_BYTES)
        .then(|| std::fs::read_to_string(file).ok())
        .flatten()
}

/// An edit's before and after, when `old` occurs exactly once (the edit
/// tool's own rule; otherwise it fails, and there is no diff to show).
fn edited(
    now: Option<String>,
    old: Option<&str>,
    new: Option<&str>,
) -> Option<(Option<String>, String)> {
    let (now, old, new) = (now?, old?, new?);
    if old.is_empty() || now.matches(old).count() != 1 {
        return None;
    }
    let after = now.replacen(old, new, 1);
    Some((Some(now), after))
}

/// A write's before (`None`: a new file) and after.
fn written(
    file: &Path,
    now: Option<String>,
    content: Option<&str>,
) -> Option<(Option<String>, String)> {
    let content = content?.to_string();
    match now {
        Some(now) => Some((Some(now), content)),
        // A file that exists but cannot be previewed is no new file.
        None if file.exists() => None,
        None => Some((None, content)),
    }
}

/// A destructive action waiting on a confirmation (§9.11: `enter delete ·
/// esc keep`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Confirmation {
    /// `Delete session 3fa2c1`: asked with `?`.
    pub(crate) question: String,
    /// What is being deleted, after the question in `muted`.
    pub(crate) detail: String,
    pub(crate) action: Confirmed,
}

/// What a confirmation does on `enter`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Confirmed {
    /// Delete the saved session with this id.
    DeleteSession(String),
}

#[cfg(test)]
mod tests;
