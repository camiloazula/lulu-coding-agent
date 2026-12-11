//! The icon set (`docs/design/app.md` §5): the TUI's glyphs as 14 px stroke
//! icons (Lucide shapes from gpui-kit's assets), each painted in the token of
//! the row it sits in, so colour still comes with a shape.
//!
//! This is the one place an icon is named: every view asks for a [`Glyph`]
//! (a meaning the TUI draws as a character), a [`Chrome`] icon (what an
//! icon-only button does) or a [`Page`] icon (a section of the Settings or
//! Help sheet) or a [`Kind`] icon (the type of a node of the Trace view), and
//! a test fails when another module names one.
//! The ring that turns, the git icon of a session's row, the meter's ring and the
//! send/stop button are here too, since they are drawn from the same rules.

use agent::turn::trace::{NodeKind, Outcome};
use agent::worktree::Standing;
use capability_permission::Mode;
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _};
use std::f32::consts::{FRAC_PI_2, TAU};

use gpui_kit::{
    canvas, div, percentage, point, px, AnyElement, Bounds, InteractiveElement as _,
    IntoElement as _, ParentElement as _, PathBuilder, Pixels, Point, Styled as _,
    TestSupportExt as _, Transformation,
};

use crate::help;
use crate::sections;
use crate::theme::{Colour, Role, Tokens};

/// An icon is 14 px wide and high. gpui-component's `small` size is 0.875 rem,
/// which is 11.4 px at the theme's 13 px rem, so the size is set in pixels.
pub const SIZE: f32 = 14.;

/// The icon of a top-level button of the window (the corner's, the sidebar's
/// search row and rail, the review pane's toolbars): 16 px in a 28 px button,
/// a step over the icons beside text.
pub const BUTTON_SIZE: f32 = 16.;

/// What a status icon means: one meaning each, the TUI's (`tui.md` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// `✓` done.
    Done,
    /// `✗` failed.
    Failed,
    /// No TUI glyph: a thing that is broken now, not a step that ended (an
    /// MCP server that failed). Not the cross: in a list a cross reads as
    /// "remove".
    Faulty,
    /// `⊘` waiting on you.
    Waiting,
    /// `⊘` stopped by you.
    StoppedByYou,
    /// `▲` stopped early.
    StoppedEarly,
    /// `◇` reasoning.
    Reasoning,
    /// `↻` a draft rejected and retried.
    Retried,
    /// `→` a notice.
    Notice,
    /// `⠋` and `⊙`, drawn still: the ring of a session or a step that runs
    /// where nothing turns it (see [`ring`] for the one that turns).
    Running,
    /// `↳` a queued message.
    Queued,
    /// `▸` folded.
    Folded,
    /// `▾` unfolded.
    Unfolded,
    /// `●` `◆` `▲` the permission mode.
    Mode(Mode),
}

impl Glyph {
    /// Every meaning, the three modes included.
    pub const ALL: [Self; 16] = [
        Self::Done,
        Self::Failed,
        Self::Faulty,
        Self::Waiting,
        Self::StoppedByYou,
        Self::StoppedEarly,
        Self::Reasoning,
        Self::Retried,
        Self::Notice,
        Self::Running,
        Self::Queued,
        Self::Folded,
        Self::Unfolded,
        Self::Mode(Mode::Manual),
        Self::Mode(Mode::Auto),
        Self::Mode(Mode::Bypass),
    ];

    /// `▾` when `open`, else `▸`.
    #[must_use]
    pub fn fold(open: bool) -> Self {
        if open {
            Self::Unfolded
        } else {
            Self::Folded
        }
    }

    /// The shape of this meaning (§5's table).
    #[must_use]
    pub fn shape(self) -> IconName {
        match self {
            Self::Done => IconName::CircleCheck,
            Self::Failed => IconName::CircleX,
            Self::Faulty => IconName::CircleAlert,
            Self::Waiting => IconName::CircleQuestionMark,
            Self::StoppedByYou => IconName::CirclePause,
            Self::StoppedEarly => IconName::TriangleAlert,
            Self::Reasoning => IconName::Sparkles,
            Self::Retried => IconName::RotateCcw,
            Self::Notice => IconName::Info,
            Self::Running => IconName::LoaderCircle,
            Self::Queued => IconName::CornerDownRight,
            Self::Folded => IconName::ChevronRight,
            Self::Unfolded => IconName::ChevronDown,
            Self::Mode(Mode::Manual) => IconName::ShieldCheck,
            Self::Mode(Mode::Auto) => IconName::Zap,
            Self::Mode(Mode::Bypass) => IconName::ShieldOff,
        }
    }

    /// The role this meaning is painted in (§5's table, §4's roles).
    #[must_use]
    pub fn role(self) -> Role {
        match self {
            Self::Done => Role::Ok,
            Self::Failed | Self::Faulty => Role::Err,
            Self::Waiting | Self::StoppedEarly => Role::Warn,
            Self::StoppedByYou
            | Self::Reasoning
            | Self::Retried
            | Self::Queued
            | Self::Folded
            | Self::Unfolded => Role::Hint,
            Self::Notice => Role::Muted,
            Self::Running => Role::Accent,
            Self::Mode(Mode::Manual) => Role::ModeManual,
            Self::Mode(Mode::Auto) => Role::ModeAuto,
            Self::Mode(Mode::Bypass) => Role::ModeBypass,
        }
    }

    /// The colour this meaning is painted in: what a line of words beside it
    /// takes too.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn paint(self, t: &Tokens) -> Colour {
        t.of(self.role())
    }

    /// The icon, 14 px, painted in its token.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn icon(self, t: &Tokens) -> Icon {
        Icon::new(self.shape())
            .with_size(px(SIZE))
            .text_color(self.paint(t))
    }

    /// [`Self::icon`] as an element.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn element(self, t: &Tokens) -> AnyElement {
        self.icon(t).into_any_element()
    }
}

/// The icon of a button or a control that does something, not a status: the
/// caller paints it (a button's colour changes under the pointer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chrome {
    /// Search a list.
    Search,
    /// Add: a new session, a plugin, or files and more to a message.
    Add,
    /// The sidebar's toggle.
    Sidebar,
    /// The review pane's toggle.
    PaneToggle,
    /// Put the side panel in the session's place.
    ExpandPane,
    /// Put the session back beside the side panel.
    ShowSession,
    /// Close the pane.
    ClosePane,
    /// Remove an attachment.
    Remove,
    /// Edit a queued message, rename a session.
    Edit,
    /// Remove a queued message.
    Dismiss,
    /// Open a path in the editor.
    OpenInEditor,
    /// Copy a path, a session's id or a theme.
    Copy,
    /// A pasted text's thumbnail.
    File,
    /// A starter.
    Begin,
    /// The send button's arrow.
    Send,
    /// The stop button's square.
    Stop,
    /// A row's menu.
    More,
    /// Delete a session.
    Delete,
    /// A folder: reveal one, or add one to a message.
    Folder,
    /// A workspace's header while it is open (collapsed it is [`Self::Folder`]).
    FolderOpen,
    /// A git branch.
    Branch,
    /// Pin a session; the Pinned section's heading.
    Pin,
    /// Take a session's pin off.
    Unpin,
    /// Put a session away.
    Archive,
    /// Bring an archived session back.
    Restore,
    /// Go back to the list the view came from.
    Back,
    /// The sidebar's view menu.
    View,
    /// The view that groups the sessions by time, in the view menu.
    Time,
    /// The view in use, in the view menu.
    Checked,
    /// Open a workspace, in the window's corner.
    OpenWorkspace,
    /// The Settings sheet, in the window's corner.
    Settings,
    /// The Help sheet, in the window's corner.
    Help,
    /// The step before the one the pane shows.
    PreviousStep,
    /// The step after the one the pane shows.
    NextStep,
    /// Put a changed file back, or a preset's colours back.
    Revert,
    /// Commit the changed files.
    Commit,
    /// Look again: Settings › Plugins' Refresh.
    Refresh,
    /// Bring something in: import a theme from the clipboard.
    Import,
    /// How much the model reasons: the tray's effort, before its level.
    Effort,
    /// Attach files or photos to a message.
    Attach,
    /// Back to the end of the transcript, once the reader scrolled up.
    Latest,
    /// Back along the sessions that were in front, in the window's title row.
    HistoryBack,
    /// Forward along them again, in the window's title row.
    HistoryForward,
    /// The conversation as a chat: the strip's view switch.
    ViewChat,
    /// The conversation as a trace of what ran: the strip's view switch.
    ViewTrace,
    /// Show what was typed into a secret's box: an eye.
    Reveal,
    /// Mask it again: the eye struck through.
    Conceal,
}

impl Chrome {
    /// Every control icon.
    pub const ALL: [Self; 47] = [
        Self::Search,
        Self::Add,
        Self::Sidebar,
        Self::PaneToggle,
        Self::ExpandPane,
        Self::ShowSession,
        Self::ClosePane,
        Self::Remove,
        Self::Edit,
        Self::Dismiss,
        Self::OpenInEditor,
        Self::Copy,
        Self::File,
        Self::Begin,
        Self::Send,
        Self::Stop,
        Self::More,
        Self::Delete,
        Self::Folder,
        Self::FolderOpen,
        Self::Branch,
        Self::Pin,
        Self::Unpin,
        Self::Archive,
        Self::Restore,
        Self::Back,
        Self::View,
        Self::Time,
        Self::Checked,
        Self::OpenWorkspace,
        Self::Settings,
        Self::Help,
        Self::PreviousStep,
        Self::NextStep,
        Self::Revert,
        Self::Commit,
        Self::Refresh,
        Self::Import,
        Self::Effort,
        Self::Attach,
        Self::Latest,
        Self::HistoryBack,
        Self::HistoryForward,
        Self::ViewChat,
        Self::ViewTrace,
        Self::Reveal,
        Self::Conceal,
    ];

    /// The shape of this control's icon.
    #[must_use]
    pub fn shape(self) -> IconName {
        match self {
            Self::Search => IconName::Search,
            Self::Add => IconName::Plus,
            Self::Sidebar => IconName::PanelLeft,
            Self::PaneToggle => IconName::PanelRight,
            Self::ExpandPane => IconName::Maximize2,
            Self::ShowSession => IconName::Minimize2,
            Self::ClosePane | Self::Dismiss | Self::Remove => IconName::X,
            Self::Edit => IconName::Pencil,
            Self::OpenInEditor => IconName::ExternalLink,
            Self::Copy => IconName::Copy,
            Self::File => IconName::File,
            Self::Begin => IconName::ArrowRight,
            Self::Send => IconName::ArrowUp,
            Self::Stop => IconName::Square,
            Self::More => IconName::Ellipsis,
            Self::Delete => IconName::Trash,
            Self::Folder => IconName::Folder,
            Self::FolderOpen => IconName::FolderOpen,
            Self::Branch => IconName::GitBranch,
            Self::Pin => IconName::Pin,
            Self::Unpin => IconName::PinOff,
            Self::Archive => IconName::Archive,
            Self::Restore => IconName::ArchiveRestore,
            Self::Back => IconName::ArrowLeft,
            Self::View => IconName::SlidersHorizontal,
            Self::Time => IconName::Calendar,
            Self::Checked => IconName::Check,
            Self::OpenWorkspace => IconName::FolderPlus,
            Self::Settings => IconName::Settings,
            Self::Help => IconName::BadgeQuestionMark,
            Self::PreviousStep => IconName::CircleChevronLeft,
            Self::NextStep => IconName::CircleChevronRight,
            Self::Revert => IconName::Undo2,
            Self::Commit => IconName::GitCommitHorizontal,
            Self::Refresh => IconName::RefreshCw,
            Self::Import => IconName::Download,
            Self::Effort => IconName::Brain,
            Self::Attach => IconName::Paperclip,
            Self::Latest => IconName::ArrowDown,
            Self::HistoryBack => IconName::ChevronLeft,
            Self::HistoryForward => IconName::ChevronRight,
            Self::ViewChat => IconName::MessagesSquare,
            Self::ViewTrace => IconName::Workflow,
            Self::Reveal => IconName::Eye,
            Self::Conceal => IconName::EyeOff,
        }
    }

    /// The icon, 14 px, in the colour of the text around it.
    #[must_use]
    pub fn icon(self) -> Icon {
        Icon::new(self.shape()).with_size(px(SIZE))
    }

    /// The icon of a top-level button, [`BUTTON_SIZE`].
    #[must_use]
    pub fn button_icon(self) -> Icon {
        Icon::new(self.shape()).with_size(px(BUTTON_SIZE))
    }

    /// The icon, 14 px, painted in `paint`.
    #[must_use]
    pub fn painted(self, paint: Colour) -> Icon {
        self.icon().text_color(paint)
    }
}

/// The icon of a section in the Settings or Help sheet's list: the shape of
/// what the section holds, painted by the row (it takes the row's text colour,
/// `muted`, and the current section's), so it names no state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// A section of the Settings sheet.
    Settings(sections::Section),
    /// A section of the Help sheet.
    Help(help::Section),
}

impl Page {
    /// Every section of both sheets: fifteen of Settings, then four of Help.
    pub const ALL: [Self; 19] = [
        Self::Settings(sections::Section::Providers),
        Self::Settings(sections::Section::Defaults),
        Self::Settings(sections::Section::Effort),
        Self::Settings(sections::Section::Context),
        Self::Settings(sections::Section::Permissions),
        Self::Settings(sections::Section::Security),
        Self::Settings(sections::Section::Profiles),
        Self::Settings(sections::Section::Capabilities),
        Self::Settings(sections::Section::Skills),
        Self::Settings(sections::Section::Plugins),
        Self::Settings(sections::Section::Mcp),
        Self::Settings(sections::Section::WebSearch),
        Self::Settings(sections::Section::Editor),
        Self::Settings(sections::Section::Appearance),
        Self::Settings(sections::Section::Logs),
        Self::Help(help::Section::Keys),
        Self::Help(help::Section::Commands),
        Self::Help(help::Section::Tools),
        Self::Help(help::Section::About),
    ];

    /// The shape of this section's icon.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn shape(self) -> IconName {
        use sections::Section as S;
        match self {
            Self::Settings(S::Providers) => IconName::Server,
            Self::Settings(S::Defaults) => IconName::Cpu,
            Self::Settings(S::Effort) => IconName::Gauge,
            Self::Settings(S::Context) => IconName::ChartPie,
            Self::Settings(S::Permissions) => IconName::Lock,
            Self::Settings(S::Security) => IconName::Shield,
            Self::Settings(S::Profiles) => IconName::UserRound,
            Self::Settings(S::Capabilities) => IconName::Blocks,
            Self::Settings(S::Skills) => IconName::ScrollText,
            Self::Settings(S::Plugins) => IconName::Puzzle,
            Self::Settings(S::Mcp) => IconName::Plug,
            Self::Settings(S::WebSearch) => IconName::Globe,
            Self::Settings(S::Editor) => IconName::Bell,
            Self::Settings(S::Appearance) => IconName::Palette,
            Self::Settings(S::Logs) => IconName::Logs,
            Self::Help(help::Section::Keys) => IconName::Keyboard,
            Self::Help(help::Section::Commands) => IconName::SquareSlash,
            Self::Help(help::Section::Tools) => IconName::Wrench,
            Self::Help(help::Section::About) => IconName::BookOpen,
        }
    }

    /// The icon, 14 px, painted in `paint`: the colour of the row's name.
    #[must_use]
    pub fn painted(self, paint: Colour) -> Icon {
        Icon::new(self.shape())
            .with_size(px(SIZE))
            .text_color(paint)
    }
}

/// The type of a node of the Trace view (`app.md` §5, "A node of the Trace
/// view"): the shape in its tile, painted in the kind's colour. Where the
/// window already has a shape for the same meaning, the kind takes that one
/// from the glyph or the section that owns it ([`Kind::owner`]); the rest
/// are shapes no other family uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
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

/// Where a [`Kind`] takes a shape another family already gives the same
/// meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Glyph(Glyph),
    Page(Page),
}

impl Kind {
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
        use agent::present::Step;
        match kind {
            NodeKind::You => Self::You,
            NodeKind::Prompt(_) => Self::Prompt,
            NodeKind::Request(_) => Self::Request,
            NodeKind::Thinking => Self::Thinking,
            NodeKind::Text { .. } => Self::Text,
            NodeKind::Draft { .. } => Self::Draft,
            NodeKind::Tool(facts) => match facts.family {
                Step::Shell | Step::Call(Some(Id::Bash | Id::Wait | Id::Stop)) => Self::Run,
                Step::Call(None) => Self::Mcp,
                Step::Call(Some(Id::Read)) => Self::Read,
                Step::Call(Some(Id::TextSearch | Id::AstSearch)) => Self::Search,
                Step::Call(Some(Id::Write | Id::Edit)) => Self::Write,
                Step::Call(Some(Id::WebSearch | Id::WebFetch)) => Self::Web,
                Step::Call(Some(Id::UseSkill)) => Self::Skill,
                Step::Call(Some(Id::RepoMap | Id::DetectLanguages)) => Self::Tool,
            },
            NodeKind::Fold { .. } => Self::Fold,
            NodeKind::Waiting { .. } => Self::Waiting,
            NodeKind::Hook => Self::Hook,
            NodeKind::Context(_) => Self::Context,
            NodeKind::Nudge(_) => Self::Nudge,
            NodeKind::Setting(_) => Self::Setting,
            NodeKind::Unplaced(_) => Self::Unplaced,
            NodeKind::End(Outcome::Done) => Self::Done,
            NodeKind::End(Outcome::Failed) => Self::Failed,
            NodeKind::End(Outcome::Cancelled) => Self::Stopped,
            // A turn has its end only once it ended; one that has not reads
            // as one that did not finish.
            NodeKind::End(Outcome::Incomplete | Outcome::Running) => Self::StoppedEarly,
        }
    }

    /// The glyph or the section whose shape this kind takes, the same
    /// meaning: `None` for a shape of the kind's own.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub const fn owner(self) -> Option<Owner> {
        use sections::Section as S;
        match self {
            Self::Request => Some(Owner::Page(Page::Settings(S::Defaults))),
            Self::Thinking => Some(Owner::Glyph(Glyph::Reasoning)),
            Self::Draft => Some(Owner::Glyph(Glyph::Retried)),
            Self::Web => Some(Owner::Page(Page::Settings(S::WebSearch))),
            Self::Mcp => Some(Owner::Page(Page::Settings(S::Mcp))),
            Self::Skill => Some(Owner::Page(Page::Settings(S::Skills))),
            Self::Tool => Some(Owner::Page(Page::Help(help::Section::Tools))),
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn paint(self, t: &Tokens) -> Colour {
        t.of(self.role())
    }

    /// The fill of the kind's tile: its colour at a tile's tint, and your
    /// message's neutral `raised`.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn tile(self, t: &Tokens) -> Colour {
        match self {
            Self::You => t.raised,
            _ => t.tile_fill(self.paint(t)),
        }
    }

    /// The icon, 14 px, painted in the kind's colour.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn icon(self, t: &Tokens) -> Icon {
        Icon::new(self.shape())
            .with_size(px(SIZE))
            .text_color(self.paint(t))
    }
}

/// The tick in a checked box: 10 px, in the box's own contrast (a box is
/// 16 px, so the tick is smaller than an icon).
#[must_use]
pub fn tick(paint: Colour) -> Icon {
    Icon::new(IconName::Check)
        .with_size(px(10.))
        .text_color(paint)
}

/// Ticks in one turn of the ring.
pub const RING_TICKS: u32 = 8;

/// The ring (§5, `⠋` and `⊙`): one turn in eight ticks of the window's clock
/// (`Workspace::tick`, 80 ms like the TUI's), still when the clock is held.
/// It turns with that tick, not with a frame callback of its own: that would
/// draw the whole window at the display's rate for as long as the turn runs.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn ring(t: &Tokens, tick: u32) -> AnyElement {
    Glyph::Running
        .icon(t)
        .transform(Transformation::rotate(percentage(
            (tick % RING_TICKS) as f32 / RING_TICKS as f32,
        )))
        .into_any_element()
}

/// The role a session's git icon is painted in (§5, §7): `hint` while the
/// folder is clean, `warn` while something is changed and not committed, and
/// `ahead` once it is clean with commits not yet pushed.
#[must_use]
pub const fn git_role(standing: Standing) -> Role {
    match standing {
        Standing::Clean => Role::Hint,
        Standing::Dirty => Role::Warn,
        Standing::Ahead => Role::Ahead,
    }
}

/// The git icon of a session's row: the branch shape, painted by where the
/// folder stands ([`git_role`]).
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn git(standing: Standing, t: &Tokens) -> AnyElement {
    Chrome::Branch
        .painted(t.of(git_role(standing)))
        .into_any_element()
}

/// The meter's ring (§5, `◔`): 14 px across, as an icon, drawn with a
/// 2 px stroke.
pub const RING: f32 = 14.;
/// The ring's stroke.
pub const RING_STROKE: f32 = 2.;
/// The segments a whole turn of the ring is drawn with.
const RING_STEPS: f32 = 64.;

/// The role the meter fills with: `accent`, `warn` past the proactive mark.
#[must_use]
pub fn meter_role(near_full: bool) -> Role {
    if near_full {
        Role::Warn
    } else {
        Role::Accent
    }
}

/// The points of the ring's arc for `fraction` of a turn, round `centre` at
/// `radius`: from twelve o'clock, clockwise (down the screen is `+y`). Empty
/// for nothing.
#[must_use]
pub fn ring_arc(fraction: f32, centre: Point<Pixels>, radius: f32) -> Vec<Point<Pixels>> {
    let fraction = fraction.clamp(0., 1.);
    if fraction <= 0. {
        return Vec::new();
    }
    let steps = (RING_STEPS * fraction).ceil().max(2.) as usize;
    (0..=steps)
        .map(|step| {
            let angle = -FRAC_PI_2 + TAU * fraction * step as f32 / steps as f32;
            point(
                centre.x + px(radius * angle.cos()),
                centre.y + px(radius * angle.sin()),
            )
        })
        .collect()
}

/// The meter's ring: a thin `hint` track, and `fraction` of it filled from
/// the top, clockwise, `accent` or `warn` past the mark ([`meter_role`]).
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn meter(t: &Tokens, fraction: f32, near_full: bool) -> AnyElement {
    let track = t.of(Role::Hint);
    let fill = t.of(meter_role(near_full));
    div()
        .id("meter-ring")
        .test_support()
        .flex_none()
        .size(px(RING))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<Pixels>, (), window, _| {
                    let radius =
                        (bounds.size.width.min(bounds.size.height).as_f32() - RING_STROKE) / 2.;
                    let centre = bounds.center();
                    let stroke = |points: &[Point<Pixels>], closed: bool| {
                        let mut path = PathBuilder::stroke(px(RING_STROKE));
                        path.add_polygon(points, closed);
                        path.build().ok()
                    };
                    let mut whole = ring_arc(1., centre, radius);
                    whole.pop();
                    if let Some(path) = stroke(&whole, true) {
                        window.paint_path(path, track);
                    }
                    let used = ring_arc(fraction, centre, radius);
                    if fraction >= 1. {
                        if let Some(path) = stroke(&whole, true) {
                            window.paint_path(path, fill);
                        }
                    } else if !used.is_empty() {
                        if let Some(path) = stroke(&used, false) {
                            window.paint_path(path, fill);
                        }
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

/// The send button's icon, its fill's role and its label (§5): a round
/// `accent` button with an up arrow; a square Stop while a turn or a `!cmd` runs; `hint`
/// under a question, whether a turn runs or not.
#[must_use]
pub fn send_look(running: bool, waiting: bool) -> (Chrome, Role, &'static str) {
    let role = if waiting { Role::Hint } else { Role::Accent };
    if running {
        (Chrome::Stop, role, "Stop")
    } else {
        (Chrome::Send, role, "Send")
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use std::path::Path;

    use super::*;
    use crate::source_scan::{is_test_file, rust_files};

    /// `app.md` §5's table: the shape and the role of each meaning, by
    /// identity (`ModeBypass` and `Err` share a value and are two roles).
    #[test]
    fn each_glyph_is_the_icon_and_role_section_5_names() {
        for (glyph, name, role) in [
            (Glyph::Done, IconName::CircleCheck, Role::Ok),
            (Glyph::Failed, IconName::CircleX, Role::Err),
            (Glyph::Faulty, IconName::CircleAlert, Role::Err),
            (Glyph::Waiting, IconName::CircleQuestionMark, Role::Warn),
            (Glyph::StoppedByYou, IconName::CirclePause, Role::Hint),
            (Glyph::StoppedEarly, IconName::TriangleAlert, Role::Warn),
            (Glyph::Reasoning, IconName::Sparkles, Role::Hint),
            (Glyph::Retried, IconName::RotateCcw, Role::Hint),
            (Glyph::Notice, IconName::Info, Role::Muted),
            (Glyph::Running, IconName::LoaderCircle, Role::Accent),
            (Glyph::Queued, IconName::CornerDownRight, Role::Hint),
            (Glyph::Folded, IconName::ChevronRight, Role::Hint),
            (Glyph::Unfolded, IconName::ChevronDown, Role::Hint),
            (
                Glyph::Mode(Mode::Manual),
                IconName::ShieldCheck,
                Role::ModeManual,
            ),
            (Glyph::Mode(Mode::Auto), IconName::Zap, Role::ModeAuto),
            (
                Glyph::Mode(Mode::Bypass),
                IconName::ShieldOff,
                Role::ModeBypass,
            ),
        ] {
            assert_eq!(glyph.shape().path(), name.path(), "{glyph:?}");
            assert_eq!(glyph.role(), role, "{glyph:?}");
            for t in [Tokens::dark(), Tokens::light()] {
                assert_eq!(glyph.paint(&t), t.of(role), "{glyph:?} is painted by role");
            }
        }
    }

    /// §5: the git icon is the branch shape in `hint`, `warn` or `ahead`.
    #[test]
    fn the_git_icon_is_painted_by_where_the_folder_stands() {
        for (standing, role) in [
            (Standing::Clean, Role::Hint),
            (Standing::Dirty, Role::Warn),
            (Standing::Ahead, Role::Ahead),
        ] {
            assert_eq!(git_role(standing), role, "{standing:?}");
        }
        assert_eq!(Chrome::Branch.shape().path(), IconName::GitBranch.path());
    }

    /// One shape, one meaning: no two glyphs share a shape, and a control's
    /// or a section's icon is never another's, except that closing,
    /// dismissing and removing are all the one cross. The right chevron is
    /// the fold's in a list and Forward's in the window's title row.
    #[test]
    fn one_shape_carries_one_meaning() {
        let mut seen: Vec<(String, String)> = Vec::new();
        for glyph in Glyph::ALL {
            seen.push((glyph.shape().path().to_string(), format!("{glyph:?}")));
        }
        for chrome in Chrome::ALL {
            seen.push((chrome.shape().path().to_string(), format!("{chrome:?}")));
        }
        for page in Page::ALL {
            seen.push((page.shape().path().to_string(), format!("{page:?}")));
        }
        // A kind takes its owner's shape, the same meaning, and has none of
        // its own then; a kind with no owner has a shape nobody else has.
        for kind in Kind::ALL {
            match kind.owner() {
                Some(Owner::Glyph(glyph)) => {
                    assert_eq!(kind.shape().path(), glyph.shape().path(), "{kind:?}");
                }
                Some(Owner::Page(page)) => {
                    assert_eq!(kind.shape().path(), page.shape().path(), "{kind:?}");
                }
                None => seen.push((kind.shape().path().to_string(), format!("Kind::{kind:?}"))),
            }
        }
        for (at, (path, who)) in seen.iter().enumerate() {
            for (other_path, other) in &seen[at + 1..] {
                let crosses = ["ClosePane", "Dismiss", "Remove"];
                let both_crosses =
                    crosses.contains(&who.as_str()) && crosses.contains(&other.as_str());
                let chevrons = ["Folded", "HistoryForward"];
                let both_chevrons =
                    chevrons.contains(&who.as_str()) && chevrons.contains(&other.as_str());
                assert!(
                    path != other_path || both_crosses || both_chevrons,
                    "{who} and {other} are both {path}"
                );
            }
        }
    }

    /// The Trace view's kinds (`app.md` §5): the shape and the role of each,
    /// by identity, and the colour its tile takes.
    #[test]
    fn each_kind_is_the_icon_and_role_section_5_names() {
        for (kind, name, role) in [
            (Kind::You, IconName::MessageCircle, Role::Text),
            (Kind::Prompt, IconName::FileSliders, Role::ChipPaste),
            (Kind::Request, IconName::Cpu, Role::Ahead),
            (Kind::Thinking, IconName::Sparkles, Role::Ahead),
            (Kind::Text, IconName::TextAlignStart, Role::Accent),
            (Kind::Draft, IconName::RotateCcw, Role::Hint),
            (Kind::Read, IconName::FileText, Role::TagPath),
            (Kind::Search, IconName::TextSearch, Role::TagPath),
            (Kind::Write, IconName::FilePenLine, Role::TagPath),
            (Kind::Run, IconName::SquareTerminal, Role::TagPath),
            (Kind::Web, IconName::Globe, Role::TagPath),
            (Kind::Mcp, IconName::Plug, Role::TagPath),
            (Kind::Skill, IconName::ScrollText, Role::TagPath),
            (Kind::Tool, IconName::Wrench, Role::TagPath),
            (Kind::Fold, IconName::Layers, Role::TagPath),
            (Kind::Waiting, IconName::CircleQuestionMark, Role::Warn),
            (Kind::Hook, IconName::Webhook, Role::Hint),
            (Kind::Nudge, IconName::Reply, Role::Accent),
            (Kind::Setting, IconName::SlidersVertical, Role::ChipPaste),
            (Kind::Context, IconName::FoldVertical, Role::ChipPaste),
            (Kind::Unplaced, IconName::CircleDashed, Role::Hint),
            (Kind::Done, IconName::CircleCheck, Role::Ok),
            (Kind::Failed, IconName::CircleX, Role::Err),
            (Kind::Stopped, IconName::CirclePause, Role::Hint),
            (Kind::StoppedEarly, IconName::TriangleAlert, Role::Warn),
        ] {
            assert_eq!(kind.shape().path(), name.path(), "{kind:?}");
            assert_eq!(kind.role(), role, "{kind:?}");
            for t in [Tokens::dark(), Tokens::light()] {
                assert_eq!(kind.paint(&t), t.of(role), "{kind:?}");
                let tile = if kind == Kind::You {
                    t.raised
                } else {
                    t.tile_fill(t.of(role))
                };
                assert_eq!(kind.tile(&t), tile, "{kind:?}");
            }
        }
    }

    /// A call's kind comes from what ran it, never from its tool's name: a
    /// tool with no identity is an MCP server's.
    #[test]
    fn a_calls_kind_is_its_tools_identity() {
        use agent::capabilities_core::ToolIdentity as Id;
        use agent::present::Step;
        let call = |family| {
            NodeKind::Tool(agent::turn::trace::ToolFacts {
                call: agent::turn::trace::CallRef::new(0, "c"),
                family,
                label: agent::model::ToolLabel {
                    verb: "Do".to_string(),
                    target: agent::model::LabelTarget::None,
                },
                size: String::new(),
                waited_ms: 0,
                rewrite: None,
                held: None,
                yours: false,
            })
        };
        for (family, kind) in [
            (Step::Call(Some(Id::Read)), Kind::Read),
            (Step::Call(Some(Id::TextSearch)), Kind::Search),
            (Step::Call(Some(Id::AstSearch)), Kind::Search),
            (Step::Call(Some(Id::Edit)), Kind::Write),
            (Step::Call(Some(Id::Write)), Kind::Write),
            (Step::Call(Some(Id::Bash)), Kind::Run),
            (Step::Shell, Kind::Run),
            (Step::Call(Some(Id::WebSearch)), Kind::Web),
            (Step::Call(Some(Id::WebFetch)), Kind::Web),
            (Step::Call(Some(Id::UseSkill)), Kind::Skill),
            (Step::Call(Some(Id::RepoMap)), Kind::Tool),
            (Step::Call(None), Kind::Mcp),
        ] {
            assert_eq!(Kind::of(&call(family)), kind, "{family:?}");
        }
        assert_eq!(Kind::of(&NodeKind::End(Outcome::Cancelled)), Kind::Stopped);
        assert_eq!(Kind::of(&NodeKind::Fold { calls: Vec::new() }), Kind::Fold);
    }

    /// Every section of both sheets has an icon, in the sheets' order.
    #[test]
    fn every_section_of_both_sheets_has_an_icon() {
        let sections: Vec<Page> = sections::Section::ALL
            .into_iter()
            .map(Page::Settings)
            .chain(help::Section::ALL.into_iter().map(Page::Help))
            .collect();
        assert_eq!(sections, Page::ALL);
    }

    #[test]
    fn the_send_button_is_an_arrow_a_square_or_grey() {
        assert_eq!(
            send_look(false, false),
            (Chrome::Send, Role::Accent, "Send")
        );
        assert_eq!(send_look(true, false), (Chrome::Stop, Role::Accent, "Stop"));
        assert_eq!(send_look(true, true), (Chrome::Stop, Role::Hint, "Stop"));
        assert_eq!(
            send_look(false, true),
            (Chrome::Send, Role::Hint, "Send"),
            "a question with no turn (the pane's own run) is grey too"
        );
    }

    #[test]
    fn the_meter_is_accent_and_warn_past_the_mark() {
        assert_eq!(meter_role(false), Role::Accent);
        assert_eq!(meter_role(true), Role::Warn);
        assert!(
            (RING - SIZE).abs() < f32::EPSILON,
            "the ring is an icon's size"
        );
    }

    /// The ring fills from twelve o'clock, clockwise: a quarter ends at three
    /// o'clock, a half at six; nothing draws no arc, and too much is a turn.
    #[test]
    fn the_ring_fills_from_the_top_clockwise() {
        let centre = point(px(10.), px(10.));
        let near = |a: Point<Pixels>, x: f32, y: f32| {
            (a.x.as_f32() - x).abs() < 0.01 && (a.y.as_f32() - y).abs() < 0.01
        };
        let quarter = ring_arc(0.25, centre, 6.);
        assert!(near(quarter[0], 10., 4.), "it starts at the top");
        assert!(
            near(*quarter.last().unwrap(), 16., 10.),
            "a quarter ends on the right"
        );
        let half = ring_arc(0.5, centre, 6.);
        assert!(
            near(*half.last().unwrap(), 10., 16.),
            "a half ends at the bottom"
        );
        assert!(ring_arc(0., centre, 6.).is_empty());
        assert_eq!(ring_arc(1.5, centre, 6.), ring_arc(1., centre, 6.));
    }

    /// The icons the app can draw all resolve in the asset source.
    #[test]
    fn every_icon_resolves_in_the_assets() {
        use gpui_kit::AssetSource as _;
        let mut names: Vec<IconName> = Glyph::ALL.iter().map(|glyph| glyph.shape()).collect();
        names.extend(Chrome::ALL.iter().map(|chrome| chrome.shape()));
        names.extend(Page::ALL.iter().map(|page| page.shape()));
        names.extend(Kind::ALL.iter().map(|kind| kind.shape()));
        names.push(IconName::Check);
        for name in names {
            let path = name.path();
            let svg = crate::assets::AppAssets.load(&path).unwrap();
            assert!(svg.is_some_and(|svg| svg.starts_with(b"<svg")), "{path}");
        }
    }

    /// Whether a line of code names an icon: the enum of gpui-kit's, or the
    /// path of one of its SVGs.
    fn names_an_icon(code: &str) -> bool {
        code.contains("IconName") || code.contains("icons/")
    }

    #[test]
    fn the_icon_scan_sees_each_way_to_name_one() {
        for planted in [
            "Icon::new(IconName::CircleCheck)",
            "use gpui_kit::assets::IconName;",
            "let icon = gpui_kit::assets::IconName::Square;",
            "Icon::empty().path(\"icons/circle-check.svg\")",
        ] {
            assert!(names_an_icon(planted), "{planted}");
        }
        for fine in [
            "icons::Glyph::Done.icon(&t)",
            "Chrome::Edit.icon()",
            "let icons = 3;",
        ] {
            assert!(!names_an_icon(fine), "{fine}");
        }
    }

    /// Whether `path` may name an icon: the icons module (`src/icons.rs` and
    /// what sits in `src/icons/`), the asset list (`src/assets.rs`), or a
    /// test file.
    fn may_name_an_icon(src: &Path, path: &Path) -> bool {
        path == src.join("icons.rs")
            || path.starts_with(src.join("icons"))
            || path == src.join("assets.rs")
            || is_test_file(path.strip_prefix(src).unwrap())
    }

    #[test]
    fn the_icon_scan_exempts_the_icons_module_and_test_files_only() {
        let src = Path::new("/app/src");
        for exempt in [
            "/app/src/icons.rs",
            "/app/src/icons/tests.rs",
            "/app/src/icons/glyph.rs",
            "/app/src/assets.rs",
            "/app/src/views/tests.rs",
            "/app/src/views/rail_tests/rows.rs",
        ] {
            assert!(may_name_an_icon(src, Path::new(exempt)), "{exempt}");
        }
        for scanned in ["/app/src/views/rail.rs", "/app/src/icons_extra.rs"] {
            assert!(!may_name_an_icon(src, Path::new(scanned)), "{scanned}");
        }
    }

    /// `app.md` §5: a status icon comes from this module, never from a
    /// literal elsewhere. The asset list (`assets.rs`) is the other file that
    /// has to name them, to embed them.
    #[test]
    fn no_other_module_names_an_icon() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(files.len() > 5, "{files:?}");
        let mut offenders = Vec::new();
        for path in files.iter().filter(|path| !may_name_an_icon(&src, path)) {
            let source = std::fs::read_to_string(path).unwrap();
            // A file's production code ends at its inline test module.
            let mut lines = source.lines().enumerate().peekable();
            while let Some((at, line)) = lines.next() {
                let trimmed = line.trim();
                let next = lines.peek().map_or("", |(_, next)| next.trim());
                if trimmed == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
                    break;
                }
                if !trimmed.starts_with("//") && names_an_icon(line) {
                    offenders.push(format!("{}:{}: {trimmed}", path.display(), at + 1));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "an icon is named outside icons.rs; add it to Glyph, Chrome or Page there:\n{}",
            offenders.join("\n")
        );
    }
}
