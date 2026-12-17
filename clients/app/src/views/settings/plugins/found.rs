//! What the Plugins page lists, read from the plugin folders at once.

use lulu_sdk::capabilities::plugins::sheet::{self, Entry};

use crate::views::settings::skills::SkillsAt;

/// What the page lists, read at once: the plugins `at` finds under a config,
/// global ones first, as the capability lists them.
#[derive(Debug, Clone, Default)]
pub struct FoundPlugins {
    pub at: SkillsAt,
    pub entries: Vec<Entry>,
}

impl FoundPlugins {
    /// Read the plugins `at` finds under `cfg`.
    #[must_use]
    pub fn read(cfg: &agent::Config, at: SkillsAt) -> Self {
        let entries = sheet::entries(cfg, &at.folders);
        Self { at, entries }
    }
}
