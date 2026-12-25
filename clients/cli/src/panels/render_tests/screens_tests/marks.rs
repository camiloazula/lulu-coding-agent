//! The marks of each golden screen: the cells whose colours say what the
//! mockup's classes say.

use super::question_tests;
use super::Screen;
use crate::theme::Token;
use crate::theme::Token::{
    Accent, AccentSoft, ChipImage, ChipPaste, DiffAdd, DiffAddWord, DiffDel, DiffDelWord, Err,
    Hint, Line as Rule, ModeBypass, ModeManual, Muted, Ok, Raised, SignAdd, SignDel, TagPath, Text,
    Warn,
};
use Paint::{Bg, Bold, Fg};

/// Where a mark looks: a cell's foreground or its background.
#[derive(Clone, Copy, Debug)]
pub(super) enum Paint {
    Fg(Token),
    Bg(Token),
    /// The foreground, bold.
    Bold(Token),
}

impl Screen {
    /// The cells whose colours say what the mockup's classes say: the first
    /// cell showing each text, and the token it is painted in.
    pub(super) fn marks(self) -> &'static [(&'static str, Paint)] {
        match self {
            Screen::WelcomeProject => WELCOME_PROJECT,
            Screen::Welcome => WELCOME,
            Screen::Working => WORKING,
            Screen::Done => DONE,
            Screen::Diffs => DIFFS,
            Screen::Approval => APPROVAL,
            Screen::Shell => SHELL,
            Screen::Typed => TYPED,
            Screen::Aside => ASIDE,
            Screen::Palette => PALETTE,
            Screen::Model => MODEL,
            Screen::ModelNoKey => MODEL_NO_KEY,
            Screen::Providers => PROVIDERS,
            Screen::Plugins => PLUGINS,
            Screen::TrustQuestion => TRUST_QUESTION,
            Screen::Skills => SKILLS,
            Screen::ProviderNew => PROVIDER_NEW,
            Screen::ProviderEdit => PROVIDER_EDIT,
            Screen::ProviderSaving => PROVIDER_SAVING,
            Screen::ProviderTesting => PROVIDER_TESTING,
            Screen::ProviderReachable => PROVIDER_REACHABLE,
            Screen::ProviderUnreachable => PROVIDER_UNREACHABLE,
            Screen::ProviderEngine => PROVIDER_ENGINE,
            Screen::Settings => SETTINGS,
            Screen::Security => SECURITY,
            Screen::SecurityKeys => SECURITY_KEYS,
            Screen::Effort => EFFORT,
            Screen::EffortUnknown => EFFORT_UNKNOWN,
            Screen::Form => FORM,
            Screen::Files => FILES,
            Screen::Detail => DETAIL,
            Screen::States => STATES,
            Screen::Narrow => NARROW,
            Screen::ProviderEngineUnset => PROVIDER_ENGINE_UNSET,
            Screen::LimitsDetected
            | Screen::LimitsBelowTraining
            | Screen::LimitsConfigured
            | Screen::LimitsUnknown => LIMITS,
        }
    }
}

const TRUST_QUESTION: &[(&str, Paint)] = &[
    ("a project plugin in", Fg(Muted)),
    ("Trust plugin shell-guard?  ", Bold(Warn)),
    (".lulu/plugins  ", Fg(Muted)),
    ("enter trust", Fg(Text)),
];

const WELCOME_PROJECT: &[(&str, Paint)] = &[
    ("lulu", Bold(Accent)),
    ("lulu · ", Fg(Text)),
    ("~/Development", Fg(Muted)),
    ("main", Fg(Text)),
];

const WELCOME: &[(&str, Paint)] = &[
    ("lulu", Bold(Accent)),
    ("0.1.0", Fg(Hint)),
    ("~/Development", Fg(Muted)),
    ("coding agent for local LLMs", Fg(Hint)),
    ("main", Fg(Text)),
    ("Rust", Fg(Hint)),
    ("CLAUDE.md", Fg(Hint)),
    ("❯", Fg(Accent)),
    ("Ask Lulu anything", Fg(Hint)),
    ("╭", Fg(Hint)),
    ("‖ Manual", Fg(ModeManual)),
    ("♙", Fg(Hint)),
    ("Agents", Fg(Muted)),
    ("? keys", Bold(Text)),
    ("○ 0%", Fg(Accent)),
    ("0%", Fg(Muted)),
];

const WORKING: &[(&str, Paint)] = &[
    ("▌", Fg(Accent)),
    ("✻", Fg(Hint)),
    ("✓", Fg(Ok)),
    ("Read", Bold(Text)),
    ("clients/cli/src/slash/status.rs", Fg(Muted)),
    ("112 lines", Fg(Hint)),
    ("+5", Fg(Ok)),
    ("−1", Fg(Err)),
    ("fn run", Fg(Hint)),
    ("⊙ Run", Fg(Accent)),
    ("Running", Bold(Accent)),
    ("also mention", Fg(Text)),
    ("ctrl+o", Bold(Text)),
    ("◑", Fg(Accent)),
];

const DONE: &[(&str, Paint)] = &[
    ("✓", Fg(Ok)),
    ("lulu status --json", Bg(AccentSoft)),
    ("•", Fg(Hint)),
    ("5.4s", Fg(Hint)),
    ("▌", Fg(Accent)),
    ("+2", Fg(Ok)),
    ("+    ", Bg(DiffAdd)),
    ("Ask Lulu anything", Fg(Hint)),
];

const DIFFS: &[(&str, Paint)] = &[
    ("+2", Fg(Ok)),
    ("−1", Fg(Err)),
    ("⋯ fn client", Fg(Hint)),
    ("−      let", Bold(SignDel)),
    ("−    ", Bg(DiffDel)),
    ("30", Bg(DiffDelWord)),
    ("cfg.timeout_secs", Bg(DiffAddWord)),
    ("+    ", Bg(DiffAdd)),
    ("+      let", Bold(SignAdd)),
    ("Create", Bold(Text)),
    ("+24", Fg(Ok)),
    ("21 more lines", Fg(Hint)),
];

const APPROVAL: &[(&str, Paint)] = &[
    ("╭", Fg(Warn)),
    ("Run a command?", Bold(Warn)),
    ("manual mode asks", Fg(Hint)),
    ("cargo test --workspace", Bold(Text)),
    (question_tests::IN_WORK, Fg(Hint)),
    ("›", Fg(Accent)),
    ("Allow once", Bg(Raised)),
    ("Answer the question", Fg(Hint)),
];

const SHELL: &[(&str, Paint)] = &[
    // The input keeps the keyboard: the card's border is `line`.
    ("╭", Fg(Rule)),
    ("Shell", Bold(Text)),
    ("goes with your next message", Fg(Hint)),
    ("✗", Fg(Err)),
    ("cargo test -p lulu status", Fg(Muted)),
    ("31 lines", Fg(Hint)),
    ("… 22 more lines", Fg(Hint)),
    ("test result: FAILED", Fg(Muted)),
    ("enter", Bold(Text)),
    ("skip", Fg(Hint)),
    ("Running", Bold(Accent)),
];

const TYPED: &[(&str, Paint)] = &[
    // Your message keeps the input's colours; the aside's question
    // is muted with its chip coloured; the `!cmd` is red.
    ("fix the failing", Fg(Text)),
    ("@clients/cli/src/slash/status.rs", Fg(TagPath)),
    ("[Pasted text #1 · 212 lines]", Fg(ChipPaste)),
    ("[Image #2]", Fg(ChipImage)),
    ("the same bug?", Fg(Muted)),
    ("[Pasted text #3 · 40 lines]", Fg(ChipPaste)),
    ("!cargo", Bold(Err)),
    ("test -p lulu status", Fg(Err)),
];

const ASIDE: &[(&str, Paint)] = &[
    // The input keeps the keyboard: the card's border is `line`.
    ("╭", Fg(Rule)),
    ("Aside", Bold(Text)),
    ("not saved", Fg(Hint)),
    ("what does", Fg(Muted)),
    ("esc", Bold(Text)),
    ("Running", Bold(Accent)),
    ("❯", Fg(Accent)),
];

const PALETTE: &[(&str, Paint)] = &[
    // The palette is inside the input box, which keeps `hint`.
    ("╭", Fg(Hint)),
    ("/mo", Fg(Text)),
    ("Commands", Bold(Text)),
    ("›", Fg(Accent)),
    ("/mode", Bg(Raised)),
    ("esc", Bold(Text)),
];

const MODEL: &[(&str, Paint)] = &[
    // The sheet has the keyboard: the input's border is `line`.
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("Model", Fg(Accent)),
    ("Permissions", Fg(Muted)),
    ("openai  ", Fg(Hint)),
    ("●", Fg(Accent)),
    ("○", Fg(Hint)),
    ("›", Fg(Accent)),
    ("in use", Fg(Muted)),
];

const MODEL_NO_KEY: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("Model", Fg(Accent)),
    ("anthropic", Fg(Hint)),
    // The reason a key is not used, in `err`; the fact on the detail
    // line is `hint`, like `no API key`.
    ("No API key used", Fg(Err)),
    ("in use", Fg(Muted)),
];

const PROVIDERS: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("Providers", Fg(Accent)),
    ("Permissions", Fg(Muted)),
    ("no API key", Fg(Hint)),
    ("API key set", Fg(Text)),
    ("›", Fg(Accent)),
    ("Work OpenAI", Bg(Raised)),
];

const PLUGINS: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Plugins", Bold(Text)),
    ("saved to", Fg(Hint)),
    // The label of a row that is not selected; the plugin above the selected
    // one has scrolled off.
    ("Trust", Fg(Text)),
];

const SKILLS: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Skills", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("Folders", Bold(Hint)),
];

const PROVIDER_NEW: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("Providers", Fg(Hint)),
    ("Permissions", Fg(Muted)),
];

const PROVIDER_EDIT: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("Delete this provider", Fg(Err)),
];

const PROVIDER_SAVING: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saving…", Fg(Hint)),
    ("Delete this provider", Fg(Err)),
];

const PROVIDER_TESTING: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("testing…", Fg(Hint)),
    ("Delete this provider", Fg(Err)),
];

const PROVIDER_REACHABLE: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("reachable · 12 models", Fg(Hint)),
    ("Delete this provider", Fg(Err)),
];

const PROVIDER_UNREACHABLE: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("401: the key was refused", Fg(Err)),
    ("Delete this provider", Fg(Err)),
];

const PROVIDER_ENGINE: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("●", Fg(Accent)),
    ("○", Fg(Hint)),
];

const SETTINGS: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Capabilities", Bold(Accent)),
    ("Integrations", Fg(Muted)),
    ("›", Fg(Accent)),
    ("web fetch", Bg(Raised)),
    ("filter", Fg(Hint)),
];

const SECURITY: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Security", Bold(Accent)),
    ("Integrations", Fg(Muted)),
    ("Sandbox", Bold(Hint)),
    ("filter", Fg(Hint)),
];

const SECURITY_KEYS: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Security", Bold(Accent)),
    ("Environment", Bold(Text)),
    ("filter", Fg(Hint)),
];

const EFFORT: &[(&str, Paint)] = &[("╭", Fg(Hint)), ("Thinking", Fg(Hint))];

const EFFORT_UNKNOWN: &[(&str, Paint)] = &[("╭", Fg(Hint)), ("Thinking", Fg(Hint))];

const FORM: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("MCP server github", Bold(Text)),
    ("45", Fg(Text)),
    ("seconds", Fg(Hint)),
    ("Delete this server", Fg(Err)),
    ("enter", Bold(Text)),
];

const FILES: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("@clients/cli/src/tu", Fg(TagPath)),
    ("Files", Bold(Text)),
    ("folder", Fg(Hint)),
    ("›", Fg(Accent)),
    ("clients/cli/src/setup.rs", Fg(Muted)),
];

const DETAIL: &[(&str, Paint)] = &[
    ("✓", Fg(Ok)),
    ("step 3 of 7", Fg(Hint)),
    ("──", Fg(Hint)),
    ("30", Bg(DiffDelWord)),
    ("↑↓", Bold(Text)),
    ("‖ Manual", Fg(ModeManual)),
];

const STATES: &[(&str, Paint)] = &[
    ("↻", Fg(Hint)),
    ("Stopped before finishing", Bold(Warn)),
    ("The turn failed", Bold(Err)),
    ("→ Read", Fg(Muted)),
    ("lulu held this call", Fg(Hint)),
    ("held by lulu", Fg(Hint)),
    ("⊘ Stopped by you", Fg(Hint)),
    ("→ Saved as default", Fg(Muted)),
    ("Delete session 3fa2c1?", Bold(Warn)),
    ("» Bypass", Fg(ModeBypass)),
    ("Bypass   ", Fg(ModeBypass)),
];

const NARROW: &[(&str, Paint)] = &[
    ("▌", Fg(Accent)),
    ("…/slash/status.rs", Fg(Muted)),
    ("−    ", Bg(DiffDel)),
    ("⊙ Run", Fg(Accent)),
    ("Running", Bold(Accent)),
    ("‖ Manual", Fg(ModeManual)),
];

const PROVIDER_ENGINE_UNSET: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("Settings", Bold(Text)),
    ("saved to", Fg(Hint)),
    ("Delete this provider", Fg(Err)),
    ("Ollama ▸", Fg(Err)),
    ("No base URL", Fg(Hint)),
];

const LIMITS: &[(&str, Paint)] = &[
    ("╭", Fg(Hint)),
    ("engine and limits", Bold(Text)),
    ("read-only", Fg(Hint)),
];
