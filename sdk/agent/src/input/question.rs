//! The question a turn waits on, for every frontend: an
//! approval the permission capability asks (`AgentEvent::ApprovalRequest`),
//! what it previews of the call, its three choices, the safe one, and what
//! answering does.
//!
//! The words are [`crate::present`]'s (`ALLOW_ONCE`, `DENY_AND_SAY_WHY`, the
//! step's own `STEP_DENIED`); this module holds the rules a frontend must not
//! each decide again:
//!
//! - the choices, in order: `Allow once`, `Allow <rule> for this session`
//!   only when a rule can cover the call, `Deny, and tell Lulu why`;
//! - the safe choice ([`ApprovalChoice::SAFE`], what `esc` answers) is the deny, never
//!   an allow: a question that cannot be answered is not answered yes;
//! - a deny settles the call's step as denied through the turn reducer at
//!   once, and stops the turn ([`Prompt::answer`]);
//! - the title by verb, and the mode's reason for asking;
//! - what is previewed: a command and its folder, the diff of an edit that
//!   would apply, or one line.
//!
//! Nothing here draws: a frontend takes the preview and the words and gives
//! them a face.

use std::path::Path;
use std::time::Instant;

use capabilities_core::workspace_fs::is_unasked_share;
use capabilities_core::ToolIdentity;
use model::RiskFinding;
use serde_json::Value;

use crate::turn::{Transcript, Unstarted, Verb};
use crate::{present, AgentOp, ApprovalAnswer, ToolLabel};

/// The largest file a preview reads to show an edit's diff.
const PREVIEW_MAX_BYTES: u64 = 1024 * 1024;
/// A command shows at most this many lines in its preview.
pub const COMMAND_ROWS: usize = 3;

/// One choice of an approval, in the card's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalChoice {
    /// `Allow once` (`y`).
    AllowOnce,
    /// `Allow <rule> for this session` (`a`).
    AllowForSession,
    /// `Deny, and tell Lulu why` (`n`): the call is denied and the turn
    /// stops, so the input is yours to say why; your next message resumes.
    Deny,
}

impl ApprovalChoice {
    /// The answer a question gets when it is dismissed instead of answered
    /// (`esc`): the deny. Every frontend answers a dismissed approval with
    /// this and never with an allow.
    pub const SAFE: Self = Self::Deny;

    /// What the agent is told.
    #[must_use]
    pub const fn answer(self) -> ApprovalAnswer {
        match self {
            Self::AllowOnce => ApprovalAnswer::AllowOnce,
            Self::AllowForSession => ApprovalAnswer::AllowForSession,
            Self::Deny => ApprovalAnswer::Deny,
        }
    }
}

/// What an approval shows of the call it asks about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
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

/// The permission mode, as far as a question words its reason. The mode
/// itself belongs to the permission capability, which the SDK may not use:
/// a frontend maps its mode to this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionMode {
    /// Asks before edits and before a command that changes the machine or
    /// reads beyond the workspace; a command that only reads inside it runs.
    Manual,
    /// Asks only for what the classifier did not clear.
    Auto,
    /// Asks for nothing but what no mode clears (a skill).
    Bypass,
}

/// An approval the running turn waits on.
#[derive(Clone, Debug)]
pub struct Prompt {
    pub approval_id: u64,
    pub tool_name: String,
    /// What `Allow … for this session` covers (`cargo test`); `None`: that
    /// choice is not offered.
    pub session_rule: Option<String>,
    /// The call as its step row says it: the label the tool declared
    /// on `ToolStart` when the frontend has it ([`Self::with_label`]), else
    /// a canonical tool's own or the name made readable.
    pub label: ToolLabel,
    /// The call's arguments, as the agent sent them: a step settled from the
    /// question (a deny before the call's start arrived) is drawn from them.
    pub args: Value,
    /// The call this question gates (`ApprovalRequest::call_id`): a deny
    /// settles its step at once ([`Self::with_call_id`]).
    pub call_id: Option<String>,
    /// What made the gate judge the call risky ([`Self::with_findings`]):
    /// one row under the command for each ([`present::risk_row`]).
    pub findings: Vec<RiskFinding>,
    pub preview: Preview,
    /// How the shell guard read a command ([`present::reading_rows`]), for
    /// a frontend that opens `why am I asked?`; empty for any other call.
    reading: Vec<String>,
    /// The focused choice's index in [`Self::choices`].
    focus: usize,
}

impl Prompt {
    /// The approval for `tool_name(args)`, its preview read against
    /// `workspace` (an edit's file is read once, here).
    #[must_use]
    pub fn new(
        approval_id: u64,
        tool_name: String,
        args: Value,
        session_rule: Option<String>,
        workspace: &Path,
    ) -> Self {
        let preview = preview(&tool_name, &args, workspace);
        let reading = match (&preview, args.get("command").and_then(Value::as_str)) {
            (Preview::Command { .. }, Some(command)) => present::reading_rows(command, workspace),
            _ => Vec::new(),
        };
        Self {
            approval_id,
            label: capabilities_core::tool_label(&tool_name, &args),
            tool_name,
            session_rule,
            preview,
            args,
            call_id: None,
            findings: Vec::new(),
            reading,
            focus: 0,
        }
    }

    /// How the shell guard read the command, one row per line of its
    /// account ([`present::reading_rows`]); empty for any other call.
    #[must_use]
    pub fn reading_rows(&self) -> &[String] {
        &self.reading
    }

    /// The same approval, for the call `call_id`.
    #[must_use]
    pub fn with_call_id(mut self, call_id: String) -> Self {
        self.call_id = Some(call_id);
        self
    }

    /// The same approval, with what made the gate judge the call risky.
    #[must_use]
    pub fn with_findings(mut self, findings: Vec<RiskFinding>) -> Self {
        self.findings = findings;
        self
    }

    /// The rows under the command, one per finding ([`present::risk_row`]).
    #[must_use]
    pub fn risk_rows(&self) -> Vec<String> {
        self.findings.iter().map(present::risk_row).collect()
    }

    /// The same approval, its call named by the label its step row shows.
    #[must_use]
    pub fn with_label(mut self, label: ToolLabel) -> Self {
        self.label = label;
        self
    }

    /// The choices, in order: `Allow … for this session` only when a rule
    /// can cover the call.
    #[must_use]
    pub fn choices(&self) -> Vec<ApprovalChoice> {
        let mut choices = vec![ApprovalChoice::AllowOnce];
        if self.session_rule.is_some() {
            choices.push(ApprovalChoice::AllowForSession);
        }
        choices.push(ApprovalChoice::Deny);
        choices
    }

    /// The focused choice.
    #[must_use]
    pub fn focused(&self) -> ApprovalChoice {
        let choices = self.choices();
        choices[self.focus.min(choices.len() - 1)]
    }

    /// Move the focus up or down, stopping at the ends.
    pub fn move_focus(&mut self, down: bool) {
        let last = self.choices().len() - 1;
        self.focus = if down {
            (self.focus + 1).min(last)
        } else {
            self.focus.saturating_sub(1)
        };
    }

    /// The words of `Allow … for this session` for this call, when it has a
    /// rule.
    #[must_use]
    pub fn allow_for_session(&self) -> Option<String> {
        self.session_rule.as_deref().map(present::allow_for_session)
    }

    /// The title: `Run a command?`, `Edit a file?`,
    /// `Create a file?`, `Use a skill?`, else the step's own words as a
    /// question (`Fetch docs.rs/ratatui?`, `Describe shot.png?`).
    #[must_use]
    pub fn title(&self) -> String {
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
    #[must_use]
    pub fn is_skill(&self) -> bool {
        ToolIdentity::parse(&self.tool_name) == Some(ToolIdentity::UseSkill)
    }

    /// Why Lulu asks: the mode that asks. `None` when no mode does (bypass).
    #[must_use]
    pub fn reason(&self, mode: PermissionMode) -> Option<String> {
        if self.is_skill() {
            return Some("project skills ask before they run".to_string());
        }
        let what = match Verb::of(&self.tool_name) {
            Some(Verb::Run) => "commands",
            Some(Verb::Edit | Verb::Create) => "edits",
            _ => "this tool",
        };
        match mode {
            PermissionMode::Manual => Some(format!("manual mode asks before {what}")),
            PermissionMode::Auto => Some("auto mode did not clear this".to_string()),
            PermissionMode::Bypass => None,
        }
    }

    /// Settle what answering with `choice` settles in `transcript`: the turn
    /// stops waiting on you now, whatever you chose (the trace's wait ends
    /// here, [`Transcript::answered`]), and a deny settles the call's step as
    /// denied now, because the stop that follows usually ends the turn before
    /// the call's own end arrives. Nothing else settles anything.
    pub fn settle(&self, choice: ApprovalChoice, transcript: &mut Transcript) {
        self.settle_at(choice, transcript, Instant::now());
    }

    /// [`Self::settle`], answered at `at` on the frontend's own clock (a
    /// held one, in a scripted window).
    pub fn settle_at(&self, choice: ApprovalChoice, transcript: &mut Transcript, at: Instant) {
        if let Some(call_id) = &self.call_id {
            transcript.answer_question(
                call_id,
                choice.answer(),
                Unstarted::new(
                    self.tool_name.clone(),
                    self.label.clone(),
                    self.args.clone(),
                ),
                at,
            );
        }
    }

    /// Answer with `choice`: settle the step ([`Self::settle`]) and give the
    /// ops to send, the answer and, after a deny, the stop
    /// ([`AgentOp::answer_approval`]).
    #[must_use]
    pub fn answer(&self, choice: ApprovalChoice, transcript: &mut Transcript) -> Vec<AgentOp> {
        self.answer_at(choice, transcript, Instant::now())
    }

    /// [`Self::answer`], answered at `at` on the frontend's own clock.
    #[must_use]
    pub fn answer_at(
        &self,
        choice: ApprovalChoice,
        transcript: &mut Transcript,
        at: Instant,
    ) -> Vec<AgentOp> {
        self.settle_at(choice, transcript, at);
        AgentOp::answer_approval(self.approval_id, choice.answer())
    }
}

/// What the question previews of `tool_name(args)`.
fn preview(tool_name: &str, args: &Value, workspace: &Path) -> Preview {
    let text = |key: &str| args.get(key).and_then(Value::as_str);
    let summary = || Preview::Summary(present::approval_summary(tool_name, args));
    match ToolIdentity::parse(tool_name) {
        Some(ToolIdentity::Bash) => Preview::Command {
            lines: text("command")
                .unwrap_or("")
                .lines()
                .map(str::to_string)
                .collect(),
            dir: present::folder(workspace, std::env::home_dir().as_deref()),
        },
        Some(identity @ (ToolIdentity::Edit | ToolIdentity::Write)) => {
            let Some(path) = text("path") else {
                return summary();
            };
            let file = workspace.join(path);
            // The question is not answered yet: a share is not opened for it.
            if is_unasked_share(&file, &[workspace.to_path_buf()]) {
                return summary();
            }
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

#[cfg(test)]
mod tests;
