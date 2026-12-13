//! What a capability adds to the system prompt: an [`Instruction`] for one
//! [`WorkflowStep`], at its [`Position`] among the others.

/// A step of the agent's workflow, the place in the system prompt where a
/// capability's guidance about its tools goes: the step in which the model
/// uses them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WorkflowStep {
    /// Look before answering or changing anything: read, search, map.
    Inspect,
    /// Change files.
    Modify,
    /// Run builds, tests and scripts.
    Test,
    /// Say what was done and what the verification showed.
    Report,
}

impl WorkflowStep {
    /// Every step, in workflow order.
    pub const ALL: [Self; 4] = [Self::Inspect, Self::Modify, Self::Test, Self::Report];

    /// The slot name the base instructions mark this step's place with:
    /// `{{inspect}}`, `{{modify}}`, `{{test}}`, `{{report}}`.
    #[must_use]
    pub fn marker(self) -> &'static str {
        match self {
            Self::Inspect => "{{inspect}}",
            Self::Modify => "{{modify}}",
            Self::Test => "{{test}}",
            Self::Report => "{{report}}",
        }
    }
}

/// Where an instruction sits among the others of its workflow step: the
/// reading order is the capability's to claim, not the registration order's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Position {
    /// Before the others: what the step starts with.
    First,
    /// Registration order, between the first and the last.
    #[default]
    Middle,
    /// After the others: how to read what the step produced.
    Last,
}

/// Guidance a capability contributes to the system prompt: text for one
/// workflow step, about the tools of that capability only (see
/// [`Capability::instructions`](crate::Capability::instructions)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub step: WorkflowStep,
    pub text: String,
    pub position: Position,
}

impl Instruction {
    #[must_use]
    pub fn new(step: WorkflowStep, text: impl Into<String>) -> Self {
        Self {
            step,
            text: text.into(),
            position: Position::Middle,
        }
    }

    /// Place this instruction before the others of its step.
    #[must_use]
    pub fn first(mut self) -> Self {
        self.position = Position::First;
        self
    }

    /// Place this instruction after the others of its step.
    #[must_use]
    pub fn last(mut self) -> Self {
        self.position = Position::Last;
        self
    }

    /// One instruction per non-empty line of `text`, all for `step`: a prompt
    /// file with a line per rule becomes a bullet per rule.
    #[must_use]
    pub fn lines(step: WorkflowStep, text: &str) -> Vec<Self> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| Self::new(step, line))
            .collect()
    }
}
