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
    pub fn sections(self) -> impl Iterator<Item = NavSection> {
        NavSection::ALL
            .into_iter()
            .filter(move |section| section.group() == self)
    }
}

/// A section of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavSection {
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

impl NavSection {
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
    matches!(builtin, Builtin::Settings) || NavSection::opened_by(builtin).is_some()
}

#[cfg(test)]
mod tests;
