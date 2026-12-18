//! The marks of each golden screen: the cells whose colours say what the
//! mockup's classes say.

use super::Screen;
use crate::theme::Token;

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
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn marks(self) -> &'static [(&'static str, Paint)] {
        use Paint::{Bg, Bold, Fg};
        use Token::{
            Accent, AccentSoft, ChipImage, ChipPaste, DiffAdd, DiffAddWord, DiffDel, DiffDelWord,
            Err, Hint, Line as Rule, ModeBypass, ModeManual, Muted, Ok, Raised, SignAdd, SignDel,
            TagPath, Text, Warn,
        };
        match self {
            Screen::WelcomeProject => &[
                ("lulu", Bold(Accent)),
                ("lulu · ", Fg(Text)),
                ("~/Development", Fg(Muted)),
                ("main", Fg(Text)),
            ],
            Screen::Welcome => &[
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
            ],
            Screen::Working => &[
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
            ],
            Screen::Done => &[
                ("✓", Fg(Ok)),
                ("lulu status --json", Bg(AccentSoft)),
                ("•", Fg(Hint)),
                ("5.4s", Fg(Hint)),
                ("▌", Fg(Accent)),
                ("+2", Fg(Ok)),
                ("+    ", Bg(DiffAdd)),
                ("Ask Lulu anything", Fg(Hint)),
            ],
            Screen::Diffs => &[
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
            ],
            Screen::Approval => &[
                ("╭", Fg(Warn)),
                ("Run a command?", Bold(Warn)),
                ("manual mode asks", Fg(Hint)),
                ("cargo test --workspace", Bold(Text)),
                ("in /work", Fg(Hint)),
                ("›", Fg(Accent)),
                ("Allow once", Bg(Raised)),
                ("Answer the question", Fg(Hint)),
            ],
            Screen::Shell => &[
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
            ],
            Screen::Typed => &[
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
            ],
            Screen::Aside => &[
                // The input keeps the keyboard: the card's border is `line`.
                ("╭", Fg(Rule)),
                ("Aside", Bold(Text)),
                ("not saved", Fg(Hint)),
                ("what does", Fg(Muted)),
                ("esc", Bold(Text)),
                ("Running", Bold(Accent)),
                ("❯", Fg(Accent)),
            ],
            Screen::Palette => &[
                // The palette is inside the input box, which keeps `hint`.
                ("╭", Fg(Hint)),
                ("/mo", Fg(Text)),
                ("Commands", Bold(Text)),
                ("›", Fg(Accent)),
                ("/mode", Bg(Raised)),
                ("esc", Bold(Text)),
            ],
            Screen::Model => &[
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
            ],
            Screen::ModelNoKey => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("Model", Fg(Accent)),
                ("anthropic", Fg(Hint)),
                // The reason a key is not used, in `err`; the fact on the detail
                // line is `hint`, like `no API key`.
                ("No API key used", Fg(Err)),
                ("in use", Fg(Muted)),
            ],
            Screen::Providers => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Providers", Fg(Accent)),
                ("Permissions", Fg(Muted)),
                ("no API key", Fg(Hint)),
                ("API key set", Fg(Text)),
                ("›", Fg(Accent)),
                ("Work OpenAI", Bg(Raised)),
            ],
            Screen::Plugins => &[
                ("╭", Fg(Hint)),
                ("Plugins", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("redact-paths", Fg(Text)),
            ],
            Screen::Skills => &[
                ("╭", Fg(Hint)),
                ("Skills", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Folders", Bold(Hint)),
            ],
            Screen::ProviderNew => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Providers", Fg(Hint)),
                ("Permissions", Fg(Muted)),
            ],
            Screen::ProviderEdit => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderSaving => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saving…", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderTesting => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("testing…", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderReachable => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("reachable · 12 models", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderUnreachable => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("401: the key was refused", Fg(Err)),
                ("Delete this provider", Fg(Err)),
            ],
            Screen::ProviderEngine => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("●", Fg(Accent)),
                ("○", Fg(Hint)),
            ],
            Screen::Settings => &[
                ("╭", Fg(Hint)),
                ("Capabilities", Bold(Accent)),
                ("Integrations", Fg(Muted)),
                ("›", Fg(Accent)),
                ("web fetch", Bg(Raised)),
                ("filter", Fg(Hint)),
            ],
            Screen::Security => &[
                ("╭", Fg(Hint)),
                ("Security", Bold(Accent)),
                ("Integrations", Fg(Muted)),
                ("Sandbox", Bold(Hint)),
                ("filter", Fg(Hint)),
            ],
            Screen::SecurityKeys => &[
                ("╭", Fg(Hint)),
                ("Security", Bold(Accent)),
                ("Environment", Bold(Text)),
                ("filter", Fg(Hint)),
            ],
            Screen::Effort => &[("╭", Fg(Hint)), ("Thinking", Fg(Hint))],
            Screen::EffortUnknown => &[("╭", Fg(Hint)), ("Thinking", Fg(Hint))],
            Screen::Form => &[
                ("╭", Fg(Hint)),
                ("MCP server github", Bold(Text)),
                ("45", Fg(Text)),
                ("seconds", Fg(Hint)),
                ("Delete this server", Fg(Err)),
                ("enter", Bold(Text)),
            ],
            Screen::Files => &[
                ("╭", Fg(Hint)),
                ("@clients/cli/src/tu", Fg(TagPath)),
                ("Files", Bold(Text)),
                ("folder", Fg(Hint)),
                ("›", Fg(Accent)),
                ("clients/cli/src/setup.rs", Fg(Muted)),
            ],
            Screen::Detail => &[
                ("✓", Fg(Ok)),
                ("step 3 of 7", Fg(Hint)),
                ("──", Fg(Hint)),
                ("30", Bg(DiffDelWord)),
                ("↑↓", Bold(Text)),
                ("‖ Manual", Fg(ModeManual)),
            ],
            Screen::States => &[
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
            ],
            Screen::Narrow => &[
                ("▌", Fg(Accent)),
                ("…/slash/status.rs", Fg(Muted)),
                ("−    ", Bg(DiffDel)),
                ("⊙ Run", Fg(Accent)),
                ("Running", Bold(Accent)),
                ("‖ Manual", Fg(ModeManual)),
            ],
            Screen::ProviderEngineUnset => &[
                ("╭", Fg(Hint)),
                ("Settings", Bold(Text)),
                ("saved to", Fg(Hint)),
                ("Delete this provider", Fg(Err)),
                ("Ollama ▸", Fg(Err)),
                ("No base URL", Fg(Hint)),
            ],
            Screen::LimitsDetected
            | Screen::LimitsBelowTraining
            | Screen::LimitsConfigured
            | Screen::LimitsUnknown => &[
                ("╭", Fg(Hint)),
                ("engine and limits", Bold(Text)),
                ("read-only", Fg(Hint)),
            ],
        }
    }
}
