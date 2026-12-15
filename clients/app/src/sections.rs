//! The sections of the Settings sheet (`app.md` §10): fifteen, in four
//! groups, and the slash commands that open them. The one list the window's
//! navigation, the palette's Settings rows and the command dispatcher read.

use agent::commands::Builtin;

/// The four groups of the window's navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavGroup {
    Model,
    Agent,
    Integrations,
    App,
}

impl NavGroup {
    pub const ALL: [Self; 4] = [Self::Model, Self::Agent, Self::Integrations, Self::App];

    /// The group's heading.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Model => "Model",
            Self::Agent => "Agent",
            Self::Integrations => "Integrations",
            Self::App => "App",
        }
    }

    /// The sections of the group, in order.
    pub fn sections(self) -> impl Iterator<Item = Section> {
        Section::ALL
            .into_iter()
            .filter(move |section| section.group() == self)
    }
}

/// A section of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Providers,
    Defaults,
    Effort,
    Context,
    Permissions,
    Security,
    Profiles,
    Capabilities,
    Skills,
    Plugins,
    Mcp,
    WebSearch,
    Editor,
    Appearance,
    Logs,
}

impl Section {
    pub const ALL: [Self; 15] = [
        Self::Providers,
        Self::Defaults,
        Self::Effort,
        Self::Context,
        Self::Permissions,
        Self::Security,
        Self::Profiles,
        Self::Capabilities,
        Self::Skills,
        Self::Plugins,
        Self::Mcp,
        Self::WebSearch,
        Self::Editor,
        Self::Appearance,
        Self::Logs,
    ];

    /// The name in the navigation and in the palette.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Providers => "Providers",
            Self::Defaults => "Defaults",
            Self::Effort => "Effort and thinking",
            Self::Context => "Context",
            Self::Permissions => "Permissions",
            Self::Security => "Security",
            Self::Profiles => "Profiles",
            Self::Capabilities => "Capabilities",
            Self::Skills => "Skills",
            Self::Plugins => "Plugins",
            Self::Mcp => "MCP servers",
            Self::WebSearch => "Web search",
            Self::Editor => "Editor and notifications",
            Self::Appearance => "Appearance",
            Self::Logs => "Logs and telemetry",
        }
    }

    #[must_use]
    pub const fn group(self) -> NavGroup {
        match self {
            Self::Providers | Self::Defaults | Self::Effort | Self::Context => NavGroup::Model,
            Self::Permissions
            | Self::Security
            | Self::Profiles
            | Self::Capabilities
            | Self::Skills
            | Self::Plugins => NavGroup::Agent,
            Self::Mcp | Self::WebSearch => NavGroup::Integrations,
            Self::Editor | Self::Appearance | Self::Logs => NavGroup::App,
        }
    }

    /// The section a palette row or a saved name stands for.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.name() == name)
    }

    /// The section a slash command opens (`app.md` §10): `/settings` opens the
    /// one last shown, so it names none. `/model`, `/mode`, `/effort`,
    /// `/thinking` and `/profile` open the tray's popovers instead.
    #[must_use]
    pub const fn opened_by(builtin: Builtin) -> Option<Self> {
        match builtin {
            Builtin::Provider => Some(Self::Providers),
            Builtin::Capabilities => Some(Self::Capabilities),
            Builtin::Security | Builtin::Sandbox => Some(Self::Security),
            Builtin::Skills => Some(Self::Skills),
            Builtin::Plugins => Some(Self::Plugins),
            Builtin::Mcp => Some(Self::Mcp),
            Builtin::Websearch => Some(Self::WebSearch),
            Builtin::Logger | Builtin::Telemetry => Some(Self::Logs),
            _ => None,
        }
    }
}

/// Whether a command opens the Settings sheet.
#[must_use]
pub const fn opens_settings(builtin: Builtin) -> bool {
    matches!(builtin, Builtin::Settings) || Section::opened_by(builtin).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_groups_hold_fifteen_sections_in_the_designs_order() {
        let names: Vec<(&str, Vec<&str>)> = NavGroup::ALL
            .into_iter()
            .map(|group| (group.name(), group.sections().map(Section::name).collect()))
            .collect();
        assert_eq!(
            names,
            vec![
                (
                    "Model",
                    vec!["Providers", "Defaults", "Effort and thinking", "Context"]
                ),
                (
                    "Agent",
                    vec![
                        "Permissions",
                        "Security",
                        "Profiles",
                        "Capabilities",
                        "Skills",
                        "Plugins"
                    ]
                ),
                ("Integrations", vec!["MCP servers", "Web search"]),
                (
                    "App",
                    vec![
                        "Editor and notifications",
                        "Appearance",
                        "Logs and telemetry"
                    ]
                ),
            ]
        );
    }

    #[test]
    fn each_settings_command_opens_its_section() {
        let opened = |builtin| Section::opened_by(builtin);
        assert_eq!(opened(Builtin::Provider), Some(Section::Providers));
        assert_eq!(opened(Builtin::Capabilities), Some(Section::Capabilities));
        assert_eq!(opened(Builtin::Sandbox), Some(Section::Security));
        assert_eq!(opened(Builtin::Security), Some(Section::Security));
        assert_eq!(opened(Builtin::Skills), Some(Section::Skills));
        assert_eq!(opened(Builtin::Plugins), Some(Section::Plugins));
        assert_eq!(opened(Builtin::Mcp), Some(Section::Mcp));
        assert_eq!(opened(Builtin::Websearch), Some(Section::WebSearch));
        assert_eq!(opened(Builtin::Logger), Some(Section::Logs));
        assert_eq!(opened(Builtin::Telemetry), Some(Section::Logs));
        assert_eq!(opened(Builtin::Settings), None);
        assert!(opens_settings(Builtin::Settings));
        // The popovers' commands stay popovers.
        for builtin in [
            Builtin::Model,
            Builtin::Mode,
            Builtin::Effort,
            Builtin::Thinking,
            Builtin::Profile,
        ] {
            assert!(!opens_settings(builtin), "{}", builtin.name());
        }
    }

    #[test]
    fn a_name_finds_its_section() {
        for section in Section::ALL {
            assert_eq!(Section::named(section.name()), Some(section));
        }
        assert_eq!(Section::named("Nothing"), None);
    }
}
