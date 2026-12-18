//! The kinds of the Trace view's nodes: the shape in each one's tile and
//! the colour it is painted in.

use agent::turn::trace::{NodeKind, TurnStatus};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{px, Styled as _};

use super::{Glyph, PageIcon, SIZE};
use crate::theme::{Colour, Role, Tokens};
use crate::{help_sections, nav_sections};

/// The type of a node of the Trace view (`app.md` §5, "A node of the Trace
/// view"): the shape in its tile, painted in the kind's colour. Where the
/// window already has a shape for the same meaning, the kind takes that one
/// from the glyph or the section that owns it ([`TraceNodeKind::owner`]); the rest
/// are shapes no other family uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceNodeKind {
    /// Your message.
    You,
    /// What a request was sent, where it changed.
    Prompt,
    /// A request to the model.
    Request,
    /// A thought of a request.
    Thinking,
    /// Text a request wrote; the answer.
    Text,
    /// A reply sent back for another pass.
    Draft,
    /// A call that reads a file.
    Read,
    /// A call that searches the files.
    Search,
    /// A call that writes or edits a file.
    Write,
    /// A command run: the model's `bash`, or your own `!cmd`.
    Run,
    /// A search of the web, or a page fetched from it.
    Web,
    /// A call to an MCP server's tool (a tool with no identity).
    Mcp,
    /// A skill loaded.
    Skill,
    /// Any other call.
    Tool,
    /// Calls of one reply folded into one node.
    Fold,
    /// The turn waiting on you.
    Waiting,
    /// A slow hook.
    Hook,
    /// Lulu speaking to the model on its own: a guard's nudge.
    Nudge,
    /// A change to the session: the model, a setting, the tools.
    Setting,
    /// What a turn's trace could not place, counted.
    Unplaced,
    /// The conversation compacted, or something cut.
    Context,
    /// The turn's end: done.
    Done,
    /// The turn's end: failed.
    Failed,
    /// The turn's end: stopped by you.
    Stopped,
    /// The turn's end: stopped early.
    StoppedEarly,
}

/// Where a [`TraceNodeKind`] takes a shape another family already gives the same
/// meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Glyph(Glyph),
    Page(PageIcon),
}

impl TraceNodeKind {
    /// Every kind.
    pub const ALL: [Self; 25] = [
        Self::You,
        Self::Prompt,
        Self::Request,
        Self::Thinking,
        Self::Text,
        Self::Draft,
        Self::Read,
        Self::Search,
        Self::Write,
        Self::Run,
        Self::Web,
        Self::Mcp,
        Self::Skill,
        Self::Tool,
        Self::Fold,
        Self::Waiting,
        Self::Hook,
        Self::Nudge,
        Self::Setting,
        Self::Context,
        Self::Unplaced,
        Self::Done,
        Self::Failed,
        Self::Stopped,
        Self::StoppedEarly,
    ];

    /// The kind of a node of the trace. A call's comes from what ran it (its
    /// tool's identity, or your `!cmd`), never from the tool's name.
    #[must_use]
    pub fn of(kind: &NodeKind) -> Self {
        use agent::capabilities_core::ToolIdentity as Id;
        use agent::present::StepSource;
        match kind {
            NodeKind::You => Self::You,
            NodeKind::Prompt(_) => Self::Prompt,
            NodeKind::Request(_) => Self::Request,
            NodeKind::Thinking => Self::Thinking,
            NodeKind::Text { .. } => Self::Text,
            NodeKind::Draft { .. } => Self::Draft,
            NodeKind::Tool(facts) => match facts.family {
                StepSource::Shell | StepSource::Call(Some(Id::Bash | Id::Wait | Id::Stop)) => {
                    Self::Run
                }
                StepSource::Call(None) => Self::Mcp,
                StepSource::Call(Some(Id::Read)) => Self::Read,
                StepSource::Call(Some(Id::TextSearch | Id::AstSearch)) => Self::Search,
                StepSource::Call(Some(Id::Write | Id::Edit)) => Self::Write,
                StepSource::Call(Some(Id::WebSearch | Id::WebFetch)) => Self::Web,
                StepSource::Call(Some(Id::UseSkill)) => Self::Skill,
                StepSource::Call(Some(Id::RepoMap | Id::DetectLanguages)) => Self::Tool,
            },
            NodeKind::Fold { .. } => Self::Fold,
            NodeKind::Waiting { .. } => Self::Waiting,
            NodeKind::Hook => Self::Hook,
            NodeKind::Context(_) => Self::Context,
            NodeKind::Nudge(_) => Self::Nudge,
            NodeKind::Setting(_) => Self::Setting,
            NodeKind::Unplaced(_) => Self::Unplaced,
            NodeKind::End(TurnStatus::Done) => Self::Done,
            NodeKind::End(TurnStatus::Failed) => Self::Failed,
            NodeKind::End(TurnStatus::Cancelled) => Self::Stopped,
            // A turn has its end only once it ended; one that has not reads
            // as one that did not finish.
            NodeKind::End(TurnStatus::Incomplete | TurnStatus::Running) => Self::StoppedEarly,
        }
    }

    /// The glyph or the section whose shape this kind takes, the same
    /// meaning: `None` for a shape of the kind's own.
    #[must_use]
    pub const fn owner(self) -> Option<Owner> {
        use nav_sections::NavSection;
        match self {
            Self::Request => Some(Owner::Page(PageIcon::Settings(NavSection::Defaults))),
            Self::Thinking => Some(Owner::Glyph(Glyph::Reasoning)),
            Self::Draft => Some(Owner::Glyph(Glyph::Retried)),
            Self::Web => Some(Owner::Page(PageIcon::Settings(NavSection::WebSearch))),
            Self::Mcp => Some(Owner::Page(PageIcon::Settings(NavSection::Mcp))),
            Self::Skill => Some(Owner::Page(PageIcon::Settings(NavSection::Skills))),
            Self::Tool => Some(Owner::Page(PageIcon::Help(
                help_sections::HelpSection::Tools,
            ))),
            Self::Waiting => Some(Owner::Glyph(Glyph::Waiting)),
            Self::Done => Some(Owner::Glyph(Glyph::Done)),
            Self::Failed => Some(Owner::Glyph(Glyph::Failed)),
            Self::Stopped => Some(Owner::Glyph(Glyph::StoppedByYou)),
            Self::StoppedEarly => Some(Owner::Glyph(Glyph::StoppedEarly)),
            Self::You
            | Self::Prompt
            | Self::Text
            | Self::Read
            | Self::Search
            | Self::Write
            | Self::Run
            | Self::Fold
            | Self::Hook
            | Self::Nudge
            | Self::Setting
            | Self::Context
            | Self::Unplaced => None,
        }
    }

    /// The shape in the kind's tile: its owner's, or its own.
    #[must_use]
    pub fn shape(self) -> IconName {
        match self.owner() {
            Some(Owner::Glyph(glyph)) => glyph.shape(),
            Some(Owner::Page(page)) => page.shape(),
            None => match self {
                Self::You => IconName::MessageCircle,
                Self::Prompt => IconName::FileSliders,
                Self::Text => IconName::TextAlignStart,
                Self::Read => IconName::FileText,
                Self::Search => IconName::TextSearch,
                Self::Write => IconName::FilePenLine,
                Self::Run => IconName::SquareTerminal,
                Self::Fold => IconName::Layers,
                Self::Hook => IconName::Webhook,
                Self::Nudge => IconName::Reply,
                Self::Setting => IconName::SlidersVertical,
                Self::Unplaced => IconName::CircleDashed,
                // `Context`, and nothing else reaches here.
                _ => IconName::FoldVertical,
            },
        }
    }

    /// The role the kind is painted in (the proposal's colour table): its
    /// icon, its word, its tile's tint, and its border and ports once chosen.
    #[must_use]
    pub fn role(self) -> Role {
        match self {
            Self::You => Role::Text,
            Self::Request | Self::Thinking => Role::Ahead,
            // Lulu speaking, as the answer is.
            Self::Text | Self::Nudge => Role::Accent,
            // Quiet: what could not be placed is said, not shown off.
            Self::Draft | Self::Hook | Self::Unplaced => Role::Hint,
            Self::Read
            | Self::Search
            | Self::Write
            | Self::Run
            | Self::Web
            | Self::Mcp
            | Self::Skill
            | Self::Tool
            | Self::Fold => Role::TagPath,
            Self::Waiting => Role::Warn,
            // Machinery, set back, as a cut or a compaction is.
            Self::Prompt | Self::Setting | Self::Context => Role::ChipPaste,
            Self::Done => Glyph::Done.role(),
            Self::Failed => Glyph::Failed.role(),
            Self::Stopped => Glyph::StoppedByYou.role(),
            Self::StoppedEarly => Glyph::StoppedEarly.role(),
        }
    }

    /// The colour the kind is painted in.
    #[must_use]
    pub fn paint(self, tokens: &Tokens) -> Colour {
        tokens.of(self.role())
    }

    /// The fill of the kind's tile: its colour at a tile's tint, and your
    /// message's neutral `raised`.
    #[must_use]
    pub fn tile(self, tokens: &Tokens) -> Colour {
        match self {
            Self::You => tokens.raised,
            _ => tokens.tile_fill(self.paint(tokens)),
        }
    }

    /// The icon, 14 px, painted in the kind's colour.
    #[must_use]
    pub fn icon(self, tokens: &Tokens) -> Icon {
        Icon::new(self.shape())
            .with_size(px(SIZE))
            .text_color(self.paint(tokens))
    }
}
